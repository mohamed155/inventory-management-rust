//! Writes stock movements (spec 010, FR-010 to FR-015, research R1, R2, R10).

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;

use crate::error::{AppError, ErrorCode};
use crate::ledger::{reference_text, Actor, MovementType, OnProblem};
use crate::sync::format::{Change, Movement, Operation};
use crate::sync::transaction::{cancel_shortage, hold_short};
use crate::time;

/// Longest stored note, in characters (data-model.md `StockMovement.note`).
pub const MAX_NOTE_CHARS: usize = 500;

/// The sale or purchase that caused a movement. Links point to the header, never a line (research R2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MovementLink<'a> {
    None,
    Sale(&'a str),
    Purchase(&'a str),
}

/// Records one stock change of `batch_id` in the caller's transaction.
///
/// A zero change saves nothing. The change is refused with `INSUFFICIENT_STOCK` when it would
/// take the batch below 0, or lower a batch that is already negative (FR-012, research R3). The
/// database trigger applies the change to `ProductBatch.quantity` after the insert.
pub fn record_movement(
    transaction: &Transaction<'_>,
    actor: &Actor,
    batch_id: &str,
    change: i64,
    movement_type: MovementType,
    note: Option<&str>,
    link: MovementLink<'_>,
) -> Result<(), AppError> {
    let movement = NewMovement {
        batch_id,
        change,
        movement_type,
        note,
        link,
    };
    write_movement(transaction, actor, movement, OnProblem::Refuse).map(|_| ())
}

/// [`record_movement`] for a resolution (spec 012 R6). With [`OnProblem::Report`], a change that the
/// batch cannot take is recorded whole but applied only down to 0, and the units missing are returned.
pub(crate) fn record_movement_on(
    transaction: &Transaction<'_>,
    actor: &Actor,
    batch_id: &str,
    change: i64,
    movement_type: MovementType,
    link: MovementLink<'_>,
    on: OnProblem,
) -> Result<i64, AppError> {
    let movement = NewMovement {
        batch_id,
        change,
        movement_type,
        note: None,
        link,
    };
    write_movement(transaction, actor, movement, on)
}

struct NewMovement<'a> {
    batch_id: &'a str,
    change: i64,
    movement_type: MovementType,
    note: Option<&'a str>,
    link: MovementLink<'a>,
}

/// The units the batch holds, and the units a change of it finds missing.
fn shortfall(
    transaction: &Transaction<'_>,
    batch_id: &str,
    change: i64,
    on: OnProblem,
) -> Result<(i64, i64), AppError> {
    let (current, product_id): (i64, String) = transaction
        .query_row(
            "SELECT quantity, productId FROM ProductBatch WHERE id = ?1",
            [batch_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    let next = current + change;
    if next >= 0 || next >= current {
        return Ok((current, 0));
    }
    match on {
        // The detail names the product, like every other INSUFFICIENT_STOCK error, because the
        // frontend looks the line up by product.
        OnProblem::Refuse => Err(AppError::with_detail(
            ErrorCode::InsufficientStock,
            format!("{product_id}:{current}"),
        )),
        OnProblem::Report => Ok((current, -change - current.max(0))),
    }
}

fn write_movement(
    transaction: &Transaction<'_>,
    actor: &Actor,
    movement: NewMovement<'_>,
    on: OnProblem,
) -> Result<i64, AppError> {
    let NewMovement {
        batch_id,
        change,
        movement_type,
        note,
        link,
    } = movement;
    if change == 0 {
        return Ok(0);
    }

    let (current, missing) = shortfall(transaction, batch_id, change, on)?;
    let reference = link_reference(transaction, link)?;
    let (sale_id, purchase_id) = match link {
        MovementLink::None => (None, None),
        MovementLink::Sale(id) => (Some(id), None),
        MovementLink::Purchase(id) => (None, Some(id)),
    };
    let note = trimmed_note(note);
    let id = Uuid::new_v4().to_string();
    if change > 0 {
        // Stock that never left, because the batch ran short, does not come back.
        cancel_shortage(transaction, &id, batch_id, sale_id, purchase_id, change)?;
    } else if missing > 0 {
        hold_short(transaction, &id, -current.max(0))?;
    }

    transaction.execute(
        "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, note, saleId, purchaseId, reference, beforeUpgrade) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0)",
        params![
            id,
            batch_id,
            change,
            movement_type.as_str(),
            time::current_db_time(),
            actor.id,
            actor.user_name,
            note,
            sale_id,
            purchase_id,
            reference,
        ],
    )?;
    Ok(missing)
}

/// Why a resolution corrects a batch (data-model.md `StockMovement.purpose`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// The goods had been handed over: the units cover the shortage.
    HandedOver,
    /// One half of taking units from another batch.
    OtherBatch,
    /// The real count, entered by an admin.
    Recount,
}

impl Purpose {
    const fn as_str(self) -> &'static str {
        match self {
            Self::HandedOver => "handed_over",
            Self::OtherBatch => "other_batch",
            Self::Recount => "recount",
        }
    }
}

