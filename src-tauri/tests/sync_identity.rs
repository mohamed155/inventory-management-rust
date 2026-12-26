#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T018: the device ID (research R11, data-model.md "DeviceSelf"). The ID survives restarts,
//! and a database that could reuse a `seq` (restored, copied or rolled back) gets a new one. Written
//! before `device.json` and the new-ID rules (T031), so some tests fail until then.
//!
//! A device ID is read as the author of a logged change, so it does not matter whether it is assigned at
//! startup or at the first write.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use inventory_management::backup::auth::AdminCredentials;
use inventory_management::backup::format::{self, BackupManifest, KdfParams};
use inventory_management::backup::{export, restore, safety};
use inventory_management::db::Db;
use inventory_management::startup::{self, migrate};
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::transaction::LoggedTransaction;

const CHANGE_LOG_MIGRATION: &str = "20261222000000_change_log";
const BACKUP_PASSWORD: &str = "identity-password";
/// The admin of `electron-latest.db`.
const ADMIN_NAME: &str = "mona.admin";

/// The business tables that exist before the change log (data-model.md, research R1).
const BUSINESS_TABLES: [&str; 12] = [
    "User",
    "Inventory",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Purchase",
    "PurchaseItem",
    "Sale",
    "SaleItem",
    "StockMovement",
    "Payment",
];

// ---- an install on disk ------------------------------------------------------------------------

/// One app data folder, removed when dropped.
struct Install {
    dir: PathBuf,
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Install {
    fn empty() -> Self {
        Self {
            dir: common::temp_dir().expect("temporary directory"),
        }
    }

    /// An install whose database is a copy of the Electron fixture, not yet started.
    fn with_fixture() -> Self {
        let install = Self::empty();
        let fixture = common::copy_fixture("electron-latest.db").expect("copy fixture");
        fs::copy(&fixture, install.database()).expect("place the fixture");
        fs::remove_dir_all(fixture.parent().expect("fixture folder")).expect("remove the copy");
        install
    }

    fn database(&self) -> PathBuf {
        self.dir.join("app.db")
    }

    /// Starts the app on this folder. Dropping the result closes the app.
    fn start(&self) -> Db {
        startup::run_with_paths(&self.database(), None).expect("startup")
    }

    fn assert_closed(&self) {
        for suffix in ["-wal", "-shm", "-journal"] {
            assert!(
                !self.dir.join(format!("app.db{suffix}")).exists(),
                "the closed database has no {suffix} file"
            );
        }
    }
}

fn admin() -> AdminCredentials {
    AdminCredentials {
        username: ADMIN_NAME.to_owned(),
        password: "Admin-001!".to_owned(),
    }
}

// ---- writing and reading the log ----------------------------------------------------------------

/// Writes one logged change and returns the device ID that authored it.
fn change(connection: &Connection) -> String {
    let admin_id: String = connection
        .query_row(
            "SELECT id FROM User WHERE username = ?1",
            [ADMIN_NAME],
            |row| row.get(0),
        )
        .expect("find the admin");
    let actor = acting_user(connection, &admin_id).expect("acting user");
    let id = uuid::Uuid::new_v4().to_string();
    let transaction = LoggedTransaction::begin(connection, &actor).expect("begin");
    transaction
        .execute(
            "INSERT INTO Inventory (id, name, createdAt, updatedAt, currency) VALUES (?1, ?1, '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00', 'EGP')",
            [&id],
        )
        .expect("insert an inventory");
    transaction.commit().expect("commit");
    connection
        .query_row(
            "SELECT d.deviceId FROM \"Change\" c JOIN Device d ON d.localId = c.device ORDER BY c.id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("read the author")
}

fn change_on(db: &Db) -> String {
    change(&db.0.lock().expect("lock"))
}

/// Every logged change as (device ID, seq, user name, payload).
type Authors = BTreeSet<(String, i64, Option<String>, Vec<u8>)>;

fn authors(connection: &Connection) -> Authors {
    let mut statement = connection
        .prepare(
            "SELECT d.deviceId, c.seq, c.userName, c.payload FROM \"Change\" c JOIN Device d ON d.localId = c.device",
        )
        .expect("prepare");
    statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query")
        .collect::<rusqlite::Result<_>>()
        .expect("read the log")
}

fn count(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
            row.get(0)
        })
        .expect("count")
}

