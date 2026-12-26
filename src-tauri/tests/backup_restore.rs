#![allow(clippy::expect_used)]

mod common;

use std::fs;
use std::path::Path;

use inventory_management::backup::auth::AdminCredentials;
use inventory_management::backup::{export, restore, safety};
use inventory_management::db::Db;
use inventory_management::error::ErrorCode;
use rusqlite::Connection;

const BACKUP_PASSWORD: &str = "restore-password";
fn admin() -> AdminCredentials {
    AdminCredentials {
        username: "mona.admin".to_owned(),
        password: "Admin-001!".to_owned(),
    }
}

fn fixture(name: &str) -> (std::path::PathBuf, Db) {
    let path = common::copy_fixture(name).expect("copy fixture");
    let db = Db::open_existing(&path).expect("open fixture");
    (path, db)
}

fn export_fixture(db: &Db, output: &Path) {
    let connection = db.0.lock().expect("lock export db");
    export::export_to_with_kdf(
        &connection,
        output,
        BACKUP_PASSWORD,
        "test-version",
        inventory_management::backup::format::KdfParams::test(),
    )
    .expect("export backup");
    assert!(output.exists());
}

fn target_fixture() -> (std::path::PathBuf, Db) {
    let original = common::copy_fixture("electron-latest.db").expect("copy target fixture");
    let data_dir = original.parent().expect("fixture parent").to_path_buf();
    let target = data_dir.join("app.db");
    fs::rename(original, &target).expect("move fixture copy to app.db");
    let db = Db::open_existing(&target).expect("open target fixture");
    (target, db)
}

