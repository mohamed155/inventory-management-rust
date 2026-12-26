//! What went wrong or is pending in an exchange (spec 011, data-model.md `SyncDiagnostic`, FR-008):
//! the local `SyncDiagnostic` rows and the log line of a received set.
//!
//! Nothing here can hold business data. A code is one of [`Code`], whose only text is a fixed reason; a
//! change is named by its local device number and `seq`; the log line holds counts and conflict types,
//! never a conflict ID, since an ID can be guessed from the value it is about (research R5).

use rusqlite::{params, Connection};

use crate::error::AppError;
use crate::startup::report;
use crate::sync::receive::ReceiveReport;
use crate::time;

/// `SyncDiagnostic.code`.
#[derive(Clone, Copy, Debug)]
pub(super) enum Code {
    /// Waits for a change that has not arrived.
    Waiting,
    /// Set aside until the app is updated.
    NeedsUpdate,
    /// Failed a check, with the reason.
    Rejected(&'static str),
    /// Another content under the `(device, seq)` of a stored change.
    IdReused,
    /// A decision its user was not allowed to make.
    NotAllowed,
    /// Failed an envelope check. Nothing in it can be trusted, so no change is named.
    NotStored,
}

impl Code {
    fn text(self) -> String {
        match self {
            Self::Waiting => "waiting".to_owned(),
            Self::NeedsUpdate => "needs_update".to_owned(),
            Self::Rejected(reason) => format!("rejected: {reason}"),
            Self::IdReused => "id_reused".to_owned(),
            Self::NotStored => "not_stored".to_owned(),
            Self::NotAllowed => "RESOLUTION_NOT_ALLOWED".to_owned(),
        }
    }
}

/// Adds a row unless it is there: a refused change is offered again at every exchange.
fn insert(
    connection: &Connection,
    code: Code,
    device: Option<i64>,
    seq: Option<i64>,
) -> Result<(), AppError> {
    connection.execute(
        "INSERT INTO SyncDiagnostic (createdAt, code, device, seq) SELECT ?1, ?2, ?3, ?4
         WHERE NOT EXISTS (SELECT 1 FROM SyncDiagnostic WHERE code = ?2 AND device IS ?3 AND seq IS ?4)",
        params![time::current_db_time(), code.text(), device, seq],
    )?;
    Ok(())
}

/// The local device number and `seq` of a stored change.
fn place(connection: &Connection, change_id: i64) -> Result<(i64, i64), AppError> {
    Ok(connection.query_row(
        "SELECT device, seq FROM \"Change\" WHERE id = ?1",
        [change_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

/// Notes once that the decision in the change `(device, seq)` was not allowed, and so has no effect
/// (spec 012 FR-034).
pub(super) fn note_not_allowed(
    connection: &Connection,
    (device, seq): (i64, i64),
) -> Result<(), AppError> {
    insert(connection, Code::NotAllowed, Some(device), Some(seq))
}

/// The reason of a change that replay leaves out because it uses an id that is taken.
const REUSED_ID: Code = Code::Rejected("a reused id");

/// Makes the rows about reused ids name exactly `ignored`, given by local device number and `seq`.
pub(super) fn note_ignored(
    connection: &Connection,
    ignored: &[(i64, i64)],
) -> Result<(), AppError> {
    let stored = connection
        .prepare("SELECT device, seq FROM SyncDiagnostic WHERE code = ?1")?
        .query_map([REUSED_ID.text()], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(i64, i64)>>>()?;
    for &(device, seq) in stored.iter().filter(|one| !ignored.contains(one)) {
        connection.execute(
            "DELETE FROM SyncDiagnostic WHERE code = ?1 AND device = ?2 AND seq = ?3",
            params![REUSED_ID.text(), device, seq],
        )?;
    }
    for &(device, seq) in ignored {
        insert(connection, REUSED_ID, Some(device), Some(seq))?;
    }
    Ok(())
}

/// Records how many rows of `table` the upgrade left out of the starting changes (spec 011, T083).
pub(super) fn note_orphans(
    connection: &Connection,
    table: &str,
    count: i64,
) -> Result<(), AppError> {
    connection.execute(
        "INSERT INTO SyncDiagnostic (createdAt, code) VALUES (?1, ?2)",
        params![
            time::current_db_time(),
            format!("orphan rows left out: {table} {count}")
        ],
    )?;
    Ok(())
}

/// Records something about the stored change with this row id.
pub(super) fn record(connection: &Connection, code: Code, change_id: i64) -> Result<(), AppError> {
    let (device, seq) = place(connection, change_id)?;
    insert(connection, code, Some(device), Some(seq))
}

/// Records an `ID_REUSED` of a change this database holds under `device` and `seq`.
pub(super) fn record_reused(
    connection: &Connection,
    device: &str,
    seq: i64,
) -> Result<(), AppError> {
    let local: i64 = connection.query_row(
        "SELECT localId FROM Device WHERE deviceId = ?1",
        [device],
        |row| row.get(0),
    )?;
    insert(connection, Code::IdReused, Some(local), Some(seq))
}

pub(super) fn record_not_stored(connection: &Connection) -> Result<(), AppError> {
    insert(connection, Code::NotStored, None, None)
}

/// Removes what no longer holds of a change that has been given a status. `set_aside` is whether that
/// status is `needs_update`, whose row then stays as first noted.
pub(super) fn settled(
    connection: &Connection,
    change_id: i64,
    set_aside: bool,
) -> Result<(), AppError> {
    let (device, seq) = place(connection, change_id)?;
    connection.execute(
        "DELETE FROM SyncDiagnostic WHERE device = ?1 AND seq = ?2
         AND (code = 'waiting' OR (code = 'needs_update' AND NOT ?3))",
        params![device, seq, set_aside],
    )?;
    Ok(())
}

/// One line of counts to the app log, with the open conflicts by type.
pub(super) fn log_received(connection: &Connection, received: &ReceiveReport) {
    // Reading the counts is not worth failing an exchange that has been committed.
    let conflicts = open_conflicts(connection).unwrap_or_else(|_| "unknown".to_owned());
    report::log_info(
        "sync",
        &format!(
            "applied={} known={} waiting={} needs_update={} rejected={} not_stored={}; open conflicts: {conflicts}",
            received.applied,
            received.known,
            received.waiting,
            received.needs_update,
            received.rejected,
            received.not_stored,
        ),
    );
}

fn open_conflicts(connection: &Connection) -> Result<String, AppError> {
    let counts = connection
        .prepare(
            "SELECT type, COUNT(*) FROM Conflict WHERE state = 'open' GROUP BY type ORDER BY type",
        )?
        .query_map([], |row| {
            Ok(format!(
                "{}={}",
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(if counts.is_empty() {
        "none".to_owned()
    } else {
        counts.join(" ")
    })
}
