//! The safety copy (FR-037): exactly one copy, `safety-copy.db`, kept in private app storage.
//!
//! The copy and its metadata (`createdAt`, `appVersion`, `counts`) are one file. The metadata is a table
//! inside the copy, so a publication replaces both with a single rename, and no reader can see one
//! without the other. Restores drop that table from their private copy before the swap (see
//! `strip_metadata`), so it never reaches the live database.
//!
//! Prior layouts are still readable: the metadata file beside the copy (the first layout), and the slot and
//! generation files (the per-generation layout). Their order cannot be proven from timestamps, because the
//! system clock can move backwards. So a timestamp only chooses which copy is served: a prior copy is served
//! over the copy file only when it is strictly later by `createdAt`, and a tie keeps the copy file. Nothing is
//! deleted or overwritten on that basis. A copy file lists, when it is written, the prior records it supersedes;
//! only those are removed. A prior copy is migrated into the copy file only when no copy file exists. A copy
//! file written before the list existed proves nothing, so its prior files stay until the next publication or
//! deletion.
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

use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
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
const SUPERSEDES_KEY: &str = "supersedes";
/// The metadata of copies made before the metadata moved into the copy file.
const LEGACY_INFO_FILE: &str = "safety-copy.json";
/// Files of the unreleased per-generation layout. They are removed by a publication or a deletion.
const SLOT_FILES: [&str; 2] = ["safety-copy-slot-0.json", "safety-copy-slot-1.json"];
const GENERATION_PREFIX: &str = "safety-copy-";

/// Serializes publication, deletion, reads and the restore's copy. A copy is still always one complete
/// file, because a publication never changes a file in place; the lock keeps the metadata read and the
/// file copy in step with each other.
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
        File::open(data_dir)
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
/// 2. Write the metadata table into the part file: the copy's info, and the list of every readable prior record
///    it supersedes. Check that the counts equal the live counts, switch the part file to the rollback journal,
///    and sync it.
/// 3. Rename the part file over `safety-copy.db`. This is the commit point. A stop before it leaves the
///    previous copy as it was.
/// 4. Sync the directory (Unix), then remove the prior layouts' files. Failures in step 4 are ignored: the new
///    copy is already committed, and readers ignore those files.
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
    let supersedes = superseded_by(&prior_records(data_dir).0, None);
    let part = data_dir.join(COPY_PART);
    let _ = fs::remove_file(&part);
    let mut committed = false;
    let result = write_copy(
        connection,
        data_dir,
        &info,
        &supersedes,
        stop_after,
        &mut committed,
    );
    if result.is_err() && !committed && stop_after.is_none() {
        let _ = fs::remove_file(&part);
    }
    result.map(|()| info)
}