fn inventory_name(connection: &Connection) -> String {
    connection
        .query_row(
            "SELECT name FROM Inventory ORDER BY rowid LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("read inventory name")
}

#[test]
fn restore_replaces_all_data_and_creates_manifested_safety_copy() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let backup_path = source_path.with_extension("imsbackup");
    {
        let connection = source_db.0.lock().expect("lock source");
        connection
            .execute("UPDATE Inventory SET name = 'BACKUP DATA' WHERE rowid = (SELECT min(rowid) FROM Inventory)", [])
            .expect("mark source");
    }
    {
        let connection = target_db.0.lock().expect("lock target");
        connection
            .execute("UPDATE Inventory SET name = 'OLD DATA' WHERE rowid = (SELECT min(rowid) FROM Inventory)", [])
            .expect("mark target");
    }
    export_fixture(&source_db, &backup_path);

    let outcome = restore::restore_from(
        &target_db,
        target_path.parent().expect("target parent"),
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("restore backup");
    assert_eq!(
        inventory_name(&target_db.0.lock().expect("lock restored")),
        "BACKUP DATA"
    );
    let restore::RestoreOutcome::Restored { counts } = outcome;
    assert!(counts.contains_key("Inventory"));
    let safety_info = safety::get_safety_copy(target_path.parent().expect("target parent"))
        .expect("read safety info")
        .expect("safety copy exists");
    assert!(safety_info.counts.contains_key("Inventory"));

    let _ = fs::remove_file(backup_path);
    let _ = fs::remove_file(source_path);
    let _ = fs::remove_file(target_path);
}

#[test]
fn restore_from_a_wal_database_folds_its_pending_frames_before_the_swap() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let data_dir = target_path.parent().expect("target parent");
    let backup_path = source_path.with_extension("imsbackup");
    source_db
        .0
        .lock()
        .expect("lock source")
        .execute(
            "UPDATE Inventory SET name = 'BACKUP DATA' WHERE id = 'default'",
            [],
        )
        .expect("mark backup data");
    export_fixture(&source_db, &backup_path);
    {
        let connection = target_db.0.lock().expect("lock target");
        let mode: String = connection
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .expect("switch to WAL");
        assert_eq!(mode, "wal");
        connection
            .execute(
                "UPDATE Inventory SET name = 'WAL DATA' WHERE id = 'default'",
                [],
            )
            .expect("write pending WAL frames");
    }

    restore::restore_from(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("restore over a WAL database");

    assert_eq!(
        default_name(&target_db.0.lock().expect("lock restored")),
        "BACKUP DATA"
    );
    let leftover_wal = target_path.with_extension("db-wal");
    assert!(
        fs::metadata(&leftover_wal).map_or(true, |metadata| metadata.len() == 0),
        "the old database's WAL must not survive the swap"
    );
}

#[test]
fn empty_database_restore_with_no_admin_does_not_create_a_safety_copy() {
    let (_source_path, source_db) = fixture("electron-latest.db");
    let data_dir = common::temp_dir().expect("make target directory");
    let target_path = data_dir.join("app.db");
    let target_db = Db::create_new(&target_path).expect("create empty target");
    inventory_management::startup::migrate::ensure_bookkeeping(
        &target_db.0.lock().expect("lock empty target"),
    )
    .expect("bookkeeping");
    inventory_management::startup::migrate::apply_pending(
        &target_db.0.lock().expect("lock empty target"),
    )
    .expect("apply schema");
    let backup_path = data_dir.join("fresh.imsbackup");
    export_fixture(&source_db, &backup_path);

    restore::restore_from(&target_db, &data_dir, &backup_path, BACKUP_PASSWORD, None)
        .expect("fresh install restore");
    assert!(safety::get_safety_copy(&data_dir)
        .expect("read safety info")
        .is_none());
}

#[test]
fn restore_rejects_bad_credentials_and_short_password_without_changing_data() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let backup_path = source_path.with_extension("imsbackup");
    export_fixture(&source_db, &backup_path);
    let before = inventory_name(&target_db.0.lock().expect("lock target"));
    let wrong_admin = AdminCredentials {
        username: admin().username,
        password: "incorrect".to_owned(),
    };
    assert_eq!(
        restore::restore_from(
            &target_db,
            target_path.parent().expect("target parent"),
            &backup_path,
            BACKUP_PASSWORD,
            Some(&wrong_admin),
        )
        .expect_err("reject incorrect admin credentials")
        .code,
        ErrorCode::NotAdmin
    );
    assert_eq!(
        export::export_to(
            &source_db.0.lock().expect("lock source"),
            &source_path.with_extension("short.imsbackup"),
            "short",
            "test-version",
        )
        .expect_err("reject short password")
        .code,
        ErrorCode::BackupPasswordTooShort
    );
    assert_eq!(
        inventory_name(&target_db.0.lock().expect("lock target")),
        before
    );
}

