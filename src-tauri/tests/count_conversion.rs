#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::sync::{Arc, Mutex};

use inventory_management::db::{ipc_count, Db};
use inventory_management::error::ErrorCode;
use inventory_management::startup::report::set_runtime_log_dirs;
use rusqlite::Connection;

#[test]
fn counts_that_fit_the_ipc_number_range_convert_unchanged() {
    assert_eq!(ipc_count(0).unwrap(), 0);
    assert_eq!(ipc_count(i64::from(i32::MAX)).unwrap(), i32::MAX);
}

#[test]
fn out_of_range_count_is_an_internal_error_that_reaches_the_runtime_log() {
    let log_dir = std::env::temp_dir().join(format!(
        "inventory-management-count-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&log_dir);
    fs::create_dir_all(&log_dir).expect("test log directory");
    assert!(set_runtime_log_dirs(log_dir.clone(), None));

    let db = Db(Arc::new(Mutex::new(
        Connection::open_in_memory().expect("in-memory database"),
    )));
    let error = tauri::async_runtime::block_on(db.run("get_users_count", |_| ipc_count(i64::MAX)))
        .expect_err("a count beyond i32 must fail");

    assert_eq!(error.code, ErrorCode::Internal);
    let log = fs::read_to_string(log_dir.join("inventory-management.log"))
        .expect("runtime log was written");
    assert!(log.contains("get_users_count"));
    assert!(log.contains("count exceeds IPC number range"));
    let _ = fs::remove_dir_all(log_dir);
}
