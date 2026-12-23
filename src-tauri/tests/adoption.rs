#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use inventory_management::startup::run_with_paths;
use rusqlite::{Connection, OpenFlags};

#[cfg(feature = "fault-injection")]
use inventory_management::startup::run_with_paths_and_fault_injection;

fn prefixed_files(directory: &Path, prefix: &str) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .expect("read database directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(prefix))
        })
        .collect()
}

/// The columns each table has in this database, in declaration order.
fn columns_of_tables(path: &Path, tables: &[String]) -> Vec<(String, Vec<String>)> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open database read-only");
    tables
        .iter()
        .map(|table| {
            let mut statement = connection
                .prepare(&format!("PRAGMA table_info(\"{table}\")"))
                .expect("prepare column list");
            let columns = statement
                .query_map([], |row| row.get::<_, String>(1))
                .expect("list columns")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("collect columns");
            (table.clone(), columns)
        })
        .collect()
}

/// Rows of the given tables, one sorted line per row, reading only the given columns, so that
/// adoption can be checked without depending on the newest schema: tables added by later migrations
/// are simply not listed, and columns added later (such as `Inventory.currency`) are not read.
fn rows_of_tables(path: &Path, tables: &[(String, Vec<String>)]) -> Vec<String> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open database read-only");
    let mut rows = Vec::new();
    for (table, columns) in tables {
        let column_list = columns
            .iter()
            .map(|column| format!("\"{column}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let mut statement = connection
            .prepare(&format!("SELECT {column_list} FROM \"{table}\""))
            .expect("prepare table read");
        let column_count = statement.column_count();
        let table_rows = statement
            .query_map([], |row| {
                let values = (0..column_count)
                    .map(|index| row.get::<_, rusqlite::types::Value>(index))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(format!("{table}: {values:?}"))
            })
            .expect("read table rows")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("collect table rows");
        rows.extend(table_rows);
    }
    rows.sort();
    rows
}

fn table_names(path: &Path) -> Vec<String> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open database read-only");
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> '_applied_migrations' ORDER BY name")
        .expect("prepare table list");
    let names = statement
        .query_map([], |row| row.get::<_, String>(0))
        .expect("list tables")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect tables");
    names
}

/// One applied migration per folder in `src-tauri/migrations`, so the count moves with new migrations.
fn migration_folder_count() -> i64 {
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    fs::read_dir(migrations)
        .expect("read migrations folder")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_dir())
        .count()
        .try_into()
        .expect("migration count fits in i64")
}

fn copy_fixture_to(source_name: &str, destination: &Path) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(source_name);
    fs::copy(source, destination).expect("copy fixture into test database");
}

#[test]
fn adoption_backup_precedes_writes_and_is_not_repeated() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    copy_fixture_to("electron-latest.db", &database);
    let original_dump = common::dump(&database).expect("source dump");
    let original_tables = table_names(&database);
    let original_columns = columns_of_tables(&database, &original_tables);
    let original_rows = rows_of_tables(&database, &original_columns);

    drop(run_with_paths(&database, None).expect("adopt latest fixture"));
    let adoption_backups = prefixed_files(&directory, "app.db.backup-adoption-");
    assert_eq!(adoption_backups.len(), 1);
    assert_eq!(
        common::dump(&adoption_backups[0]).expect("backup dump"),
        original_dump
    );
    assert_eq!(
        Connection::open(&adoption_backups[0])
            .expect("open adoption backup")
            .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
            .expect("backup integrity check"),
        "ok"
    );
    assert!(directory.join("app.db.adopted").exists());
    // Adoption migrates the database, so its full dump gains the newer tables and triggers. The rows
    // of every table that the fixture already had must be exactly the same.
    assert_eq!(
        rows_of_tables(&database, &original_columns),
        original_rows,
        "adoption must not change existing rows"
    );

    drop(run_with_paths(&database, None).expect("repeat startup"));
    assert_eq!(
        prefixed_files(&directory, "app.db.backup-adoption-").len(),
        1
    );
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn adoption_backup_of_pre_multi_database_precedes_bookkeeping_and_migrations() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    copy_fixture_to("electron-pre-multi-inventory.db", &database);
    let original_dump = common::dump(&database).expect("source dump");

    drop(run_with_paths(&database, None).expect("adopt historical fixture"));

    let backups = prefixed_files(&directory, "app.db.backup-adoption-");
    assert_eq!(backups.len(), 1);
    assert_eq!(
        common::dump(&backups[0]).expect("adoption backup dump"),
        original_dump
    );
    let connection = Connection::open(&database).expect("open migrated database");
    let migration_count: i64 = connection
        .query_row("SELECT count(*) FROM _applied_migrations", [], |row| {
            row.get(0)
        })
        .expect("migration count");
    assert_eq!(migration_count, migration_folder_count());
    let purchase_has_inventory_id: i64 = connection
        .query_row(
            "SELECT count(*) FROM pragma_table_info('Purchase') WHERE name = 'inventoryId'",
            [],
            |row| row.get(0),
        )
        .expect("Purchase inventoryId column");
    assert_eq!(purchase_has_inventory_id, 1);
    let _ = fs::remove_dir_all(directory);
}