#[test]
fn older_backup_applies_missing_migrations() {
    let (source_path, source_db) = fixture("electron-pre-multi-inventory.db");
    let (target_path, target_db) = target_fixture();
    let backup_path = source_path.with_extension("imsbackup");
    export_fixture(&source_db, &backup_path);
    restore::restore_from(
        &target_db,
        target_path.parent().expect("target parent"),
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("restore older backup");
    assert!(inventory_management::startup::migrate::pending(
        &target_db.0.lock().expect("lock migrated db")
    )
    .expect("check pending migrations")
    .is_empty());
}

/// Spec 012 data-model.md "Backups": `Decision` is shared data, `ReviewCheck` is a store of results of
/// this device that a restore empties.
#[test]
fn a_restore_keeps_decisions_and_empties_review_checks() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let backup_path = source_path.with_extension("imsbackup");
    {
        let connection = source_db.0.lock().expect("lock source");
        inventory_management::startup::migrate::apply_pending(&connection).expect("migrate source");
        connection
            .execute_batch(
                "INSERT INTO Decision (device, seq, conflictId, round, choice, state)
                 VALUES (1, 1, 'conflict', 1, 'keep', 'applied');
                 INSERT INTO ReviewCheck (device, seq, basis, stillExists) VALUES (1, 1, 'hash', 1);",
            )
            .expect("seed source");
    }
    export_fixture(&source_db, &backup_path);

    let outcome = restore::restore_from(
        &target_db,
        target_path.parent().expect("target parent"),
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("restore backup");

    let restore::RestoreOutcome::Restored { counts } = outcome;
    assert_eq!(counts.get("Decision"), Some(&1));
    assert!(!counts.contains_key("ReviewCheck"));
    let connection = target_db.0.lock().expect("lock restored");
    let count = |table: &str| -> i64 {
        connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("count rows")
    };
    assert_eq!(count("Decision"), 1);
    assert_eq!(count("ReviewCheck"), 0);

    let _ = fs::remove_file(backup_path);
    let _ = fs::remove_file(source_path);
}

#[test]
fn unknown_migrations_are_rejected_as_too_new() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let backup_path = source_path.with_extension("unknown.imsbackup");
    let snapshot_path = source_path.with_extension("snapshot.db");
    let connection = source_db.0.lock().expect("lock source");
    connection
        .execute("VACUUM INTO ?1", [snapshot_path.to_string_lossy().as_ref()])
        .expect("create snapshot");
    let manifest = inventory_management::backup::format::BackupManifest {
        format_version: inventory_management::backup::format::FORMAT_VERSION,
        app_version: "test-version".to_owned(),
        migrations: vec!["migration-from-the-future".to_owned()],
        created_at: "2026-01-01T00:00:00.000Z".to_owned(),
        counts: std::collections::BTreeMap::new(),
    };
    drop(connection);
    inventory_management::backup::format::encrypt_backup(
        fs::File::open(&snapshot_path).expect("open snapshot"),
        fs::File::create(&backup_path).expect("create backup"),
        &manifest,
        BACKUP_PASSWORD,
        inventory_management::backup::format::KdfParams::test(),
    )
    .expect("encrypt backup");
    assert_eq!(
        restore::restore_from(
            &target_db,
            target_path.parent().expect("target parent"),
            &backup_path,
            BACKUP_PASSWORD,
            Some(&admin()),
        )
        .expect_err("reject unknown migration")
        .code,
        ErrorCode::BackupTooNew
    );
}

#[test]
fn non_admin_and_missing_admin_are_rejected_for_populated_database() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let backup_path = source_path.with_extension("imsbackup");
    export_fixture(&source_db, &backup_path);
    let assistant = common::credentials()
        .expect("read fixture credentials")
        .into_iter()
        .find(|credential| credential.role != "admin")
        .expect("non-admin credential exists");
    let assistant = AdminCredentials {
        username: assistant.username,
        password: assistant.password,
    };
    for credentials in [Some(&assistant), None] {
        assert_eq!(
            restore::restore_from(
                &target_db,
                target_path.parent().expect("target parent"),
                &backup_path,
                BACKUP_PASSWORD,
                credentials,
            )
            .expect_err("reject unauthorized restore")
            .code,
            ErrorCode::NotAdmin
        );
    }
}

