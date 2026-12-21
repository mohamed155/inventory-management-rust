use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::error::AppError;
use crate::time::to_bridge;

const LOG_NAME: &str = "inventory-management.log";
const MAX_LOG_BYTES: u64 = 1_048_576;

#[derive(Clone, Debug)]
struct RuntimeLogDirs {
    database: PathBuf,
    app_log: Option<PathBuf>,
}

static RUNTIME_LOG_DIRS: OnceLock<RuntimeLogDirs> = OnceLock::new();

/// Configures the runtime log fallback order once startup knows both locations.
pub fn set_runtime_log_dirs(database_dir: PathBuf, app_log_dir: Option<PathBuf>) -> bool {
    RUNTIME_LOG_DIRS
        .set(RuntimeLogDirs {
            database: database_dir,
            app_log: app_log_dir,
        })
        .is_ok()
}

/// Appends a technical error to the configured log locations.
pub fn write_log(database_dir: &Path, app_log_dir: Option<&Path>, entry: &str) -> Option<PathBuf> {
    let mut locations = vec![database_dir.to_path_buf()];
    if let Some(path) = app_log_dir {
        locations.push(path.to_path_buf());
    }
    locations.push(std::env::temp_dir());
    write_log_in_locations(&locations, entry)
}

fn write_log_in_locations(locations: &[PathBuf], entry: &str) -> Option<PathBuf> {
    locations
        .iter()
        .find_map(|directory| write_log_in_directory(directory, entry).ok())
}

fn write_log_in_directory(directory: &Path, entry: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(directory)?;
    let path = directory.join(LOG_NAME);
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > MAX_LOG_BYTES) {
        let previous = directory.join("inventory-management.log.1");
        if previous.exists() {
            fs::remove_file(&previous)?;
        }
        fs::rename(&path, previous)?;
    }

    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    writeln!(file, "{}", entry)?;
    Ok(path)
}

/// Writes one information line to the runtime log (spec 010, research R9: the startup check's duration).
pub fn log_info(command: &str, message: &str) {
    let entry = format!("{} [{}]: {}", timestamp(), command, message);
    let _ = write_log_in_locations(&runtime_log_locations(), &entry);
}

/// Logs a backend failure without accepting or recording command arguments.
pub fn log_runtime_error(command: &str, error: &AppError) {
    let detail = error
        .internal_detail()
        .unwrap_or("No internal detail available");
    let entry = format!("{} [{}]: {}", timestamp(), command, detail);
    let _ = write_log_in_locations(&runtime_log_locations(), &entry);
}

fn runtime_log_locations() -> Vec<PathBuf> {
    let mut locations = RUNTIME_LOG_DIRS.get().map_or_else(Vec::new, |dirs| {
        let mut paths = vec![dirs.database.clone()];
        if let Some(path) = &dirs.app_log {
            paths.push(path.clone());
        }
        paths
    });
    locations.push(std::env::temp_dir());
    locations
}

/// Shows the bilingual startup error and exits after the user dismisses it.
pub fn show_startup_error(app: &AppHandle, code: &str, log_path: Option<&Path>) {
    if let Some(splash) = app.get_webview_window("splash") {
        let _ = splash.hide();
    }

    let (english, arabic) = startup_error_text(code);
    let log_line = log_path.map_or_else(
        || "Log could not be written".to_owned(),
        |path| format!("Log: {}", path.display()),
    );
    let body = format!("{english}\n\n{arabic}\n\nCode: {code}\n{log_line}");

    app.dialog()
        .message(body)
        .title("Startup Error")
        .kind(MessageDialogKind::Error)
        .blocking_show();
    app.exit(1);
}

fn startup_error_text(code: &str) -> (&'static str, &'static str) {
    match code {
        "DB_BUSY" => (
            "The database is being used by another program. Close it and try again. Your data has not been changed.",
            "قاعدة البيانات مستخدمة من برنامج آخر. أغلقه وحاول مرة أخرى. لم يتم تغيير بياناتك.",
        ),
        "DB_BACKUP_FAILED" => (
            "The app could not make a backup of your database, so it did not continue. Check free disk space. Your data has not been changed.",
            "تعذر على التطبيق إنشاء نسخة احتياطية من قاعدة البيانات، لذلك لم يكمل. تحقق من المساحة المتاحة. لم يتم تغيير بياناتك.",
        ),
        "DB_MIGRATION_FAILED" => (
            "The app could not update its database. Your data has not been changed.",
            "تعذر على التطبيق تحديث قاعدة البيانات. لم يتم تغيير بياناتك.",
        ),
        _ => (
            "The app could not open its database. Your data has not been changed.",
            "تعذر على التطبيق فتح قاعدة البيانات. لم يتم تغيير بياناتك.",
        ),
    }
}

fn timestamp() -> String {
    to_bridge(chrono::Utc::now())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::{
        log_runtime_error, set_runtime_log_dirs, timestamp, write_log_in_locations, LOG_NAME,
        MAX_LOG_BYTES,
    };
    use crate::error::{AppError, ErrorCode};

    fn test_directory(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "inventory-management-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn log_writer_uses_the_first_writable_location() {
        let root = test_directory("fallback");
        let blocker = root.join("not-a-directory");
        fs::create_dir_all(&root).ok();
        fs::write(&blocker, "blocker").ok();
        let fallback = root.join("fallback");

        let actual = write_log_in_locations(&[blocker.join("child"), fallback.clone()], "entry");
        assert_eq!(actual, Some(fallback.join(LOG_NAME)));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn log_writer_rotates_files_larger_than_one_megabyte() {
        let root = test_directory("rotation");
        fs::create_dir_all(&root).ok();
        fs::write(root.join(LOG_NAME), vec![b'x'; MAX_LOG_BYTES as usize + 1]).ok();

        let actual = write_log_in_locations(std::slice::from_ref(&root), "next");
        assert_eq!(actual, Some(root.join(LOG_NAME)));
        assert_eq!(
            fs::metadata(root.join("inventory-management.log.1"))
                .map(|metadata| metadata.len())
                .ok(),
            Some(MAX_LOG_BYTES + 1)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn runtime_errors_try_database_directory_before_app_log_directory() {
        let root = test_directory("runtime-order");
        let database_dir = root.join("database");
        let app_log_dir = root.join("application");
        assert!(set_runtime_log_dirs(
            database_dir.clone(),
            Some(app_log_dir.clone())
        ));

        log_runtime_error(
            "example_command",
            &AppError::with_detail(ErrorCode::Database, "private detail"),
        );

        let database_log = fs::read_to_string(database_dir.join(LOG_NAME));
        assert!(database_log.is_ok());
        assert!(!app_log_dir.join(LOG_NAME).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn log_timestamp_is_iso_8601() {
        assert!(chrono::DateTime::parse_from_rfc3339(&timestamp()).is_ok());
    }
}
