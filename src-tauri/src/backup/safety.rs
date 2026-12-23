//! The safety copy (FR-037): exactly one copy, `safety-copy.db`, kept in private app storage.
//!
//! The copy and its metadata (`createdAt`, `appVersion`, `counts`) are one file. The metadata is a table
//! inside the copy, so a publication replaces both with a single rename, and no reader can see one
//! without the other. Restores drop that table from their private copy before the swap (see
//! `strip_metadata`), so it never reaches the live database.
//!
//! The committed layout before that (`safety-copy.db` beside `safety-copy.json`) is still read. The first
//! access that finds it moves its metadata into the copy file, then removes the JSON file. No other layout is
//! read or removed.
//!
//! Durability, and what cannot be verified here:
//! - Unix: the publication is durable once the directory has been synced after the rename. A crash before
//!   that leaves the previous copy in place. The directory sync is an fsync of the directory.
//! - Windows: a rename over an existing file (`MoveFileExW` with replace) always leaves the name naming one
//!   complete file, and the file is never changed in place. std offers no write-through rename, and the
//!   write-through flags need FFI and `unsafe`, which `lib.rs` forbids and Constitution V allows only with a
//!   spec justification. After a power loss the previous complete copy can therefore reappear. Directories
//!   cannot be flushed there, so `sync_directory` does nothing. None of this has been run on Windows; the
//!   CI job runs the tests but not a power cut.

use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OpenFlags};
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

/// The one safety copy.
const COPY_FILE: &str = "safety-copy.db";
const COPY_PART: &str = "safety-copy.db.part";
/// The metadata table inside the copy. `export::counts` skips it.
const METADATA_TABLE: &str = "_safety_copy_info";
const METADATA_KEY: &str = "info";
/// The metadata of the committed layout, which kept it beside the copy file in a JSON file.
const LEGACY_INFO_FILE: &str = "safety-copy.json";

static STORE: Mutex<()> = Mutex::new(());

fn store() -> MutexGuard<'static, ()> {
    STORE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn failed<E>(_: E) -> AppError {
    AppError::new(ErrorCode::RestoreFailed)
}

fn stop_at(stop_after: Option<u8>, step: u8) -> Result<(), AppError> {
    if stop_after == Some(step) {
        Err(failed(()))
    } else {
        Ok(())
    }
}

/// Makes directory entries (creations, renames and removals) in `data_dir` durable. On Unix this is an
/// fsync of the directory. Windows cannot open a directory as a file, so there the call does nothing; see
/// the module documentation.
pub(crate) fn sync_directory(data_dir: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        std::fs::File::open(data_dir)
            .and_then(|directory| directory.sync_all())
            .map_err(failed)
    }
    #[cfg(not(unix))]
    {
        let _ = data_dir;
        Ok(())
    }
}

/// Flushes a file's contents to disk. `sync_all` needs a handle with write access on Windows
/// (`FlushFileBuffers`), so the file is opened for writing even though its data is not changed.
pub(crate) fn sync_file(path: &Path) -> Result<(), AppError> {
    OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.sync_all())
        .map_err(failed)
}

/// The business tables (data-model.md, research R1). Only their rows are data. The sync tables, such as
/// `Device` and `SyncDataset`, are structural state and never make a database count as having data.
const BUSINESS_TABLES: [&str; 12] = [
    "User",
    "Inventory",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Purchase",
    "PurchaseItem",
    "Sale",
    "SaleItem",
    "StockMovement",
    "Payment",
];

/// The rows of a business table. A table that an older backup does not have holds no rows.
fn row_count(connection: &Connection, table: &str) -> Result<i64, AppError> {
    let exists: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(0);
    }
    Ok(
        connection.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
            row.get::<_, i64>(0)
        })?,
    )
}

pub(crate) fn has_data(connection: &Connection) -> Result<bool, AppError> {
    let mut business_rows = 0;
    for table in BUSINESS_TABLES {
        business_rows += row_count(connection, table)?;
    }
    if business_rows == 0 {
        return Ok(false);
    }
    // The multi-inventory migration inserts this sentinel on a fresh install.
    // It is structural state, not user data, and must not create a safety copy.
    let only_default_inventory = business_rows == 1
        && row_count(connection, "Inventory")? == 1
        && connection.query_row(
            "SELECT count(*) FROM Inventory WHERE id != 'default'",
            [],
            |row| row.get::<_, i64>(0),
        )? == 0;
    Ok(!only_default_inventory)
}

