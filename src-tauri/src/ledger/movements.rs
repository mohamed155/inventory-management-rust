//! Writes stock movements (spec 010, FR-010 to FR-015, research R1, R2, R10).

use rusqlite::{params, OptionalExtension, Transaction};
use uuid::Uuid;

use crate::error::{AppError, ErrorCode};
use crate::ledger::{reference_text, Actor, MovementType};
use crate::sync::format::Movement;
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
    if change == 0 {
        return Ok(());
    }

    let (current, product_id): (i64, String) = transaction
        .query_row(
            "SELECT quantity, productId FROM ProductBatch WHERE id = ?1",
            [batch_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    let next = current + change;
    if next < 0 && next < current {
        // The detail names the product, like every other INSUFFICIENT_STOCK error, because the
        // frontend looks the line up by product.
        return Err(AppError::with_detail(
            ErrorCode::InsufficientStock,
            format!("{product_id}:{current}"),
        ));
    }

    let reference = link_reference(transaction, link)?;
    let (sale_id, purchase_id) = match link {
        MovementLink::None => (None, None),
        MovementLink::Sale(id) => (Some(id), None),
        MovementLink::Purchase(id) => (None, Some(id)),
    };
    let note = trimmed_note(note);

    transaction.execute(
        "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, note, saleId, purchaseId, reference, beforeUpgrade) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0)",
        params![
            Uuid::new_v4().to_string(),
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
    Ok(())
}

/// Writes back a movement exactly as a logged change holds it (spec 011, replay). Only for capture mode
/// `apply`: the stock trigger is silent there, and replay sets the batch quantity itself.
pub(crate) fn restore(
    connection: &rusqlite::Connection,
    movement: &Movement,
) -> Result<(), AppError> {
    connection.execute(
        "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, note, saleId, purchaseId, reference, beforeUpgrade) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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

/// The movements of one batch, newest first, each with the quantity after it (contracts/ipc-commands.md).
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
        i32,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        bool,
    );
    let mut statement = connection.prepare(
        "SELECT id, createdAt, type, change, resulting, userName, note, saleId, purchaseId, reference, beforeUpgrade FROM (
            SELECT m.rowid AS rid, m.id, m.createdAt, m.type, m.change,
                   SUM(m.change) OVER (ORDER BY m.createdAt, m.rowid) AS resulting,
                   m.userName, m.note,
                   CASE WHEN s.id IS NOT NULL THEN m.saleId END AS saleId,
                   CASE WHEN p.id IS NOT NULL THEN m.purchaseId END AS purchaseId,
                   m.reference, m.beforeUpgrade
            FROM StockMovement m
            LEFT JOIN Sale s ON s.id = m.saleId
            LEFT JOIN Purchase p ON p.id = m.purchaseId
            WHERE m.batchId = ?1
         ) ORDER BY createdAt DESC, rid DESC",
    )?;
    let rows = statement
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
            ))
        })?
        .collect::<rusqlite::Result<Vec<Raw>>>()?;
    rows.into_iter()
        .map(
            |(
                id,
                created_at,
                kind,
                change,
                resulting,
                user_name,
                note,
                sale_id,
                purchase_id,
                reference,
                before_upgrade,
            )| {
                Ok(crate::ledger::BatchMovement {
                    id,
                    created_at,
                    movement_type: crate::ledger::parse_stored(&kind)?,
                    change,
                    resulting_quantity: resulting,
                    user_name,
                    note,
                    sale_id,
                    purchase_id,
                    reference,
                    before_upgrade,
                })
            },
        )
        .collect()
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