#[test]
fn replacing_and_restoring_safety_copy_swaps_the_saved_database() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let data_dir = target_path.parent().expect("target parent");
    let backup_path = source_path.with_extension("imsbackup");
    source_db
        .0
        .lock()
        .expect("lock source")
        .execute(
            "UPDATE Inventory SET name = 'BACKUP DATA' WHERE id = 'default'",
            [],
        )
        .expect("mark backup data");
    export_fixture(&source_db, &backup_path);
    restore::restore_from(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("first restore");
    common::seed(&target_db.0.lock().expect("lock live db"), |connection| {
        connection.execute(
            "UPDATE Inventory SET name = 'INTERMEDIATE' WHERE id = 'default'",
            [],
        )
    })
    .expect("mark intermediate data");
    restore::restore_from(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("second restore");
    // Close the safety copy before restoring it: Windows cannot rename over a file that is still open.
    {
        let safety_db = Connection::open(
            safety::safety_copy_database_path(data_dir).expect("safety copy path"),
        )
        .expect("open safety db");
        assert_eq!(inventory_name(&safety_db), "INTERMEDIATE");
    }
    safety::restore_safety_copy(&target_db, data_dir, &admin()).expect("restore safety copy");
    assert_eq!(
        inventory_name(&target_db.0.lock().expect("lock swapped db")),
        "INTERMEDIATE"
    );
    assert_eq!(
        inventory_name(
            &Connection::open(
                safety::safety_copy_database_path(data_dir).expect("safety copy path")
            )
            .expect("open swapped safety")
        ),
        "BACKUP DATA"
    );
}

/// How many metadata tables the connection's database has (0 or 1).
/// Row counts of the tables that the safety copy recorded. Tables added by later migrations (the
/// stock and payment ledgers) are not in the recorded counts, so they are left out here; a recorded
/// table that is missing after the restore still fails the comparison.
fn restored_counts(
    connection: &Connection,
    recorded: &std::collections::BTreeMap<String, i64>,
) -> std::collections::BTreeMap<String, i64> {
    export::counts(connection)
        .expect("count restored data")
        .into_iter()
        .filter(|(table, _)| recorded.contains_key(table))
        .collect()
}

fn metadata_table_count(connection: &Connection) -> i64 {
    connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = '_safety_copy_info'",
            [],
            |row| row.get(0),
        )
        .expect("look for the metadata table")
}

fn has_metadata_table(path: &Path) -> bool {
    metadata_table_count(&Connection::open(path).expect("open database file")) > 0
}

#[test]
fn a_restore_removes_the_metadata_table_before_the_data_goes_live() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let data_dir = target_path.parent().expect("target parent");
    let backup_path = source_path.with_extension("imsbackup");
    export_fixture(&source_db, &backup_path);
    restore::restore_from(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("restore");
    // The restore published a safety copy of the previous data, and that copy carries the metadata.
    let info = safety::get_safety_copy(data_dir)
        .expect("read safety copy")
        .expect("a safety copy exists");
    let copy_path = safety::safety_copy_database_path(data_dir).expect("copy path");
    assert!(has_metadata_table(&copy_path));

    safety::restore_safety_copy(&target_db, data_dir, &admin()).expect("restore safety copy");

    let connection = target_db.0.lock().expect("lock restored");
    assert_eq!(metadata_table_count(&connection), 0);
    assert_eq!(restored_counts(&connection, &info.counts), info.counts);
}