fn write_copy(
    connection: &Connection,
    data_dir: &Path,
    info: &SafetyCopyInfo,
    supersedes: &[Superseded],
    stop_after: Option<u8>,
    committed: &mut bool,
) -> Result<(), AppError> {
    let part = data_dir.join(COPY_PART);
    connection
        .execute("VACUUM INTO ?1", [part.to_string_lossy().as_ref()])
        .map_err(failed)?;
    stop_at(stop_after, 1)?;

    write_metadata(&part, info, supersedes)?;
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
fn write_metadata(
    part: &Path,
    info: &SafetyCopyInfo,
    supersedes: &[Superseded],
) -> Result<(), AppError> {
    let copy = Connection::open(part).map_err(failed)?;
    copy.execute_batch(&format!(
        "CREATE TABLE {METADATA_TABLE} (key TEXT PRIMARY KEY, value TEXT NOT NULL)"
    ))
    .map_err(failed)?;
    let rows = [
        (METADATA_KEY, serde_json::to_string(info).map_err(failed)?),
        (
            SUPERSEDES_KEY,
            serde_json::to_string(supersedes).map_err(failed)?,
        ),
    ];
    for (key, value) in rows {
        copy.execute(
            &format!("INSERT INTO {METADATA_TABLE} (key, value) VALUES (?1, ?2)"),
            rusqlite::params![key, value],
        )
        .map_err(failed)?;
    }
    // A file in WAL mode would keep its pending pages in a sidecar, which is not part of the copy.
    copy.pragma_update(None, "journal_mode", "DELETE")
        .map_err(failed)?;
    if counts(&copy)? != info.counts {
        return Err(failed(()));
    }
    copy.close().map_err(|(_, error)| failed(error))
}

/// Removes what the prior layouts left beside the copy: the metadata file, the slot files and the
/// generation files. Only publication and deletion call it, and both supersede every prior file. Errors are
/// ignored: a leftover file cannot be served once the new copy is in place.
fn remove_leftovers(data_dir: &Path) {
    let _ = remove_if_present(&data_dir.join(LEGACY_INFO_FILE));
    for name in SLOT_FILES {
        let _ = remove_if_present(&data_dir.join(name));
    }
    let Ok(entries) = fs::read_dir(data_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(name) = name.to_str() {
            if name.starts_with(GENERATION_PREFIX) && name.ends_with(".db") {
                let _ = remove_if_present(&entry.path());
            }
        }
    }
}

/// The metadata stored inside a copy file.
struct CopyMetadata {
    info: SafetyCopyInfo,
    /// `None` for a copy file written before the list existed. Such a copy proves no prior file is older.
    supersedes: Option<Vec<Superseded>>,
}

/// A prior record that a copy was published or migrated over, so it is provably older than that copy.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Superseded {
    generation: String,
    sequence: u64,
}

