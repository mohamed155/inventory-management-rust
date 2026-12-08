#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;

use inventory_management::error::AppError;
use inventory_management::startup::report::{self, set_runtime_log_dirs};
use rusqlite::{Error as SqliteError, ErrorCode as SqliteErrorCode};

fn sqlite_error() -> SqliteError {
    SqliteError::SqliteFailure(
        rusqlite::ffi::Error::new(SqliteErrorCode::ConstraintViolation as i32),
        Some("sensitive sqlite cause for test".to_owned()),
    )
}

#[test]
fn database_error_serialization_does_not_expose_sqlite_cause() {
    let error = AppError::from(sqlite_error());
    let serialized = serde_json::to_string(&error).expect("AppError serializes");

    assert!(!serialized.contains("sensitive sqlite cause for test"));
    assert!(!serialized.contains("internal_detail"));
}

#[test]
fn runtime_error_log_keeps_command_and_sqlite_cause() {
    let log_dir = std::env::temp_dir().join(format!(
        "inventory-management-error-log-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&log_dir);
    fs::create_dir_all(&log_dir).expect("test log directory");
    assert!(set_runtime_log_dirs(log_dir.clone(), None));

    let error = AppError::from(sqlite_error());
    report::log_runtime_error("save_inventory", &error);

    let log = fs::read_to_string(log_dir.join("inventory-management.log"))
        .expect("runtime log was written");
    assert!(log.contains("save_inventory"));
    assert!(log.contains("sensitive sqlite cause for test"));
    let _ = fs::remove_dir_all(log_dir);
}
