//! Writes and reads the "needs attention" list (spec 010, FR-044, data-model.md `DataIssue`).
//! Only the ledger writes `DataIssue` rows (research R1).

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};

use crate::error::{AppError, ErrorCode};
use crate::ledger::payments::PaymentTarget;
use crate::ledger::{
    acting_user, parse_stored, reference_text, require_admin, short_date, Actor, DataIssue,
    IssueKind,
};
use crate::time;

/// Whether the batch has an open `negative_stock` issue, which makes its edits admin-only (FR-014).
pub fn has_open_negative_stock(
    transaction: &Transaction<'_>,
    batch_id: &str,
) -> Result<bool, AppError> {
    Ok(transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM DataIssue WHERE kind = 'negative_stock' AND batchId = ?1 AND resolvedAt IS NULL)",
        [batch_id],
        |row| row.get::<_, bool>(0),
    )?)
}

/// Closes the open `negative_stock` issue of a batch, recording the admin who fixed it
/// (data-model.md, "How each kind closes"). The caller checks that the actor is an admin and that the
/// batch is no longer negative, and runs this in the same transaction as the correction.
pub fn close_negative_stock_issue(
    transaction: &Transaction<'_>,
    actor: &Actor,
    batch_id: &str,
) -> Result<(), AppError> {
    transaction.execute(
        "UPDATE DataIssue SET resolvedAt = ?1, resolvedBy = ?2 WHERE kind = 'negative_stock' AND batchId = ?3 AND resolvedAt IS NULL",
        params![time::current_db_time(), actor.id, batch_id],
    )?;
    Ok(())
}

/// Closes the open `paid_out_of_range` issue of a sale or purchase, recording the admin who fixed
/// it (data-model.md, "How each kind closes"). The caller runs this only after an edit that
/// checked `0 <= paid <= total`, in the same transaction as that edit.
pub fn close_paid_out_of_range_issue(
    transaction: &Transaction<'_>,
    actor: &Actor,
    target: PaymentTarget<'_>,
) -> Result<(), AppError> {
    let (column, id) = match target {
        PaymentTarget::Sale(id) => ("saleId", id),
        PaymentTarget::Purchase(id) => ("purchaseId", id),
    };
    transaction.execute(
        &format!("UPDATE DataIssue SET resolvedAt = ?1, resolvedBy = ?2 WHERE kind = 'paid_out_of_range' AND {column} = ?3 AND resolvedAt IS NULL"),
        params![time::current_db_time(), actor.id, id],
    )?;
    Ok(())
}

