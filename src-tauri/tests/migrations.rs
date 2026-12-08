#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;
use std::fs;

use inventory_management::startup::migrate::{
    apply_pending, apply_recovery_rule, ensure_bookkeeping, pending, MIGRATIONS,
};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

const EXPECTED_NAMES: [&str; 14] = [
    "20251113111102_init",
    "20251121175922_structure",
    "20251129221238_product_batch",
    "20251226201229_transaction_pay_due_date",
    "20260124164421_purchase_sale_price",
    "20260124193809_purchase_date",
    "20260527004038_user_roles",
    "20260528001455_multi_inventory",
    "20260528003620_fix_cascade_chain",
    "20260602215541_product_unit_price",
    "20260628000000_optional_batch_dates",
    "20260629000001_purchase_discount",
    "20260731000000_add_product_is_expirable",
    "20260812000000_optional_unique_phone",
];

#[test]
fn embedded_migration_names_are_exact_and_byte_sorted() {
    let names = MIGRATIONS.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    assert_eq!(names, EXPECTED_NAMES);
    assert!(names
        .windows(2)
        .all(|pair| pair[0].as_bytes() < pair[1].as_bytes()));
}

#[test]
fn embedded_migrations_match_the_pinned_sha256_checksums() {
    let checksums = include_str!("../migrations/CHECKSUMS")
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let checksum = parts.next()?.to_owned();
            let path = parts.next()?.to_owned();
            Some((path, checksum))
        })
        .collect::<BTreeMap<_, _>>();

    for (name, sql) in MIGRATIONS {
        let expected = checksums
            .get(&format!("{name}/migration.sql"))
            .expect("checksum entry exists");
        let actual = Sha256::digest(sql.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(&actual, expected, "checksum for {name}");
    }
}

#[test]
fn migrations_have_no_transaction_control_or_trigger_statements() {
    for (name, sql) in MIGRATIONS {
        for statement in sql
            .lines()
            .filter(|line| !line.trim_start().starts_with("--"))
            .collect::<String>()
            .split(';')
            .map(str::trim)
        {
            let statement = statement.to_ascii_uppercase();
            assert!(
                !["BEGIN", "COMMIT", "END", "ROLLBACK"]
                    .iter()
                    .any(|keyword| statement == *keyword
                        || statement.starts_with(&format!("{keyword} "))),
                "transaction control in {name}: {statement}"
            );
            assert!(
                !statement.starts_with("CREATE TRIGGER"),
                "trigger in {name}: {statement}"
            );
        }
    }
}

