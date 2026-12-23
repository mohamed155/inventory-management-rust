use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::{AppError, ErrorCode};
use crate::startup::report;

/// Converts a row count to the 32-bit number the frontend receives.
///
/// Call it inside `Db::run` so a failure reaches the runtime log (FR-007c).
pub fn ipc_count(count: i64) -> Result<i32, AppError> {
    i32::try_from(count).map_err(|_| AppError::internal("count exceeds IPC number range"))
}

/// A SQLite connection shared by async commands through a mutex.
pub struct Db(pub Arc<Mutex<Connection>>);

impl Db {
    pub fn open_existing(path: &Path) -> Result<Self, AppError> {
        Self::open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
    }

    pub fn create_new(path: &Path) -> Result<Self, AppError> {
        Self::open(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
    }

    fn open(path: &Path, flags: OpenFlags) -> Result<Self, AppError> {
        let connection = Connection::open_with_flags(path, flags)?;
        connection.busy_timeout(Duration::from_millis(5_000))?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        // A large delete keeps the old rows in temporary tables; keep them off the disk.
        connection.pragma_update(None, "temp_store", "MEMORY")?;
        let _: i64 =
            connection.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))?;
        reset_sync_mode(&connection)?;
        Ok(Self(Arc::new(Mutex::new(connection))))
    }

    /// Runs a synchronous SQLite operation on Tauri's blocking thread pool.
    pub async fn run<T, F>(&self, command_name: &'static str, operation: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, AppError> + Send + 'static,
    {
        let connection = Arc::clone(&self.0);
        let result = match tauri::async_runtime::spawn_blocking(move || {
            let guard = connection
                .lock()
                .map_err(|_| AppError::internal("database connection mutex is poisoned"))?;
            operation(&guard)
        })
        .await
        {
            Ok(result) => result,
            Err(error) => Err(AppError::internal(error.to_string())),
        };

        if let Err(error) = &result {
            if matches!(error.code, ErrorCode::Database | ErrorCode::Internal) {
                report::log_runtime_error(command_name, error);
            }
            // Spec 007: only unexpected errors (not rule outcomes) are reported, with their code only.
            crate::reporting::capture_app_error(error);
        }
        result
    }
}

/// Puts the change log's capture mode back to `none` (spec 011, research R1). It runs when a connection
/// opens, in case a raw commit left `local` or `apply` behind. A database from before the change log has
/// no `SyncState` table, so nothing happens there.
pub(crate) fn reset_sync_mode(connection: &Connection) -> Result<(), AppError> {
    let has_table: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'SyncState')",
        [],
        |row| row.get(0),
    )?;
    if has_table {
        // The row is only written when the mode is not already `none`, so a normal open writes nothing.
        connection.execute(
            "UPDATE SyncState SET mode = 'none' WHERE id = 1 AND mode <> 'none'",
            [],
        )?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::io;
    use std::path::{Path, PathBuf};

    use rusqlite::Connection;

    use crate::startup::migrate;

    /// A scratch folder that is removed when it is dropped.
    pub struct ScratchDir(PathBuf);

    impl ScratchDir {
        pub fn new() -> io::Result<Self> {
            let path = std::env::temp_dir().join(format!("im-sync-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path)?;
            Ok(Self(path))
        }

        pub fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A database file in a new scratch folder, migrated to the current schema as a new install is.
    pub fn migrated_file() -> Result<(ScratchDir, PathBuf), String> {
        let scratch = ScratchDir::new().map_err(|error| error.to_string())?;
        let path = scratch.file("database.db");
        let connection = Connection::open(&path).map_err(|error| error.to_string())?;
        migrate::ensure_bookkeeping(&connection).map_err(|error| error.to_string())?;
        migrate::apply_pending(&connection).map_err(|error| format!("{error:?}"))?;
        drop(connection);
        Ok((scratch, path))
    }

    /// Sets the stored capture mode directly, as a raw commit that did not finish would leave it.
    pub fn set_sync_mode(path: &Path, mode: &str) -> Result<(), String> {
        let connection = Connection::open(path).map_err(|error| error.to_string())?;
        connection
            .execute("UPDATE SyncState SET mode = ?1 WHERE id = 1", [mode])
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// The stored capture mode, read without any reset.
    pub fn sync_mode(path: &Path) -> Result<String, String> {
        let connection = Connection::open(path).map_err(|error| error.to_string())?;
        connection
            .query_row("SELECT mode FROM SyncState WHERE id = 1", [], |row| {
                row.get(0)
            })
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{migrated_file, set_sync_mode, sync_mode};
    use super::*;

    fn stored_mode(db: &Db) -> String {
        let connection = db.0.lock().unwrap();
        connection
            .query_row("SELECT mode FROM SyncState WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn opening_a_database_resets_a_left_behind_local_mode_to_none() {
        let (_scratch, path) = migrated_file().unwrap();
        set_sync_mode(&path, "local").unwrap();

        let db = Db::open_existing(&path).unwrap();

        assert_eq!(stored_mode(&db), "none");
    }

    #[test]
    fn opening_a_database_resets_a_left_behind_apply_mode_to_none() {
        let (_scratch, path) = migrated_file().unwrap();
        set_sync_mode(&path, "apply").unwrap();

        let db = Db::open_existing(&path).unwrap();

        assert_eq!(stored_mode(&db), "none");
    }

    #[test]
    fn the_reset_is_stored_in_the_file_not_only_in_the_open_connection() {
        let (_scratch, path) = migrated_file().unwrap();
        set_sync_mode(&path, "local").unwrap();

        drop(Db::open_existing(&path).unwrap());

        assert_eq!(sync_mode(&path).unwrap(), "none");
    }

    #[test]
    fn opening_a_database_without_the_sync_state_table_is_not_an_error() {
        let scratch = super::test_support::ScratchDir::new().unwrap();
        let path = scratch.file("before-change-log.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE \"Inventory\" (\"id\" TEXT NOT NULL PRIMARY KEY)")
            .unwrap();

        let db = Db::open_existing(&path).unwrap();

        let connection = db.0.lock().unwrap();
        let tables: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'SyncState'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0);
    }

    #[test]
    fn opening_a_database_whose_sync_state_row_is_missing_is_not_an_error() {
        let (_scratch, path) = migrated_file().unwrap();
        Connection::open(&path)
            .unwrap()
            .execute("DELETE FROM SyncState", [])
            .unwrap();

        assert!(Db::open_existing(&path).is_ok());
    }
}
