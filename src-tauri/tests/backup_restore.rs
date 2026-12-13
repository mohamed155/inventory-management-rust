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
    target_db
        .0
        .lock()
        .expect("lock live db")
        .execute(
            "UPDATE Inventory SET name = 'INTERMEDIATE' WHERE id = 'default'",
            [],
        )
        .expect("mark intermediate data");
    restore::restore_from(
        &target_db,
        data_dir,
        &backup_path,
        BACKUP_PASSWORD,
        Some(&admin()),
    )
    .expect("second restore");
    let safety_db = Connection::open(data_dir.join("safety-copy.db")).expect("open safety db");
    assert_eq!(inventory_name(&safety_db), "INTERMEDIATE");
    safety::restore_safety_copy(&target_db, data_dir, &admin()).expect("restore safety copy");
    assert_eq!(
        inventory_name(&target_db.0.lock().expect("lock swapped db")),
        "INTERMEDIATE"
    );
    assert_eq!(
        inventory_name(
            &Connection::open(data_dir.join("safety-copy.db")).expect("open swapped safety")
        ),
        "BACKUP DATA"
    );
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
        let name = inventory_name(&target_db.0.lock().expect("lock after injected stop"));
        assert!(
            name == "OLD DATA" || name == "NEW DATA",
            "step {step}: {name}"
        );
    }
}
