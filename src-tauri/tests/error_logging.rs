#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use common::sync::{converge, World};
use inventory_management::conflicts::effects::{Choice, FieldValue};
use inventory_management::conflicts::view::{details, preview, save};
use inventory_management::db::Db;
use inventory_management::error::{AppError, ErrorCode};
use inventory_management::startup::report::{self, set_runtime_log_dirs};
use inventory_management::sync::actor::acting_user;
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

/// The log folder of this test process. It can be set only once, so both tests share it and
/// neither removes it.
fn log_dir() -> &'static PathBuf {
    static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
    LOG_DIR.get_or_init(|| {
        let log_dir = std::env::temp_dir().join(format!(
            "inventory-management-error-log-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&log_dir);
        fs::create_dir_all(&log_dir).expect("test log directory");
        assert!(set_runtime_log_dirs(log_dir.clone(), None));
        log_dir
    })
}

#[test]
fn runtime_error_log_keeps_command_and_sqlite_cause() {
    let log_dir = log_dir();

    let error = AppError::from(sqlite_error());
    report::log_runtime_error("save_inventory", &error);
    let _ = inventory_management::shell::log_shell_error(
        "is_maximized",
        "failed to read maximize state: window gone".to_owned(),
    );
    let _ = inventory_management::shell::log_shell_error(
        "restore_window",
        "failed to restore window: window gone".to_owned(),
    );

    let log = fs::read_to_string(log_dir.join("inventory-management.log"))
        .expect("runtime log was written");
    assert!(log.contains("save_inventory"));
    assert!(log.contains("sensitive sqlite cause for test"));
    assert!(log.contains("is_maximized"));
    assert!(log.contains("failed to read maximize state: window gone"));
    assert!(log.contains("restore_window"));
    assert!(log.contains("failed to restore window: window gone"));
}

/// Words no log line may hold: they are the business data of the decisions below.
const NAME: &str = "Zebulon-secret-name";
const PHONE: &str = "555-000-secret-phone";
const VALUE: &str = "99 Secret Street";
const AMOUNT: f64 = 1.37;

/// What `resolve_conflict` does, through the same error logging as the command.
fn resolve(db: &Db, user: &str, conflict: &str, choice: Choice) -> Result<(), AppError> {
    let (user, conflict) = (user.to_owned(), conflict.to_owned());
    tauri::async_runtime::block_on(db.run("resolve_conflict", move |connection| {
        let actor = acting_user(connection, &user)?;
        let token = details(connection, &actor, &conflict)?.token;
        let shown = preview(connection, &actor, &conflict, &token, &choice)?;
        save(connection, &actor, &conflict, &shown.token, &choice).map(drop)
    }))
}

fn new_value() -> Choice {
    Choice::Value {
        value: Some(FieldValue::Text(VALUE.to_owned())),
        side: None,
        password: None,
    }
}

#[test]
fn resolving_refusing_and_failing_log_no_business_data() {
    let log_dir = log_dir();
    let world = World::new(2);
    let admin = &world.admins[0];
    let built = world.field(0);
    let paid = world.paid_correction(0);
    let other = world.field(0);
    for (id, column, value) in [
        (&built.scope_id, "firstname", NAME),
        (&built.scope_id, "phone", PHONE),
    ] {
        world.dbs[0].edit_at(common::sync::now_ms(), admin, "Customer", id, column, value);
    }
    world.merge();
    let db = Db::open_existing(&world.dbs[0].path()).expect("database");

    // Resolved, with the other database receiving the decision.
    resolve(&db, admin, &built.id, new_value()).expect("resolved");
    resolve(&db, admin, &paid.id, Choice::Amount { amount: AMOUNT }).expect("resolved");
    converge(&[&world.dbs[0], &world.dbs[1]]);

    // Refused: by who asks, and by the rules.
    let refused = resolve(&db, &world.assistants[0], &paid.id, new_value()).unwrap_err();
    assert_ne!(refused.code, ErrorCode::Database);
    let refused = resolve(&db, admin, &other.id, Choice::Keep {}).unwrap_err();
    assert_eq!(refused.code, ErrorCode::ChoiceNotAvailable);

    // Failed: the database refuses the last write of the save.
    world.dbs[0]
        .execute_batch(
            "CREATE TRIGGER stop_decision BEFORE INSERT ON Decision
             BEGIN SELECT RAISE(ABORT, 'forced failure'); END",
        )
        .expect("trigger");
    let failed = resolve(&db, admin, &other.id, new_value()).unwrap_err();
    assert_eq!(failed.code, ErrorCode::Database, "{failed:?}");

    let log = fs::read_to_string(log_dir.join("inventory-management.log")).expect("runtime log");
    assert!(
        log.contains("[resolve_conflict]: ") && log.contains("forced failure"),
        "the failure is logged"
    );
    // Without the time each line begins with, whose seconds could look like the amount.
    let said: String = log
        .lines()
        .map(|line| line.split_once(" [").map_or(line, |(_, rest)| rest))
        .collect::<Vec<_>>()
        .join("\n");
    for secret in [NAME, PHONE, VALUE, "1.37", &built.scope_id] {
        assert!(!said.contains(secret), "the log holds {secret}");
    }
    let cents = said
        .split(|one: char| !one.is_ascii_alphanumeric())
        .any(|word| word == "137");
    assert!(!cents, "the log holds the amount in cents");
}
