#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
#[path = "common/rebuild.rs"]
mod rebuild_check;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use inventory_management::error::ErrorCode;
use inventory_management::handover::preferences::CurrencyCode;
use inventory_management::inventories::repo;
use inventory_management::startup::migrate;
use inventory_management::sync::format::{Change, Operation};
use inventory_management::sync::identity;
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
    migrate_fixture(&connection);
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
    let inventory =
        repo::create(&connection, "New inventory", None, ACTOR).expect("create inventory");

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
    let created =
        repo::create(&connection, "Lookup inventory", None, ACTOR).expect("create inventory");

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
fn update_refuses_a_blank_name_and_stores_a_name_trimmed() {
    let (directory, connection) = migrated_database();
    let created = repo::create(&connection, "Shop", None, ACTOR).expect("create inventory");
    let name = || {
        repo::get_by_id(&connection, &created.id)
            .expect("read inventory")
            .expect("inventory exists")
            .name
    };

    for blank in ["", "   "] {
        assert_eq!(
            repo::update(&connection, &created.id, Some(blank), None, ACTOR)
                .expect_err("a blank name is refused")
                .code,
            ErrorCode::ChoiceNotAvailable
        );
        assert_eq!(name(), "Shop");
    }
    repo::update(&connection, &created.id, Some("  Corner "), None, ACTOR).expect("rename");
    assert_eq!(name(), "Corner");
    repo::update(
        &connection,
        &created.id,
        None,
        Some(CurrencyCode::Usd),
        ACTOR,
    )
    .expect("a currency change alone needs no name");
    assert_eq!(name(), "Corner");

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn update_renames_inventory_and_missing_id_returns_not_found() {
    let (directory, connection) = migrated_database();
    let created =
        repo::create(&connection, "Before rename", None, ACTOR).expect("create inventory");
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Inventory SET updatedAt = '2020-01-01T00:00:00.000+00:00' WHERE id = ?1",
            [&created.id],
        )
    })
    .expect("set known old timestamp");

    let updated = repo::update(&connection, &created.id, Some("After rename"), None, ACTOR)
        .expect("rename inventory");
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
        repo::update(
            &connection,
            "missing-id",
            Some("Does not exist"),
            None,
            ACTOR
        )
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
        repo::create(&connection, "Second inventory", None, ACTOR).expect("create inventory");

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
    Change::from_stored(&payload)
        .expect("parse the change")
        .operations()
        .expect("read the change body")
}

