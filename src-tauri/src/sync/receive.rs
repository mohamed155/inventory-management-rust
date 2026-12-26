//! Exchanging changes between devices (spec 011, contracts/change-format.md "Summary" and "Change set",
//! FR-015): [`summary`] says which changes this device holds, [`missing_for`] lists the change sets
//! another device with a given summary is missing, and [`receive`] stores one of them and applies it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;

#[cfg(feature = "sync-testing")]
use crate::db::Db;
use crate::error::{AppError, ErrorCode};
use crate::sync::conflicts::Cause;
use crate::sync::diagnostics::{self, Code};
use crate::sync::format::{stored_bytes, Change, Envelope};
use crate::sync::validate::{checked_envelope, Status, Validator};
use crate::sync::{identity, replay};

/// The most changes in one change set (research R13).
const MAX_SET_CHANGES: usize = 500;

/// The largest change set, header and line ends included (research R13).
const MAX_SET_BYTES: usize = 16 * 1024 * 1024;

/// What a device holds. `have` is each device's highest `seq` without a gap from 1, and `extra` lists the
/// changes held beyond a gap.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub dataset_id: Option<String>,
    pub have: BTreeMap<String, u64>,
    pub extra: BTreeMap<String, Vec<u64>>,
}

/// The first line of a change set.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetHeader<'a> {
    format: &'static str,
    version: u32,
    dataset_id: Option<&'a str>,
    count: usize,
}

/// A stored change, without its payload.
struct Stored {
    id: i64,
    device: String,
    seq: u64,
    clock_ms: i64,
    counter: i64,
}

/// A record that a received change set altered.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize, Type)]
pub struct RecordRef {
    #[serde(rename = "type")]
    pub record_type: String,
    pub id: String,
}

/// Received changes altered these records, so open screens must refresh (FR-006, research R14). An empty
/// list means "everything". Only code behind `sync-testing` sends it: no release build receives changes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type, Event)]
#[tauri_specta(event_name = "data-changed")]
pub struct DataChanged {
    pub records: Vec<RecordRef>,
}

/// [`receive`] on the app's shared connection, then `notify` if anything was applied. The connection is
/// unlocked before `notify` runs, so the screens it wakes can read at once. A running app passes
/// `|event| event.emit(&app)`.
#[cfg(feature = "sync-testing")]
pub fn receive_and_notify(
    db: &Db,
    bytes: &[u8],
    notify: impl FnOnce(DataChanged),
) -> Result<ReceiveReport, AppError> {
    let report = {
        let connection =
            db.0.lock()
                .map_err(|_| AppError::internal("database connection mutex is poisoned"))?;
        receive(&connection, bytes)?
    };
    if report.applied > 0 {
        notify(DataChanged {
            records: report.changed.clone(),
        });
    }
    Ok(report)
}

/// What [`receive`] did with one change set.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiveReport {
    pub applied: usize,
    pub known: usize,
    pub waiting: usize,
    pub needs_update: usize,
    pub rejected: usize,
    pub not_stored: usize,
    pub changed: Vec<RecordRef>,
    pub update_needed: bool,
}

/// Stores one change set and applies what is ready, in one transaction (contracts/change-format.md
/// "Change set" and "Checks", research R3). A refused set changes nothing. A change that fails an envelope
/// check is not stored; every other change is stored as received, and is `ready`, `rejected`,
/// `needs_update` or `waiting`, decided by its content and the changes it had seen, so that every device
/// decides the same, whatever the order of delivery.
///
/// Like [`missing_for`], it must not be called inside a transaction.
pub fn receive(connection: &Connection, bytes: &[u8]) -> Result<ReceiveReport, AppError> {
    receive_with(connection, bytes, Validator::default())
}

/// [`receive`] as an app that reads body versions up to `known_version`, for tests of FR-052.
#[doc(hidden)]
pub fn receive_as(
    connection: &Connection,
    bytes: &[u8],
    known_version: u32,
) -> Result<ReceiveReport, AppError> {
    receive_with(connection, bytes, Validator::knowing(known_version))
}

