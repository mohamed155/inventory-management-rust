#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use inventory_management::error::ErrorCode;
use inventory_management::inventories::repo;
use inventory_management::startup::migrate;
use inventory_management::sync::format::{Change, Operation};
use rusqlite::Connection;

const ACTOR: &str = "actor";

fn migrated_database() -> (PathBuf, Connection) {
    let directory = common::temp_dir().expect("create temporary directory");
    let database = directory.join("test.db");
    let connection = Connection::open(&database).expect("open temporary database");
    for (_, migration) in inventory_management::startup::migrate::MIGRATIONS {
        connection
            .execute_batch(migration)
            .expect("apply current app migration");
    }
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    common::seed_dashboard_user(&connection, ACTOR).expect("seed the acting user");
    (directory, connection)
}

/// Brings a copy of a fixture database up to the current schema, with foreign keys on.
fn migrate_fixture(connection: &Connection) {
    migrate::ensure_bookkeeping(connection).expect("bookkeeping table");
    migrate::apply_pending(connection).expect("apply migrations");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
}

fn admin_id(connection: &Connection) -> String {
    connection
        .query_row(
            "SELECT id FROM User WHERE role = 'admin' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("fixture admin exists")
}

#[test]
fn get_all_uses_sql_text_order_and_converts_fixture_dates_to_bridge_values() {
    let database = common::copy_fixture("electron-latest.db").expect("copy latest fixture");
    let connection = Connection::open(&database).expect("open fixture database");
    let inventories = repo::get_all(&connection).expect("list inventories");
    let expected_ids = {
        let mut statement = connection
            .prepare("SELECT id FROM Inventory ORDER BY createdAt ASC")
            .expect("prepare ordered query");
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query ordered inventory ids")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("read ordered inventory ids")
    };

    assert_eq!(
        inventories
            .iter()
            .map(|inventory| inventory.id.clone())
            .collect::<Vec<_>>(),
        expected_ids
    );
    let default_raw_date: String = connection
        .query_row(
            "SELECT createdAt FROM Inventory WHERE id = 'default'",
            [],
            |row| row.get(0),
        )
        .expect("read seeded inventory date");
    assert_eq!(default_raw_date.len(), 19);
    assert!(default_raw_date.contains(' '));

    let default_inventory = inventories
        .iter()
        .find(|inventory| inventory.id == "default")
        .expect("default inventory is present");
    assert!(default_inventory.created_at.ends_with('Z'));
    assert!(default_inventory.updated_at.ends_with('Z'));
    assert!(
        inventories
            .iter()
            .all(|inventory| inventory.created_at.contains('T')
                && inventory.created_at.ends_with('Z'))
    );

    drop(connection);
    if let Some(parent) = database.parent() {
        fs::remove_dir_all(parent).expect("remove fixture copy");
    }
}

#[test]
fn create_writes_prisma_dates_and_a_lowercase_v4_id() {
    let (directory, connection) = migrated_database();
    let inventory = repo::create(&connection, "New inventory", ACTOR).expect("create inventory");

    assert_eq!(inventory.name, "New inventory");
    assert_eq!(
        uuid::Uuid::parse_str(&inventory.id)
            .expect("valid inventory UUID")
            .get_version_num(),
        4
    );
    assert_eq!(inventory.id, inventory.id.to_ascii_lowercase());
    let (created_at, updated_at): (String, String) = connection
        .query_row(
            "SELECT createdAt, updatedAt FROM Inventory WHERE id = ?1",
            [&inventory.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read created timestamps");
    for value in [created_at, updated_at] {
        assert_eq!(value.len(), 29);
        assert!(value.contains('T'));
        assert!(value.ends_with("+00:00"));
    }

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn get_by_id_and_count_cover_existing_and_missing_inventories() {
    let (directory, connection) = migrated_database();
    let created = repo::create(&connection, "Lookup inventory", ACTOR).expect("create inventory");

    assert_eq!(repo::count(&connection).expect("inventory count"), 2);
    assert_eq!(
        repo::get_by_id(&connection, &created.id).expect("known id"),
        Some(created)
    );
    assert_eq!(
        repo::get_by_id(&connection, "missing-id").expect("unknown id"),
        None
    );

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn update_renames_inventory_and_missing_id_returns_not_found() {
    let (directory, connection) = migrated_database();
    let created = repo::create(&connection, "Before rename", ACTOR).expect("create inventory");
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Inventory SET updatedAt = '2020-01-01T00:00:00.000+00:00' WHERE id = ?1",
            [&created.id],
        )
    })
    .expect("set known old timestamp");

    let updated =
        repo::update(&connection, &created.id, "After rename", ACTOR).expect("rename inventory");
    assert_eq!(updated.name, "After rename");
    let raw_updated_at: String = connection
        .query_row(
            "SELECT updatedAt FROM Inventory WHERE id = ?1",
            [&created.id],
            |row| row.get(0),
        )
        .expect("read updated timestamp");
    assert_ne!(raw_updated_at, "2020-01-01T00:00:00.000+00:00");
    assert_eq!(
        repo::update(&connection, "missing-id", "Does not exist", ACTOR)
            .expect_err("missing inventory is not renamed")
            .code,
        ErrorCode::NotFound
    );

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn delete_enforces_last_inventory_and_missing_id_rules() {
    let (directory, connection) = migrated_database();
    let second_inventory =
        repo::create(&connection, "Second inventory", ACTOR).expect("create inventory");

    assert_eq!(
        repo::delete(&connection, "missing-id", ACTOR)
            .expect_err("missing inventory is not deleted")
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(repo::count(&connection).expect("count unchanged"), 2);
    repo::delete(&connection, &second_inventory.id, ACTOR).expect("delete second inventory");
    assert_eq!(
        repo::count(&connection).expect("second inventory removed"),
        1
    );
    assert_eq!(
        repo::delete(&connection, "default", ACTOR)
            .expect_err("last inventory cannot be deleted")
            .code,
        ErrorCode::LastInventory
    );
    assert_eq!(repo::count(&connection).expect("last inventory remains"), 1);

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

fn scoped_counts(connection: &Connection, inventory_id: &str) -> BTreeMap<String, i64> {
    let queries = [
        ("Product", "SELECT count(*) FROM Product WHERE inventoryId = ?1"),
        ("ProductBatch", "SELECT count(*) FROM ProductBatch b JOIN Product p ON p.id = b.productId WHERE p.inventoryId = ?1"),
        ("Customer", "SELECT count(*) FROM Customer WHERE inventoryId = ?1"),
        ("Provider", "SELECT count(*) FROM Provider WHERE inventoryId = ?1"),
        ("Purchase", "SELECT count(*) FROM Purchase WHERE inventoryId = ?1"),
        ("PurchaseItem", "SELECT count(*) FROM PurchaseItem i JOIN Purchase p ON p.id = i.purchaseId WHERE p.inventoryId = ?1"),
        ("Sale", "SELECT count(*) FROM Sale WHERE inventoryId = ?1"),
        ("SaleItem", "SELECT count(*) FROM SaleItem i JOIN Sale s ON s.id = i.saleId WHERE s.inventoryId = ?1"),
    ];
    queries
        .into_iter()
        .map(|(table, sql)| {
            let count = connection
                .query_row(sql, [inventory_id], |row| row.get(0))
                .expect("count rows scoped to inventory");
            (table.to_owned(), count)
        })
        .collect()
}

fn total_rows(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
            row.get(0)
        })
        .expect("count rows")
}

#[test]
fn deleting_fixture_inventory_cascades_only_its_domain_rows() {
    let database = common::copy_fixture("electron-latest.db").expect("copy latest fixture");
    let connection = Connection::open(&database).expect("open fixture database");
    migrate_fixture(&connection);
    let inventories = repo::get_all(&connection).expect("read fixture inventories");
    let target_id = inventories
        .iter()
        .find(|inventory| inventory.id == "default")
        .expect("seeded default inventory exists")
        .id
        .clone();
    let other_counts = inventories
        .iter()
        .filter(|inventory| inventory.id != target_id)
        .map(|inventory| {
            (
                inventory.id.clone(),
                scoped_counts(&connection, &inventory.id),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let target_before = scoped_counts(&connection, &target_id);
    assert!(target_before.values().all(|count| *count > 0));

    let users_before = total_rows(&connection, "User");

    let changes_before = change_count(&connection);
    repo::delete(&connection, &target_id, &admin_id(&connection)).expect("delete target inventory");

    assert_eq!(change_count(&connection), changes_before + 1);
    let operations = last_operations(&connection);
    assert!(
        matches!(
            operations.as_slice(),
            [Operation::Delete(delete)] if delete.record_type == "Inventory" && delete.id == target_id
        ),
        "{operations:?}"
    );

    assert_eq!(total_rows(&connection, "User"), users_before);
    let orphans: i64 = connection
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .expect("check foreign keys");
    assert_eq!(orphans, 0);
    assert_eq!(
        repo::get_by_id(&connection, &target_id).expect("target lookup"),
        None
    );
    for (inventory_id, counts_before) in other_counts {
        assert_eq!(scoped_counts(&connection, &inventory_id), counts_before);
    }
    assert!(scoped_counts(&connection, &target_id)
        .values()
        .all(|count| *count == 0));

    drop(connection);
    if let Some(parent) = database.parent() {
        fs::remove_dir_all(parent).expect("remove fixture copy");
    }
}

#[test]
fn failed_delete_keeps_the_inventory_and_all_its_history() {
    let database = common::copy_fixture("electron-latest.db").expect("copy latest fixture");
    let connection = Connection::open(&database).expect("open fixture database");
    migrate_fixture(&connection);
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER refuse_delete BEFORE DELETE ON Inventory
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .expect("make the last delete step fail");
    let before = scoped_counts(&connection, "default");
    assert!(before.values().all(|count| *count > 0));

    let changes_before = change_count(&connection);

    repo::delete(&connection, "default", &admin_id(&connection)).expect_err("delete fails");

    assert_eq!(change_count(&connection), changes_before);

    assert_eq!(scoped_counts(&connection, "default"), before);

    drop(connection);
    if let Some(parent) = database.parent() {
        fs::remove_dir_all(parent).expect("remove fixture copy");
    }
}

fn change_count(connection: &Connection) -> i64 {
    total_rows(connection, "Change")
}

fn last_operations(connection: &Connection) -> Vec<Operation> {
    let payload: Vec<u8> = connection
        .query_row(
            "SELECT payload FROM \"Change\" ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("read the newest change");
    Change::parse(&payload)
        .expect("parse the change")
        .operations()
        .expect("read the change body")
}

#[test]
fn every_successful_write_logs_one_change_and_a_failed_one_logs_none() {
    let (directory, connection) = migrated_database();
    let start = change_count(&connection);

    let created = repo::create(&connection, "Logged", ACTOR).expect("create");
    assert_eq!(change_count(&connection), start + 1);
    assert!(matches!(
        last_operations(&connection).as_slice(),
        [Operation::Create { record_type, id, .. }] if record_type == "Inventory" && *id == created.id
    ));
    repo::update(&connection, &created.id, "Renamed", ACTOR).expect("update");
    assert_eq!(change_count(&connection), start + 2);
    repo::delete(&connection, &created.id, ACTOR).expect("delete");
    assert_eq!(change_count(&connection), start + 3);

    let failures = [
        repo::create(&connection, "Refused", "missing").map(drop),
        repo::update(&connection, "default", "Refused", "missing").map(drop),
        repo::update(&connection, "missing-id", "Refused", ACTOR).map(drop),
        repo::delete(&connection, "default", "missing"),
        repo::delete(&connection, "default", ACTOR),
    ];
    let codes = failures.map(|result| result.expect_err("the write is refused").code);
    assert_eq!(
        codes,
        [
            ErrorCode::NotFound,
            ErrorCode::NotFound,
            ErrorCode::NotFound,
            ErrorCode::NotFound,
            ErrorCode::LastInventory,
        ]
    );
    assert_eq!(change_count(&connection), start + 3);
    assert_eq!(repo::count(&connection).expect("count"), 1);

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}