/// The ids of every business row, by table. A table that does not exist yet has none.
fn business_ids(connection: &Connection) -> BTreeMap<&'static str, BTreeSet<String>> {
    BUSINESS_TABLES
        .into_iter()
        .map(|table| {
            let exists: bool = connection
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                    [table],
                    |row| row.get(0),
                )
                .expect("look for the table");
            let ids = if exists {
                connection
                    .prepare(&format!("SELECT id FROM \"{table}\""))
                    .expect("prepare")
                    .query_map([], |row| row.get::<_, String>(0))
                    .expect("query")
                    .collect::<rusqlite::Result<BTreeSet<_>>>()
                    .expect("read ids")
            } else {
                BTreeSet::new()
            };
            (table, ids)
        })
        .collect()
}

// ---- backups ------------------------------------------------------------------------------------

/// Exports a backup into the install's folder.
fn export_backup(install: &Install, connection: &Connection) -> PathBuf {
    let path = install.dir.join("backup.imsbackup");
    export::export_to_with_kdf(
        connection,
        &path,
        BACKUP_PASSWORD,
        "test-version",
        KdfParams::test(),
    )
    .expect("export");
    path
}

fn restore_into(install: &Install, db: &Db, backup: &Path) {
    restore::restore_from(db, &install.dir, backup, BACKUP_PASSWORD, Some(&admin()))
        .expect("restore");
}

/// A backup as the app before the change log wrote it. Built without `export`, which only ever runs on a
/// migrated database.
fn old_backup(install: &Install, connection: &Connection) -> PathBuf {
    let snapshot = install.dir.join("snapshot.db");
    connection
        .execute("VACUUM INTO ?1", [snapshot.to_string_lossy().as_ref()])
        .expect("snapshot");
    let manifest = BackupManifest {
        format_version: format::FORMAT_VERSION,
        app_version: "test-version".to_owned(),
        migrations: connection
            .prepare("SELECT name FROM _applied_migrations ORDER BY rowid")
            .expect("prepare")
            .query_map([], |row| row.get(0))
            .expect("query")
            .collect::<rusqlite::Result<_>>()
            .expect("read migration names"),
        created_at: "2026-01-02T03:04:05.000Z".to_owned(),
        counts: export::counts(connection).expect("counts"),
    };
    let path = install.dir.join("old-backup.imsbackup");
    format::encrypt_backup(
        File::open(snapshot).expect("open the snapshot"),
        File::create(&path).expect("create the backup"),
        &manifest,
        BACKUP_PASSWORD,
        KdfParams::test(),
    )
    .expect("encrypt");
    path
}

/// Opens the database inside a backup, without the changes a restore makes to it.
fn open_backup(install: &Install, backup: &Path) -> Connection {
    let decrypted = install.dir.join("decrypted.db");
    format::decrypt_backup(
        File::open(backup).expect("open the backup"),
        File::create(&decrypted).expect("create the decrypted file"),
        BACKUP_PASSWORD,
    )
    .expect("decrypt");
    Connection::open(decrypted).expect("open the decrypted database")
}

// ---- restarts ------------------------------------------------------------------------------------

#[test]
fn the_device_id_survives_restarts() {
    let install = Install::with_fixture();

    let first = change_on(&install.start());
    let second = change_on(&install.start());
    let third = change_on(&install.start());

    assert_eq!(second, first, "the second start changed the device ID");
    assert_eq!(third, first, "the third start changed the device ID");
}

// ---- databases that get a new ID -------------------------------------------------------------------

