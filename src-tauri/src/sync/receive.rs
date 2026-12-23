//! Exchanging changes between devices (spec 011, contracts/change-format.md "Summary" and "Change set",
//! FR-015): [`summary`] says which changes this device holds, and [`missing_for`] lists the change sets
//! another device with a given summary is missing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::sync::identity;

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
        let bytes: Vec<u8> = payload.query_row([change.id], |row| row.get(0))?;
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
