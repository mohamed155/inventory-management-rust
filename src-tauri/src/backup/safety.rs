use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use chrono::{SecondsFormat, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use specta::Type;

use super::export::counts;
use crate::error::{AppError, ErrorCode};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SafetyCopyInfo {
    pub created_at: String,
    pub app_version: String,
    #[specta(type = std::collections::BTreeMap<String, specta_typescript::Number>)]
    pub counts: std::collections::BTreeMap<String, i64>,
}

fn db_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("safety-copy.db")
}

fn info_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("safety-copy.json")
}

fn part_path(data_dir: &Path, name: &str) -> std::path::PathBuf {
    data_dir.join(name)
}

pub(crate) fn has_data(connection: &Connection) -> Result<bool, AppError> {
    let row_counts = counts(connection)?;
    if !row_counts.values().any(|count| *count > 0) {
        return Ok(false);
    }
    // The multi-inventory migration inserts this sentinel on a fresh install.
    // It is structural state, not user data, and must not create a safety copy.
    let only_default_inventory = row_counts.get("Inventory") == Some(&1)
        && row_counts
            .iter()
            .all(|(table, count)| table == "Inventory" || *count == 0)
        && connection.query_row(
            "SELECT count(*) FROM Inventory WHERE id != 'default'",
            [],
            |row| row.get::<_, i64>(0),
        )? == 0;
    Ok(!only_default_inventory)
}

/// Replaces the one saved safety copy with a consistent snapshot of the live database.
pub(crate) fn create_safety_copy(
    connection: &Connection,
    data_dir: &Path,
    app_version: &str,
) -> Result<SafetyCopyInfo, AppError> {
    fs::create_dir_all(data_dir).map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
    let counts = counts(connection)?;
    let created_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let info = SafetyCopyInfo {
        created_at,
        app_version: app_version.to_owned(),
        counts,
    };
    let db_part = part_path(data_dir, "safety-copy.db.part");
    let info_part = part_path(data_dir, "safety-copy.json.part");
    let _ = fs::remove_file(&db_part);
    let _ = fs::remove_file(&info_part);
    let result = (|| {
        connection
            .execute("VACUUM INTO ?1", [db_part.to_string_lossy().as_ref()])
            .map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
        File::open(&db_part)
            .and_then(|file| file.sync_all())
            .map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
        let info_json =
            serde_json::to_vec(&info).map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
        let mut info_file =
            File::create(&info_part).map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
        info_file
            .write_all(&info_json)
            .and_then(|()| info_file.sync_all())
            .map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
        fs::rename(&db_part, db_path(data_dir))
            .map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
        fs::rename(&info_part, info_path(data_dir))
            .map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
        Ok(info)
    })();
    if result.is_err() {
        let _ = fs::remove_file(db_part);
        let _ = fs::remove_file(info_part);
    }
    result
}

pub fn get_safety_copy(data_dir: &Path) -> Result<Option<SafetyCopyInfo>, AppError> {
    let path = info_path(data_dir);
    if !path.is_file() || !db_path(data_dir).is_file() {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|_| AppError::new(ErrorCode::RestoreFailed))?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| AppError::new(ErrorCode::RestoreFailed))
}

pub fn delete_safety_copy(data_dir: &Path) -> Result<(), AppError> {
    for path in [db_path(data_dir), info_path(data_dir)] {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(AppError::new(ErrorCode::RestoreFailed)),
        }
    }
    Ok(())
}

pub fn restore_safety_copy(
    db: &crate::db::Db,
    data_dir: &Path,
    admin: &super::auth::AdminCredentials,
) -> Result<super::restore::RestoreOutcome, AppError> {
    super::restore::restore_safety_database(db, data_dir, admin)
}