fn receive_with(
    connection: &Connection,
    bytes: &[u8],
    validator: Validator,
) -> Result<ReceiveReport, AppError> {
    let set = parse_set(bytes)?;
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    let ours = identity::dataset_id(&transaction)?;
    if let (Some(ours), Some(theirs)) = (&ours, &set.dataset_id) {
        if ours != theirs {
            return Err(AppError::new(ErrorCode::DatasetMismatch));
        }
    }

    let mut report = ReceiveReport::default();
    let mut stored = Vec::new();
    let mut new_identity = false;
    for line in set.changes {
        let Some(change) = checked_envelope(line) else {
            report.not_stored += 1;
            diagnostics::record_not_stored(&transaction)?;
            continue;
        };
        match store(&transaction, &change)? {
            Outcome::Known => report.known += 1,
            Outcome::Reused => {
                report.not_stored += 1;
                let envelope = &change.envelope;
                diagnostics::record_reused(
                    &transaction,
                    &envelope.device,
                    to_stored(envelope.seq)?,
                )?;
            }
            Outcome::New(id) => {
                new_identity |= leave_reused_identity(&transaction, &change.envelope)?;
                stored.push(id);
            }
        }
    }

    // A database without a dataset ID takes that of the first it merges with (research R10). A set
    // of which nothing is stored merges nothing.
    if let (None, Some(theirs), false) = (&ours, &set.dataset_id, stored.is_empty()) {
        identity::set_dataset_id(&transaction, theirs)?;
    }

    let settled = settle(&transaction, validator)?;
    let mut changed = BTreeSet::new();
    let mut applied = Vec::new();
    for (id, status, change) in &settled {
        match status {
            Status::Ready => {
                report.applied += 1;
                applied.extend(change.touches.iter());
                changed.extend(
                    change
                        .touches
                        .iter()
                        .filter(|touch| touch.2 != "refer")
                        .map(|touch| RecordRef {
                            record_type: touch.0.clone(),
                            id: touch.1.clone(),
                        }),
                );
            }
            Status::NeedsUpdate => report.needs_update += 1,
            Status::Rejected => report.rejected += 1,
        }
        stored.retain(|waiting| waiting != id);
    }
    report.waiting = stored.len();
    for &id in &stored {
        diagnostics::record(&transaction, Code::Waiting, id)?;
    }
    report.changed = changed.into_iter().collect();
    report.update_needed = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM \"Change\" WHERE status = 'needs_update')",
        [],
        |row| row.get(0),
    )?;
    if report.applied > 0 {
        replay::replay_touching(&transaction, applied, Cause::Received)?;
    }
    transaction.commit()?;
    diagnostics::log_received(connection, &report);

    if new_identity {
        if let Some(directory) = connection
            .path()
            .and_then(|database| Path::new(database).parent())
        {
            identity::record_outside(connection, directory)?;
        }
    }
    Ok(report)
}

/// Applies the changes set aside for an update that this app can now read, with whatever waited for
/// them, and returns how many there were (FR-052). One transaction holds the new statuses and the
/// rebuilt data. Startup calls it; it must not be called inside a transaction.
pub fn take_up(connection: &Connection) -> Result<usize, AppError> {
    take_up_with(connection, Validator::default())
}

/// [`take_up`] as an app that reads body versions up to `known_version`, for tests.
#[doc(hidden)]
pub fn take_up_as(connection: &Connection, known_version: u32) -> Result<usize, AppError> {
    take_up_with(connection, Validator::knowing(known_version))
}

fn take_up_with(connection: &Connection, mut validator: Validator) -> Result<usize, AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    // In agreed order, so a change comes after what it had seen: its clock is after theirs.
    let set_aside = transaction
        .prepare(
            "SELECT c.id, c.payload FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE c.status = 'needs_update' ORDER BY c.clockMs, c.counter, d.deviceId",
        )?
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut taken = 0;
    let mut applies = false;
    for (id, bytes) in set_aside {
        let envelope = Change::from_stored(&bytes)
            .map_err(|_| AppError::internal("a stored change cannot be read"))?
            .envelope;
        let status = give_status(&transaction, &mut validator, &envelope, id)?;
        if status == Status::NeedsUpdate {
            continue;
        }
        taken += 1;
        applies |= status == Status::Ready;
    }
    if applies {
        replay::rebuild_in(&transaction, Cause::Received)?;
    }
    transaction.commit()?;
    Ok(taken)
}

