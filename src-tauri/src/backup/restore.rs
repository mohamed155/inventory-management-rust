use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use specta::Type;

use super::auth::{self, AdminCredentials};
use super::export::counts;
use super::format::{self, BackupManifest};
use super::safety;
use crate::db::Db;
use crate::error::{AppError, ErrorCode};

#[cfg(feature = "fault-injection")]
type ReauthorizationHook = Box<dyn FnOnce(&Connection) + Send>;

#[derive(Clone, Debug, Serialize, Type)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum RestoreOutcome {
    Restored {
        counts: std::collections::BTreeMap<String, i64>,
    },
}

fn restore_error() -> AppError {
    AppError::new(ErrorCode::RestoreFailed)
}

fn app_db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("app.db")
}

fn temp_restore_path(data_dir: &Path) -> PathBuf {
    data_dir.join(format!("restore-{}.db.part", uuid::Uuid::new_v4()))
}

fn connection_for(path: &Path) -> Result<Connection, AppError> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|_| restore_error())?;
    connection
        .busy_timeout(Duration::from_millis(5_000))
        .map_err(|_| restore_error())?;
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|_| restore_error())?;
    Ok(connection)
}

fn table_exists(connection: &Connection, name: &str) -> Result<bool, AppError> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )?)
}

fn recorded_migrations(connection: &Connection) -> Result<Vec<String>, AppError> {
    let mut statement =
        connection.prepare("SELECT name FROM _applied_migrations ORDER BY rowid")?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn embedded_names() -> Result<std::collections::HashSet<String>, AppError> {
    let scratch = Connection::open_in_memory()?;
    Ok(crate::startup::migrate::pending(&scratch)?
        .into_iter()
        .map(str::to_owned)
        .collect())
}

fn validate_and_migrate(
    path: &Path,
    manifest: Option<&BackupManifest>,
) -> Result<std::collections::BTreeMap<String, i64>, AppError> {
    let connection = connection_for(path)?;
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|_| restore_error())?;
    if integrity != "ok" || !table_exists(&connection, "_applied_migrations")? {
        return Err(restore_error());
    }
    let applied = recorded_migrations(&connection)?;
    let known = embedded_names()?;
    if applied.iter().any(|name| !known.contains(name)) {
        return Err(AppError::new(ErrorCode::BackupTooNew));
    }
    if let Some(manifest) = manifest {
        if manifest.migrations.iter().any(|name| !known.contains(name)) {
            return Err(AppError::new(ErrorCode::BackupTooNew));
        }
        if manifest
            .migrations
            .iter()
            .collect::<std::collections::HashSet<_>>()
            != applied.iter().collect::<std::collections::HashSet<_>>()
        {
            return Err(AppError::new(ErrorCode::BackupDamaged));
        }
    }
    drop(connection);

    let migration_connection = connection_for(path)?;
    crate::startup::migrate::apply_pending(&migration_connection).map_err(|_| restore_error())?;
    let result_counts = counts(&migration_connection)?;
    if let Some(manifest) = manifest {
        if manifest
            .counts
            .iter()
            .any(|(table, count)| result_counts.get(table) != Some(count))
        {
            return Err(AppError::new(ErrorCode::BackupDamaged));
        }
    }
    Ok(result_counts)
}

fn is_injected(step: u8, fault_after: Option<u8>) -> bool {
    fault_after == Some(step)
}

fn inject(step: u8, fault_after: Option<u8>) -> Result<(), AppError> {
    if is_injected(step, fault_after) {
        Err(restore_error())
    } else {
        Ok(())
    }
}

fn authorize_initial(db: &Db, admin: Option<&AdminCredentials>) -> Result<(), AppError> {
    let guard =
        db.0.lock()
            .map_err(|_| AppError::internal("backup authorization lock poisoned"))?;
    auth::check_admin(&guard, admin)
}

fn reopen_live(guard: &mut MutexGuard<'_, Connection>, path: &Path) -> Result<(), AppError> {
    **guard = connection_for(path)?;
    Ok(())
}

fn swap_database(
    db: &Db,
    data_dir: &Path,
    restore_path: &Path,
    admin: Option<&AdminCredentials>,
    fault_after: Option<u8>,
    #[cfg(feature = "fault-injection")] before_authorization: Option<ReauthorizationHook>,
) -> Result<(), AppError> {
    let target = app_db_path(data_dir);
    let mut guard =
        db.0.lock()
            .map_err(|_| AppError::internal("restore database lock poisoned"))?;
    #[cfg(feature = "fault-injection")]
    if let Some(before_authorization) = before_authorization {
        before_authorization(&guard);
    }
    auth::check_admin(&guard, admin)?;
    if safety::has_data(&guard)? {
        safety::create_safety_copy(&guard, data_dir, env!("CARGO_PKG_VERSION"))?;
    }
    inject(5, fault_after)?;

    let placeholder = Connection::open_in_memory().map_err(|_| restore_error())?;
    let old = std::mem::replace(&mut *guard, placeholder);
    drop(old);
    if is_injected(6, fault_after) {
        reopen_live(&mut guard, &target)?;
        return Err(restore_error());
    }

    if let Err(_error) = fs::rename(restore_path, &target) {
        reopen_live(&mut guard, &target)?;
        return Err(restore_error());
    }
    for sidecar in [
        target.with_extension("db-wal"),
        target.with_extension("db-shm"),
    ] {
        match fs::remove_file(sidecar) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {}
        }
    }
    if let Some(parent) = target.parent() {
        if let Ok(directory) = File::open(parent) {
            let _ = directory.sync_all();
        }
    }
    reopen_live(&mut guard, &target)?;
    inject(7, fault_after)
}