#[test]
fn a_backup_restored_on_another_install_gets_a_new_device_id() {
    let source = Install::with_fixture();
    let source_db = source.start();
    let source_id = change_on(&source_db);
    let backup = export_backup(&source, &source_db.0.lock().expect("lock"));

    let target = Install::with_fixture();
    let target_db = target.start();
    let target_id = change_on(&target_db);
    assert_ne!(target_id, source_id);
    restore_into(&target, &target_db, &backup);

    let restored_id = change_on(&target_db);
    assert_ne!(
        restored_id, source_id,
        "the restored database kept the ID of the device that exported it"
    );
    assert_ne!(
        restored_id, target_id,
        "the restored database kept the ID of the install, whose seq numbers it lost"
    );
}

#[test]
fn an_own_backup_restored_gets_a_new_device_id() {
    let install = Install::with_fixture();
    let db = install.start();
    let before = change_on(&db);
    let backup = export_backup(&install, &db.0.lock().expect("lock"));
    // This change is lost by the restore, so its seq must not be used again under the same ID.
    assert_eq!(change_on(&db), before);

    restore_into(&install, &db, &backup);

    assert_ne!(
        change_on(&db),
        before,
        "the restored database reuses the device ID"
    );
}

#[test]
fn a_restored_safety_copy_gets_a_new_device_id() {
    let install = Install::with_fixture();
    let db = install.start();
    let before = change_on(&db);
    safety::create_safety_copy(&db.0.lock().expect("lock"), &install.dir, "test-version")
        .expect("create the safety copy");
    assert_eq!(change_on(&db), before);

    safety::restore_safety_copy(&db, &install.dir, &admin()).expect("restore the safety copy");

    assert_ne!(
        change_on(&db),
        before,
        "the restored safety copy reuses the device ID"
    );
}

#[test]
fn a_copied_database_file_gets_a_new_device_id() {
    let original = Install::with_fixture();
    let original_id = change_on(&original.start());
    original.assert_closed();

    // Only the database is copied: the copy has no record of its own outside it.
    let copy = Install::empty();
    fs::copy(original.database(), copy.database()).expect("copy the database");

    assert_ne!(
        change_on(&copy.start()),
        original_id,
        "the copied file kept the device ID"
    );
}

#[test]
fn a_rolled_back_database_file_gets_a_new_device_id() {
    let install = Install::with_fixture();
    let before = change_on(&install.start());
    drop(install.start());
    install.assert_closed();
    let old = install.dir.join("old-app.db");
    fs::copy(install.database(), &old).expect("keep the old database");

    assert_eq!(change_on(&install.start()), before);
    // What is known outside the database is updated at startup, so the app starts once more.
    drop(install.start());
    install.assert_closed();
    fs::copy(&old, install.database()).expect("put the old database back");

    assert_ne!(
        change_on(&install.start()),
        before,
        "the rolled-back file kept the device ID"
    );
}

// ---- what an export holds --------------------------------------------------------------------------

#[test]
fn an_export_holds_no_device_self_row() {
    let install = Install::with_fixture();
    let db = install.start();
    change_on(&db);
    let connection = db.0.lock().expect("lock");
    assert_eq!(count(&connection, "DeviceSelf"), 1);

    let backup = export_backup(&install, &connection);

    assert_eq!(
        count(&open_backup(&install, &backup), "DeviceSelf"),
        0,
        "the export holds this device's identity"
    );
    assert_eq!(
        count(&connection, "DeviceSelf"),
        1,
        "the export changed the live database"
    );
}

#[test]
fn an_export_keeps_the_authors_of_past_changes() {
    let install = Install::with_fixture();
    let db = install.start();
    change_on(&db);
    change_on(&db);
    let connection = db.0.lock().expect("lock");
    let logged = authors(&connection);
    assert!(logged.len() >= 2);

    let backup = export_backup(&install, &connection);

    assert_eq!(authors(&open_backup(&install, &backup)), logged);
}

// ---- backups from before and after the change log --------------------------------------------------