/// A change set whose header was accepted.
struct Set<'a> {
    dataset_id: Option<String>,
    changes: Vec<&'a [u8]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceivedHeader {
    format: String,
    version: u32,
    #[serde(deserialize_with = "Option::deserialize")]
    dataset_id: Option<String>,
    count: usize,
}

/// Splits a set into its header and change lines, and makes the whole-set refusals that need no database.
fn parse_set(bytes: &[u8]) -> Result<Set<'_>, AppError> {
    let too_large = || AppError::new(ErrorCode::SetTooLarge);
    let malformed = || AppError::new(ErrorCode::SetMalformed);
    if bytes.len() > MAX_SET_BYTES {
        return Err(too_large());
    }
    // Split at `\n` only: each change is stored byte for byte.
    let mut lines = bytes
        .strip_suffix(b"\n")
        .unwrap_or(bytes)
        .split(|&byte| byte == b'\n');
    let header: ReceivedHeader = lines
        .next()
        .and_then(|line| serde_json::from_slice(line).ok())
        .ok_or_else(malformed)?;
    if header.format != "im-changes" || header.version != 1 {
        return Err(malformed());
    }
    let dataset_id = header
        .dataset_id
        .map(|id| uuid::Uuid::parse_str(&id).map(|id| id.to_string()))
        .transpose()
        .map_err(|_| malformed())?;
    let changes: Vec<&[u8]> = lines.take(MAX_SET_CHANGES + 1).collect();
    if header.count > MAX_SET_CHANGES || changes.len() > MAX_SET_CHANGES {
        return Err(too_large());
    }
    if changes.len() != header.count {
        return Err(malformed());
    }
    Ok(Set {
        dataset_id,
        changes,
    })
}

/// What [`store`] found.
enum Outcome {
    /// Stored now, as `waiting`, under this row id.
    New(i64),
    /// Already held with the same bytes.
    Known,
    /// `ID_REUSED`: held with other bytes, and the first one is kept.
    Reused,
}

fn store(transaction: &Transaction<'_>, change: &Change) -> Result<Outcome, AppError> {
    let envelope = &change.envelope;
    transaction.execute(
        "INSERT INTO Device (deviceId) SELECT ?1
         WHERE NOT EXISTS (SELECT 1 FROM Device WHERE deviceId = ?1)",
        [&envelope.device],
    )?;
    let device: i64 = transaction.query_row(
        "SELECT localId FROM Device WHERE deviceId = ?1",
        [&envelope.device],
        |row| row.get(0),
    )?;
    let seq = to_stored(envelope.seq)?;
    let held: Option<Vec<u8>> = transaction
        .query_row(
            "SELECT payload FROM \"Change\" WHERE device = ?1 AND seq = ?2",
            params![device, seq],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(payload) = held {
        // Compared uncompressed: another build may compress the same bytes differently.
        let bytes = stored_bytes(&payload)
            .map_err(|_| AppError::internal("a stored change cannot be read"))?;
        return Ok(if bytes == change.bytes() {
            Outcome::Known
        } else {
            Outcome::Reused
        });
    }
    let user = envelope.user.as_ref();
    transaction.execute(
        "INSERT INTO \"Change\" (device, seq, clockMs, counter, formatVersion, appVersion, userId, userName, recordedAt, resolves, payload, status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'waiting')",
        params![
            device,
            seq,
            envelope.clock.ms,
            envelope.clock.counter,
            envelope.v,
            envelope.app,
            user.map(|user| &user.id),
            user.map(|user| &user.name),
            envelope.at,
            change.may_resolve(),
            change
                .to_stored()
                .map_err(|error| AppError::internal(error.to_string()))?,
        ],
    )?;
    let id = transaction.last_insert_rowid();
    for touch in &envelope.touches {
        // A repeated touch is one row.
        transaction.execute(
            "INSERT INTO ChangeTouch (recordType, recordId, device, seq, role) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT DO NOTHING",
            params![touch.0, touch.1, device, seq, touch.2],
        )?;
    }
    Ok(Outcome::New(id))
}

/// A change under this device's ID that it never made means the database lost changes without the
/// startup check noticing. Its next save would reuse the number, so it takes a new ID (research R11).
fn leave_reused_identity(
    transaction: &Transaction<'_>,
    envelope: &Envelope,
) -> Result<bool, AppError> {
    let lost: bool = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM DeviceSelf s JOIN Device d ON d.localId = s.device
         WHERE d.deviceId = ?1 AND s.lastSeq < ?2)",
        params![envelope.device, to_stored(envelope.seq)?],
        |row| row.get(0),
    )?;
    if lost {
        identity::replace_this_device(transaction)?;
    }
    Ok(lost)
}