/// A stock correction that a resolution of `conflict_id` makes (spec 012 R4). A zero change saves
/// nothing, and a decrease is refused like any other. `CHOICE_NOT_AVAILABLE` for goods handed over
/// that are not an increase.
pub fn record_covering(
    transaction: &Transaction<'_>,
    actor: &Actor,
    batch_id: &str,
    change: i64,
    purpose: Purpose,
    conflict_id: &str,
) -> Result<(), AppError> {
    if change == 0 {
        return Ok(());
    }
    if purpose == Purpose::HandedOver && change < 0 {
        return Err(AppError::new(ErrorCode::ChoiceNotAvailable));
    }
    shortfall(transaction, batch_id, change, OnProblem::Refuse)?;
    let id = Uuid::new_v4().to_string();
    if change > 0 {
        cancel_shortage(transaction, &id, batch_id, None, None, change)?;
    }
    transaction.execute(
        "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, beforeUpgrade, purpose, conflictId) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9)",
        params![
            id,
            batch_id,
            change,
            MovementType::StockCorrection.as_str(),
            time::current_db_time(),
            actor.id,
            actor.user_name,
            purpose.as_str(),
            conflict_id,
        ],
    )?;
    Ok(())
}

/// Writes back a movement exactly as a logged change holds it (spec 011, replay). Only for capture mode
/// `apply`: the stock trigger is silent there, and replay sets the batch quantity itself.
pub(crate) fn restore(
    connection: &rusqlite::Connection,
    movement: &Movement,
    mark: &crate::sync::format::Mark,
) -> Result<(), AppError> {
    connection.execute(
        "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, note, saleId, purchaseId, reference, beforeUpgrade, conflictId, purpose) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            movement.id,
            movement.batch_id,
            movement.change,
            movement.kind,
            movement.created_at,
            movement.user_id,
            movement.user_name,
            movement.note,
            movement.sale_id,
            movement.purchase_id,
            movement.reference,
            movement.before_upgrade,
            mark.conflict_id,
            mark.purpose,
        ],
    )?;
    Ok(())
}

/// Trims a note and keeps at most `MAX_NOTE_CHARS` characters; an empty note is stored as NULL.
pub fn trimmed_note(note: Option<&str>) -> Option<String> {
    let trimmed = note?.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(MAX_NOTE_CHARS).collect())
    }
}