#[test]
fn a_legacy_safety_copy_pair_restores_until_the_next_restore_replaces_it() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let data_dir = target_path.parent().expect("target parent");
    let backup_path = source_path.with_extension("imsbackup");
    export_fixture(&source_db, &backup_path);
    restore::restore_from(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("first restore");
    let info = safety::get_safety_copy(data_dir)
        .expect("read safety copy")
        .expect("a safety copy exists");

    // The layout that predates the metadata table: the data file beside a JSON metadata file.
    let copy_path = safety::safety_copy_database_path(data_dir).expect("copy path");
    Connection::open(&copy_path)
        .expect("open safety copy")
        .execute_batch("DROP TABLE _safety_copy_info; VACUUM;")
        .expect("drop metadata table");
    fs::write(
        data_dir.join("safety-copy.json"),
        serde_json::to_vec(&info).expect("serialize metadata"),
    )
    .expect("write legacy metadata");
    assert_eq!(
        safety::get_safety_copy(data_dir).expect("read legacy copy"),
        Some(info.clone())
    );

    safety::restore_safety_copy(&target_db, data_dir, &admin()).expect("restore legacy copy");
    {
        let connection = target_db.0.lock().expect("lock restored");
        assert_eq!(restored_counts(&connection, &info.counts), info.counts);
        assert_eq!(metadata_table_count(&connection), 0);
    }

    restore::restore_from(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("second restore");
    assert!(!data_dir.join("safety-copy.json").exists());
    assert!(has_metadata_table(
        &safety::safety_copy_database_path(data_dir).expect("replaced copy path")
    ));
}

/// A copy file with its metadata, and an extra row that an earlier build may have written, still restores, and
/// the extra row never reaches the live database.
#[test]
fn a_single_copy_with_an_extra_supersedes_row_restores() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let data_dir = target_path.parent().expect("target parent");
    let backup_path = source_path.with_extension("imsbackup");
    export_fixture(&source_db, &backup_path);
    restore::restore_from(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("first restore");
    let info = safety::get_safety_copy(data_dir)
        .expect("read safety copy")
        .expect("a safety copy exists");
    let copy_path = safety::safety_copy_database_path(data_dir).expect("copy path");
    Connection::open(&copy_path)
        .expect("open safety copy")
        .execute(
            "INSERT INTO _safety_copy_info (key, value) VALUES ('supersedes', '[]')",
            [],
        )
        .expect("add the extra row");
    {
        let connection = target_db.0.lock().expect("lock live");
        common::seed(&connection, |connection| {
            connection.execute(
                "UPDATE Inventory SET name = 'CHANGED' WHERE id = 'default'",
                [],
            )
        })
        .expect("change live data");
    }

    assert_eq!(
        safety::get_safety_copy(data_dir).expect("read with the extra row"),
        Some(info.clone())
    );
    safety::restore_safety_copy(&target_db, data_dir, &admin())
        .expect("restore with the extra row");

    let connection = target_db.0.lock().expect("lock restored");
    assert_eq!(restored_counts(&connection, &info.counts), info.counts);
    assert_eq!(metadata_table_count(&connection), 0);
    assert_ne!(inventory_name(&connection), "CHANGED");
}

#[cfg(feature = "fault-injection")]
#[test]
fn authorization_is_rechecked_at_the_swap_boundary() {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let backup_path = source_path.with_extension("imsbackup");
    export_fixture(&source_db, &backup_path);
    target_db
        .0
        .lock()
        .expect("lock target")
        .execute(
            "UPDATE Inventory SET name = 'OLD DATA' WHERE id = 'default'",
            [],
        )
        .expect("mark old data");
    let error = restore::restore_from_with_reauthorization_hook(
        &target_db,
        target_path.parent().expect("target parent"),
        &backup_path,
        BACKUP_PASSWORD,
        &admin(),
        Box::new(|connection| {
            connection
                .execute(
                    "UPDATE User SET role = 'assistant' WHERE username = ?1",
                    ["mona.admin"],
                )
                .expect("change admin role");
        }),
    )
    .expect_err("recheck rejects changed role");
    assert_eq!(error.code, ErrorCode::NotAdmin);
    assert_eq!(
        inventory_name(&target_db.0.lock().expect("lock unchanged db")),
        "OLD DATA"
    );
}

#[cfg(feature = "fault-injection")]
#[test]
fn injected_restore_failures_leave_either_the_complete_old_or_new_database() {
    for step in 2..=7 {
        let (source_path, source_db) = fixture("electron-latest.db");
        let (target_path, target_db) = target_fixture();
        let backup_path = source_path.with_extension("imsbackup");
        {
            let connection = source_db.0.lock().expect("lock source");
            connection
                .execute("UPDATE Inventory SET name = 'NEW DATA' WHERE rowid = (SELECT min(rowid) FROM Inventory)", [])
                .expect("mark new database");
        }
        export_fixture(&source_db, &backup_path);
        {
            let connection = target_db.0.lock().expect("lock target");
            connection
                .execute("UPDATE Inventory SET name = 'OLD DATA' WHERE rowid = (SELECT min(rowid) FROM Inventory)", [])
                .expect("mark old database");
        }
        let _ = restore::restore_from_with_fault(
            &target_db,
            target_path.parent().expect("target parent"),
            &backup_path,
            BACKUP_PASSWORD,
            Some(&admin()),
            step,
        );
        let connection = target_db.0.lock().expect("lock after injected stop");
        assert!(
            is_file_backed(&connection),
            "step {step}: placeholder left installed"
        );
        // Steps 2 to 6 stop before the file is replaced; step 7 stops after the new file is live.
        let expected = if step == 7 { "NEW DATA" } else { "OLD DATA" };
        assert_eq!(inventory_name(&connection), expected, "step {step}");
        assert_writable(&connection);
        assert_no_restore_leftovers(target_path.parent().expect("target parent"));
    }
}

/// True when the live handle is a file-backed connection. The placeholder is in-memory and reports an empty name.
#[cfg(feature = "fault-injection")]
fn is_file_backed(connection: &Connection) -> bool {
    connection.path().is_some_and(|path| !path.is_empty())
}

fn default_name(connection: &Connection) -> String {
    connection
        .query_row(
            "SELECT name FROM Inventory WHERE id = 'default'",
            [],
            |row| row.get(0),
        )
        .expect("read default inventory name")
}

/// The live handle accepts a write and reads it back.
#[cfg(feature = "fault-injection")]
fn assert_writable(connection: &Connection) {
    let write = |connection: &Connection| {
        connection.execute(
            "UPDATE Inventory SET name = 'WRITABLE' WHERE id = 'default'",
            [],
        )
    };
    // The live database is the restored one, with the change log, or the old one from before it.
    let has_change_log: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'SyncState')",
            [],
            |row| row.get(0),
        )
        .expect("look for the change log");
    if has_change_log {
        common::seed(connection, write)
    } else {
        write(connection)
    }
    .expect("write through the live connection");
    assert_eq!(default_name(connection), "WRITABLE");
    assert_eq!(
        metadata_table_count(connection),
        0,
        "the safety-copy metadata must never reach the live database"
    );
}