fn from_stored(seq: i64) -> Result<u64, AppError> {
    u64::try_from(seq).map_err(|_| AppError::internal("a change seq is negative"))
}

fn to_stored(seq: u64) -> Result<i64, AppError> {
    i64::try_from(seq).map_err(|_| AppError::internal("change seq is too large"))
}

/// Stores the status of the change with row id `id`, and what is to be said about it.
fn give_status(
    transaction: &Transaction<'_>,
    validator: &mut Validator,
    envelope: &Envelope,
    id: i64,
) -> Result<Status, AppError> {
    let (status, reason) = validator.status_of(transaction, envelope)?;
    transaction.execute(
        "UPDATE \"Change\" SET status = ?1 WHERE id = ?2",
        params![status.as_str(), id],
    )?;
    diagnostics::settled(transaction, id, status == Status::NeedsUpdate)?;
    match status {
        Status::Ready => {}
        Status::NeedsUpdate => diagnostics::record(transaction, Code::NeedsUpdate, id)?,
        Status::Rejected => {
            let code = Code::Rejected(reason.unwrap_or("unknown"));
            diagnostics::record(transaction, code, id)?;
        }
    }
    Ok(status)
}

/// Gives a status to every waiting change whose previous change and `seen` changes have one, until none
/// is left that can get one.
fn settle(
    transaction: &Transaction<'_>,
    mut validator: Validator,
) -> Result<Vec<(i64, Status, Envelope)>, AppError> {
    // The highest `seq` of each device that no longer waits. There are no gaps below it.
    let mut highest: BTreeMap<String, u64> = BTreeMap::new();
    // The waiting changes of each device.
    let mut waiting: BTreeMap<String, BTreeMap<u64, i64>> = BTreeMap::new();
    let mut settled_rows = transaction.prepare(
        "SELECT d.deviceId, MAX(c.seq) FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE c.status <> 'waiting' GROUP BY d.deviceId",
    )?;
    let mut rows = settled_rows.query([])?;
    while let Some(row) = rows.next()? {
        highest.insert(row.get(0)?, from_stored(row.get(1)?)?);
    }
    let mut waiting_rows = transaction.prepare(
        "SELECT d.deviceId, c.seq, c.id FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE c.status = 'waiting'",
    )?;
    let mut rows = waiting_rows.query([])?;
    while let Some(row) = rows.next()? {
        waiting
            .entry(row.get(0)?)
            .or_default()
            .insert(from_stored(row.get(1)?)?, row.get(2)?);
    }

    let mut settled = Vec::new();
    let mut payload = transaction.prepare("SELECT payload FROM \"Change\" WHERE id = ?1")?;
    let mut moved = true;
    while moved {
        moved = false;
        for (device, changes) in &waiting {
            loop {
                let next = highest.get(device).copied().unwrap_or(0) + 1;
                let Some(&id) = changes.get(&next) else { break };
                let bytes: Vec<u8> = payload.query_row([id], |row| row.get(0))?;
                let envelope = Change::from_stored(&bytes)
                    .map_err(|_| AppError::internal("a stored change cannot be read"))?
                    .envelope;
                if !envelope
                    .seen
                    .iter()
                    .all(|(other, &seq)| highest.get(other).copied().unwrap_or(0) >= seq)
                {
                    break;
                }
                let status = give_status(transaction, &mut validator, &envelope, id)?;
                highest.insert(device.clone(), next);
                settled.push((id, status, envelope));
                moved = true;
            }
        }
    }
    Ok(settled)
}

