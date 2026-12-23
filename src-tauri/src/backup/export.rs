use std::fs::{self, File};
use std::path::{Path, PathBuf};

use chrono::{SecondsFormat, Utc};
use rusqlite::Connection;

use super::format::{self, BackupManifest, KdfParams};
use crate::error::{AppError, ErrorCode};

fn table_names(connection: &Connection) -> Result<Vec<String>, AppError> {
    let mut statement = connection.prepare(
        // `_safety_copy_info` holds a safety copy's metadata; it is not data.
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT IN ('_applied_migrations', '_safety_copy_info') ORDER BY name",
    )?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Local-only tables (spec 011, data-model.md "New tables: local only"): not backup data, so they are
/// left out of the counts that backups, safety copies and restores compare (research R11).
pub(crate) const LOCAL_ONLY_TABLES: [&str; 5] = [
    "DeviceSelf",
    "SyncState",
    "PendingOp",
    "ConflictNote",
    "SyncDiagnostic",
];

pub fn counts(
    connection: &Connection,
) -> Result<std::collections::BTreeMap<String, i64>, AppError> {
    let mut counts = std::collections::BTreeMap::new();
    for table in table_names(connection)? {
        if LOCAL_ONLY_TABLES.contains(&table.as_str()) {
            continue;
        }
        let escaped = table.replace('"', "\"\"");
        let sql = format!("SELECT count(*) FROM \"{escaped}\"");
        let count = connection.query_row(&sql, [], |row| row.get::<_, i64>(0))?;
        counts.insert(table, count);
    }
    Ok(counts)
}

pub(crate) fn migration_names(connection: &Connection) -> Result<Vec<String>, AppError> {
    let exists: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_applied_migrations')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(Vec::new());
    }
    let mut statement =
        connection.prepare("SELECT name FROM _applied_migrations ORDER BY rowid")?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn temp_sibling(path: &Path, suffix: &str) -> Result<PathBuf, AppError> {
    let parent = path
        .parent()
        .ok_or_else(|| AppError::new(ErrorCode::BackupWriteFailed))?;
    Ok(parent.join(format!("backup-{}-{suffix}.part", uuid::Uuid::new_v4())))
}

/// Takes the device's identity out of the snapshot (research R11) and describes what is left in it.
fn prepare_snapshot(path: &Path, app_version: &str) -> Result<BackupManifest, AppError> {
    let snapshot = Connection::open(path)?;
    let has_identity_table: bool = snapshot.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'DeviceSelf')",
        [],
        |row| row.get(0),
    )?;
    if has_identity_table {
        snapshot.execute("DELETE FROM DeviceSelf", [])?;
    }
    let manifest = BackupManifest {
        format_version: format::FORMAT_VERSION,
        app_version: app_version.to_owned(),
        migrations: migration_names(&snapshot)?,
        created_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        counts: counts(&snapshot)?,
    };
    snapshot
        .close()
        .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
    Ok(manifest)
}

/// Writes a consistent encrypted backup of the supplied live connection.
pub fn export_to(
    connection: &Connection,
    out_path: &Path,
    backup_password: &str,
    app_version: &str,
) -> Result<(), AppError> {
    export_to_with_kdf(
        connection,
        out_path,
        backup_password,
        app_version,
        KdfParams::production(),
    )
}

/// Internal variant used by integration tests to keep Argon2 inexpensive.
pub fn export_to_with_kdf(
    connection: &Connection,
    out_path: &Path,
    backup_password: &str,
    app_version: &str,
    kdf: KdfParams,
) -> Result<(), AppError> {
    format::validate_password(backup_password)?;
    let snapshot_path = temp_sibling(out_path, "snapshot")?;
    let result = (|| {
        connection.execute("VACUUM INTO ?1", [snapshot_path.to_string_lossy().as_ref()])?;
        let manifest = prepare_snapshot(&snapshot_path, app_version)?;
        let snapshot =
            File::open(&snapshot_path).map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
        let output =
            File::create(out_path).map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
        format::encrypt_backup(snapshot, output, &manifest, backup_password, kdf)
    })();
    let _ = fs::remove_file(snapshot_path);
    if result.is_err() {
        let _ = fs::remove_file(out_path);
    }
    result
}
