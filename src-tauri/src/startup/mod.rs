// `StartupError` reaches clippy's 128-byte limit only on Windows, where paths are larger. It is returned
// once, on the way to the startup failure dialog, so its size does not matter.
#![allow(clippy::result_large_err)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use specta::Type;
use tauri::Manager;
use thiserror::Error;

use crate::db::Db;
use crate::error::{AppError, ErrorCode};
use crate::sync::identity;
use crate::sync::receive::take_up;

pub mod backup;
pub mod migrate;
pub mod paths;
pub mod report;

#[derive(Debug, Error)]
#[error("startup failed ({code}): {cause}")]
pub struct StartupError {
    pub code: &'static str,
    pub cause: String,
    pub database_path: Option<PathBuf>,
    pub log_path: Option<PathBuf>,
    pub journal_mode: Option<String>,
}

impl StartupError {
    pub fn new(
        code: &'static str,
        cause: impl Into<String>,
        database_path: Option<PathBuf>,
    ) -> Self {
        Self {
            code,
            cause: cause.into(),
            database_path,
            log_path: None,
            journal_mode: None,
        }
    }
}

/// Where startup stands (spec 009, research R2). On a phone the window exists before the database is open,
/// so the frontend waits for `ready`; on Windows the window appears only after startup.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum StartupStatus {
    #[default]
    Starting,
    Ready,
    /// A fixed failure code from spec 007; never the cause text or a path.
    Failed {
        code: String,
    },
}

/// The managed startup status cell.
#[derive(Default)]
pub struct StartupState(Mutex<StartupStatus>);

impl StartupState {
    fn set(&self, status: StartupStatus) {
        if let Ok(mut current) = self.0.lock() {
            *current = status;
        }
    }

    fn get(&self) -> StartupStatus {
        self.0
            .lock()
            .map(|current| current.clone())
            .unwrap_or(StartupStatus::Failed {
                code: "DB_OPEN_FAILED".to_owned(),
            })
    }
}

#[tauri::command]
#[specta::specta]
pub fn startup_status(state: tauri::State<'_, StartupState>) -> StartupStatus {
    state.get()
}

fn set_startup_status(app: &tauri::AppHandle, status: StartupStatus) {
    if let Some(state) = app.try_state::<StartupState>() {
        state.set(status);
    }
}

/// Opens or creates the database and applies the startup migration state machine.
pub fn run(app: &tauri::AppHandle) -> Result<Db, StartupError> {
    let database_path = paths::resolve_database_path(app)?;
    #[cfg(target_os = "ios")]
    {
        use tauri_plugin_native_shell::NativeShellExt;

        // FR-005: protect the private data directory before SQLite creates any files.
        let failure =
            |cause: String| StartupError::new("DB_OPEN_FAILED", cause, Some(database_path.clone()));
        let data = app
            .path()
            .app_data_dir()
            .map_err(|e| failure(e.to_string()))?;
        let home = app.path().home_dir().map_err(|e| failure(e.to_string()))?;
        let paths = [data, home.join("Library/WebKit")]
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        app.native_shell()
            .exclude_from_backup(paths)
            .map_err(|e| failure(e.to_string()))?;
    }
    let _ = configure_runtime_logging(app, &database_path);
    let app_log_dir = app.path().app_log_dir().ok();
    #[cfg(feature = "fault-injection")]
    let inject_startup_fault =
        std::env::var_os("INVENTORY_FAULT_INJECTION").is_some_and(|value| !value.is_empty());
    #[cfg(not(feature = "fault-injection"))]
    let inject_startup_fault = false;

    run_with_paths_internal(&database_path, app_log_dir.as_deref(), inject_startup_fault)
}

/// Runs startup against an explicit database path; used by integration tests.
pub fn run_with_paths(
    database_path: &Path,
    app_log_dir: Option<&Path>,
) -> Result<Db, StartupError> {
    run_with_paths_internal(database_path, app_log_dir, false)
}