#[test]
fn fresh_database_migrates_once_and_preserves_unknown_records() {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("fresh.db");
    let connection = Connection::open(&path).expect("new database");
    ensure_bookkeeping(&connection).expect("bookkeeping table");
    connection
        .execute(
            "INSERT INTO _applied_migrations (name) VALUES (?1)",
            ["from-a-newer-build"],
        )
        .expect("unknown migration record");
    apply_recovery_rule(&connection).expect("recovery check");
    apply_pending(&connection).expect("apply migrations");

    let count: i64 = connection
        .query_row("SELECT count(*) FROM _applied_migrations", [], |row| {
            row.get(0)
        })
        .expect("migration count");
    assert_eq!(count, 15);
    let before = common::dump(&path).expect("dump after first run");
    assert!(pending(&connection).expect("pending migrations").is_empty());
    apply_pending(&connection).expect("repeat migration run");
    let after = common::dump(&path).expect("dump after second run");
    assert_eq!(before, after);

    let unknown: i64 = connection
        .query_row(
            "SELECT count(*) FROM _applied_migrations WHERE name = ?1",
            ["from-a-newer-build"],
            |row| row.get(0),
        )
        .expect("unknown migration retained");
    assert_eq!(unknown, 1);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn broken_multi_inventory_records_are_recovered_and_reapplied() {
    let path = common::copy_fixture("electron-broken-multi-inventory.db").expect("fixture copy");
    let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("open fixture");
    apply_recovery_rule(&connection).expect("apply recovery rule");
    for name in [
        "20260528001455_multi_inventory",
        "20260528003620_fix_cascade_chain",
    ] {
        let count: i64 = connection
            .query_row(
                "SELECT count(*) FROM _applied_migrations WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .expect("check recovered record");
        assert_eq!(count, 0);
    }
    assert!(pending(&connection)
        .expect("pending migrations")
        .contains(&"20260528001455_multi_inventory"));
    apply_pending(&connection).expect("reapply migrations");
    let has_inventory_id: bool = connection
        .prepare("PRAGMA table_info('Purchase')")
        .expect("purchase columns")
        .query_map([], |row| row.get::<_, String>(1))
        .expect("read purchase columns")
        .filter_map(Result::ok)
        .any(|column| column == "inventoryId");
    assert!(has_inventory_id);
}

#[test]
fn pre_multi_inventory_migrations_preserve_rows_and_foreign_keys() {
    let path = common::copy_fixture("electron-pre-multi-inventory.db").expect("fixture copy");
    let before = common::table_counts(&path).expect("historical row counts");
    let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("open fixture");
    apply_recovery_rule(&connection).expect("recovery rule");
    apply_pending(&connection).expect("apply remaining migrations");
    let after = common::table_counts(&path).expect("upgraded row counts");
    for (table, before_count) in before {
        if table == "_applied_migrations" {
            continue;
        }
        assert_eq!(
            after.get(&table),
            Some(&before_count),
            "row count in {table}"
        );
    }
    let mut violations = connection
        .prepare("PRAGMA foreign_key_check")
        .expect("foreign key check");
    let rows = violations
        .query_map([], |_| Ok(()))
        .expect("read foreign key violations")
        .count();
    assert_eq!(rows, 0);
}

#[cfg(feature = "fault-injection")]
#[test]
fn fault_injected_migration_is_byte_atomic_and_fk_increase_rolls_back() {
    use inventory_management::startup::migrate::{
        apply_migration, apply_pending_with_fault_injection,
    };

    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("fault.db");
    let connection = Connection::open(&path).expect("new database");
    ensure_bookkeeping(&connection).expect("bookkeeping table");
    for (name, sql) in &MIGRATIONS[..MIGRATIONS.len() - 1] {
        connection
            .pragma_update(None, "foreign_keys", "OFF")
            .expect("disable fk");
        connection
            .execute_batch(sql)
            .expect("apply setup migration");
        connection
            .execute("INSERT INTO _applied_migrations (name) VALUES (?1)", [name])
            .expect("record setup migration");
    }
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable fk");
    let before = common::sha256(&path).expect("database hash before fault");
    let last_name = MIGRATIONS
        .last()
        .map(|(name, _)| *name)
        .expect("last migration");
    let error =
        apply_pending_with_fault_injection(&connection).expect_err("fault injection should fail");
    assert_eq!(error.code, "DB_MIGRATION_FAILED");
    assert_eq!(
        common::sha256(&path).expect("database hash after fault"),
        before
    );
    let absent: i64 = connection
        .query_row(
            "SELECT count(*) FROM _applied_migrations WHERE name = ?1",
            [last_name],
            |row| row.get(0),
        )
        .expect("check failed migration record");
    assert_eq!(absent, 0);

    let fk_path = directory.join("foreign-keys.db");
    let fk = Connection::open(&fk_path).expect("foreign key database");
    fk.execute_batch(
        "PRAGMA foreign_keys=OFF;
         CREATE TABLE parent (id INTEGER PRIMARY KEY);
         CREATE TABLE child (parent_id INTEGER REFERENCES parent(id));
         INSERT INTO child (parent_id) VALUES (77);",
    )
    .expect("seed existing violation");
    ensure_bookkeeping(&fk).expect("fk bookkeeping");
    apply_migration(&fk, "no_new_violation", "CREATE TABLE marker (id INTEGER)")
        .expect("old violation does not block migration");
    let failure = apply_migration(
        &fk,
        "new_violation",
        "INSERT INTO child (parent_id) VALUES (88)",
    )
    .expect_err("new violation is rejected");
    assert_eq!(failure.code, "DB_MIGRATION_FAILED");
    let child_count: i64 = fk
        .query_row("SELECT count(*) FROM child", [], |row| row.get(0))
        .expect("child count after rollback");
    assert_eq!(child_count, 1);
    let _ = fs::remove_dir_all(directory);
}

#[cfg(feature = "fault-injection")]
#[test]
fn startup_migrations_succeed_when_fault_injection_feature_is_enabled() {
    use inventory_management::startup::run_with_paths;

    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("feature-enabled.db");
    drop(run_with_paths(&path, None).expect("feature-enabled startup succeeds"));
    let connection = Connection::open(&path).expect("open startup database");
    let count: i64 = connection
        .query_row("SELECT count(*) FROM _applied_migrations", [], |row| {
            row.get(0)
        })
        .expect("read migration count");
    assert_eq!(count, 14);
    let _ = fs::remove_dir_all(directory);
}
