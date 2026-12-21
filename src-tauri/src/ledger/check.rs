//! Startup consistency check (spec 010, research R9). It runs after the window is shown and changes
//! no data except adding open `mismatch` issues. The partial unique index on `DataIssue` makes a
//! second run add nothing for a record that is still open, and an acknowledged mismatch is not
//! raised again while its stored and expected values stay the same.

use rusqlite::{params, Connection, Transaction, TransactionBehavior};

use crate::error::AppError;
use crate::time;

/// Checks every batch, sale and purchase against its movements and payments. Returns how many records
/// disagree with them, including those that already have an open issue.
pub fn run(connection: &Connection) -> Result<usize, AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    let mut found = 0;

    let batches = mismatches(
        &transaction,
        "SELECT b.id, p.inventoryId, CAST(b.quantity AS TEXT), CAST(COALESCE(SUM(m.change), 0) AS TEXT)
         FROM ProductBatch b
         JOIN Product p ON p.id = b.productId
         LEFT JOIN StockMovement m ON m.batchId = b.id
         GROUP BY b.id
         HAVING b.quantity <> COALESCE(SUM(m.change), 0)",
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
    found += batches.len();

    let sales = mismatches(
        &transaction,
        "SELECT s.id, s.inventoryId, printf('%.2f', ROUND(s.paidAmount * 100) / 100.0), printf('%.2f', COALESCE(SUM(p.amountCents), 0) / 100.0)
         FROM Sale s
         LEFT JOIN Payment p ON p.saleId = s.id
         GROUP BY s.id
         HAVING CAST(ROUND(s.paidAmount * 100) AS INTEGER) <> COALESCE(SUM(p.amountCents), 0)",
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
        "SELECT pu.id, pu.inventoryId, printf('%.2f', ROUND(pu.paidAmount * 100) / 100.0), printf('%.2f', COALESCE(SUM(p.amountCents), 0) / 100.0)
         FROM Purchase pu
         LEFT JOIN Payment p ON p.purchaseId = pu.id
         GROUP BY pu.id
         HAVING CAST(ROUND(pu.paidAmount * 100) AS INTEGER) <> COALESCE(SUM(p.amountCents), 0)",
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