/// Runs startup with the explicit fault-injection flag used by integration tests.
#[cfg(feature = "fault-injection")]
pub fn run_with_paths_and_fault_injection(
    database_path: &Path,
    app_log_dir: Option<&Path>,
) -> Result<Db, StartupError> {
    run_with_paths_internal(database_path, app_log_dir, true)
}

/// Deletes the unfinished files a stopped restore can leave next to the database (spec 009, research R5;
/// data-model.md Safety copy, "Leftovers"). Returns how many were removed.
pub fn remove_leftover_parts(directory: &Path) -> std::io::Result<usize> {
    let mut removed = 0;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let restore_part = name.starts_with("restore-") && name.ends_with(".db.part");
        let safety_part = name == "safety-copy.db.part" || name == "safety-copy.json.part";
        if (restore_part || safety_part) && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn run_with_paths_internal(
    database_path: &Path,
    app_log_dir: Option<&Path>,
    inject_startup_fault: bool,
) -> Result<Db, StartupError> {
    if let Some(directory) = database_path.parent() {
        if directory.is_dir() {
            if let Err(error) = remove_leftover_parts(directory) {
                eprintln!(
                    "could not remove unfinished restore files: {}",
                    error.kind()
                );
            }
        }
    }
    let result = run_database(database_path, inject_startup_fault);
    result.map_err(|mut error| {
        let database_dir = database_path.parent().unwrap_or_else(|| Path::new("."));
        let entry = format!(
            "{} [{}] database={} journal_mode={}: {}",
            crate::time::to_bridge(chrono::Utc::now()),
            error.code,
            database_path.display(),
            error.journal_mode.as_deref().unwrap_or("unavailable"),
            error.cause
        );
        error.log_path = report::write_log(database_dir, app_log_dir, &entry);
        error
    })
}

fn run_database(database_path: &Path, inject_startup_fault: bool) -> Result<Db, StartupError> {
    let database_dir = database_path.parent().unwrap_or_else(|| Path::new("."));
    let fresh = !try_database_exists(database_path).map_err(|error| {
        StartupError::new(
            "DB_OPEN_FAILED",
            error.to_string(),
            Some(database_path.to_path_buf()),
        )
    })?;
    fs::create_dir_all(database_dir).map_err(|error| {
        StartupError::new(
            "DB_OPEN_FAILED",
            error.to_string(),
            Some(database_path.to_path_buf()),
        )
    })?;

    let db = if fresh {
        Db::create_new(database_path)
    } else {
        Db::open_existing(database_path)
    }
    .map_err(|error| {
        let code = if error.code == ErrorCode::DbBusy {
            "DB_BUSY"
        } else {
            "DB_OPEN_FAILED"
        };
        StartupError::new(
            code,
            error
                .internal_detail()
                .unwrap_or("database open failed")
                .to_owned(),
            Some(database_path.to_path_buf()),
        )
    })?;

    if fresh {
        write_adoption_marker(database_path).map_err(|error| {
            StartupError::new(
                "DB_OPEN_FAILED",
                error.to_string(),
                Some(database_path.to_path_buf()),
            )
        })?;
    }

    let connection = db.0.lock().map_err(|_| {
        StartupError::new(
            "DB_OPEN_FAILED",
            "database lock poisoned",
            Some(database_path.to_path_buf()),
        )
    })?;

    if !fresh {
        let pending = migrate::pending(&connection).map_err(|error| {
            database_startup_error(
                if matches!(error, rusqlite::Error::SqliteFailure(ref failure, _)
                    if matches!(failure.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
                {
                    "DB_BUSY"
                } else {
                    "DB_OPEN_FAILED"
                },
                error.to_string(),
                database_path,
                &connection,
            )
        })?;
        if !pending.is_empty() {
            log_existing_foreign_key_violations(&connection, database_dir);
        }
        let marker_path = database_path.with_file_name("app.db.adopted");
        if !marker_path.exists() {
            backup::backup(&connection, backup::BackupKind::Adoption).map_err(|error| {
                database_startup_error(
                    backup_error_code(&error),
                    error.to_string(),
                    database_path,
                    &connection,
                )
            })?;
            write_adoption_marker(database_path).map_err(|error| {
                database_startup_error(
                    "DB_BACKUP_FAILED",
                    error.to_string(),
                    database_path,
                    &connection,
                )
            })?;
        } else if !pending.is_empty() {
            let backup_path = backup::backup(&connection, backup::BackupKind::Premigration)
                .map_err(|error| {
                    database_startup_error(
                        backup_error_code(&error),
                        error.to_string(),
                        database_path,
                        &connection,
                    )
                })?;
            if let Some(directory) = backup_path.parent() {
                if let Err(error) = backup::prune_premigration(directory, 3) {
                    let warning = format!(
                        "{} [WARN] could not prune old pre-migration backups in {}: {}",
                        crate::time::to_bridge(chrono::Utc::now()),
                        directory.display(),
                        error
                    );
                    let _ = report::write_log(database_dir, None, &warning);
                }
            }
        }
    }

    migrate::ensure_bookkeeping(&connection).map_err(|error| {
        database_startup_error(
            sqlite_error_code(&error, "DB_MIGRATION_FAILED"),
            error.to_string(),
            database_path,
            &connection,
        )
    })?;
    // Asked before the migrations: an upgrade's starting changes can create the ID.
    let had_identity = identity::has_identity(&connection)
        .map_err(|error| identity_startup_error(&error, database_path, &connection))?;
    migrate::apply_recovery_rule(&connection).map_err(|error| {
        database_startup_error(
            sqlite_error_code(&error, "DB_MIGRATION_FAILED"),
            error.to_string(),
            database_path,
            &connection,
        )
    })?;
    let migration_result = if inject_startup_fault {
        #[cfg(feature = "fault-injection")]
        {
            migrate::apply_pending_with_fault_injection_first_pending(&connection)
        }
        #[cfg(not(feature = "fault-injection"))]
        {
            migrate::apply_pending(&connection)
        }
    } else {
        migrate::apply_pending(&connection)
    };
    migration_result.map_err(|error| {
        database_startup_error(error.code, error.cause, database_path, &connection)
    })?;

    identity::check_at_startup(&connection, database_dir, had_identity)
        .map_err(|error| identity_startup_error(&error, database_path, &connection))?;

    // Changes an older version set aside. A failure leaves them set aside, and the shop must still open,
    // so it is only logged: another device's change never locks this one out.
    if take_up(&connection).is_err() {
        let entry = format!(
            "{} [WARN] changes set aside for an update could not be applied",
            crate::time::to_bridge(chrono::Utc::now())
        );
        let _ = report::write_log(database_dir, None, &entry);
    }

    if let Ok(journal_mode) =
        connection.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
    {
        let entry = format!(
            "{} [INFO] startup succeeded journal_mode={journal_mode}",
            crate::time::to_bridge(chrono::Utc::now())
        );
        let _ = report::write_log(database_dir, None, &entry);
    }

    drop(connection);
    Ok(db)
}

fn log_existing_foreign_key_violations(connection: &rusqlite::Connection, directory: &Path) {
    let Ok(count) = migrate::foreign_key_violation_count(connection) else {
        return;
    };
    if count == 0 {
        return;
    }
    let entry = format!(
        "{} [WARN] found {count} pre-existing foreign-key violations before migrations",
        crate::time::to_bridge(chrono::Utc::now())
    );
    let _ = report::write_log(directory, None, &entry);
}

fn try_database_exists(path: &Path) -> std::io::Result<bool> {
    path.try_exists()
}

fn backup_error_code(error: &std::io::Error) -> &'static str {
    if matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        "DB_BUSY"
    } else {
        "DB_BACKUP_FAILED"
    }
}

fn sqlite_error_code(error: &rusqlite::Error, fallback: &'static str) -> &'static str {
    if matches!(error, rusqlite::Error::SqliteFailure(failure, _)
        if matches!(failure.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
    {
        "DB_BUSY"
    } else {
        fallback
    }
}

fn identity_startup_error(
    error: &AppError,
    database_path: &Path,
    connection: &rusqlite::Connection,
) -> StartupError {
    let code = if error.code == ErrorCode::DbBusy {
        "DB_BUSY"
    } else {
        "DB_OPEN_FAILED"
    };
    database_startup_error(
        code,
        error.internal_detail().unwrap_or("device identity failed"),
        database_path,
        connection,
    )
}

fn database_startup_error(
    code: &'static str,
    cause: impl Into<String>,
    database_path: &Path,
    connection: &rusqlite::Connection,
) -> StartupError {
    let mut error = StartupError::new(code, cause, Some(database_path.to_path_buf()));
    error.journal_mode = connection
        .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
        .ok();
    error
}

fn write_adoption_marker(database_path: &Path) -> std::io::Result<()> {
    let marker_path = database_path.with_file_name("app.db.adopted");
    let marker = format!(
        "{}\n{}\n",
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        env!("CARGO_PKG_VERSION")
    );
    fs::write(marker_path, marker)
}

pub fn launch_startup(app: tauri::AppHandle) {
    // The old Electron app exists only on Windows (spec 009 FR-003).
    #[cfg(all(not(debug_assertions), desktop))]
    {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

        let started = std::time::Instant::now();
        let outcome = crate::handover::old_app::wait_for_old_app(
            || crate::win::process_running(crate::handover::old_app::OLD_APP_IMAGE_NAME),
            || {
                let retry = app
                    .dialog()
                    .message(concat!(
                        "The old Inventory Management app is still open. Close it, then choose Retry.\n\n",
                        "تطبيق إدارة المخزون القديم ما زال مفتوحًا. أغلقه ثم اختر إعادة المحاولة."
                    ))
                    .title("Inventory Management")
                    .kind(MessageDialogKind::Warning)
                    .buttons(MessageDialogButtons::OkCancelCustom(
                        "Retry / إعادة المحاولة".to_owned(),
                        "Quit / خروج".to_owned(),
                    ))
                    .blocking_show();
                if retry {
                    crate::handover::old_app::WaitAction::Retry
                } else {
                    crate::handover::old_app::WaitAction::Quit
                }
            },
            std::thread::sleep,
            || started.elapsed(),
        );
        if outcome == crate::handover::old_app::StartupWaitOutcome::Quit {
            app.exit(0);
            return;
        }
    }

    match run(&app) {
        Ok(db) => {
            if !app.manage(db) {
                return;
            }
            // Spec 009 research R2: a phone creates its only window at launch, so there is nothing to build.
            if app.get_webview_window("main").is_some() {
                #[cfg(all(mobile, feature = "mobile-smoke"))]
                crate::smoke::run_on_startup(&app);
                set_startup_status(&app, StartupStatus::Ready);
                spawn_consistency_check(&app);
                return;
            }
            let Some(window_config) = app
                .config()
                .app
                .windows
                .iter()
                .find(|window| window.label == "main")
                .cloned()
            else {
                show_startup_failure(
                    &app,
                    StartupError::new("DB_OPEN_FAILED", "main window config is missing", None),
                );
                return;
            };

            let app_handle = app.clone();
            if let Err(error) = tauri::WebviewWindowBuilder::from_config(&app, &window_config)
                .map(|builder| {
                    builder
                        .on_page_load(move |window, payload| {
                            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                                let _ = window.show();
                                if let Some(splash) = app_handle.get_webview_window("splash") {
                                    let _ = splash.close();
                                }
                                spawn_consistency_check(&app_handle);
                            }
                        })
                        .build()
                })
                .and_then(|result| result)
            {
                show_startup_failure(
                    &app,
                    StartupError::new("DB_OPEN_FAILED", error.to_string(), None),
                );
            } else {
                set_startup_status(&app, StartupStatus::Ready);
                // Spec 007 FR-015: check for updates at start and every 6 hours. Never in debug builds,
                // so `bun run tauri dev` stays offline.
                #[cfg(all(not(debug_assertions), desktop))]
                {
                    let manager = app.state::<crate::updater::UpdateManager>().inner().clone();
                    let _ = crate::updater::spawn_schedule(manager);
                }
            }
        }
        Err(error) => show_startup_failure(&app, error),
    }
}

/// Runs the consistency check (spec 010, research R9) on its own thread, after the window is shown, so the
/// login screen is not delayed. It logs how long it took and how many records disagree.
fn spawn_consistency_check(app: &tauri::AppHandle) {
    // The window's page-load hook fires again on every reload; the check runs once per launch.
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let Some(state) = app.try_state::<crate::db::Db>() else {
        return;
    };
    let connection = std::sync::Arc::clone(&state.0);
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let outcome = connection
            .lock()
            .map_err(|_| crate::error::AppError::internal("database connection mutex is poisoned"))
            .and_then(|guard| crate::ledger::check::run(&guard));
        let elapsed = started.elapsed().as_millis();
        match outcome {
            Ok(found) => report::log_info(
                "startup_check",
                &format!("{found} records disagree with their history; checked in {elapsed} ms"),
            ),
            Err(error) => report::log_runtime_error("startup_check", &error),
        }
    });
}

fn show_startup_failure(app: &tauri::AppHandle, error: StartupError) {
    let mut error = error;
    set_startup_status(
        app,
        StartupStatus::Failed {
            code: error.code.to_owned(),
        },
    );
    // Spec 007 FR-021: the fixed failure code is reported, never the cause text or the paths. It is only
    // queued here; the exit handler in `run()` sends it after the dialog closes (`show_startup_error`
    // ends with `app.exit(1)`), so an offline machine never waits before seeing the dialog (FR-024).
    crate::reporting::capture_code(error.code);
    if error.log_path.is_none() {
        let database_dir = error
            .database_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| app.path().config_dir().ok());
        let app_log_dir = app.path().app_log_dir().ok();
        if let Some(database_dir) = database_dir {
            let entry = format!(
                "{} [{}] database={:?} journal_mode={}: {}",
                crate::time::to_bridge(chrono::Utc::now()),
                error.code,
                error.database_path,
                error.journal_mode.as_deref().unwrap_or("unavailable"),
                error.cause
            );
            error.log_path = report::write_log(&database_dir, app_log_dir.as_deref(), &entry);
        }
    }
    // On a phone the open window shows the failure (spec 009, research R2); Windows keeps its dialog.
    #[cfg(desktop)]
    report::show_startup_error(app, error.code, error.log_path.as_deref());
}

