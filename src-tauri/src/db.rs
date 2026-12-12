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
        let _: i64 =
            connection.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))?;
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
