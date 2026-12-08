use std::path::PathBuf;

#[cfg(not(debug_assertions))]
use tauri::Manager;

use super::StartupError;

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
        let directory = production_database_dir(&config_dir);
        eprintln!("using application database folder: {}", directory.display());
        let app_log_dir = app.path().app_log_dir().ok();
        let entry = format!(
            "{} [INFO] database folder selected: {}",
            crate::time::to_bridge(chrono::Utc::now()),
            directory.display()
        );
        let _ = super::report::write_log(&directory, app_log_dir.as_deref(), &entry);
        Ok(directory.join("app.db"))
    }
}

#[cfg(any(not(debug_assertions), test))]
fn production_database_dir(config_dir: &std::path::Path) -> PathBuf {
    ["Inventory Management", "inventory-management"]
        .into_iter()
        .map(|name| config_dir.join(name))
        .find(|directory| directory.join("app.db").is_file())
        .unwrap_or_else(|| config_dir.join("Inventory Management"))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::production_database_dir;

    fn root() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "inventory-path-probe-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("create test root");
        path
    }

    #[test]
    fn prefers_inventory_management_when_both_database_folders_exist() {
        let root = root();
        fs::create_dir_all(root.join("Inventory Management")).expect("create preferred folder");
        fs::create_dir_all(root.join("inventory-management")).expect("create fallback folder");
        fs::write(root.join("Inventory Management/app.db"), []).expect("preferred database");
        fs::write(root.join("inventory-management/app.db"), []).expect("fallback database");

        assert_eq!(
            production_database_dir(&root),
            root.join("Inventory Management")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn uses_lowercase_folder_when_only_it_contains_the_database() {
        let root = root();
        fs::create_dir_all(root.join("inventory-management")).expect("create fallback folder");
        fs::write(root.join("inventory-management/app.db"), []).expect("fallback database");

        assert_eq!(
            production_database_dir(&root),
            root.join("inventory-management")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn defaults_to_inventory_management_when_neither_database_exists() {
        let root = root();
        assert_eq!(
            production_database_dir(&root),
            root.join("Inventory Management")
        );
        let _ = fs::remove_dir_all(root);
    }
}
