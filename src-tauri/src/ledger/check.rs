//! Startup consistency check (spec 010, research R9). It runs after the window is shown and changes
//! no data except adding open `mismatch` issues. The partial unique index on `DataIssue` makes a
//! second run add nothing for a record that is still open, and an acknowledged mismatch is not
//! raised again while its stored and expected values stay the same. A movement or payment that
//! applies only in part counts with its applied amount (spec 011, research R6). A batch below zero,
//! and below the negative stock it was upgraded with, is listed as `negative_stock` (spec 011,
//! data-model.md invariant 3). A record whose inventory is missing, which only old data can hold, is
//! not listed: an issue belongs to an inventory.

use rusqlite::{params, Connection, Transaction, TransactionBehavior};

use crate::error::AppError;
use crate::time;

/// Checks every batch, sale and purchase against its movements and payments, and every batch against the
/// lowest quantity it may have. Returns how many records are wrong, including those that already have an
/// open issue.
pub fn run(connection: &Connection) -> Result<usize, AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    let mut found = 0;

    let batches = mismatches(
        &transaction,
        "SELECT b.id, p.inventoryId, CAST(b.quantity AS TEXT), CAST(COALESCE(SUM(COALESCE(a.applied, m.change)), 0) AS TEXT)
         FROM ProductBatch b
         JOIN Product p ON p.id = b.productId
         JOIN Inventory i ON i.id = p.inventoryId
         LEFT JOIN StockMovement m ON m.batchId = b.id
         LEFT JOIN AppliedAmount a ON a.recordId = m.id
         GROUP BY b.id
         HAVING b.quantity <> COALESCE(SUM(COALESCE(a.applied, m.change)), 0)",
    )?;
    for (id, inventory_id, stored, expected) in &batches {
        insert_mismatch(
            &transaction,
            inventory_id,
            Target::Batch(id),
            stored,
            expected,
        )?;
    }
    let below = below_floor(&transaction)?;
    for (id, inventory_id) in &below {
        insert_below_floor(&transaction, inventory_id, id)?;
    }
    found += batches.len()
        + below
            .iter()
            .filter(|(id, _)| !batches.iter().any(|batch| batch.0 == *id))
            .count();

    let sales = mismatches(
        &transaction,
        "SELECT s.id, s.inventoryId, printf('%.2f', ROUND(s.paidAmount * 100) / 100.0), printf('%.2f', COALESCE(SUM(COALESCE(a.applied, p.amountCents)), 0) / 100.0)
         FROM Sale s
         JOIN Inventory i ON i.id = s.inventoryId
         LEFT JOIN Payment p ON p.saleId = s.id
         LEFT JOIN AppliedAmount a ON a.recordId = p.id
         GROUP BY s.id
         HAVING CAST(ROUND(s.paidAmount * 100) AS INTEGER) <> COALESCE(SUM(COALESCE(a.applied, p.amountCents)), 0)",
    )?;
    for (id, inventory_id, stored, expected) in &sales {
        insert_mismatch(
            &transaction,
            inventory_id,
            Target::Sale(id),
            stored,
            expected,
        )?;
    }
    found += sales.len();

    let purchases = mismatches(
        &transaction,
        "SELECT pu.id, pu.inventoryId, printf('%.2f', ROUND(pu.paidAmount * 100) / 100.0), printf('%.2f', COALESCE(SUM(COALESCE(a.applied, p.amountCents)), 0) / 100.0)
         FROM Purchase pu
         JOIN Inventory i ON i.id = pu.inventoryId
         LEFT JOIN Payment p ON p.purchaseId = pu.id
         LEFT JOIN AppliedAmount a ON a.recordId = p.id
         GROUP BY pu.id
         HAVING CAST(ROUND(pu.paidAmount * 100) AS INTEGER) <> COALESCE(SUM(COALESCE(a.applied, p.amountCents)), 0)",
    )?;
    for (id, inventory_id, stored, expected) in &purchases {
        insert_mismatch(
            &transaction,
            inventory_id,
            Target::Purchase(id),
            stored,
            expected,
        )?;
    }
    found += purchases.len();

    transaction.commit()?;
    Ok(found)
}

/// The `(batch id, inventory id)` of every batch below 0 and below its baseline: only a batch upgraded
/// below zero may be there, and no further down.
fn below_floor(transaction: &Transaction<'_>) -> Result<Vec<(String, String)>, AppError> {
    let mut statement = transaction.prepare(
        "SELECT b.id, p.inventoryId
         FROM ProductBatch b
         JOIN Product p ON p.id = b.productId
         JOIN Inventory i ON i.id = p.inventoryId
         LEFT JOIN BatchBaseline base ON base.batchId = b.id
         WHERE b.quantity < MIN(COALESCE(base.quantity, 0), 0)",
    )?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Lists a batch below its floor as spec 010 lists negative stock: a stock correction closes it.
fn insert_below_floor(
    transaction: &Transaction<'_>,
    inventory_id: &str,
    batch_id: &str,
) -> Result<(), AppError> {
    transaction.execute(
        "INSERT OR IGNORE INTO DataIssue (id, inventoryId, kind, batchId, detectedAt)
         VALUES (?1, ?2, 'negative_stock', ?3, ?4)",
        params![
            uuid::Uuid::new_v4().to_string(),
            inventory_id,
            batch_id,
            time::current_db_time(),
        ],
    )?;
    Ok(())
}

/// The record a mismatch belongs to.
enum Target<'a> {
    Batch(&'a str),
    Sale(&'a str),
    Purchase(&'a str),
}

/// Rows of `(record id, inventory id, stored value, value the records add up to)`, both as text:
/// a whole number for stock, an amount with two decimals for money.
fn mismatches(
    transaction: &Transaction<'_>,
    query: &str,
) -> Result<Vec<(String, String, String, String)>, AppError> {
    let mut statement = transaction.prepare(query)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn insert_mismatch(
    transaction: &Transaction<'_>,
    inventory_id: &str,
    target: Target<'_>,
    stored: &str,
    expected: &str,
) -> Result<(), AppError> {
    let (batch_id, sale_id, purchase_id) = match target {
        Target::Batch(id) => (Some(id), None, None),
        Target::Sale(id) => (None, Some(id), None),
        Target::Purchase(id) => (None, None, Some(id)),
    };
    // Language-neutral on purpose: the app words it in the user's language ("stored|expected").
    let detail = format!("{stored}|{expected}");
    // An admin's acknowledgement of these exact values is kept: the same disagreement is not raised
    // again at the next start. Different values are a new disagreement and open a new issue.
    transaction.execute(
        "INSERT OR IGNORE INTO DataIssue (id, inventoryId, kind, batchId, saleId, purchaseId, detail, detectedAt)
         SELECT ?1, ?2, 'mismatch', ?3, ?4, ?5, ?6, ?7
         WHERE NOT EXISTS (
             SELECT 1 FROM DataIssue d
             WHERE d.kind = 'mismatch' AND d.resolvedAt IS NOT NULL AND d.detail = ?6
               AND COALESCE(d.batchId, d.saleId, d.purchaseId) = COALESCE(?3, ?4, ?5)
         )",
        params![
            uuid::Uuid::new_v4().to_string(),
            inventory_id,
            batch_id,
            sale_id,
            purchase_id,
            detail,
            time::current_db_time(),
        ],
    )?;
    Ok(())
}
