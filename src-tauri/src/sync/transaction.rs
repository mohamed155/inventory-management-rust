//! The only way to write business data (spec 011, research R1 and R2). `begin` sets the capture mode,
//! the writes are captured by the database triggers, and `commit` turns them into one change in the
//! same transaction. Dropping a [`LoggedTransaction`] rolls everything back.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Deref;

use chrono::{TimeZone, Utc};
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::error::AppError;
use crate::sync::actor::Actor;
use crate::sync::capture::PendingRow;
use crate::sync::clock::{next_clock, Clock, SystemClock, TimeSource};
use crate::sync::compose::{compose, compose_resolution, Composed, Extras};
use crate::sync::conflicts::Cause;
use crate::sync::format::{
    body_value, Change, Envelope, Movement, Operation, Touch, User, WriteRef,
};
use crate::sync::{capture, identity, replay, start, validate};
use crate::time;

/// The version of the change body this app writes (contracts/change-format.md).
const BODY_VERSION: u32 = 1;

/// A transaction whose writes become one change. It derefs to the [`Transaction`], so the repository
/// and ledger functions work inside it.
pub struct LoggedTransaction<'conn> {
    transaction: Transaction<'conn>,
    change_id: i64,
    /// `None` only for a change from before the upgrade, which no user made.
    actor: Option<Actor>,
    time: &'conn dyn TimeSource,
}

impl<'conn> LoggedTransaction<'conn> {
    /// Starts an immediate transaction that logs what is written in it, as made by `actor`.
    pub fn begin(connection: &'conn Connection, actor: &Actor) -> Result<Self, AppError> {
        Self::begin_with_time(connection, actor, &SystemClock)
    }