/// The placeholder rejects both a read and a write, so nothing can continue against it.
#[cfg(feature = "fault-injection")]
fn assert_rejects_work(connection: &Connection) {
    assert!(
        connection
            .query_row("SELECT count(*) FROM Inventory", [], |row| row
                .get::<_, i64>(0))
            .is_err(),
        "reads through the placeholder must fail"
    );
    assert!(
        connection
            .execute("CREATE TABLE probe (x INTEGER)", [])
            .is_err(),
        "writes through the placeholder must fail"
    );
}

/// A source backup marked NEW and a live database marked OLD, both on the default inventory.
#[cfg(feature = "fault-injection")]
fn new_and_old_databases() -> (std::path::PathBuf, Db, std::path::PathBuf) {
    let (source_path, source_db) = fixture("electron-latest.db");
    let (target_path, target_db) = target_fixture();
    let backup_path = source_path.with_extension("imsbackup");
    source_db
        .0
        .lock()
        .expect("lock source")
        .execute(
            "UPDATE Inventory SET name = 'NEW DATA' WHERE id = 'default'",
            [],
        )
        .expect("mark new data");
    export_fixture(&source_db, &backup_path);
    target_db
        .0
        .lock()
        .expect("lock target")
        .execute(
            "UPDATE Inventory SET name = 'OLD DATA' WHERE id = 'default'",
            [],
        )
        .expect("mark old data");
    (target_path, target_db, backup_path)
}

/// The restore directory holds no `restore-*` files: the swap cleans up its temporary copy and any snapshot.
#[cfg(feature = "fault-injection")]
fn assert_no_restore_leftovers(data_dir: &std::path::Path) {
    let leftovers: Vec<String> = fs::read_dir(data_dir)
        .expect("read data directory")
        .map(|entry| entry.expect("directory entry").file_name())
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.starts_with("restore"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "leftover restore files: {leftovers:?}"
    );
}

#[cfg(feature = "fault-injection")]
fn faults(stop_after: Option<u8>, failing_reopens: u32, failing_renames: u32) -> restore::Faults {
    restore::Faults {
        stop_after,
        failing_reopens,
        failing_renames,
    }
}