/// The changes this device holds, whatever their status.
pub fn summary(connection: &Connection) -> Result<Summary, AppError> {
    // One read transaction, so the dataset ID and the changes belong together.
    let transaction = connection.unchecked_transaction()?;
    let mut summary = Summary {
        dataset_id: identity::dataset_id(&transaction)?,
        ..Summary::default()
    };
    for change in stored_changes(&transaction)? {
        let have = summary.have.get(&change.device).copied().unwrap_or(0);
        if change.seq == have + 1 {
            summary.have.insert(change.device, change.seq);
        } else {
            summary
                .extra
                .entry(change.device)
                .or_default()
                .push(change.seq);
        }
    }
    Ok(summary)
}

/// Every stored change that a device with the summary `has` does not hold, in agreed order, as change sets.
/// Empty when it holds everything. A dataset ID that differs is left to the receiver, which refuses the set.
///
/// Records this device's last `seq` outside the database first (research R11), so it must not be called
/// inside a transaction.
pub fn missing_for(connection: &Connection, has: &Summary) -> Result<Vec<Vec<u8>>, AppError> {
    let database = connection
        .path()
        .ok_or_else(|| AppError::internal("the database has no readable path"))?;
    // One read transaction, so no change is offered that is newer than the one recorded outside.
    let transaction = connection.unchecked_transaction()?;
    // An in-memory database has an empty path, and no copy of it can outlive it.
    if let Some(directory) = Path::new(database).parent() {
        identity::record_outside(&transaction, directory)?;
    }

    let extra: BTreeSet<(&str, u64)> = has
        .extra
        .iter()
        .flat_map(|(device, seqs)| seqs.iter().map(move |&seq| (device.as_str(), seq)))
        .collect();
    let mut missing = stored_changes(&transaction)?;
    missing.retain(|change| {
        change.seq > has.have.get(&change.device).copied().unwrap_or(0)
            && !extra.contains(&(change.device.as_str(), change.seq))
    });
    pack(
        &transaction,
        identity::dataset_id(&transaction)?.as_deref(),
        in_agreed_order(missing),
    )
}

/// All stored changes, by device and then `seq`.
fn stored_changes(connection: &Connection) -> Result<Vec<Stored>, AppError> {
    let rows = connection
        .prepare(
            "SELECT c.id, d.deviceId, c.seq, c.clockMs, c.counter FROM \"Change\" c
             JOIN Device d ON d.localId = c.device ORDER BY d.deviceId, c.seq",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, device, seq, clock_ms, counter)| {
            let seq =
                u64::try_from(seq).map_err(|_| AppError::internal("a change seq is negative"))?;
            Ok(Stored {
                id,
                device,
                seq,
                clock_ms,
                counter,
            })
        })
        .collect()
}

/// Orders changes, given by device and `seq`, by `(clockMs, counter, deviceId)`. A change that was rejected
/// for its clock can sort before its device's previous one, so each device's places in that order are
/// filled by `seq`.
fn in_agreed_order(changes: Vec<Stored>) -> Vec<Stored> {
    let mut places: Vec<(i64, i64, String)> = changes
        .iter()
        .map(|change| (change.clock_ms, change.counter, change.device.clone()))
        .collect();
    places.sort_unstable();

    let mut by_device: BTreeMap<String, VecDeque<Stored>> = BTreeMap::new();
    for change in changes {
        by_device
            .entry(change.device.clone())
            .or_default()
            .push_back(change);
    }
    places
        .into_iter()
        .filter_map(|(_, _, device)| by_device.get_mut(&device)?.pop_front())
        .collect()
}