/// Configures the shared runtime log fallback order during startup.
pub fn configure_runtime_logging(app: &tauri::AppHandle, database_path: &std::path::Path) -> bool {
    let database_dir = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let app_log_dir = app.path().app_log_dir().ok();
    report::set_runtime_log_dirs(database_dir, app_log_dir)
}

#[cfg(all(test, unix))]
mod database_existence_tests {
    use std::os::unix::fs::symlink;

    use super::try_database_exists;

    #[test]
    fn database_freshness_check_preserves_existence_lookup_errors() {
        let root = std::env::temp_dir().join(format!(
            "inventory-db-exists-loop-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("create test root");
        let loop_path = root.join("loop.db");
        symlink(&loop_path, &loop_path).expect("create symlink loop");

        assert!(try_database_exists(&loop_path).is_err());
        let error = super::run_database(&loop_path, false)
            .err()
            .expect("freshness lookup error must fail startup");
        assert_eq!(error.code, "DB_OPEN_FAILED");

        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod leftover_tests {
    use super::remove_leftover_parts;

    #[test]
    fn startup_removes_only_unfinished_restore_and_safety_copy_parts() {
        // data-model.md Safety copy, "Leftovers": `*.part` files of a stopped restore go at the next start.
        let root = std::env::temp_dir().join(format!("inventory-parts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("create test root");
        for name in [
            "restore-1234.db.part",
            "safety-copy.db.part",
            "safety-copy.json.part",
            "app.db",
            "safety-copy.db",
            "safety-copy.json",
            "notes.part",
        ] {
            std::fs::write(root.join(name), b"x").expect("write file");
        }

        let removed = remove_leftover_parts(&root).expect("cleanup");

        assert_eq!(removed, 3);
        for kept in ["app.db", "safety-copy.db", "safety-copy.json", "notes.part"] {
            assert!(root.join(kept).exists(), "{kept} must stay");
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
