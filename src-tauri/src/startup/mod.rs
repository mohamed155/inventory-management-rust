pub mod migrate;
pub mod report;

/// Configures the shared runtime log fallback order during startup.
pub fn configure_runtime_logging(app: &tauri::AppHandle, database_path: &std::path::Path) -> bool {
    use tauri::Manager;

    let database_dir = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let app_log_dir = app.path().app_log_dir().ok();
    report::set_runtime_log_dirs(database_dir, app_log_dir)
}