/// The metadata stored inside the copy file, or `None` when the file has no metadata table.
fn read_metadata(copy: &Path) -> Result<Option<CopyMetadata>, AppError> {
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
    let info = serde_json::from_str(&value).map_err(failed)?;
    let stored: Option<String> = connection
        .query_row(
            &format!("SELECT value FROM {METADATA_TABLE} WHERE key = ?1"),
            [SUPERSEDES_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(failed)?;
    let supersedes = stored
        .map(|value| serde_json::from_str(&value).map_err(failed))
        .transpose()?;
    Ok(Some(CopyMetadata { info, supersedes }))
}

/// The copy to serve: its data file and its metadata.
struct Served {
    path: PathBuf,
    info: SafetyCopyInfo,
}

/// A record of a prior layout: the file that holds it, the data file it describes, and its order.
struct PriorRecord {
    source: String,
    generation: String,
    sequence: u64,
    info: SafetyCopyInfo,
}

/// The fields that prior layouts stored. The first layout stored the metadata alone, beside
/// `safety-copy.db`, so both `generation` and `sequence` default to that layout's values.
#[derive(Deserialize)]
struct StoredRecord {
    #[serde(default = "copy_file_name")]
    generation: String,
    #[serde(default)]
    sequence: u64,
    #[serde(flatten)]
    info: SafetyCopyInfo,
}

fn copy_file_name() -> String {
    COPY_FILE.to_owned()
}

/// FNV-1a over the record bytes, the checksum the slot records were written with. It detects torn and
/// corrupted writes; it is not a security measure.
fn checksum(payload: &[u8]) -> u64 {
    payload
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

/// A slot holds a 16-digit hex checksum, a newline, then the record as JSON. A torn or corrupt slot is `None`.
fn decode_slot(bytes: &[u8]) -> Option<StoredRecord> {
    let newline = bytes.iter().position(|byte| *byte == b'\n')?;
    let (header, payload) = (&bytes[..newline], &bytes[newline + 1..]);
    if header != format!("{:016x}", checksum(payload)).as_bytes() {
        return None;
    }
    serde_json::from_slice(payload).ok()
}

/// Only names this module writes, so a stored record cannot point at another file of the data directory.
fn is_copy_file_name(name: &str) -> bool {
    name == COPY_FILE
        || (name.starts_with(GENERATION_PREFIX)
            && name.ends_with(".db")
            && !name.contains(['/', '\\']))
}

fn push_record(records: &mut Vec<PriorRecord>, source: &str, stored: StoredRecord) {
    if is_copy_file_name(&stored.generation) {
        records.push(PriorRecord {
            source: source.to_owned(),
            generation: stored.generation,
            sequence: stored.sequence,
            info: stored.info,
        });
    }
}

/// The records that prior layouts left: the slot records that are intact, and the metadata file. The
/// flag is set when the metadata file exists but cannot be read.
fn prior_records(data_dir: &Path) -> (Vec<PriorRecord>, bool) {
    let mut records = Vec::new();
    for name in SLOT_FILES {
        if let Some(stored) = fs::read(data_dir.join(name))
            .ok()
            .and_then(|bytes| decode_slot(&bytes))
        {
            push_record(&mut records, name, stored);
        }
    }
    let mut unreadable = false;
    match fs::read(data_dir.join(LEGACY_INFO_FILE)) {
        Ok(bytes) => match serde_json::from_slice::<StoredRecord>(&bytes) {
            Ok(stored) => push_record(&mut records, LEGACY_INFO_FILE, stored),
            Err(_) => unreadable = true,
        },
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => unreadable = true,
    }
    (records, unreadable)
}

/// Checks a prior data file before it is trusted: it must pass `quick_check`, and its counts must be the
/// counts its record describes.
fn validate(path: &Path, info: &SafetyCopyInfo) -> Result<(), AppError> {
    let connection =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(failed)?;
    let check: String = connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(failed)?;
    if check != "ok" || counts(&connection)? != info.counts {
        return Err(failed(()));
    }
    Ok(())
}

/// What is on disk: the metadata-bearing copy file, if there is one, and the prior records.
struct Disk {
    single: Option<CopyMetadata>,
    records: Vec<PriorRecord>,
    unreadable: bool,
}

fn scan(data_dir: &Path) -> Result<Disk, AppError> {
    let copy = data_dir.join(COPY_FILE);
    let single = if copy.is_file() {
        read_metadata(&copy)?
    } else {
        None
    };
    let (records, unreadable) = prior_records(data_dir);
    Ok(Disk {
        single,
        records,
        unreadable,
    })
}

/// Whether a copy lists this record as superseded. A record is identified by its file and its sequence.
fn is_listed(record: &PriorRecord, supersedes: &[Superseded]) -> bool {
    supersedes
        .iter()
        .any(|listed| listed.generation == record.generation && listed.sequence == record.sequence)
}

/// The records a copy supersedes: every record at or below `through`, or every record when `through` is
/// `None`. The copy file itself is never a superseded record.
fn superseded_by(records: &[PriorRecord], through: Option<u64>) -> Vec<Superseded> {
    records
        .iter()
        .filter(|record| record.generation != COPY_FILE)
        .filter(|record| match through {
            None => true,
            Some(limit) => record.sequence <= limit,
        })
        .map(|record| Superseded {
            generation: record.generation.clone(),
            sequence: record.sequence,
        })
        .collect()
}

/// The newest prior record that validates and is not listed as superseded. Listed records are provably older
/// than the copy that lists them, so they are never served.
fn newest_valid<'a>(
    data_dir: &Path,
    records: &'a [PriorRecord],
    supersedes: &[Superseded],
    include_copy_file: bool,
) -> Option<&'a PriorRecord> {
    let mut candidates: Vec<&PriorRecord> = records
        .iter()
        .filter(|record| include_copy_file || record.generation != COPY_FILE)
        .filter(|record| !is_listed(record, supersedes))
        .collect();
    candidates.sort_by_key(|record| std::cmp::Reverse(record.sequence));
    candidates.into_iter().find(|record| {
        let path = data_dir.join(&record.generation);
        path.is_file() && validate(&path, &record.info).is_ok()
    })
}

/// True only when both `createdAt` values parse and `newer` is strictly later. An unparsable timestamp never
/// proves that a copy is newer.
fn is_newer(newer: &SafetyCopyInfo, older: &SafetyCopyInfo) -> bool {
    let parse = |info: &SafetyCopyInfo| chrono::DateTime::parse_from_rfc3339(&info.created_at).ok();
    matches!((parse(newer), parse(older)), (Some(a), Some(b)) if a > b)
}

/// The copy to serve. A copy file with metadata is served, unless a valid prior record that it does not list is
/// strictly later by `createdAt`. That choice is a heuristic, and it never deletes or overwrites anything. The
/// copy file wins a tie, and it wins when a timestamp cannot be read.
fn resolve(data_dir: &Path) -> Result<Option<Served>, AppError> {
    let disk = scan(data_dir)?;
    match disk.single {
        Some(single) => {
            let listed = single.supersedes.unwrap_or_default();
            if let Some(prior) = newest_valid(data_dir, &disk.records, &listed, false) {
                if is_newer(&prior.info, &single.info) {
                    return Ok(Some(Served {
                        path: data_dir.join(&prior.generation),
                        info: prior.info.clone(),
                    }));
                }
            }
            Ok(Some(Served {
                path: data_dir.join(COPY_FILE),
                info: single.info,
            }))
        }
        None => match newest_valid(data_dir, &disk.records, &[], true) {
            Some(prior) => Ok(Some(Served {
                path: data_dir.join(&prior.generation),
                info: prior.info.clone(),
            })),
            None if disk.unreadable => Err(failed(())),
            None => Ok(None),
        },
    }
}

/// Brings the store to the state its copy file describes. With no copy file, the newest valid prior copy is
/// migrated into one, which overwrites nothing. With a copy file, only the records it lists are removed, because
/// it proves they are older. Errors leave the served copy where it is; callers that only read ignore them.
fn ensure_single_file(data_dir: &Path) -> Result<(), AppError> {
    let disk = scan(data_dir)?;
    match disk.single {
        None => match newest_valid(data_dir, &disk.records, &[], true) {
            Some(prior) => migrate(data_dir, prior, &disk.records),
            None => Ok(()),
        },
        Some(single) => {
            let listed = single.supersedes.unwrap_or_default();
            remove_superseded(data_dir, &disk.records, &listed);
            Ok(())
        }
    }
}

/// Copies a prior data file into `safety-copy.db`, listing every record up to it as superseded. The new file is
/// committed by one rename, and only then are the listed records removed. A failure before the rename removes
/// the part file and leaves the prior copy as it was.
fn migrate(data_dir: &Path, prior: &PriorRecord, records: &[PriorRecord]) -> Result<(), AppError> {
    let supersedes = superseded_by(records, Some(prior.sequence));
    let source = data_dir.join(&prior.generation);
    let part = data_dir.join(COPY_PART);
    let _ = fs::remove_file(&part);
    if let Err(error) = copy_and_commit(data_dir, &source, &prior.info, &supersedes, &part) {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    remove_superseded(data_dir, records, &supersedes);
    Ok(())
}

fn copy_and_commit(
    data_dir: &Path,
    source: &Path,
    info: &SafetyCopyInfo,
    supersedes: &[Superseded],
    part: &Path,
) -> Result<(), AppError> {
    fs::copy(source, part).map_err(failed)?;
    write_metadata(part, info, supersedes)?;
    sync_file(part)?;
    fs::rename(part, data_dir.join(COPY_FILE)).map_err(failed)?;
    sync_directory(data_dir)
}

/// Removes the records that a copy lists as superseded. It also removes any record that names the copy file
/// itself: a first-layout metadata file describes data the copy file has replaced. A generation file is removed
/// only when no record that stays refers to it. Errors are ignored, because the copy that lists them is in place.
fn remove_superseded(data_dir: &Path, records: &[PriorRecord], supersedes: &[Superseded]) {
    remove_records(data_dir, records, |record| {
        record.generation == COPY_FILE || is_listed(record, supersedes)
    });
}

/// Removes the records that `removed` selects, with the data file each one names. A data file that a record
/// which stays still names is kept.
fn remove_records(
    data_dir: &Path,
    records: &[PriorRecord],
    removed: impl Fn(&PriorRecord) -> bool,
) {
    let kept: Vec<&str> = records
        .iter()
        .filter(|record| !removed(record))
        .map(|record| record.generation.as_str())
        .collect();
    for record in records.iter().filter(|record| removed(record)) {
        let _ = remove_if_present(&data_dir.join(&record.source));
        if record.generation != COPY_FILE && !kept.contains(&record.generation.as_str()) {
            let _ = remove_if_present(&data_dir.join(&record.generation));
        }
    }
}

/// Startup cleanup. Removes the prior records that the copy file lists as superseded, and nothing else. It
/// takes the same lock as every other access. It never validates or migrates, and it never fails: anything
/// it cannot read is left as it is, for the next access to deal with.
pub fn settle_listed_records(data_dir: &Path) {
    let _store = store();
    let copy = data_dir.join(COPY_FILE);
    if !copy.is_file() {
        return;
    }
    let Ok(Some(single)) = read_metadata(&copy) else {
        return;
    };
    let Some(listed) = single.supersedes.filter(|listed| !listed.is_empty()) else {
        return;
    };
    let (records, _) = prior_records(data_dir);
    remove_records(data_dir, &records, |record| is_listed(record, &listed));
}

/// The metadata of the copy in place, after any migration. `None` when there is nothing to serve.
fn current_info(data_dir: &Path) -> Result<Option<SafetyCopyInfo>, AppError> {
    Ok(resolve(data_dir)?.map(|served| served.info))
}

pub fn get_safety_copy(data_dir: &Path) -> Result<Option<SafetyCopyInfo>, AppError> {
    let _store = store();
    // A prior copy that cannot be migrated is still served from where it is.
    let _ = ensure_single_file(data_dir);
    current_info(data_dir)
}

/// The database file of the current safety copy.
pub fn safety_copy_database_path(data_dir: &Path) -> Result<PathBuf, AppError> {
    let _store = store();
    let _ = ensure_single_file(data_dir);
    resolve(data_dir)?
        .map(|resolved| resolved.path)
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
    let _ = ensure_single_file(data_dir);
    let resolved = resolve(data_dir)?.ok_or_else(|| failed(()))?;
    between();
    fs::copy(&resolved.path, destination)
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

/// Deletes the safety copy and everything the prior layouts left. See `delete_locked` for the order.
pub fn delete_safety_copy(data_dir: &Path) -> Result<(), AppError> {
    delete_locked(data_dir, None)
}

/// Test hook: stops the deletion after `step` without the rest of it, as a crash would.
/// Steps: 1 = the prior records and their files are gone, 2 = the leftover files are gone,
/// 3 = the copy file is gone.
#[cfg(feature = "fault-injection")]
pub fn delete_safety_copy_stopped_after(data_dir: &Path, step: u8) -> Result<(), AppError> {
    delete_locked(data_dir, Some(step))
}

/// Deletes in an order where a crash at any point leaves at most the newest copy on disk, and never a data
/// file whose record is gone:
///
/// 1. Each prior record goes with the data file it names, oldest first.
/// 2. Every other leftover goes (orphan generations, metadata and slot files).
/// 3. The copy file goes. It is the newest copy, so it is removed last.
/// 4. The part file goes, then the directory is synced.
fn delete_locked(data_dir: &Path, stop_after: Option<u8>) -> Result<(), AppError> {
    let _store = store();
    let (mut records, _) = prior_records(data_dir);
    records.sort_by_key(|record| record.sequence);
    for record in records {
        remove_if_present(&data_dir.join(&record.source))?;
        if record.generation != COPY_FILE {
            remove_if_present(&data_dir.join(&record.generation))?;
        }
    }
    stop_at(stop_after, 1)?;
    remove_leftovers(data_dir);
    stop_at(stop_after, 2)?;
    remove_if_present(&data_dir.join(COPY_FILE))?;
    stop_at(stop_after, 3)?;
    remove_if_present(&data_dir.join(COPY_PART))?;
    sync_directory(data_dir)
}

/// Attempts a removal a few times. A file that another program holds open can fail for a moment, and the
/// superseded copies must not stay on disk for that reason. A missing file is already removed.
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