#[cfg(feature = "fault-injection")]
#[test]
fn startup_fault_injection_rolls_back_first_pending_migration_after_backup() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    copy_fixture_to("electron-pre-multi-inventory.db", &database);
    fs::write(directory.join("app.db.adopted"), "already adopted").expect("adoption marker");
    let original_hash = common::sha256(&database).expect("source hash");

    let error = run_with_paths_and_fault_injection(&database, None)
        .err()
        .expect("explicit fault-injection flag should fail startup");

    assert_eq!(error.code, "DB_MIGRATION_FAILED");
    assert_eq!(
        common::sha256(&database).expect("database hash after injected failure"),
        original_hash
    );
    assert_eq!(
        prefixed_files(&directory, "app.db.backup-premigration-").len(),
        1
    );
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn startup_warns_about_existing_foreign_key_violations_but_continues() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    copy_fixture_to("electron-pre-multi-inventory.db", &database);
    fs::write(directory.join("app.db.adopted"), "already adopted").expect("adoption marker");
    let connection = Connection::open(&database).expect("open historical database");
    connection
        .execute_batch("PRAGMA foreign_keys=OFF")
        .expect("disable FK enforcement");
    connection
        .execute(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            ("orphan-item", "missing-sale", "missing-product", "missing-batch", 1, 1.0),
        )
        .expect("insert orphan row");
    drop(connection);

    drop(run_with_paths(&database, None).expect("existing FK violation does not block startup"));

    let log =
        fs::read_to_string(directory.join("inventory-management.log")).expect("startup log exists");
    assert!(log.contains("WARN"));
    assert!(log.contains("pre-existing foreign-key violations"));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn successful_startup_logs_the_read_only_journal_mode() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");

    drop(run_with_paths(&database, None).expect("fresh database startup"));

    let log = fs::read_to_string(directory.join("inventory-management.log"))
        .expect("successful startup log exists");
    assert!(log.contains("journal_mode=delete"));
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn pre_migration_backups_do_not_collide_and_keep_three_recent() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("electron-pre-multi-inventory.db");
    let adoption_backup = directory.join("app.db.backup-adoption-kept");
    fs::write(&adoption_backup, "keep adoption backup").expect("seed adoption backup");
    fs::write(
        directory.join("app.db.adopted"),
        "existing installation marker",
    )
    .expect("adoption marker");

    for _ in 0..4 {
        fs::copy(&source, &database).expect("reset historical database");
        drop(run_with_paths(&database, None).expect("pre-migration startup"));
        let backups = prefixed_files(&directory, "app.db.backup-premigration-");
        assert!(backups.len() <= 3);
        assert!(adoption_backup.exists());
    }
    assert_eq!(
        prefixed_files(&directory, "app.db.backup-premigration-").len(),
        3
    );
    let names = prefixed_files(&directory, "app.db.backup-premigration-")
        .into_iter()
        .filter_map(|path| path.file_name()?.to_str().map(str::to_owned))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(names.len(), 3);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn invalid_database_is_unchanged_and_does_not_create_another_database() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    fs::write(&database, b"not a sqlite database").expect("invalid database bytes");
    let before = common::sha256(&database).expect("hash before startup");

    let error = run_with_paths(&database, None)
        .err()
        .expect("invalid database should fail");
    assert_eq!(error.code, "DB_OPEN_FAILED");
    assert_eq!(
        common::sha256(&database).expect("hash after startup"),
        before
    );
    let database_files = fs::read_dir(&directory)
        .expect("read database directory")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "db")
        })
        .count();
    assert_eq!(database_files, 1);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn exclusive_lock_times_out_without_changing_the_database() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    copy_fixture_to("electron-latest.db", &database);
    let before = common::sha256(&database).expect("hash before startup");
    let lock = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("open lock connection");
    lock.execute_batch("BEGIN EXCLUSIVE")
        .expect("hold exclusive lock");

    let started = std::time::Instant::now();
    let error = run_with_paths(&database, None)
        .err()
        .expect("busy database should fail");
    assert_eq!(error.code, "DB_BUSY");
    // The backup waits 5 seconds for the lock. Startup also opens and checks files around that wait,
    // which is slower on Windows, so the upper bound only proves that it does not hang.
    assert!(
        (std::time::Duration::from_secs(5)..=std::time::Duration::from_secs(15))
            .contains(&started.elapsed())
    );
    assert_eq!(
        common::sha256(&database).expect("hash after startup"),
        before
    );
    lock.execute_batch("ROLLBACK").expect("release lock");
    drop(lock);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn immediate_lock_during_startup_is_db_busy_and_keeps_database_unchanged() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    copy_fixture_to("electron-pre-multi-inventory.db", &database);
    fs::write(directory.join("app.db.adopted"), "already adopted").expect("adoption marker");
    let before = common::dump(&database).expect("database dump before startup");
    let lock = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("open lock connection");
    lock.execute_batch("BEGIN IMMEDIATE")
        .expect("hold immediate write lock");

    let error = run_with_paths(&database, None)
        .err()
        .expect("write lock should fail startup");

    assert_eq!(error.code, "DB_BUSY");
    assert_eq!(
        common::dump(&database).expect("database dump after startup"),
        before
    );
    lock.execute_batch("ROLLBACK").expect("release lock");
    drop(lock);
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn failure_to_prune_old_premigration_backup_does_not_stop_startup() {
    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    copy_fixture_to("electron-pre-multi-inventory.db", &database);
    fs::write(directory.join("app.db.adopted"), "already adopted").expect("adoption marker");
    let undeletable = directory.join("app.db.backup-premigration-00000000-000000-000");
    fs::create_dir(&undeletable).expect("create unremovable backup directory");
    for suffix in 1..=3 {
        fs::write(
            directory.join(format!(
                "app.db.backup-premigration-00000000-000000-{suffix}"
            )),
            "old backup",
        )
        .expect("seed old premigration backup");
    }

    drop(run_with_paths(&database, None).expect("migration continues after prune warning"));

    let connection = Connection::open(&database).expect("open migrated database");
    let migration_count: i64 = connection
        .query_row("SELECT count(*) FROM _applied_migrations", [], |row| {
            row.get(0)
        })
        .expect("migration count");
    assert_eq!(migration_count, migration_folder_count());
    assert!(undeletable.is_dir());
    let warning_log = fs::read_to_string(directory.join("inventory-management.log"))
        .expect("read prune warning log");
    assert!(warning_log.contains("[WARN] could not prune old pre-migration backups"));
    let _ = fs::remove_dir_all(directory);
}