fn prepare_and_swap(
    db: &Db,
    data_dir: &Path,
    restore_path: &Path,
    manifest: Option<&BackupManifest>,
    admin: Option<&AdminCredentials>,
    fault_after: Option<u8>,
    #[cfg(feature = "fault-injection")] before_authorization: Option<ReauthorizationHook>,
) -> Result<RestoreOutcome, AppError> {
    let result = (|| {
        let counts = validate_and_migrate(restore_path, manifest)?;
        inject(3, fault_after)?;
        inject(4, fault_after)?;
        swap_database(
            db,
            data_dir,
            restore_path,
            admin,
            fault_after,
            #[cfg(feature = "fault-injection")]
            before_authorization,
        )?;
        Ok(RestoreOutcome::Restored { counts })
    })();
    if result.is_err() {
        let _ = fs::remove_file(restore_path);
    }
    result
}

fn restore_from_inner(
    db: &Db,
    data_dir: &Path,
    backup_path: &Path,
    backup_password: &str,
    admin: Option<&AdminCredentials>,
    fault_after: Option<u8>,
) -> Result<RestoreOutcome, AppError> {
    authorize_initial(db, admin)?;
    fs::create_dir_all(data_dir).map_err(|_| restore_error())?;
    let restore_path = temp_restore_path(data_dir);
    let mut encrypted =
        File::open(backup_path).map_err(|_| AppError::new(ErrorCode::BackupDamaged))?;
    let output = File::create(&restore_path).map_err(|_| restore_error())?;
    let manifest = match format::decrypt_backup(&mut encrypted, output, backup_password) {
        Ok(manifest) => manifest,
        Err(error) => {
            let _ = fs::remove_file(&restore_path);
            return Err(error);
        }
    };
    if let Err(error) = inject(2, fault_after) {
        let _ = fs::remove_file(&restore_path);
        return Err(error);
    }
    prepare_and_swap(
        db,
        data_dir,
        &restore_path,
        Some(&manifest),
        admin,
        fault_after,
        #[cfg(feature = "fault-injection")]
        None,
    )
}

/// Decrypts, validates, migrates and atomically swaps the app database.
pub fn restore_from(
    db: &Db,
    data_dir: &Path,
    backup_path: &Path,
    backup_password: &str,
    admin: Option<&AdminCredentials>,
) -> Result<RestoreOutcome, AppError> {
    restore_from_inner(db, data_dir, backup_path, backup_password, admin, None)
}

#[cfg(feature = "fault-injection")]
pub fn restore_from_with_fault(
    db: &Db,
    data_dir: &Path,
    backup_path: &Path,
    backup_password: &str,
    admin: Option<&AdminCredentials>,
    stop_after_step: u8,
) -> Result<RestoreOutcome, AppError> {
    restore_from_inner(
        db,
        data_dir,
        backup_path,
        backup_password,
        admin,
        Some(stop_after_step),
    )
}

#[cfg(feature = "fault-injection")]
pub fn restore_from_with_reauthorization_hook(
    db: &Db,
    data_dir: &Path,
    backup_path: &Path,
    backup_password: &str,
    admin: &AdminCredentials,
    before_authorization: ReauthorizationHook,
) -> Result<RestoreOutcome, AppError> {
    authorize_initial(db, Some(admin))?;
    fs::create_dir_all(data_dir).map_err(|_| restore_error())?;
    let restore_path = temp_restore_path(data_dir);
    let mut encrypted =
        File::open(backup_path).map_err(|_| AppError::new(ErrorCode::BackupDamaged))?;
    let output = File::create(&restore_path).map_err(|_| restore_error())?;
    let manifest = match format::decrypt_backup(&mut encrypted, output, backup_password) {
        Ok(manifest) => manifest,
        Err(error) => {
            let _ = fs::remove_file(&restore_path);
            return Err(error);
        }
    };
    prepare_and_swap(
        db,
        data_dir,
        &restore_path,
        Some(&manifest),
        Some(admin),
        None,
        Some(before_authorization),
    )
}

pub(crate) fn restore_safety_database(
    db: &Db,
    data_dir: &Path,
    admin: &AdminCredentials,
) -> Result<RestoreOutcome, AppError> {
    authorize_initial(db, Some(admin))?;
    let saved_db = data_dir.join("safety-copy.db");
    let restore_path = temp_restore_path(data_dir);
    fs::copy(&saved_db, &restore_path).map_err(|_| restore_error())?;
    prepare_and_swap(
        db,
        data_dir,
        &restore_path,
        None,
        Some(admin),
        None,
        #[cfg(feature = "fault-injection")]
        None,
    )
}