    /// A change for data that was there before the change log, written after the upgrade: the currency
    /// handover (research R12). It is marked `start` and names no user.
    pub fn begin_before_upgrade(connection: &'conn Connection) -> Result<Self, AppError> {
        // Only here can a transaction be without a user, so the placeholder is dropped at once.
        let placeholder = Actor {
            id: String::new(),
            user_name: String::new(),
            is_admin: false,
        };
        let mut logged = Self::begin(connection, &placeholder)?;
        logged.actor = None;
        Ok(logged)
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
            actor: Some(actor.clone()),
            time,
        })
    }

    /// Writes the change for what was captured, if anything changed, and commits.
    ///
    /// The change is checked as a receiving device will check it (research R1), so that none is saved
    /// which others would reject. `CHANGE_TOO_LARGE` when it is over the size limit; an internal error
    /// when it fails another check. Either way nothing is saved.
    ///
    /// A save that touches a record with a conflict or an `AppliedAmount` row also replays what it
    /// affects before committing, so that what it closes or changes is up to date at once (research R5).
    pub fn commit(self) -> Result<(), AppError> {
        let rows = capture::pending_rows(&self.transaction, self.change_id)?;
        // The records the change touches, when what it affects must be replayed.
        let mut replay = None;
        if !rows.is_empty() {
            let logged_rows = without_left_out(&self.transaction, &rows)?;
            let mut composed = compose(&self.transaction, &logged_rows)?;
            unlink_left_out(&self.transaction, &rows, &mut composed)?;
            if !composed.ops.is_empty() {
                // A `start` change describes data from before the log: it is no save that closes anything.
                if self.actor.is_some()
                    && needs_replay(&self.transaction, &rows, &composed.touches)?
                {
                    replay = Some(composed.touches.clone());
                }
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
        // Last: the replay writes in its own capture mode, and what it writes is not part of a change.
        if let Some(touches) = replay {
            replay::replay_touching(&self.transaction, &touches, Cause::Local)?;
        }
        self.transaction.commit()?;
        Ok(())
    }

    /// Commits a change the caller composed, a resolution, and applies it by replaying the log.
    /// Nothing else may be written in the transaction.
    pub(super) fn commit_resolution(self, composed: Composed) -> Result<(), AppError> {
        self.write_change(composed)?;
        self.transaction.execute(
            "UPDATE SyncState SET mode = 'none', currentChange = NULL WHERE id = 1",
            [],
        )?;
        capture::remove(&self.transaction)?;
        replay::rebuild_in(&self.transaction, Cause::Local)?;
        self.transaction.commit()?;
        Ok(())
    }

    /// The rows written so far, and what a resolution of `conflict` composes from them (spec 012 R6).
    pub(super) fn composed_resolution(
        &self,
        conflict: &str,
    ) -> Result<(Vec<PendingRow>, Composed, Extras), AppError> {
        let rows = capture::pending_rows(&self.transaction, self.change_id)?;
        let logged = without_left_out(&self.transaction, &rows)?;
        let (mut composed, extras) = compose_resolution(&self.transaction, &logged, conflict)?;
        unlink_left_out(&self.transaction, &rows, &mut composed)?;
        Ok((rows, composed, extras))
    }

    /// Writes the drafted resolution and replays what it affects, without committing, so that the
    /// caller can read what it gives. Nothing else it wrote may still be there.
    pub(super) fn apply_resolution(
        &self,
        change: &Change,
        heads: &[(String, String)],
    ) -> Result<(), AppError> {
        self.transaction.execute(
            "DELETE FROM PendingOp WHERE changeId = ?1",
            [self.change_id],
        )?;
        self.transaction.execute(
            "UPDATE SyncState SET mode = 'none', currentChange = NULL WHERE id = 1",
            [],
        )?;
        capture::remove(&self.transaction)?;
        self.append(change, heads)?;
        replay::replay_touching(&self.transaction, &change.envelope.touches, Cause::Local)
    }

    /// Applies a part of a resolution without checking it, and captures again what is written next.
    /// For effects that need the data a resolution gives before their normal writes (spec 012 R6).
    /// The caller rolls all of it back to a savepoint; nothing may have been written before it.
    pub(super) fn stage_resolution(&self, change: &Change) -> Result<(), AppError> {
        if !capture::pending_rows(&self.transaction, self.change_id)?.is_empty() {
            return Err(AppError::internal(
                "a resolution is staged before other writes",
            ));
        }
        self.transaction.execute(
            "UPDATE SyncState SET mode = 'none', currentChange = NULL WHERE id = 1",
            [],
        )?;
        capture::remove(&self.transaction)?;
        self.insert(change, &[])?;
        replay::replay_touching(&self.transaction, &change.envelope.touches, Cause::Local)?;
        capture::install(&self.transaction)?;
        self.transaction.execute(
            "UPDATE SyncState SET mode = 'local', currentChange = ?1 WHERE id = 1",
            [self.change_id],
        )?;
        Ok(())
    }

    /// Commits what [`Self::apply_resolution`] wrote.
    pub(super) fn commit_applied(self) -> Result<(), AppError> {
        self.transaction.commit()?;
        Ok(())
    }

    fn write_change(&self, composed: Composed) -> Result<(), AppError> {
        let body =
            body_value(composed.ops).map_err(|error| AppError::internal(error.to_string()))?;
        let change = self.draft(BODY_VERSION, body, composed.touches)?;
        self.append(&change, &composed.heads)
    }

    /// The change this device would write now with `body`. It takes the next number of the device.
    pub(super) fn draft(
        &self,
        version: u32,
        body: serde_json::Value,
        touches: Vec<Touch>,
    ) -> Result<Change, AppError> {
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

        Change::from_envelope(Envelope {
            v: version,
            app: env!("CARGO_PKG_VERSION").to_owned(),
            device: device.device_id,
            seq,
            clock,
            at,
            user: self.actor.as_ref().map(|actor| User {
                id: actor.id.clone(),
                name: actor.user_name.clone(),
            }),
            seen,
            unapplied,
            touches,
            start: self.actor.is_none(),
            proof: None,
            body,
            extra: BTreeMap::new(),
        })
        .map_err(|error| AppError::internal(error.to_string()))
    }

    /// Checks a drafted change and stores it.
    fn append(&self, change: &Change, heads: &[(String, String)]) -> Result<(), AppError> {
        validate::check_local(&self.transaction, change)?;
        self.insert(change, heads)
    }

    fn insert(&self, change: &Change, heads: &[(String, String)]) -> Result<(), AppError> {
        let transaction = &self.transaction;
        let device = identity::ensure_this_device(transaction)?;
        let envelope = &change.envelope;
        let seq = i64::try_from(envelope.seq)
            .map_err(|_| AppError::internal("change seq is too large"))?;
        transaction.execute(
            "INSERT INTO \"Change\" (id, device, seq, clockMs, counter, formatVersion, appVersion, userId, userName, recordedAt, resolves, payload, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'ready')",
            params![
                self.change_id,
                device.local_id,
                seq,
                envelope.clock.ms,
                envelope.clock.counter,
                envelope.v,
                env!("CARGO_PKG_VERSION"),
                self.actor.as_ref().map(|actor| &actor.id),
                self.actor.as_ref().map(|actor| &actor.user_name),
                envelope.at,
                change.may_resolve(),
                change
                    .to_stored()
                    .map_err(|error| AppError::internal(error.to_string()))?,
            ],
        )?;
        for touch in &envelope.touches {
            transaction.execute(
                "INSERT INTO ChangeTouch (recordType, recordId, device, seq, role) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![touch.0, touch.1, device.local_id, seq, touch.2],
            )?;
        }
        for (record_id, field) in heads {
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

/// The records this save created: they are not yet in the log, and are not left out of it.
fn inserted(rows: &[PendingRow]) -> HashSet<(&str, &str)> {
    rows.iter()
        .filter(|row| row.inserted)
        .map(|row| (row.table, row.id.as_str()))
        .collect()
}

/// The rows of `rows` that the change is made of: all but those of records that the upgrade left out of
/// the log ([`start::left_out`]), with their lines and payments, and the movements of their batches.
/// Writing them changes this database only.
fn without_left_out(
    connection: &Connection,
    rows: &[PendingRow],
) -> Result<Vec<PendingRow>, AppError> {
    let new = inserted(rows);
    let mut kept = Vec::new();
    for row in rows {
        // The columns that name the records the row belongs to.
        let owners: &[(&str, &str)] = match row.table {
            "SaleItem" => &[("Sale", "saleId")],
            "PurchaseItem" => &[("Purchase", "purchaseId")],
            "StockMovement" => &[("ProductBatch", "batchId")],
            "Payment" => &[("Sale", "saleId"), ("Purchase", "purchaseId")],
            _ => &[],
        };
        let mut records = Vec::new();
        if owners.is_empty() {
            records.push((row.table, row.id.clone()));
        } else {
            let values = match capture::current_row(connection, row.table, &row.id)? {
                Some(values) => Some(values),
                None if row.inserted => None,
                None => capture::before_row(connection, row.table, &row.id)?,
            };
            for &(table, column) in owners {
                if let Some(Value::Text(id)) = values.as_ref().and_then(|row| row.get(column)) {
                    records.push((table, id.clone()));
                }
            }
        }
        let mut left = false;
        for (table, id) in records {
            left |=
                !new.contains(&(table, id.as_str())) && start::left_out(connection, table, &id)?;
        }
        if !left {
            kept.push(PendingRow {
                table: row.table,
                id: row.id.clone(),
                inserted: row.inserted,
            });
        }
    }
    Ok(kept)
}

/// A movement of a logged batch may be for a sale or purchase that the log does not hold, such as the
/// stock that comes back when one is deleted. The change says nothing of it, or no device could take it.
fn unlink_left_out(
    connection: &Connection,
    rows: &[PendingRow],
    composed: &mut Composed,
) -> Result<(), AppError> {
    let new = inserted(rows);
    let left = |table: &str, id: &Option<String>| -> Result<bool, AppError> {
        match id {
            Some(id) if !new.contains(&(table, id.as_str())) => {
                start::left_out(connection, table, id)
            }
            _ => Ok(false),
        }
    };
    let unlink = |movement: &mut Movement| -> Result<(), AppError> {
        if left("Sale", &movement.sale_id)? {
            movement.sale_id = None;
        }
        if left("Purchase", &movement.purchase_id)? {
            movement.purchase_id = None;
        }
        Ok(())
    };
    for operation in &mut composed.ops {
        match operation {
            Operation::Movement(movement) => {
                if left("Sale", &movement.sale_id)? {
                    movement.sale_id = None;
                }
                if left("Purchase", &movement.purchase_id)? {
                    movement.purchase_id = None;
                }
            }
            Operation::Items(items) => items.movements.iter_mut().try_for_each(unlink)?,
            Operation::Delete(delete) => delete.movements.iter_mut().try_for_each(unlink)?,
            _ => {}
        }
    }
    Ok(())
}

/// Whether a record this save wrote or touched takes part in an unsettled conflict, or has a movement or payment
/// that applies only in part. Deleted rows, cascaded ones included, are among `rows`.
fn needs_replay(
    connection: &Connection,
    rows: &[PendingRow],
    touches: &[Touch],
) -> Result<bool, AppError> {
    // A save that leaves no admin or no inventory makes a conflict that holds one (spec 011).
    for (table, left) in [
        ("User", "SELECT 1 FROM User WHERE role = 'admin'"),
        ("Inventory", "SELECT 1 FROM Inventory"),
    ] {
        if rows.iter().any(|row| row.table == table) {
            let none: bool =
                connection
                    .query_row(&format!("SELECT NOT EXISTS ({left})"), [], |row| row.get(0))?;
            if none {
                return Ok(true);
            }
        }
    }
    // A shop with one device has neither, and pays only for this.
    let any: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM Conflict) OR EXISTS (SELECT 1 FROM AppliedAmount)",
        [],
        |row| row.get(0),
    )?;
    if !any {
        return Ok(false);
    }
    // Who can sign in depends on every admin, not only on the ones in a conflict (spec 011, FR-048).
    if rows.iter().any(|row| row.table == "User") {
        return Ok(true);
    }
    // What the save writes itself, and what it only touches, such as a sale's customer.
    let written: BTreeSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    let ids: BTreeSet<&str> = written
        .iter()
        .copied()
        .chain(
            touches
                .iter()
                // Nearly every save adds to an inventory, which does not edit it.
                .filter(|touch| !(touch.0 == "Inventory" && touch.2 == "child"))
                .map(|touch| touch.1.as_str()),
        )
        .collect();
    // A settled conflict of a record that is only touched calls for nothing (spec 012, research R7):
    // what it left held or partly applied is in `AppliedAmount`. Writing the record itself can change
    // what the conflict lists.
    let mut statement = connection.prepare(
        "SELECT EXISTS (SELECT 1 FROM Conflict
                 WHERE scopeId = ?1 AND (?2 OR state <> 'resolved'))
             OR EXISTS (SELECT 1 FROM ConflictPart p JOIN Conflict c ON c.id = p.conflictId
                 WHERE p.recordId = ?1 AND (?2 OR c.state <> 'resolved'))
             OR EXISTS (SELECT 1 FROM AppliedAmount WHERE recordId = ?1)
             OR EXISTS (SELECT 1 FROM AppliedAmount a JOIN StockMovement m ON m.id = a.recordId
                 WHERE m.batchId = ?1 OR m.saleId = ?1 OR m.purchaseId = ?1)
             OR EXISTS (SELECT 1 FROM AppliedAmount a JOIN Payment p ON p.id = a.recordId
                 WHERE p.saleId = ?1 OR p.purchaseId = ?1)",
    )?;
    for id in ids {
        if statement.query_row(params![id, written.contains(id)], |row| row.get(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A decrease of a batch can find less stock than it needs; the rest is short (research R6). A later
/// increase from the same sale or purchase, or among the batch's corrections, cancels that first. This
/// stores what `movement_id`, an increase of `change`, still adds, before the movement is inserted,
/// which is when the stock trigger reads it. The replay computes the same.
pub(crate) fn cancel_shortage(
    connection: &Connection,
    movement_id: &str,
    batch_id: &str,
    sale_id: Option<&str>,
    purchase_id: Option<&str>,
    change: i64,
) -> Result<(), AppError> {
    let short: i64 = connection.query_row(
        "SELECT COALESCE(SUM(a.applied - m.change), 0) FROM StockMovement m
         JOIN AppliedAmount a ON a.recordId = m.id
         WHERE m.batchId = ?1 AND a.held = 0 AND m.saleId IS ?2 AND m.purchaseId IS ?3",
        params![batch_id, sale_id, purchase_id],
        |row| row.get(0),
    )?;
    let cancelled = change.min(short);
    if cancelled > 0 {
        connection.execute(
            "INSERT INTO AppliedAmount (recordId, applied, held) VALUES (?1, ?2, 0)",
            params![movement_id, change - cancelled],
        )?;
    }
    Ok(())
}

/// Stores what `movement_id`, a decrease that the batch could not take whole, applies, before the
/// movement is inserted (spec 012 R6). The replay computes the same from the log.
pub(crate) fn hold_short(
    connection: &Connection,
    movement_id: &str,
    applied: i64,
) -> Result<(), AppError> {
    connection.execute(
        "INSERT INTO AppliedAmount (recordId, applied, held) VALUES (?1, ?2, 0)",
        params![movement_id, applied],
    )?;
    Ok(())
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