#[cfg(unix)]
#[test]
fn read_only_database_directory_fails_backup_and_logs_to_fallback() {
    use std::os::unix::fs::PermissionsExt;

    let directory = common::temp_dir().expect("temporary directory");
    let database = directory.join("app.db");
    copy_fixture_to("electron-pre-multi-inventory.db", &database);
    fs::write(directory.join("app.db.adopted"), "already adopted").expect("adoption marker");
    let before = common::sha256(&database).expect("hash before startup");
    let app_log_dir = common::temp_dir().expect("fallback log directory");
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o555))
        .expect("make database directory read-only");

    let error = run_with_paths(&database, Some(&app_log_dir))
        .err()
        .expect("backup in a read-only folder should fail");

    fs::set_permissions(&directory, fs::Permissions::from_mode(0o755))
        .expect("restore database directory permissions");
    assert_eq!(error.code, "DB_BACKUP_FAILED");
    assert_eq!(
        common::sha256(&database).expect("hash after startup"),
        before
    );
    assert_eq!(
        error.log_path.as_deref().and_then(Path::parent),
        Some(app_log_dir.as_path())
    );
    assert!(prefixed_files(&directory, "app.db.backup-premigration-").is_empty());
    assert!(error.log_path.as_ref().is_some_and(|path| path.exists()));
    let _ = fs::remove_dir_all(directory);
    let _ = fs::remove_dir_all(app_log_dir);
}