#[test]
fn a_backup_made_before_the_change_log_restores() {
    // Not started: the fixture is brought to the last schema before the change log.
    let source = Install::with_fixture();
    let connection = Connection::open(source.database()).expect("open");
    common::migrate_to_before_upgrade(&connection).expect("before spec 010");
    let (name, sql) = migrate::MIGRATIONS
        .iter()
        .find(|(name, _)| *name == common::STOCK_PAYMENT_MIGRATION)
        .expect("the migration is embedded");
    migrate::apply_migration(&connection, name, sql).expect("apply spec 010");
    assert_eq!(
        migrate::pending(&connection).expect("pending"),
        vec![CHANGE_LOG_MIGRATION, "20261224000000_resolve_conflicts"]
    );
    let expected = business_ids(&connection);
    let backup = old_backup(&source, &connection);
    drop(connection);

    let target = Install::with_fixture();
    let db = target.start();
    change_on(&db);
    restore_into(&target, &db, &backup);

    {
        let connection = db.0.lock().expect("lock");
        assert!(migrate::pending(&connection).expect("pending").is_empty());
        assert_eq!(business_ids(&connection), expected);
        assert_eq!(count(&connection, "PendingOp"), 0);
    }
    change_on(&db);
}

#[test]
fn a_backup_made_after_the_change_log_restores_with_its_log() {
    let source = Install::with_fixture();
    let source_db = source.start();
    change_on(&source_db);
    let (expected, logged, backup) = {
        let connection = source_db.0.lock().expect("lock");
        (
            business_ids(&connection),
            authors(&connection),
            export_backup(&source, &connection),
        )
    };

    let target = Install::with_fixture();
    let db = target.start();
    change_on(&db);
    restore_into(&target, &db, &backup);

    {
        let connection = db.0.lock().expect("lock");
        assert_eq!(business_ids(&connection), expected);
        assert_eq!(authors(&connection), logged);
    }
    change_on(&db);
}

// ---- the record kept beside the database -----------------------------------------------------------

#[test]
fn the_new_device_id_of_a_restored_backup_survives_restarts() {
    let install = Install::with_fixture();
    let db = install.start();
    change_on(&db);
    let backup = export_backup(&install, &db.0.lock().expect("lock"));
    restore_into(&install, &db, &backup);
    let restored = change_on(&db);
    drop(db);

    assert_eq!(change_on(&install.start()), restored);
}

#[test]
fn the_new_device_id_of_a_restored_safety_copy_survives_restarts() {
    let install = Install::with_fixture();
    let db = install.start();
    change_on(&db);
    safety::create_safety_copy(&db.0.lock().expect("lock"), &install.dir, "test-version")
        .expect("create the safety copy");
    safety::restore_safety_copy(&db, &install.dir, &admin()).expect("restore the safety copy");
    let restored = change_on(&db);
    drop(db);

    assert_eq!(change_on(&install.start()), restored);
}

#[test]
fn a_refused_restore_keeps_the_device_id() {
    let install = Install::with_fixture();
    let db = install.start();
    let before = change_on(&db);
    let backup = export_backup(&install, &db.0.lock().expect("lock"));
    assert!(
        restore::restore_from(&db, &install.dir, &backup, "wrong-password", Some(&admin()))
            .is_err()
    );
    drop(db);

    assert_eq!(change_on(&install.start()), before);
}

#[test]
fn an_unreadable_device_record_gives_a_new_device_id() {
    let install = Install::with_fixture();
    let before = change_on(&install.start());
    fs::write(install.dir.join("device.json"), "not json").expect("damage the record");

    assert_ne!(change_on(&install.start()), before);
}

#[cfg(feature = "fault-injection")]
#[test]
fn a_rolled_back_restore_keeps_the_device_id() {
    // The restore fails after the restore file got its new ID, and the old database is put back.
    let install = Install::with_fixture();
    let db = install.start();
    let before = change_on(&db);
    let backup = export_backup(&install, &db.0.lock().expect("lock"));
    let faults = restore::Faults {
        failing_reopens: restore::RETRY_ATTEMPTS,
        ..restore::Faults::default()
    };
    assert!(restore::restore_from_with_faults(
        &db,
        &install.dir,
        &backup,
        BACKUP_PASSWORD,
        Some(&admin()),
        faults,
    )
    .is_err());
    assert_eq!(change_on(&db), before);
    drop(db);

    assert_eq!(change_on(&install.start()), before);
}
