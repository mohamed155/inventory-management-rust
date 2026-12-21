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