#[test]
fn every_successful_write_logs_one_change_and_a_failed_one_logs_none() {
    let (directory, connection) = migrated_database();
    let start = change_count(&connection);

    let created = repo::create(&connection, "Logged", None, ACTOR).expect("create");
    assert_eq!(change_count(&connection), start + 1);
    assert!(matches!(
        last_operations(&connection).as_slice(),
        [Operation::Create { record_type, id, .. }] if record_type == "Inventory" && *id == created.id
    ));
    repo::update(&connection, &created.id, Some("Renamed"), None, ACTOR).expect("update");
    assert_eq!(change_count(&connection), start + 2);
    repo::delete(&connection, &created.id, ACTOR).expect("delete");
    assert_eq!(change_count(&connection), start + 3);

    let failures = [
        repo::create(&connection, "Refused", None, "missing").map(drop),
        repo::update(&connection, "default", Some("Refused"), None, "missing").map(drop),
        repo::update(&connection, "missing-id", Some("Refused"), None, ACTOR).map(drop),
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

// ---- Currency (spec 011 user story 6, research R12) ----

/// Removes its folder even when the test fails.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The upgraded latest fixture: its inventories have no currency and the handover is pending.
fn upgraded_database() -> (RemoveOnDrop, Connection) {
    let database = common::copy_fixture("electron-latest.db").expect("copy latest fixture");
    let connection = Connection::open(&database).expect("open fixture database");
    migrate_fixture(&connection);
    let directory = database.parent().expect("fixture directory").to_path_buf();
    (RemoveOnDrop(directory), connection)
}

/// A new install, made the way startup makes one.
fn new_install() -> (RemoveOnDrop, Connection) {
    let directory = common::temp_dir().expect("create temporary directory");
    let connection = Connection::open(directory.join("test.db")).expect("open temporary database");
    migrate_fixture(&connection);
    (RemoveOnDrop(directory), connection)
}

fn currencies(connection: &Connection) -> BTreeMap<String, Option<CurrencyCode>> {
    repo::get_all(connection)
        .expect("list inventories")
        .into_iter()
        .map(|inventory| (inventory.id, inventory.currency))
        .collect()
}

fn currency_pending(connection: &Connection) -> bool {
    connection
        .query_row("SELECT currencyPending FROM SyncState", [], |row| {
            row.get(0)
        })
        .expect("read the handover flag")
}

#[test]
fn the_handover_fills_only_empty_currencies_once_as_one_change_from_before_the_upgrade() {
    let (_directory, connection) = upgraded_database();
    let admin = admin_id(&connection);
    let chosen = repo::create(&connection, "Chosen", Some(CurrencyCode::Usd), &admin)
        .expect("create an inventory with a currency");
    assert!(currency_pending(&connection));
    let empty = currencies(&connection)
        .into_iter()
        .filter(|(_, currency)| currency.is_none())
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    assert!(!empty.is_empty());
    let changes_before = change_count(&connection);
    let dates_before = updated_dates(&connection);

    repo::adopt_device_currency(&connection, CurrencyCode::Sar).expect("hand over the currency");

    assert_eq!(updated_dates(&connection), dates_before);
    let after = currencies(&connection);
    assert!(empty.iter().all(|id| after[id] == Some(CurrencyCode::Sar)));
    assert_eq!(after[&chosen.id], Some(CurrencyCode::Usd));
    assert!(!currency_pending(&connection));
    assert_eq!(change_count(&connection), changes_before + 1);
    let payload: Vec<u8> = connection
        .query_row(
            "SELECT payload FROM \"Change\" ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("read the newest change");
    let change = Change::from_stored(&payload).expect("parse the change");
    assert!(change.envelope.start, "marked as before the upgrade");
    assert!(change.envelope.user.is_none(), "no user is known");
    let author: (Option<String>, Option<String>) = connection
        .query_row(
            "SELECT userId, userName FROM \"Change\" ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read the author");
    assert_eq!(author, (None, None));
    assert_rebuilds_from_the_log(&connection);
    assert_eq!(change.operations().expect("operations").len(), empty.len());

    repo::adopt_device_currency(&connection, CurrencyCode::Gbp).expect("a second call");
    assert_eq!(currencies(&connection), after);
    assert_eq!(change_count(&connection), changes_before + 1);
}

fn updated_dates(connection: &Connection) -> BTreeMap<String, String> {
    repo::get_all(connection)
        .expect("list inventories")
        .into_iter()
        .map(|inventory| (inventory.id, inventory.updated_at))
        .collect()
}

fn assert_rebuilds_from_the_log(connection: &Connection) {
    let folder = RemoveOnDrop(common::temp_dir().expect("folder for the rebuild"));
    let differences = rebuild_check::rebuild_from_log(connection, &folder.0).expect("rebuild");
    assert_eq!(differences, Vec::<String>::new());
}

/// A restore gives the database a new device ID before the handover runs.
#[test]
fn the_handover_after_a_device_id_change_still_rebuilds_from_the_log() {
    let (_directory, connection) = upgraded_database();
    let transaction = connection.unchecked_transaction().expect("transaction");
    identity::replace_this_device(&transaction).expect("new device ID");
    transaction.commit().expect("commit");

    repo::adopt_device_currency(&connection, CurrencyCode::Sar).expect("hand over the currency");

    assert!(currencies(&connection)
        .values()
        .all(|currency| *currency == Some(CurrencyCode::Sar)));
    assert_rebuilds_from_the_log(&connection);
}

#[test]
fn the_handover_with_nothing_empty_logs_nothing_and_is_no_longer_pending() {
    let (_directory, connection) = upgraded_database();
    let admin = admin_id(&connection);
    for id in currencies(&connection).keys() {
        repo::update(&connection, id, None, Some(CurrencyCode::Eur), &admin).expect("set currency");
    }
    let changes_before = change_count(&connection);

    repo::adopt_device_currency(&connection, CurrencyCode::Sar).expect("hand over the currency");

    assert!(!currency_pending(&connection));
    assert_eq!(change_count(&connection), changes_before);
    assert!(currencies(&connection)
        .values()
        .all(|currency| *currency == Some(CurrencyCode::Eur)));
}

#[test]
fn a_new_inventory_gets_the_given_currency_or_egp() {
    let (directory, connection) = migrated_database();
    let _directory = RemoveOnDrop(directory);

    let given = repo::create(&connection, "Given", Some(CurrencyCode::Aed), ACTOR).expect("create");
    let default = repo::create(&connection, "Default", None, ACTOR).expect("create");

    assert_eq!(given.currency, Some(CurrencyCode::Aed));
    assert_eq!(default.currency, Some(CurrencyCode::Egp));
    assert_eq!(currencies(&connection)[&given.id], given.currency);
    assert_eq!(currencies(&connection)[&default.id], default.currency);
}

#[test]
fn a_rename_keeps_the_currency_and_a_currency_change_keeps_the_name_and_other_inventories() {
    let (directory, connection) = migrated_database();
    let _directory = RemoveOnDrop(directory);
    let first = repo::create(&connection, "First", Some(CurrencyCode::Usd), ACTOR).expect("create");
    let other = repo::create(&connection, "Other", Some(CurrencyCode::Eur), ACTOR).expect("create");

    let renamed =
        repo::update(&connection, &first.id, Some("Renamed"), None, ACTOR).expect("rename");
    let changed = repo::update(&connection, &first.id, None, Some(CurrencyCode::Gbp), ACTOR)
        .expect("change the currency");

    assert_eq!(renamed.currency, Some(CurrencyCode::Usd));
    assert_eq!(changed.name, "Renamed");
    assert_eq!(changed.currency, Some(CurrencyCode::Gbp));
    assert_eq!(currencies(&connection)[&other.id], Some(CurrencyCode::Eur));
}

#[test]
fn a_new_install_starts_with_egp_and_nothing_to_hand_over() {
    let (_directory, connection) = new_install();

    assert_eq!(
        currencies(&connection),
        BTreeMap::from([("default".to_owned(), Some(CurrencyCode::Egp))])
    );
    assert!(!currency_pending(&connection));
    repo::adopt_device_currency(&connection, CurrencyCode::Sar).expect("nothing to do");
    assert_eq!(currencies(&connection)["default"], Some(CurrencyCode::Egp));
    assert_eq!(change_count(&connection), 0);
}