/// Publishes the safety copy of the live database, replacing the previous one. See `publish`.
pub fn create_safety_copy(
    connection: &Connection,
    data_dir: &Path,
    app_version: &str,
) -> Result<SafetyCopyInfo, AppError> {
    publish(connection, data_dir, app_version, None)
}

/// Test hook: stops the publication after `step` without the usual cleanup, as a crash would.
/// Steps: 1 = data written to the part file, 2 = metadata written and synced in the part file,
/// 3 = renamed over the copy (committed; the directory sync and cleanup did not run).
#[cfg(feature = "fault-injection")]
pub fn create_safety_copy_stopped_after(
    connection: &Connection,
    data_dir: &Path,
    app_version: &str,
    step: u8,
) -> Result<SafetyCopyInfo, AppError> {
    publish(connection, data_dir, app_version, Some(step))
}

/// Publishes the safety copy:
///
/// 1. `VACUUM INTO` the part file.
/// 2. Write the metadata table into the part file, check that its counts equal the live counts, switch the
///    part file to the rollback journal, and sync it.
/// 3. Rename the part file over `safety-copy.db`. This is the commit point. A stop before it leaves the
///    previous copy as it was.
/// 4. Sync the directory (Unix), then remove the committed layout's JSON file. Failures in step 4 are
///    ignored: the new copy is already committed, and that file is never read once the copy file has its
///    metadata.
///
/// A real failure before the commit removes the part file. The previous copy is never touched.
fn publish(
    connection: &Connection,
    data_dir: &Path,
    app_version: &str,
    stop_after: Option<u8>,
) -> Result<SafetyCopyInfo, AppError> {
    let _store = store();
    fs::create_dir_all(data_dir).map_err(failed)?;
    let info = SafetyCopyInfo {
        created_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        app_version: app_version.to_owned(),
        counts: counts(connection)?,
    };
    let part = data_dir.join(COPY_PART);
    let _ = fs::remove_file(&part);
    let mut committed = false;
    let result = write_copy(connection, data_dir, &info, stop_after, &mut committed);
    if result.is_err() && !committed && stop_after.is_none() {
        let _ = fs::remove_file(&part);
    }
    result.map(|()| info)
}

fn write_copy(
    connection: &Connection,
    data_dir: &Path,
    info: &SafetyCopyInfo,
    stop_after: Option<u8>,
    committed: &mut bool,
) -> Result<(), AppError> {
    let part = data_dir.join(COPY_PART);
    connection
        .execute("VACUUM INTO ?1", [part.to_string_lossy().as_ref()])
        .map_err(failed)?;
    stop_at(stop_after, 1)?;

    write_metadata(&part, info)?;
    sync_file(&part)?;
    stop_at(stop_after, 2)?;

    fs::rename(&part, data_dir.join(COPY_FILE)).map_err(failed)?;
    *committed = true;
    sync_directory(data_dir)?;
    stop_at(stop_after, 3)?;

    remove_leftovers(data_dir);
    Ok(())
}

/// Writes the metadata into the part file and checks that the copy holds the counts it describes.
fn write_metadata(part: &Path, info: &SafetyCopyInfo) -> Result<(), AppError> {
    let copy = Connection::open(part).map_err(failed)?;
    copy.execute_batch(&format!(
        "CREATE TABLE {METADATA_TABLE} (key TEXT PRIMARY KEY, value TEXT NOT NULL)"
    ))
    .map_err(failed)?;
    let value = serde_json::to_string(info).map_err(failed)?;
    copy.execute(
        &format!("INSERT INTO {METADATA_TABLE} (key, value) VALUES (?1, ?2)"),
        rusqlite::params![METADATA_KEY, value],
    )
    .map_err(failed)?;
    // A file in WAL mode would keep its pending pages in a sidecar, which is not part of the copy.
    copy.pragma_update(None, "journal_mode", "DELETE")
        .map_err(failed)?;
    if counts(&copy)? != info.counts {
        return Err(failed(()));
    }
    copy.close().map_err(|(_, error)| failed(error))
}

/// Removes the committed layout's JSON file, which a publication supersedes. Errors are ignored: once the copy
/// file holds its metadata, that file is never read.
fn remove_leftovers(data_dir: &Path) {
    let _ = remove_if_present(&data_dir.join(LEGACY_INFO_FILE));
}

/// The metadata stored inside the copy file, or `None` when the file has no metadata table.
fn read_metadata(copy: &Path) -> Result<Option<SafetyCopyInfo>, AppError> {
    let connection =
        Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(failed)?;
    let present: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [METADATA_TABLE],
            |row| row.get(0),
        )
        .map_err(failed)?;
    if !present {
        return Ok(None);
    }
    let value: String = connection
        .query_row(
            &format!("SELECT value FROM {METADATA_TABLE} WHERE key = ?1"),
            [METADATA_KEY],
            |row| row.get(0),
        )
        .map_err(failed)?;
    serde_json::from_str(&value).map(Some).map_err(failed)
}

