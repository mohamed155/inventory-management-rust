//! The only way to write business data (spec 011, research R1 and R2). `begin` sets the capture mode,
//! the writes are captured by the database triggers, and `commit` turns them into one change in the
//! same transaction. Dropping a [`LoggedTransaction`] rolls everything back.

use std::collections::BTreeMap;
use std::ops::Deref;

use chrono::{TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::error::{AppError, ErrorCode};
use crate::sync::actor::Actor;
use crate::sync::clock::{next_clock, Clock, SystemClock, TimeSource};
use crate::sync::compose::{compose, Composed};
use crate::sync::format::{body_value, Change, Envelope, User, WriteRef};
use crate::sync::{capture, identity};
use crate::time;

/// The version of the change body this app writes (contracts/change-format.md).
const BODY_VERSION: u32 = 1;

/// The largest change, envelope and body (research R13).
const MAX_CHANGE_BYTES: usize = 4 * 1024 * 1024;

/// A transaction whose writes become one change. It derefs to the [`Transaction`], so the repository
/// and ledger functions work inside it.
pub struct LoggedTransaction<'conn> {
    transaction: Transaction<'conn>,
    change_id: i64,
    actor: Actor,
    time: &'conn dyn TimeSource,
}

impl<'conn> LoggedTransaction<'conn> {
    /// Starts an immediate transaction that logs what is written in it, as made by `actor`.
    pub fn begin(connection: &'conn Connection, actor: &Actor) -> Result<Self, AppError> {
        Self::begin_with_time(connection, actor, &SystemClock)
    }

    /// [`Self::begin`] with the wall time taken from `time`, for tests with wrong clocks (research R15).
    pub fn begin_with_time(
        connection: &'conn Connection,
        actor: &Actor,
        time: &'conn dyn TimeSource,
    ) -> Result<Self, AppError> {
        let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
        // The write lock is held, and changes are never deleted, so this id stays free.
        let change_id: i64 = transaction.query_row(
            "SELECT COALESCE(MAX(id), 0) + 1 FROM \"Change\"",
            [],
            |row| row.get(0),
        )?;
        capture::install(&transaction)?;
        let updated = transaction.execute(
            "UPDATE SyncState SET mode = 'local', currentChange = ?1 WHERE id = 1",
            [change_id],
        )?;
        if updated != 1 {
            return Err(AppError::internal("SyncState has no row"));
        }
        Ok(Self {
            transaction,
            change_id,
            actor: actor.clone(),
            time,
        })
    }

    /// Writes the change for what was captured, if anything changed, and commits.
    pub fn commit(self) -> Result<(), AppError> {
        let rows = capture::pending_rows(&self.transaction, self.change_id)?;
        if !rows.is_empty() {
            let composed = compose(&self.transaction, &rows)?;
            if !composed.ops.is_empty() {
                self.write_change(composed)?;
            }
        }
        self.transaction.execute(
            "DELETE FROM PendingOp WHERE changeId = ?1",
            [self.change_id],
        )?;
        self.transaction.execute(
            "UPDATE SyncState SET mode = 'none', currentChange = NULL WHERE id = 1",
            [],
        )?;
        capture::remove(&self.transaction)?;
        self.transaction.commit()?;
        Ok(())
    }