#[cfg(feature = "fault-injection")]
#[test]
fn one_failed_reopen_after_promotion_retries_and_serves_the_new_data() {
    let (target_path, target_db, backup_path) = new_and_old_databases();
    let data_dir = target_path.parent().expect("target parent");
    restore::restore_from_with_faults(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults(None, 1, 0),
    )
    .expect("the retry succeeds after one failed reopen");
    let connection = target_db.0.lock().expect("lock live");
    assert!(is_file_backed(&connection));
    assert_eq!(default_name(&connection), "NEW DATA");
    assert_writable(&connection);
    assert_no_restore_leftovers(data_dir);
}

/// Every reopen of the promoted file fails, so the complete old data is copied back and opened.
#[cfg(feature = "fault-injection")]
#[test]
fn reopen_failing_after_promotion_rolls_back_to_a_usable_old_file() {
    let (target_path, target_db, backup_path) = new_and_old_databases();
    let data_dir = target_path.parent().expect("target parent");
    let error = restore::restore_from_with_faults(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults(None, restore::RETRY_ATTEMPTS, 0),
    )
    .expect_err("a rolled-back restore is reported as failed");
    assert_eq!(error.code, ErrorCode::RestoreFailed);
    {
        let connection = target_db.0.lock().expect("lock rolled back");
        assert!(
            is_file_backed(&connection),
            "the live handle must be a file"
        );
        assert_eq!(default_name(&connection), "OLD DATA");
    }
    // The file on disk is the old data too, so the next start opens the same thing.
    let reopened = Db::open_existing(&target_path).expect("open rolled back file");
    assert_eq!(
        default_name(&reopened.0.lock().expect("lock rolled back file")),
        "OLD DATA"
    );
    let connection = target_db.0.lock().expect("lock rolled back");
    assert_writable(&connection);
    assert_no_restore_leftovers(data_dir);
}

/// Every reopen fails, including the rollback. Only then does the guard keep the placeholder.
#[cfg(feature = "fault-injection")]
#[test]
fn reopen_failing_everywhere_leaves_a_rejecting_placeholder_and_the_rolled_back_file() {
    let (target_path, target_db, backup_path) = new_and_old_databases();
    let data_dir = target_path.parent().expect("target parent");
    let error = restore::restore_from_with_faults(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults(None, u32::MAX, 0),
    )
    .expect_err("no usable connection can be opened");
    assert_eq!(error.code, ErrorCode::RestoreFailed);
    {
        let connection = target_db.0.lock().expect("lock placeholder");
        assert!(!is_file_backed(&connection));
        assert_rejects_work(&connection);
    }
    // The rollback copy was installed before the final reopen failed, so the file holds the old data.
    let reopened = Db::open_existing(&target_path).expect("open file");
    assert_eq!(
        default_name(&reopened.0.lock().expect("lock file")),
        "OLD DATA"
    );
}

#[cfg(feature = "fault-injection")]
#[test]
fn failed_reopen_before_promotion_retries_and_keeps_the_old_data() {
    let (target_path, target_db, backup_path) = new_and_old_databases();
    let data_dir = target_path.parent().expect("target parent");
    let error = restore::restore_from_with_faults(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults(Some(6), 1, 0),
    )
    .expect_err("the restore stops before promotion");
    assert_eq!(error.code, ErrorCode::RestoreFailed);
    let connection = target_db.0.lock().expect("lock old");
    assert!(is_file_backed(&connection));
    assert_eq!(default_name(&connection), "OLD DATA");
    assert_writable(&connection);
    assert_no_restore_leftovers(data_dir);
}

/// The old file cannot be opened before promotion, so it is replaced by its own complete copy.
#[cfg(feature = "fault-injection")]
#[test]
fn reopen_failing_before_promotion_rolls_back_to_a_usable_old_file() {
    let (target_path, target_db, backup_path) = new_and_old_databases();
    let data_dir = target_path.parent().expect("target parent");
    restore::restore_from_with_faults(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults(Some(6), restore::RETRY_ATTEMPTS, 0),
    )
    .expect_err("the restore stops before promotion");
    let connection = target_db.0.lock().expect("lock old");
    assert!(is_file_backed(&connection));
    assert_eq!(default_name(&connection), "OLD DATA");
    assert_writable(&connection);
    assert_no_restore_leftovers(data_dir);
}