/// The metadata of the committed layout. `None` when its JSON file is absent; a file that cannot be read or
/// parsed is an error.
fn legacy_info(data_dir: &Path) -> Result<Option<SafetyCopyInfo>, AppError> {
    match fs::read(data_dir.join(LEGACY_INFO_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(failed),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(failed(())),
    }
}

/// The copy to serve: its data file and its metadata. A copy file with metadata is served as it is. A copy file
/// without metadata is served only together with the committed JSON file; without that pair, nothing is
/// advertised.
struct Served {
    path: PathBuf,
    info: SafetyCopyInfo,
}

fn served(data_dir: &Path) -> Result<Option<Served>, AppError> {
    let copy = data_dir.join(COPY_FILE);
    if !copy.is_file() {
        return Ok(None);
    }
    let info = match read_metadata(&copy)? {
        Some(info) => info,
        None => match legacy_info(data_dir)? {
            Some(info) => info,
            None => return Ok(None),
        },
    };
    Ok(Some(Served { path: copy, info }))
}

/// Brings the committed pair into the single-file layout, on the first access that finds it. A copy file that
/// already has metadata only loses a JSON file beside it, which is stale.
fn settle(data_dir: &Path) -> Result<(), AppError> {
    let copy = data_dir.join(COPY_FILE);
    if !copy.is_file() {
        return Ok(());
    }
    if read_metadata(&copy)?.is_some() {
        let _ = remove_if_present(&data_dir.join(LEGACY_INFO_FILE));
        return Ok(());
    }
    match legacy_info(data_dir)? {
        Some(info) => migrate(data_dir, &info),
        None => Ok(()),
    }
}

/// Copies the committed data file into the part file with its metadata, and renames it over the copy file. The
/// JSON file is removed after the rename. A failure before the rename removes the part file, and the pair
/// stays served as it was.
fn migrate(data_dir: &Path, info: &SafetyCopyInfo) -> Result<(), AppError> {
    let part = data_dir.join(COPY_PART);
    let _ = fs::remove_file(&part);
    if let Err(error) = copy_and_commit(data_dir, info, &part) {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    let _ = remove_if_present(&data_dir.join(LEGACY_INFO_FILE));
    Ok(())
}

fn copy_and_commit(data_dir: &Path, info: &SafetyCopyInfo, part: &Path) -> Result<(), AppError> {
    fs::copy(data_dir.join(COPY_FILE), part).map_err(failed)?;
    write_metadata(part, info)?;
    sync_file(part)?;
    fs::rename(part, data_dir.join(COPY_FILE)).map_err(failed)?;
    sync_directory(data_dir)
}

pub fn get_safety_copy(data_dir: &Path) -> Result<Option<SafetyCopyInfo>, AppError> {
    let _store = store();
    // A committed pair that cannot be migrated is still served from where it is.
    let _ = settle(data_dir);
    Ok(served(data_dir)?.map(|served| served.info))
}

/// The database file of the current safety copy.
pub fn safety_copy_database_path(data_dir: &Path) -> Result<PathBuf, AppError> {
    let _store = store();
    let _ = settle(data_dir);
    served(data_dir)?
        .map(|served| served.path)
        .ok_or_else(|| failed(()))
}

/// Copies the current safety copy to `destination`. The copy is taken under the safety-copy lock, and
/// the file is never changed in place, so the copy is always one complete generation. It still carries
/// the metadata table; restores remove it with `strip_metadata`.
pub fn copy_current_database(data_dir: &Path, destination: &Path) -> Result<(), AppError> {
    copy_locked(data_dir, destination, || {})
}

/// Test hook: `between` runs after the copy has checked the copy and before it copies the file.
#[cfg(feature = "fault-injection")]
pub fn copy_current_database_with_hook(
    data_dir: &Path,
    destination: &Path,
    between: impl FnOnce(),
) -> Result<(), AppError> {
    copy_locked(data_dir, destination, between)
}

fn copy_locked(
    data_dir: &Path,
    destination: &Path,
    between: impl FnOnce(),
) -> Result<(), AppError> {
    let _store = store();
    let _ = settle(data_dir);
    let served = served(data_dir)?.ok_or_else(|| failed(()))?;
    between();
    fs::copy(&served.path, destination)
        .map(|_| ())
        .map_err(failed)
}

/// Removes the metadata table from a private copy, so the copy holds only the database. The file is then
/// rebuilt, so the removed table's pages are not left behind.
pub(crate) fn strip_metadata(path: &Path) -> Result<(), AppError> {
    let connection = Connection::open(path).map_err(failed)?;
    connection
        .execute_batch(&format!("DROP TABLE IF EXISTS {METADATA_TABLE}; VACUUM;"))
        .map_err(failed)?;
    connection.close().map_err(|(_, error)| failed(error))
}

/// Deletes the safety copy and the committed layout's JSON file. See `delete_locked` for the order.
pub fn delete_safety_copy(data_dir: &Path) -> Result<(), AppError> {
    delete_locked(data_dir, None)
}

/// Test hook: stops the deletion after `step` without the rest of it, as a crash would.
/// Steps: 1 = the copy file is gone, 2 = the part file is gone, 3 = the JSON file is gone.
#[cfg(feature = "fault-injection")]
pub fn delete_safety_copy_stopped_after(data_dir: &Path, step: u8) -> Result<(), AppError> {
    delete_locked(data_dir, Some(step))
}

/// The copy file goes first. Without it nothing is served, and the JSON file that remains holds no data. The
/// part file and the JSON file follow, and then the directory entry is synced.
fn delete_locked(data_dir: &Path, stop_after: Option<u8>) -> Result<(), AppError> {
    let _store = store();
    remove_if_present(&data_dir.join(COPY_FILE))?;
    stop_at(stop_after, 1)?;
    remove_if_present(&data_dir.join(COPY_PART))?;
    stop_at(stop_after, 2)?;
    remove_if_present(&data_dir.join(LEGACY_INFO_FILE))?;
    stop_at(stop_after, 3)?;
    sync_directory(data_dir)
}

/// Attempts a removal a few times. A file that another program holds open can fail for a moment, and the
/// copy must not stay on disk for that reason. A missing file is already removed.
const REMOVE_ATTEMPTS: u32 = 5;
const REMOVE_DELAY: Duration = Duration::from_millis(100);

fn remove_if_present(path: &Path) -> Result<(), AppError> {
    let mut attempt = 1;
    loop {
        match fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(_) if attempt < REMOVE_ATTEMPTS => {
                attempt += 1;
                thread::sleep(REMOVE_DELAY);
            }
            Err(_) => return Err(failed(())),
        }
    }
}

pub fn restore_safety_copy(
    db: &crate::db::Db,
    data_dir: &Path,
    admin: &super::auth::AdminCredentials,
) -> Result<super::restore::RestoreOutcome, AppError> {
    super::restore::restore_safety_database(db, data_dir, admin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::customers::{self, CustomerInput};
    use crate::db::test_support::migrated_file;
    use crate::sync::actor::Actor;
    use crate::sync::transaction::LoggedTransaction;

    /// A migrated database with the untouched built-in inventory, as a new install has.
    fn fresh() -> (crate::db::test_support::ScratchDir, Connection) {
        let (scratch, path) = migrated_file().unwrap();
        let connection = Connection::open(&path).unwrap();
        (scratch, connection)
    }

    #[test]
    fn a_fresh_database_has_no_data() {
        let (_scratch, connection) = fresh();

        assert!(!has_data(&connection).unwrap());
    }

    #[test]
    fn a_fresh_database_with_device_and_sync_dataset_rows_has_no_data() {
        let (_scratch, connection) = fresh();
        connection
            .execute(
                "INSERT INTO Device (deviceId) VALUES ('00000000-0000-4000-8000-000000000001')",
                [],
            )
            .unwrap();
        connection
            .execute("INSERT INTO SyncDataset (id, datasetId) VALUES (1, '123e4567-e89b-42d3-a456-426614174000')", [])
            .unwrap();

        assert!(!has_data(&connection).unwrap());
    }

    #[test]
    fn a_customer_is_data() {
        let (_scratch, connection) = fresh();
        // No user row: a user would count as data by itself.
        let actor = Actor {
            id: "test-actor".to_owned(),
            user_name: "test".to_owned(),
            is_admin: true,
        };
        let transaction = LoggedTransaction::begin(&connection, &actor).unwrap();
        customers::repo::create_in_transaction(
            &transaction,
            "default",
            &CustomerInput {
                firstname: "Sara".to_owned(),
                lastname: "Hassan".to_owned(),
                phone: None,
                address: None,
            },
        )
        .unwrap();
        transaction.commit().unwrap();

        assert!(has_data(&connection).unwrap());
    }
}