/// Splits the changes into sets within both limits, with each stored payload as one unchanged line.
fn pack(
    connection: &Connection,
    dataset_id: Option<&str>,
    changes: Vec<Stored>,
) -> Result<Vec<Vec<u8>>, AppError> {
    let header = |count| {
        let mut line = serde_json::to_vec(&SetHeader {
            format: "im-changes",
            version: 1,
            dataset_id,
            count,
        })
        .map_err(|error| AppError::internal(error.to_string()))?;
        line.push(b'\n');
        Ok::<_, AppError>(line)
    };
    let set = |count, lines: &mut Vec<u8>| {
        let mut set = header(count)?;
        set.append(lines);
        Ok::<_, AppError>(set)
    };

    let mut payload = connection.prepare("SELECT payload FROM \"Change\" WHERE id = ?1")?;
    let mut sets = Vec::new();
    let mut lines = Vec::new();
    let mut count = 0;
    for change in changes {
        let stored: Vec<u8> = payload.query_row([change.id], |row| row.get(0))?;
        let bytes = stored_bytes(&stored)
            .map_err(|_| AppError::internal("a stored change cannot be read"))?;
        if count > 0
            && (count == MAX_SET_CHANGES
                || header(count + 1)?.len() + lines.len() + bytes.len() + 1 > MAX_SET_BYTES)
        {
            sets.push(set(count, &mut lines)?);
            count = 0;
        }
        lines.extend_from_slice(&bytes);
        lines.push(b'\n');
        count += 1;
    }
    if count > 0 {
        sets.push(set(count, &mut lines)?);
    }
    Ok(sets)
}

#[cfg(all(test, feature = "sync-testing"))]
mod tests {
    use super::*;
    use crate::db::test_support::migrated_file;
    use crate::users::repo::{self as users, NewUser};

    fn text(error: impl std::fmt::Debug) -> String {
        format!("{error:?}")
    }

    /// The sets a new database is missing from one that signed up a user and added an inventory.
    fn sets_to_receive() -> Result<Vec<Vec<u8>>, String> {
        let (_scratch, path) = migrated_file()?;
        let db = Db::open_existing(&path).map_err(text)?;
        let connection = db.0.lock().map_err(text)?;
        let user = users::create(
            &connection,
            NewUser {
                firstname: "A".to_owned(),
                lastname: "B".to_owned(),
                username: "owner".to_owned(),
                password: "password-1".to_owned(),
                role: Some("admin".to_owned()),
            },
            None,
        )
        .map_err(text)?;
        crate::inventories::repo::create(&connection, "Shop", None, &user.id).map_err(text)?;
        missing_for(&connection, &Summary::default()).map_err(text)
    }

    #[test]
    fn an_applied_set_is_announced_once_after_the_lock_is_released() -> Result<(), String> {
        let sets = sets_to_receive()?;
        let (_scratch, path) = migrated_file()?;
        let db = Db::open_existing(&path).map_err(text)?;
        let mut events = Vec::new();

        let mut reports = Vec::new();
        for set in &sets {
            reports.push(
                receive_and_notify(&db, set, |event| {
                    assert!(db.0.try_lock().is_ok(), "the connection is still locked");
                    events.push(event);
                })
                .map_err(text)?,
            );
        }

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].records, reports[0].changed);
        assert!(events[0]
            .records
            .iter()
            .any(|record| record.record_type == "Inventory"));
        Ok(())
    }

    #[test]
    fn a_set_that_applies_nothing_is_not_announced() -> Result<(), String> {
        let sets = sets_to_receive()?;
        let (_scratch, path) = migrated_file()?;
        let db = Db::open_existing(&path).map_err(text)?;
        for set in &sets {
            receive_and_notify(&db, set, |_| {}).map_err(text)?;
        }
        let mut events = 0;

        for set in &sets {
            receive_and_notify(&db, set, |_| events += 1).map_err(text)?;
        }

        assert_eq!(events, 0);
        Ok(())
    }
}