    fn write_change(&self, composed: Composed) -> Result<(), AppError> {
        let transaction = &self.transaction;
        let device = identity::ensure_this_device(transaction)?;
        let seq = identity::allocate_seq(transaction)?;
        let now_ms = self.time.now_ms();
        let clock = next_clock(now_ms, highest_clock(transaction)?);
        if !clock.in_range() {
            return Err(AppError::internal("the change clock is out of range"));
        }
        let at = Utc
            .timestamp_millis_opt(now_ms)
            .single()
            .map(time::now_db)
            .ok_or_else(|| AppError::internal("the device time is out of range"))?;
        let (seen, unapplied) = seen(transaction, device.local_id, seq)?;

        let change = Change::from_envelope(Envelope {
            v: BODY_VERSION,
            app: env!("CARGO_PKG_VERSION").to_owned(),
            device: device.device_id,
            seq,
            clock,
            at: at.clone(),
            user: Some(User {
                id: self.actor.id.clone(),
                name: self.actor.user_name.clone(),
            }),
            seen,
            unapplied,
            touches: composed.touches.clone(),
            start: false,
            proof: None,
            body: body_value(composed.ops)
                .map_err(|error| AppError::internal(error.to_string()))?,
            extra: BTreeMap::new(),
        })
        .map_err(|error| AppError::internal(error.to_string()))?;
        if change.bytes().len() > MAX_CHANGE_BYTES {
            return Err(AppError::new(ErrorCode::ChangeTooLarge));
        }

        let seq = i64::try_from(seq).map_err(|_| AppError::internal("change seq is too large"))?;
        transaction.execute(
            "INSERT INTO \"Change\" (id, device, seq, clockMs, counter, formatVersion, appVersion, userId, userName, recordedAt, payload, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'ready')",
            params![
                self.change_id,
                device.local_id,
                seq,
                clock.ms,
                clock.counter,
                BODY_VERSION,
                env!("CARGO_PKG_VERSION"),
                self.actor.id,
                self.actor.user_name,
                at,
                change.bytes(),
            ],
        )?;
        for touch in &composed.touches {
            transaction.execute(
                "INSERT INTO ChangeTouch (recordType, recordId, device, seq, role) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![touch.0, touch.1, device.local_id, seq, touch.2],
            )?;
        }
        for (record_id, field) in &composed.heads {
            transaction.execute(
                "INSERT INTO FieldHead (recordId, field, device, seq) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(recordId, field) DO UPDATE SET device = excluded.device, seq = excluded.seq",
                params![record_id, field, device.local_id, seq],
            )?;
        }
        Ok(())
    }
}

impl<'conn> Deref for LoggedTransaction<'conn> {
    type Target = Transaction<'conn>;

    fn deref(&self) -> &Self::Target {
        &self.transaction
    }
}

/// The highest clock among all changes this device has seen, its own included (research R3).
fn highest_clock(connection: &Connection) -> Result<Option<Clock>, AppError> {
    let highest = connection
        .query_row(
            "SELECT clockMs, counter FROM \"Change\" WHERE status <> 'waiting' ORDER BY clockMs DESC, counter DESC LIMIT 1",
            [],
            |row| {
                Ok(Clock {
                    ms: row.get(0)?,
                    counter: row.get(1)?,
                })
            },
        )
        .optional()?;
    Ok(highest)
}

/// The `seen` vector of the other devices, and the `needs_update` changes within it or among this
/// device's earlier ones (research R2).
fn seen(
    connection: &Connection,
    own_device: i64,
    own_seq: u64,
) -> Result<(BTreeMap<String, u64>, Vec<WriteRef>), AppError> {
    let devices = connection
        .prepare("SELECT localId, deviceId FROM Device WHERE localId <> ?1")?
        .query_map([own_device], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut seen = BTreeMap::new();
    let mut highest = connection.prepare(
        "SELECT seq FROM \"Change\" WHERE device = ?1 AND status <> 'waiting' ORDER BY seq DESC LIMIT 1",
    )?;
    for (local_id, device_id) in devices {
        let seq: Option<i64> = highest.query_row([local_id], |row| row.get(0)).optional()?;
        if let Some(seq) = seq {
            seen.insert(device_id, to_seq(seq)?);
        }
    }

    let needs_update = connection
        .prepare(
            "SELECT d.localId, d.deviceId, c.seq FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE c.status = 'needs_update' ORDER BY d.deviceId, c.seq",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut unapplied = Vec::new();
    for (local_id, device_id, seq) in needs_update {
        let seq = to_seq(seq)?;
        let within = if local_id == own_device {
            seq < own_seq
        } else {
            seen.get(&device_id).is_some_and(|highest| seq <= *highest)
        };
        if within {
            unapplied.push(WriteRef(device_id, seq));
        }
    }
    Ok((seen, unapplied))
}

fn to_seq(seq: i64) -> Result<u64, AppError> {
    u64::try_from(seq).map_err(|_| AppError::internal("a change seq is negative"))
}