fn link_reference(
    transaction: &Transaction<'_>,
    link: MovementLink<'_>,
) -> Result<Option<String>, AppError> {
    match link {
        MovementLink::None => Ok(None),
        MovementLink::Sale(id) => {
            let (date, first, last): (String, String, String) = transaction
                .query_row(
                    "SELECT s.date, c.firstname, c.lastname FROM Sale s JOIN Customer c ON c.id = s.customerId WHERE s.id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?
                .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
            reference_text(&date, &format!("{first} {last}"), id).map(Some)
        }
        MovementLink::Purchase(id) => {
            let (date, name): (String, String) = transaction
                .query_row(
                    "SELECT p.date, pr.name FROM Purchase p JOIN Provider pr ON pr.id = p.providerId WHERE p.id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
            reference_text(&date, &name, id).map(Some)
        }
    }
}

/// The movements of one batch, newest first, each with what it applied and the quantity after it
/// (contracts/ipc-commands.md). Held movements are left out (spec 011, research R6). The order is the one
/// the quantity is computed in, so a cause comes before its effect whatever the device clocks said.
/// A sale or purchase link is kept only while that sale or purchase exists; the reference stays.
pub fn batch_history(
    connection: &rusqlite::Connection,
    batch_id: &str,
) -> Result<Vec<crate::ledger::BatchMovement>, AppError> {
    type Raw = (
        String,
        String,
        String,
        i32,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        bool,
        Option<String>,
        Option<String>,
    );
    let mut statement = connection.prepare(
        "SELECT m.id, m.createdAt, m.type, COALESCE(a.applied, m.change), m.userName, m.note,
                CASE WHEN s.id IS NOT NULL THEN m.saleId END,
                CASE WHEN p.id IS NOT NULL THEN m.purchaseId END,
                m.reference, m.beforeUpgrade, m.purpose, m.conflictId
         FROM StockMovement m
         LEFT JOIN Sale s ON s.id = m.saleId
         LEFT JOIN Purchase p ON p.id = m.purchaseId
         LEFT JOIN AppliedAmount a ON a.recordId = m.id
         WHERE m.batchId = ?1 AND a.held IS NOT 1
         ORDER BY m.createdAt, m.rowid",
    )?;
    let mut rows = statement
        .query_map([batch_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
                row.get(11)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<Raw>>>()?;
    let order = agreed_order(connection, batch_id)?;
    // Stable: movements the log gives no place, the starting ones, stay first and in their own order.
    rows.sort_by_key(|row| order.get(&row.0));

    let mut quantity = 0;
    let mut history = Vec::with_capacity(rows.len());
    for (
        id,
        created_at,
        kind,
        change,
        user_name,
        note,
        sale_id,
        purchase_id,
        reference,
        before_upgrade,
        purpose,
        conflict_entry_id,
    ) in rows
    {
        quantity += change;
        history.push(crate::ledger::BatchMovement {
            id,
            created_at,
            movement_type: crate::ledger::parse_stored(&kind)?,
            change,
            resulting_quantity: quantity,
            user_name,
            note,
            sale_id,
            purchase_id,
            reference,
            before_upgrade,
            purpose: purpose
                .as_deref()
                .map(crate::ledger::parse_stored)
                .transpose()?,
            conflict_entry_id,
        });
    }
    history.reverse();
    Ok(history)
}

/// The place of a movement in the agreed order: its change's clock and device, then its place in it.
type Place = (i64, i64, String, usize);

/// The places of the movements that the applied changes touching `batch_id` hold. Starting changes are
/// left out: what they hold comes before every other movement, in the order it was recorded.
fn agreed_order(
    connection: &rusqlite::Connection,
    batch_id: &str,
) -> Result<HashMap<String, Place>, AppError> {
    let mut statement = connection.prepare(
        "SELECT c.payload, c.clockMs, c.counter, d.deviceId FROM \"Change\" c
         JOIN Device d ON d.localId = c.device
         WHERE c.status = 'ready' AND (c.device, c.seq) IN
             (SELECT device, seq FROM ChangeTouch WHERE recordType = 'ProductBatch' AND recordId = ?1)
         ORDER BY c.clockMs, c.counter, d.deviceId",
    )?;
    let mut rows = statement.query([batch_id])?;
    let unreadable = |_| AppError::internal("a stored change cannot be read");
    let mut places = HashMap::new();
    while let Some(row) = rows.next()? {
        let payload: Vec<u8> = row.get(0)?;
        let change = Change::from_stored(&payload).map_err(unreadable)?;
        if change.envelope.start {
            continue;
        }
        let (clock, counter, device): (i64, i64, String) = (row.get(1)?, row.get(2)?, row.get(3)?);
        let mut ids = Vec::new();
        movement_ids(change.effects().map_err(unreadable)?, &mut ids);
        for (index, id) in ids.into_iter().enumerate() {
            places
                .entry(id)
                .or_insert_with(|| (clock, counter, device.clone(), index));
        }
    }
    Ok(places)
}

/// The IDs of the movements `operations` record, in the order they apply.
fn movement_ids(operations: Vec<Operation>, ids: &mut Vec<String>) {
    for operation in operations {
        match operation {
            Operation::Items(items) => ids.extend(items.movements.into_iter().map(|m| m.id)),
            Operation::Delete(delete) => ids.extend(delete.movements.into_iter().map(|m| m.id)),
            Operation::Baseline(baseline) => {
                ids.extend(baseline.movements.into_iter().map(|m| m.id))
            }
            Operation::Movement(movement) => ids.push(movement.id),
            Operation::Resolve(resolve) => movement_ids(resolve.ops, ids),
            Operation::Create { .. } | Operation::Set { .. } | Operation::Payment(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;

    fn actor() -> Actor {
        Actor {
            id: "u1".to_owned(),
            user_name: "owner".to_owned(),
            is_admin: true,
        }
    }

    /// Minimal tables for the Rust rules only. Stock is always 0 here: the single-writer rule
    /// (tests/single_writer.rs) forbids seeding quantities, so stock-dependent cases such as
    /// allocation and negative batches are covered by the integration tests.
    fn connection() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE ProductBatch (id TEXT PRIMARY KEY, productId TEXT NOT NULL, quantity INTEGER NOT NULL);
                 CREATE TABLE StockMovement (id TEXT PRIMARY KEY, batchId TEXT NOT NULL, change INTEGER NOT NULL, type TEXT NOT NULL, createdAt TEXT NOT NULL, userId TEXT, userName TEXT, note TEXT, saleId TEXT, purchaseId TEXT, reference TEXT, beforeUpgrade INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE AppliedAmount (recordId TEXT PRIMARY KEY, applied INTEGER NOT NULL, held INTEGER NOT NULL);
                 CREATE TABLE Customer (id TEXT PRIMARY KEY, firstname TEXT NOT NULL, lastname TEXT NOT NULL);
                 CREATE TABLE Sale (id TEXT PRIMARY KEY, customerId TEXT NOT NULL, date TEXT NOT NULL);
                 CREATE TABLE Provider (id TEXT PRIMARY KEY, name TEXT NOT NULL);
                 CREATE TABLE Purchase (id TEXT PRIMARY KEY, providerId TEXT NOT NULL, date TEXT NOT NULL);
                 INSERT INTO Customer VALUES ('c1', 'Sara', 'Hassan');
                 INSERT INTO Sale VALUES ('sale-0123456789', 'c1', '2026-05-09T00:00:00.000+00:00');
                 INSERT INTO Provider VALUES ('p1', 'Nile Supplies');
                 INSERT INTO Purchase VALUES ('purchase-abcdef', 'p1', '2026-02-01T00:00:00.000+00:00');
                 INSERT INTO ProductBatch (id, productId, quantity) VALUES ('b1', 'product-1', 0);",
            )
            .unwrap();
        connection
    }

    fn movement_count(connection: &Connection) -> i64 {
        connection
            .query_row("SELECT COUNT(*) FROM StockMovement", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn zero_change_saves_nothing() {
        let mut connection = connection();
        let transaction = connection.transaction().unwrap();

        record_movement(
            &transaction,
            &actor(),
            "b1",
            0,
            MovementType::StockCorrection,
            None,
            MovementLink::None,
        )
        .unwrap();

        assert_eq!(movement_count(&transaction), 0);
    }

    #[test]
    fn sale_return_movement_copies_user_and_builds_sale_reference() {
        let mut connection = connection();
        let transaction = connection.transaction().unwrap();

        record_movement(
            &transaction,
            &actor(),
            "b1",
            3,
            MovementType::SaleDeleted,
            None,
            MovementLink::Sale("sale-0123456789"),
        )
        .unwrap();

        let row: (String, String, String, String, String, Option<String>) = transaction
            .query_row(
                "SELECT type, userName, userId, saleId, reference, purchaseId FROM StockMovement",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(row.0, "sale_deleted");
        assert_eq!(row.1, "owner");
        assert_eq!(row.2, "u1");
        assert_eq!(row.3, "sale-0123456789");
        assert_eq!(row.4, "2026-05-09 · Sara Hassan · #sale-012");
        assert_eq!(row.5, None);
    }

    #[test]
    fn purchase_movement_references_the_provider_name() {
        let mut connection = connection();
        let transaction = connection.transaction().unwrap();

        record_movement(
            &transaction,
            &actor(),
            "b1",
            4,
            MovementType::PurchaseReceived,
            None,
            MovementLink::Purchase("purchase-abcdef"),
        )
        .unwrap();

        let reference: String = transaction
            .query_row("SELECT reference FROM StockMovement", [], |row| row.get(0))
            .unwrap();
        assert_eq!(reference, "2026-02-01 · Nile Supplies · #purchase");
    }

    #[test]
    fn note_is_trimmed_and_limited_to_500_characters() {
        assert_eq!(
            trimmed_note(Some("  damaged box  ")),
            Some("damaged box".to_owned())
        );
        assert_eq!(trimmed_note(Some("   ")), None);
        assert_eq!(trimmed_note(None), None);
        let long = "ع".repeat(600);
        let kept = trimmed_note(Some(&long)).unwrap();
        assert_eq!(kept.chars().count(), MAX_NOTE_CHARS);
    }

    #[test]
    fn removing_stock_the_batch_does_not_hold_is_insufficient_stock() {
        let mut connection = connection();
        let transaction = connection.transaction().unwrap();

        let error = record_movement(
            &transaction,
            &actor(),
            "b1",
            -1,
            MovementType::Sale,
            None,
            MovementLink::None,
        )
        .unwrap_err();

        assert_eq!(error.code, ErrorCode::InsufficientStock);
        // The detail names the product, not the batch, so the frontend can find the line.
        assert_eq!(error.detail.as_deref(), Some("product-1:0"));
        assert_eq!(movement_count(&transaction), 0);
    }

    #[test]
    fn unknown_batch_is_not_found() {
        let mut connection = connection();
        let transaction = connection.transaction().unwrap();

        let error = record_movement(
            &transaction,
            &actor(),
            "missing",
            1,
            MovementType::StockCorrection,
            None,
            MovementLink::None,
        )
        .unwrap_err();

        assert_eq!(error.code, ErrorCode::NotFound);
    }
}
