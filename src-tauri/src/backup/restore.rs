use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::thread;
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
use crate::sync::identity;

#[cfg(feature = "fault-injection")]
type ReauthorizationHook = Box<dyn FnOnce(&Connection) + Send>;

/// Attempts for steps that can fail transiently on Windows, where antivirus, search indexing or backup
/// software may hold the file for a moment (T112). They are spaced by `RETRY_DELAY`, about one second in all.
#[doc(hidden)]
pub const RETRY_ATTEMPTS: u32 = 10;
const RETRY_DELAY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Serialize, Type)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum RestoreOutcome {
    Restored {
        counts: std::collections::BTreeMap<String, i64>,
    },
}

/// Test hooks for the restore path. Production always passes `Faults::default()`. `stop_after` ends the
/// restore after a numbered step, `failing_reopens` makes that many opens of the live file fail, and
/// `failing_renames` makes that many attempts of the promoting rename fail.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Faults {
    pub stop_after: Option<u8>,
    pub failing_reopens: u32,
    pub failing_renames: u32,
}

/// Consumes one injected failure, if any are left.
fn take_failure(remaining: &mut u32) -> bool {
    if *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    true
}

impl Faults {
    fn stop_at(&self, step: u8) -> Result<(), AppError> {
        if self.stop_after == Some(step) {
            Err(restore_error())
        } else {
            Ok(())
        }
    }

    fn reopen_fails(&mut self) -> bool {
        take_failure(&mut self.failing_reopens)
    }

    fn rename_fails(&mut self) -> bool {
        take_failure(&mut self.failing_renames)
    }
}

/// Where a restore that cannot finish sends the live database back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Live {
    /// The restored file is open again.
    Target,
    /// The restored file could not be opened, so the complete old data was put back.
    RolledBack,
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
    crate::db::reset_sync_mode(&connection)?;
    Ok(connection)
}

/// The in-memory connection that holds the live slot while the file is swapped. It is read-only and
/// has no tables, so any work through it fails instead of writing to memory (T112).
fn placeholder_connection() -> Result<Connection, AppError> {
    let connection = Connection::open_in_memory().map_err(|_| restore_error())?;
    connection
        .pragma_update(None, "query_only", "ON")
        .map_err(|_| restore_error())?;
    Ok(connection)
}