/// What a starting change shows that needs attention (spec 011, research R7).
pub(crate) enum StartingIssue<'a> {
    NegativeStock(&'a str),
    PaidOutOfRange(PaymentTarget<'a>),
    /// With the paid amount the starting change holds.
    Rounded(PaymentTarget<'a>, f64),
}

/// Lists what a device received in a starting change, as the spec 010 upgrade listed it on the device
/// that made it. The record must still be so (stock below zero, paid out of range), and a record that
/// has ever had an issue of that kind here gets no other, so an acknowledgement or a fix stays.
pub(crate) fn raise_starting_issue(
    connection: &Connection,
    issue: StartingIssue<'_>,
) -> Result<(), AppError> {
    let paid = |target| match target {
        // Table, `DataIssue` column, line table, id.
        PaymentTarget::Sale(id) => ("Sale", "saleId", "SaleItem", id),
        PaymentTarget::Purchase(id) => ("Purchase", "purchaseId", "PurchaseItem", id),
    };
    // Each gives the issue's inventory, kind, column, record and detail. The conditions are those of
    // the spec 010 migration.
    let (column, id, amount, select) = match issue {
        StartingIssue::NegativeStock(id) => (
            "batchId",
            id,
            None,
            "SELECT p.inventoryId, 'negative_stock' AS kind, r.id AS record, ?2 AS detail
             FROM ProductBatch r JOIN Product p ON p.id = r.productId
             WHERE r.id = ?1 AND r.quantity < 0"
                .to_owned(),
        ),
        StartingIssue::PaidOutOfRange(target) => {
            let (table, column, lines, id) = paid(target);
            let select = format!(
                "SELECT r.inventoryId, 'paid_out_of_range' AS kind, r.id AS record, ?2 AS detail
                 FROM \"{table}\" r
                 WHERE r.id = ?1 AND (r.paidAmount < 0 OR r.paidAmount > (COALESCE(
                     (SELECT SUM(l.quantity * l.unitPrice) FROM {lines} l WHERE l.{column} = r.id), 0)
                     - r.discount) + 0.005)"
            );
            (column, id, None, select)
        }
        StartingIssue::Rounded(target, amount) => {
            let (table, column, _, id) = paid(target);
            let select = format!(
                "SELECT r.inventoryId, 'rounded' AS kind, r.id AS record, CAST(?2 AS TEXT) AS detail
                 FROM \"{table}\" r
                 WHERE r.id = ?1 AND ABS(?2 * 100 - ROUND(?2 * 100)) > MAX(ABS(?2 * 100) * 1e-13, 1e-9)"
            );
            (column, id, Some(amount), select)
        }
    };
    connection.execute(
        &format!(
            "INSERT INTO DataIssue (id, inventoryId, kind, {column}, detail, detectedAt)
             SELECT ?3, found.inventoryId, found.kind, found.record, found.detail, ?4
             FROM ({select}) found
             JOIN Inventory i ON i.id = found.inventoryId
             WHERE NOT EXISTS (SELECT 1 FROM DataIssue d WHERE d.kind = found.kind AND d.{column} = found.record)"
        ),
        params![id, amount, uuid::Uuid::new_v4().to_string(), time::current_db_time()],
    )?;
    Ok(())
}

/// Closes the open item of a batch that is no longer below zero: the correction may have been made on
/// another device (FR-046 and spec 010's "closes through a correction"). No user here closed it.
pub(crate) fn close_fixed_negative_stock(
    connection: &Connection,
    batch_id: &str,
) -> Result<(), AppError> {
    connection.execute(
        "UPDATE DataIssue SET resolvedAt = ?1 WHERE kind = 'negative_stock' AND batchId = ?2 AND resolvedAt IS NULL
         AND EXISTS (SELECT 1 FROM ProductBatch WHERE id = ?2 AND quantity >= 0)",
        params![time::current_db_time(), batch_id],
    )?;
    Ok(())
}

/// Closes the open item of a sale or purchase that a change has brought back in range. If it leaves
/// the range again that is a payment conflict, and it must not be listed as well (FR-046).
pub(crate) fn close_fixed_paid_out_of_range(
    connection: &Connection,
    target: PaymentTarget<'_>,
) -> Result<(), AppError> {
    let (column, id) = match target {
        PaymentTarget::Sale(id) => ("saleId", id),
        PaymentTarget::Purchase(id) => ("purchaseId", id),
    };
    connection.execute(
        &format!("UPDATE DataIssue SET resolvedAt = ?1 WHERE kind = 'paid_out_of_range' AND {column} = ?2 AND resolvedAt IS NULL"),
        params![time::current_db_time(), id],
    )?;
    Ok(())
}

/// How many resolved issues the list keeps after the open ones (contracts/ipc-commands.md).
const RESOLVED_LIMIT: u32 = 50;

const ISSUE_COLUMNS: &str = "id, kind, batchId, saleId, purchaseId, detail, detectedAt, resolvedAt";

/// An issue as stored, before its label is built and its kind is parsed.
struct RawIssue {
    id: String,
    kind: String,
    batch_id: Option<String>,
    sale_id: Option<String>,
    purchase_id: Option<String>,
    detail: Option<String>,
    detected_at: String,
    resolved_at: Option<String>,
}

fn read_raw(row: &Row<'_>) -> rusqlite::Result<RawIssue> {
    Ok(RawIssue {
        id: row.get(0)?,
        kind: row.get(1)?,
        batch_id: row.get(2)?,
        sale_id: row.get(3)?,
        purchase_id: row.get(4)?,
        detail: row.get(5)?,
        detected_at: row.get(6)?,
        resolved_at: row.get(7)?,
    })
}

fn load_raw(connection: &Connection, id: &str) -> Result<Option<RawIssue>, AppError> {
    Ok(connection
        .query_row(
            &format!("SELECT {ISSUE_COLUMNS} FROM DataIssue WHERE id = ?1"),
            [id],
            read_raw,
        )
        .optional()?)
}

/// The label: product and batch dates for a batch, or the reference of a sale or purchase.
fn label_for(connection: &Connection, raw: &RawIssue) -> Result<String, AppError> {
    if let Some(batch_id) = &raw.batch_id {
        let row: Option<(String, Option<String>, Option<String>)> = connection
            .query_row(
                "SELECT p.name, b.productionDate, b.expirationDate FROM ProductBatch b JOIN Product p ON p.id = b.productId WHERE b.id = ?1",
                [batch_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        return Ok(
            row.map_or_else(String::new, |(name, production, expiration)| {
                format!(
                    "{name} · {} → {}",
                    short_date(production.as_deref()),
                    short_date(expiration.as_deref())
                )
            }),
        );
    }
    if let Some(sale_id) = &raw.sale_id {
        let row: Option<(String, String)> = connection
            .query_row(
                "SELECT s.date, COALESCE(c.firstname || ' ' || c.lastname, '') FROM Sale s LEFT JOIN Customer c ON c.id = s.customerId WHERE s.id = ?1",
                [sale_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        return row.map_or_else(
            || Ok(String::new()),
            |(date, name)| reference_text(&date, &name, sale_id),
        );
    }
    if let Some(purchase_id) = &raw.purchase_id {
        let row: Option<(String, String)> = connection
            .query_row(
                "SELECT pu.date, COALESCE(pr.name, '') FROM Purchase pu LEFT JOIN Provider pr ON pr.id = pu.providerId WHERE pu.id = ?1",
                [purchase_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        return row.map_or_else(
            || Ok(String::new()),
            |(date, name)| reference_text(&date, &name, purchase_id),
        );
    }
    Ok(String::new())
}

fn to_issue(connection: &Connection, raw: RawIssue) -> Result<DataIssue, AppError> {
    let label = label_for(connection, &raw)?;
    Ok(DataIssue {
        kind: parse_stored::<IssueKind>(&raw.kind)?,
        id: raw.id,
        batch_id: raw.batch_id,
        sale_id: raw.sale_id,
        purchase_id: raw.purchase_id,
        label,
        detail: raw.detail,
        detected_at: raw.detected_at,
        resolved_at: raw.resolved_at,
    })
}

/// The "needs attention" list of an inventory, admin only: open issues first (newest first), then the
/// 50 most recently resolved ones.
pub fn list_data_issues(
    connection: &Connection,
    inventory_id: &str,
    user_id: &str,
) -> Result<Vec<DataIssue>, AppError> {
    require_admin(&acting_user(connection, user_id)?)?;
    let open = raw_issues(
        connection,
        inventory_id,
        "resolvedAt IS NULL ORDER BY detectedAt DESC, id",
    )?;
    let resolved = raw_issues(
        connection,
        inventory_id,
        &format!("resolvedAt IS NOT NULL ORDER BY resolvedAt DESC, id LIMIT {RESOLVED_LIMIT}"),
    )?;
    open.into_iter()
        .chain(resolved)
        .map(|raw| to_issue(connection, raw))
        .collect()
}

fn raw_issues(
    connection: &Connection,
    inventory_id: &str,
    filter: &str,
) -> Result<Vec<RawIssue>, AppError> {
    let mut statement = connection.prepare(&format!(
        "SELECT {ISSUE_COLUMNS} FROM DataIssue WHERE inventoryId = ?1 AND {filter}"
    ))?;
    let rows = statement
        .query_map([inventory_id], read_raw)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Closes a `rounded` or `mismatch` issue, recording the admin (contracts/ipc-commands.md). The other
/// kinds close only through a correction. Acknowledging a closed issue changes nothing.
pub fn acknowledge_data_issue(
    connection: &Connection,
    id: &str,
    user_id: &str,
) -> Result<DataIssue, AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    let actor = acting_user(&transaction, user_id)?;
    require_admin(&actor)?;
    let raw = load_raw(&transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    if raw.resolved_at.is_none() {
        let kind: IssueKind = parse_stored(&raw.kind)?;
        if !matches!(kind, IssueKind::Rounded | IssueKind::Mismatch) {
            return Err(AppError::new(ErrorCode::IssueNotAcknowledgeable));
        }
        transaction.execute(
            "UPDATE DataIssue SET resolvedAt = ?1, resolvedBy = ?2 WHERE id = ?3 AND resolvedAt IS NULL",
            params![time::current_db_time(), actor.id, id],
        )?;
    }
    let updated = load_raw(&transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    let issue = to_issue(&transaction, updated)?;
    transaction.commit()?;
    Ok(issue)
}

/// SQL that is true when the record in `record_column` (a `Sale`, `Purchase` or `ProductBatch` id) has an
/// open issue. It matches the partial index `DataIssue_open_kind_record_key` (migration, spec 010 T006),
/// so the paged lists never scan `DataIssue` (research R13, spec 010 T043).
pub fn has_open_issue_sql(record_column: &str) -> String {
    format!(
        "EXISTS(SELECT 1 FROM DataIssue d WHERE d.resolvedAt IS NULL AND d.kind IN ('negative_stock', 'paid_out_of_range', 'rounded', 'mismatch') AND COALESCE(d.batchId, d.saleId, d.purchaseId) = {record_column})"
    )
}