#[cfg(feature = "fault-injection")]
#[test]
fn reopen_failing_before_promotion_everywhere_leaves_a_rejecting_placeholder() {
    let (target_path, target_db, backup_path) = new_and_old_databases();
    let data_dir = target_path.parent().expect("target parent");
    restore::restore_from_with_faults(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults(Some(6), u32::MAX, 0),
    )
    .expect_err("no reopen succeeds");
    {
        let connection = target_db.0.lock().expect("lock placeholder");
        assert!(!is_file_backed(&connection));
        assert_rejects_work(&connection);
    }
    let reopened = Db::open_existing(&target_path).expect("open untouched file");
    assert_eq!(
        default_name(&reopened.0.lock().expect("lock untouched file")),
        "OLD DATA"
    );
}

/// A rename that fails once (for example while antivirus holds the file) is retried, and the restore succeeds.
#[cfg(feature = "fault-injection")]
#[test]
fn a_transient_rename_failure_is_retried() {
    let (target_path, target_db, backup_path) = new_and_old_databases();
    let data_dir = target_path.parent().expect("target parent");
    restore::restore_from_with_faults(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults(None, 0, 1),
    )
    .expect("the retry succeeds after one failed rename");
    let connection = target_db.0.lock().expect("lock live");
    assert_eq!(default_name(&connection), "NEW DATA");
    assert_writable(&connection);
    assert_no_restore_leftovers(data_dir);
}

/// A rename that keeps failing leaves the old file in place, and the live handle still works on it.
#[cfg(feature = "fault-injection")]
#[test]
fn a_persistent_rename_failure_keeps_the_old_data_usable() {
    let (target_path, target_db, backup_path) = new_and_old_databases();
    let data_dir = target_path.parent().expect("target parent");
    restore::restore_from_with_faults(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults(None, 0, u32::MAX),
    )
    .expect_err("the rename never succeeds");
    let connection = target_db.0.lock().expect("lock old");
    assert!(is_file_backed(&connection));
    assert_eq!(default_name(&connection), "OLD DATA");
    assert_writable(&connection);
    assert_no_restore_leftovers(data_dir);
}

/// A fresh install has no safety copy, so the rollback is a snapshot that exists only for this restore.
#[cfg(feature = "fault-injection")]
#[test]
fn rollback_without_a_safety_copy_uses_a_snapshot_and_removes_it() {
    let (_source_path, source_db) = fixture("electron-latest.db");
    let data_dir = common::temp_dir().expect("make target directory");
    let target_path = data_dir.join("app.db");
    let target_db = Db::create_new(&target_path).expect("create empty target");
    {
        let connection = target_db.0.lock().expect("lock empty target");
        inventory_management::startup::migrate::ensure_bookkeeping(&connection)
            .expect("bookkeeping");
        inventory_management::startup::migrate::apply_pending(&connection).expect("apply schema");
    }
    let before = default_name(&target_db.0.lock().expect("lock empty target"));
    let backup_path = data_dir.join("fresh.imsbackup");
    export_fixture(&source_db, &backup_path);

    let error = restore::restore_from_with_faults(
        &target_db,
        &data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        None,
        faults(None, restore::RETRY_ATTEMPTS, 0),
    )
    .expect_err("a rolled-back restore is reported as failed");
    assert_eq!(error.code, ErrorCode::RestoreFailed);
    assert!(safety::get_safety_copy(&data_dir)
        .expect("read safety info")
        .is_none());
    let connection = target_db.0.lock().expect("lock rolled back");
    assert!(is_file_backed(&connection));
    assert_eq!(default_name(&connection), before);
    assert_writable(&connection);
    assert_no_restore_leftovers(&data_dir);
}