/// Folds the WAL into the main file, so the file alone holds the complete data before the handle closes.
/// A checkpoint that another reader blocks is reported, so the restore stops before anything changes.
fn checkpoint(connection: &Connection) -> Result<(), AppError> {
    let busy: i64 = connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        .map_err(|_| restore_error())?;
    if busy == 0 {
        Ok(())
    } else {
        Err(restore_error())
    }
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

/// Gives the validated restore file a new device ID before it becomes the database, so that no `seq` is
/// used twice (research R11). Also empties `ReviewCheck`, which holds only results of the device that
/// made the file (spec 012, data-model.md "Backups").
fn assign_new_identity(path: &Path) -> Result<(), AppError> {
    let connection = connection_for(path)?;
    let transaction = connection.unchecked_transaction()?;
    identity::replace_this_device(&transaction)?;
    transaction.execute("DELETE FROM ReviewCheck", [])?;
    transaction.commit()?;
    connection.close().map_err(|_| restore_error())
}

fn authorize_initial(db: &Db, admin: Option<&AdminCredentials>) -> Result<(), AppError> {
    let guard =
        db.0.lock()
            .map_err(|_| AppError::internal("backup authorization lock poisoned"))?;
    auth::check_admin(&guard, admin)
}

/// Runs `attempt` up to `RETRY_ATTEMPTS` times, `RETRY_DELAY` apart, and returns the first success.
fn with_retries<T>(mut attempt: impl FnMut() -> Result<T, AppError>) -> Result<T, AppError> {
    let mut last = restore_error();
    for index in 0..RETRY_ATTEMPTS {
        if index > 0 {
            thread::sleep(RETRY_DELAY);
        }
        match attempt() {
            Ok(value) => return Ok(value),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// Deletes the WAL and shared-memory files next to `target`.
fn remove_sidecar_files(target: &Path) -> Result<(), AppError> {
    for sidecar in [
        target.with_extension("db-wal"),
        target.with_extension("db-shm"),
    ] {
        match fs::remove_file(sidecar) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => return Err(restore_error()),
        }
    }
    Ok(())
}

/// Before the old file is replaced, its WAL must be empty. A WAL that still holds frames belongs to the
/// old data, and would be replayed onto the new file.
fn remove_sidecars(target: &Path) -> Result<(), AppError> {
    let wal = target.with_extension("db-wal");
    match fs::metadata(&wal) {
        Ok(metadata) if metadata.len() > 0 => return Err(restore_error()),
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(restore_error()),
    }
    remove_sidecar_files(target)
}

/// Moves the validated restore file into place. Before this returns `Ok`, the live path still holds
/// the old database; after it, the live path holds the new one.
fn promote(restore_path: &Path, target: &Path, faults: &mut Faults) -> Result<(), AppError> {
    faults.stop_at(6)?;
    remove_sidecars(target)?;
    with_retries(|| {
        if faults.rename_fails() {
            return Err(restore_error());
        }
        fs::rename(restore_path, target).map_err(|_| restore_error())
    })?;
    // The new file is already in place. If this sync fails, a crash can only revert to the complete
    // old file, so the error is not reported.
    if let Some(parent) = target.parent() {
        let _ = safety::sync_directory(parent);
    }
    Ok(())
}

fn open_live(target: &Path, faults: &mut Faults) -> Result<Connection, AppError> {
    with_retries(|| {
        if faults.reopen_fails() {
            return Err(restore_error());
        }
        connection_for(target)
    })
}

/// Puts `source` in place of `target`: copy it, flush it, then rename it over `target`. The rename is
/// the only step that changes `target`, so a stop before it leaves the file as it was.
fn install_copy(data_dir: &Path, source: &Path, target: &Path) -> Result<(), AppError> {
    // The sidecars belong to the file being replaced. The copy is complete without them.
    remove_sidecar_files(target)?;
    let part = temp_restore_path(data_dir);
    let result = copy_into_place(&part, source, target);
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn copy_into_place(part: &Path, source: &Path, target: &Path) -> Result<(), AppError> {
    fs::copy(source, part).map_err(|_| restore_error())?;
    safety::sync_file(part)?;
    with_retries(|| fs::rename(part, target).map_err(|_| restore_error()))?;
    if let Some(parent) = target.parent() {
        let _ = safety::sync_directory(parent);
    }
    Ok(())
}

/// Opens the live file again and puts it in the guard. If the promoted file cannot be opened, the
/// complete old data (`rollback`) is installed in its place and opened instead (T112). Only when that
/// fails too does the guard keep the read-only placeholder, which rejects all work.
fn reinstall_live(
    guard: &mut MutexGuard<'_, Connection>,
    target: &Path,
    data_dir: &Path,
    rollback: &Path,
    faults: &mut Faults,
) -> Result<Live, AppError> {
    if let Ok(connection) = open_live(target, faults) {
        **guard = connection;
        return Ok(Live::Target);
    }
    install_copy(data_dir, rollback, target)?;
    **guard = open_live(target, faults)?;
    Ok(Live::RolledBack)
}

/// The complete old data, kept until the swap is over: a private snapshot of the live database, taken
/// under the same lock as the safety copy. It has no metadata table, and no concurrent publication can
/// remove it.
struct Rollback {
    source: PathBuf,
}

impl Rollback {
    /// Publishes the safety copy when the live database holds data (FR-037), then takes the snapshot.
    fn prepare(connection: &Connection, data_dir: &Path) -> Result<Self, AppError> {
        if safety::has_data(connection)? {
            safety::create_safety_copy(connection, data_dir, env!("CARGO_PKG_VERSION"))?;
        }
        let path = data_dir.join(format!("restore-rollback-{}.db.part", uuid::Uuid::new_v4()));
        let made = connection
            .execute("VACUUM INTO ?1", [path.to_string_lossy().as_ref()])
            .map_err(|_| restore_error())
            .and_then(|_| safety::sync_file(&path));
        if let Err(error) = made {
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        Ok(Self { source: path })
    }
}

impl Drop for Rollback {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.source);
    }
}

fn swap_database(
    db: &Db,
    data_dir: &Path,
    restore_path: &Path,
    admin: Option<&AdminCredentials>,
    faults: &mut Faults,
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
    let rollback = Rollback::prepare(&guard, data_dir)?;
    faults.stop_at(5)?;
    checkpoint(&guard)?;
    // The restored file must be on disk before the rename makes it the database.
    safety::sync_file(restore_path)?;

    // From here until `reinstall_live` returns, the guard holds the placeholder. The promotion result
    // is kept and returned only after the live file has been reinstalled.
    let placeholder = placeholder_connection()?;
    drop(std::mem::replace(&mut *guard, placeholder));
    let promotion = promote(restore_path, &target, faults);
    let live = reinstall_live(
        &mut guard,
        &target,
        data_dir,
        rollback.source.as_path(),
        faults,
    )?;
    promotion?;
    if live == Live::RolledBack {
        // The old data is live again, so the restore did not happen and must be reported as failed.
        return Err(restore_error());
    }
    // The restore has happened. If this fails, the next start only takes one more new ID.
    if let Err(error) = identity::record_outside(&guard, data_dir) {
        crate::startup::report::log_runtime_error("device_record", &error);
    }
    faults.stop_at(7)
}

fn prepare_and_swap(
    db: &Db,
    data_dir: &Path,
    restore_path: &Path,
    manifest: Option<&BackupManifest>,
    admin: Option<&AdminCredentials>,
    mut faults: Faults,
    #[cfg(feature = "fault-injection")] before_authorization: Option<ReauthorizationHook>,
) -> Result<RestoreOutcome, AppError> {
    let result = (|| {
        let counts = validate_and_migrate(restore_path, manifest)?;
        faults.stop_at(3)?;
        faults.stop_at(4)?;
        assign_new_identity(restore_path)?;
        swap_database(
            db,
            data_dir,
            restore_path,
            admin,
            &mut faults,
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
    faults: Faults,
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
    if let Err(error) = faults.stop_at(2) {
        let _ = fs::remove_file(&restore_path);
        return Err(error);
    }
    prepare_and_swap(
        db,
        data_dir,
        &restore_path,
        Some(&manifest),
        admin,
        faults,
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
    restore_from_inner(
        db,
        data_dir,
        backup_path,
        backup_password,
        admin,
        Faults::default(),
    )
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
    restore_from_with_faults(
        db,
        data_dir,
        backup_path,
        backup_password,
        admin,
        Faults {
            stop_after: Some(stop_after_step),
            ..Faults::default()
        },
    )
}

/// Test hook: a restore with the given injected failures.
#[cfg(feature = "fault-injection")]
pub fn restore_from_with_faults(
    db: &Db,
    data_dir: &Path,
    backup_path: &Path,
    backup_password: &str,
    admin: Option<&AdminCredentials>,
    faults: Faults,
) -> Result<RestoreOutcome, AppError> {
    restore_from_inner(db, data_dir, backup_path, backup_password, admin, faults)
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
        Faults::default(),
        Some(before_authorization),
    )
}

pub(crate) fn restore_safety_database(
    db: &Db,
    data_dir: &Path,
    admin: &AdminCredentials,
) -> Result<RestoreOutcome, AppError> {
    authorize_initial(db, Some(admin))?;
    // Copy the committed safety copy first: the swap below replaces the database with it, so its metadata
    // table is removed from the private copy. The copy is taken under the safety-copy lock.
    let restore_path = temp_restore_path(data_dir);
    let copied = safety::copy_current_database(data_dir, &restore_path)
        .and_then(|()| safety::strip_metadata(&restore_path));
    if let Err(error) = copied {
        let _ = fs::remove_file(&restore_path);
        return Err(error);
    }
    prepare_and_swap(
        db,
        data_dir,
        &restore_path,
        None,
        Some(admin),
        Faults::default(),
        #[cfg(feature = "fault-injection")]
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_support::{migrated_file, set_sync_mode, sync_mode, ScratchDir};

    #[test]
    fn a_connection_for_a_restore_resets_a_left_behind_local_mode_to_none() {
        let (_scratch, path) = migrated_file().unwrap();
        set_sync_mode(&path, "local").unwrap();

        drop(connection_for(&path).unwrap());

        assert_eq!(sync_mode(&path).unwrap(), "none");
    }

    #[test]
    fn a_connection_for_an_older_backup_without_the_change_log_opens() {
        let scratch = ScratchDir::new().unwrap();
        let path = scratch.file("older.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE \"Inventory\" (\"id\" TEXT NOT NULL PRIMARY KEY)")
            .unwrap();

        assert!(connection_for(&path).is_ok());
    }
}
