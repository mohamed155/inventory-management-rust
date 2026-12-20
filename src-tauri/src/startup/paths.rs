use std::path::{Path, PathBuf};

#[cfg(any(not(debug_assertions), mobile))]
use tauri::Manager;

use super::StartupError;

/// Spec 009 research R3: on a phone the database always lives in the private app data folder, in debug
/// and release builds alike, so a phone build never looks for the host's `dev.db`.
pub fn mobile_database_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("app.db")
}

#[cfg(mobile)]
pub fn resolve_database_path(app: &tauri::AppHandle) -> Result<PathBuf, StartupError> {
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|error| StartupError::new("DB_OPEN_FAILED", error.to_string(), None))?;
    std::fs::create_dir_all(&directory)
        .map_err(|error| StartupError::new("DB_OPEN_FAILED", error.to_string(), None))?;
    Ok(mobile_database_path(&directory))
}

#[cfg(desktop)]
pub fn resolve_database_path(app: &tauri::AppHandle) -> Result<PathBuf, StartupError> {
    #[cfg(feature = "verify-db")]
    if let Some(path) = std::env::var_os("INVENTORY_DB_PATH") {
        return Ok(PathBuf::from(path));
    }

    #[cfg(debug_assertions)]
    {
        let _ = app;
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dev.db"))
    }

    #[cfg(not(debug_assertions))]
    {
        let config_dir = app
            .path()
            .config_dir()
            .map_err(|error| StartupError::new("DB_OPEN_FAILED", error.to_string(), None))?;
        let (directory, reason) = choose_database_dir(&config_dir);
        eprintln!(
            "using application database folder: {} ({})",
            directory.display(),
            reason.as_str()
        );
        let app_log_dir = app.path().app_log_dir().ok();
        let entry = format!(
            "{} [INFO] database folder selected: {} ({})",
            crate::time::to_bridge(chrono::Utc::now()),
            directory.display(),
            reason.as_str()
        );
        let _ = super::report::write_log(&directory, app_log_dir.as_deref(), &entry);
        Ok(directory.join("app.db"))
    }
}

/// Why a database folder was chosen (logged, so a wrong guess can be diagnosed).
#[cfg(any(not(debug_assertions), test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FolderReason {
    /// The new app already adopted the database there (spec 1's marker).
    Adopted,
    /// The bridge release wrote its preferences file there, so the current app really uses it.
    PreferencesFile,
    /// Only this folder holds `app.db`.
    ExistingDatabase,
    /// Both folders hold `app.db` and nothing else tells them apart.
    BothHoldDatabase,
    /// No database yet: a fresh install.
    Fresh,
}

#[cfg(not(debug_assertions))]
impl FolderReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Adopted => "adoption marker",
            Self::PreferencesFile => "preferences file",
            Self::ExistingDatabase => "existing database",
            Self::BothHoldDatabase => "both folders hold a database; chose inventory-management",
            Self::Fresh => "fresh install",
        }
    }
}

/// Spec 007, research R9. The current app's data folder is expected to be `inventory-management`, which
/// must be confirmed on a real 2.2.1 install before release (quickstart section 1, step 4).
// TODO(FR-011): confirm the folder on a real 2.2.1 install, then remove this note.
///
/// Order: the folder with `app.db.adopted`, then the one with `preferences-export.json`, then whichever
/// holds `app.db` (`inventory-management` first), and `inventory-management` for a fresh install.
#[cfg(any(not(debug_assertions), test))]
fn choose_database_dir(config_dir: &std::path::Path) -> (PathBuf, FolderReason) {
    let folders =
        ["inventory-management", "Inventory Management"].map(|name| config_dir.join(name));
    let holding = |file: &str| {
        folders
            .iter()
            .find(|folder| folder.join(file).is_file())
            .cloned()
    };

    if let Some(folder) = holding("app.db.adopted") {
        return (folder, FolderReason::Adopted);
    }
    if let Some(folder) = holding("preferences-export.json") {
        return (folder, FolderReason::PreferencesFile);
    }
    let with_database: Vec<&PathBuf> = folders
        .iter()
        .filter(|folder| folder.join("app.db").is_file())
        .collect();
    match with_database.as_slice() {
        [] => (folders[0].clone(), FolderReason::Fresh),
        [only] => ((*only).clone(), FolderReason::ExistingDatabase),
        [first, ..] => ((*first).clone(), FolderReason::BothHoldDatabase),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{choose_database_dir, FolderReason};

    fn root() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "inventory-path-probe-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("create test root");
        path
    }

    fn touch(root: &Path, folder: &str, file: &str) {
        fs::create_dir_all(root.join(folder)).expect("create folder");
        fs::write(root.join(folder).join(file), []).expect("create file");
    }

    #[test]
    fn the_folder_with_the_adoption_marker_wins() {
        let root = root();
        touch(&root, "Inventory Management", "app.db.adopted");
        touch(&root, "inventory-management", "app.db");

        assert_eq!(
            choose_database_dir(&root),
            (root.join("Inventory Management"), FolderReason::Adopted)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_adoption_marker_beats_a_preferences_file_elsewhere() {
        let root = root();
        touch(&root, "inventory-management", "preferences-export.json");
        touch(&root, "Inventory Management", "app.db.adopted");

        assert_eq!(
            choose_database_dir(&root),
            (root.join("Inventory Management"), FolderReason::Adopted)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_folder_with_the_preferences_file_wins_without_a_marker() {
        let root = root();
        touch(&root, "Inventory Management", "preferences-export.json");
        touch(&root, "Inventory Management", "app.db");
        touch(&root, "inventory-management", "app.db");

        assert_eq!(
            choose_database_dir(&root),
            (
                root.join("Inventory Management"),
                FolderReason::PreferencesFile
            )
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn uses_the_only_folder_that_holds_the_database() {
        let root = root();
        touch(&root, "Inventory Management", "app.db");
        assert_eq!(
            choose_database_dir(&root),
            (
                root.join("Inventory Management"),
                FolderReason::ExistingDatabase
            )
        );
        let _ = fs::remove_dir_all(&root);

        let root = self::root();
        touch(&root, "inventory-management", "app.db");
        assert_eq!(
            choose_database_dir(&root),
            (
                root.join("inventory-management"),
                FolderReason::ExistingDatabase
            )
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn chooses_inventory_management_and_says_so_when_both_hold_a_database() {
        let root = root();
        touch(&root, "Inventory Management", "app.db");
        touch(&root, "inventory-management", "app.db");

        assert_eq!(
            choose_database_dir(&root),
            (
                root.join("inventory-management"),
                FolderReason::BothHoldDatabase
            )
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_fresh_install_uses_inventory_management() {
        let root = root();
        assert_eq!(
            choose_database_dir(&root),
            (root.join("inventory-management"), FolderReason::Fresh)
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn mobile_database_lives_in_the_private_app_data_folder() {
        // Spec 009 research R3: no `../dev.db`, no `INVENTORY_DB_PATH`, only the app data folder.
        let dir = Path::new("/data/data/com.example/files");
        assert_eq!(super::mobile_database_path(dir), dir.join("app.db"));
    }
}
