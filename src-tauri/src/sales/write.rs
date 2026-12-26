use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use uuid::Uuid;

use crate::contacts::{classify_constraint, ConstraintKind};
use crate::customers::{self, CustomerInput};
use crate::error::{AppError, ErrorCode};
use crate::ledger::issues::close_paid_out_of_range_issue;
use crate::ledger::movements::{record_movement, record_movement_on, MovementLink};
use crate::ledger::payments::{record_payment, to_cents, PaymentTarget};
use crate::ledger::{
    acting_user, require_admin, Actor, MovementType, OnProblem, PaymentKind, Problem,
};
use crate::sync::transaction::LoggedTransaction;
use crate::time;

use super::{Sale, SaleInput, SaleLineInput, SalePaymentInput};

fn read_sale(row: &Row<'_>) -> rusqlite::Result<Sale> {
    Ok(Sale {
        id: row.get(0)?,
        user_id: row.get(1)?,
        customer_id: row.get(2)?,
        inventory_id: row.get(3)?,
        paid_amount: row.get(4)?,
        discount: row.get(5)?,
        date: row.get(6)?,
        pay_due_date: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn bridge_sale(mut sale: Sale) -> Result<Sale, AppError> {
    sale.date = bridge_date(&sale.date)?;
    sale.pay_due_date = bridge_date(&sale.pay_due_date)?;
    sale.created_at = bridge_date(&sale.created_at)?;
    sale.updated_at = bridge_date(&sale.updated_at)?;
    Ok(sale)
}

fn bridge_date(value: &str) -> Result<String, AppError> {
    time::parse_db(&Value::Text(value.to_owned()))
        .map(time::to_bridge)
        .map_err(|error| AppError::with_detail(ErrorCode::Database, error.to_string()))
}

fn storage_date(value: &str) -> Result<String, AppError> {
    time::parse_db(&Value::Text(value.to_owned()))
        .map(time::now_db)
        .map_err(|error| AppError::internal(error.to_string()))
}

fn sale_by_id(connection: &Connection, id: &str) -> Result<Sale, AppError> {
    let sale = connection
        .query_row(
            "SELECT id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt FROM Sale WHERE id=?1",
            [id],
            read_sale,
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    bridge_sale(sale)
}

fn map_foreign_key_error(error: rusqlite::Error) -> AppError {
    if classify_constraint(&error) == Some(ConstraintKind::ForeignKey)
        || error.to_string() == "FOREIGN KEY constraint failed"
    {
        AppError::new(ErrorCode::NotFound)
    } else {
        AppError::from(error)
    }
}

/// Largest difference the money rules allow between two amounts in currency units (spec 4 and 5).
const MONEY_TOLERANCE: f64 = 0.005;

/// The sale total in currency units: lines less the discount.
fn total_of(input: &SaleInput) -> f64 {
    let gross: f64 = input
        .products
        .iter()
        .map(|line| f64::from(line.quantity) * line.unit_price)
        .sum();
    gross - input.discount.unwrap_or(0.0)
}

/// Refuses a paid amount below zero or above the total (spec 010 story 2, AC5).
fn check_paid(paid_cents: i64, total: f64) -> Result<(), AppError> {
    if paid_cents < 0 {
        return Err(AppError::new(ErrorCode::PaidBelowZero));
    }
    if cents_to_units(paid_cents) > total + MONEY_TOLERANCE {
        return Err(AppError::new(ErrorCode::PaidExceedsTotal));
    }
    Ok(())
}

fn cents_to_units(cents: i64) -> f64 {
    cents as f64 / 100.0
}

/// The sum of the applied payments of this sale, in cents. The payments are the source of truth; a
/// merge can hold one, which `AppliedAmount` records.
fn paid_cents(transaction: &Transaction<'_>, sale_id: &str) -> Result<i64, AppError> {
    Ok(transaction.query_row(
        "SELECT COALESCE(SUM(COALESCE(a.applied, p.amountCents)), 0) FROM Payment p
         LEFT JOIN AppliedAmount a ON a.recordId = p.id WHERE p.saleId=?1",
        [sale_id],
        |row| row.get(0),
    )?)
}

/// A sale with an open `paid_out_of_range` or `rounded` issue can be changed only by an admin.
fn require_admin_when_flagged(
    transaction: &Transaction<'_>,
    actor: &Actor,
    sale_id: &str,
) -> Result<(), AppError> {
    let flagged: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM DataIssue WHERE saleId=?1 AND resolvedAt IS NULL AND kind IN ('paid_out_of_range', 'rounded'))",
        [sale_id],
        |row| row.get(0),
    )?;
    if flagged {
        require_admin(actor)
    } else {
        Ok(())
    }
}

/// A negative price is allowed only on a line that the sale already holds for that product at that
/// price: old data may have one, and editing the sale must not be refused for it.
fn require_prices(
    transaction: &Transaction<'_>,
    sale_id: &str,
    lines: &[SaleLineInput],
) -> Result<(), AppError> {
    if lines.iter().all(|line| line.unit_price >= 0.0) {
        return Ok(());
    }
    let stored = stored_lines(transaction, sale_id)?;
    let unchanged = |line: &SaleLineInput| {
        stored
            .iter()
            .any(|(product, _, _, price)| *product == line.id && *price == line.unit_price)
    };
    if lines
        .iter()
        .any(|line| line.unit_price < 0.0 && !unchanged(line))
    {
        return Err(AppError::new(ErrorCode::PriceBelowZero));
    }
    Ok(())
}

/// [`check_paid`] for an edit: with [`OnProblem::Report`], a paid amount above the total is returned
/// as a problem and not refused.
fn extra_money(
    sale_id: &str,
    paid_cents: i64,
    total: f64,
    on: OnProblem,
) -> Result<Option<Problem>, AppError> {
    match check_paid(paid_cents, total) {
        Ok(()) => Ok(None),
        // No change of the payments settles a total below 0, so that stays refused (FR-025).
        Err(error)
            if error.code == ErrorCode::PaidExceedsTotal
                && on == OnProblem::Report
                && total >= -MONEY_TOLERANCE =>
        {
            Ok(Some(Problem::ExtraMoney {
                record_type: "Sale",
                record_id: sale_id.to_owned(),
                cents: paid_cents - (total * 100.0).round() as i64,
            }))
        }
        Err(error) => Err(error),
    }
}

/// The current and the requested paid amount in cents for an edit. A requested amount within
/// 0.005 of the stored paid amount counts as unchanged (research R7).
fn edited_paid_cents(
    transaction: &Transaction<'_>,
    sale_id: &str,
    input: &SaleInput,
) -> Result<(i64, i64), AppError> {
    let stored: f64 = transaction.query_row(
        "SELECT paidAmount FROM Sale WHERE id=?1",
        [sale_id],
        |row| row.get(0),
    )?;
    let current = paid_cents(transaction, sale_id)?;
    let requested = if (input.paid_amount - stored).abs() < MONEY_TOLERANCE {
        current
    } else {
        to_cents(input.paid_amount)?
    };
    Ok((current, requested))
}

pub fn create(
    connection: &Connection,
    inventory_id: &str,
    input: &SaleInput,
) -> Result<Sale, AppError> {
    let actor = acting_user(connection, &input.user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let sale = create_in(&transaction, &actor, inventory_id, input)?;
    transaction.commit()?;
    Ok(sale)
}

/// The inner part of [`create`], in the caller's change (spec 012, research R6).
pub fn create_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    inventory_id: &str,
    input: &SaleInput,
) -> Result<Sale, AppError> {
    if input.products.iter().any(|line| line.unit_price < 0.0) {
        return Err(AppError::new(ErrorCode::PriceBelowZero));
    }
    let paid_cents = to_cents(input.paid_amount)?;
    check_paid(paid_cents, total_of(input))?;
    let customer_id = match input
        .customer_id
        .as_deref()
        .filter(|customer_id| !customer_id.is_empty())
    {
        Some(customer_id) => {
            let belongs_to_inventory = transaction
                .query_row(
                    "SELECT 1 FROM Customer WHERE id=?1 AND inventoryId=?2",
                    params![customer_id, inventory_id],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !belongs_to_inventory {
                return Err(AppError::new(ErrorCode::CustomerNotInInventory));
            }
            customer_id.to_owned()
        }
        None => {
            customers::repo::create_in_transaction(
                transaction,
                inventory_id,
                &CustomerInput {
                    firstname: input.customer_firstname.clone().unwrap_or_default(),
                    lastname: input.customer_lastname.clone().unwrap_or_default(),
                    phone: input.customer_phone.clone(),
                    address: input.customer_address.clone(),
                },
            )?
            .id
        }
    };

    let sale_id = Uuid::new_v4().to_string();
    let now = time::current_db_time();
    let date = storage_date(&input.date)?;
    let pay_due_date = storage_date(&input.pay_due_date)?;
    transaction
        .execute(
            "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![
                sale_id,
                input.user_id,
                customer_id,
                inventory_id,
                0.0,
                input.discount.unwrap_or(0.0),
                date,
                pay_due_date,
                now
            ],
        )
        .map_err(map_foreign_key_error)?;
    // The stored paid amount starts at 0; the first payment is the paid amount entered (story 2).
    if paid_cents > 0 {
        record_payment(
            transaction,
            actor,
            PaymentTarget::Sale(&sale_id),
            paid_cents,
            PaymentKind::Payment,
        )?;
    }

    start_held_totals(transaction, &sale_id)?;
    for line in &input.products {
        let belongs_to_inventory = transaction
            .query_row(
                "SELECT 1 FROM Product WHERE id=?1 AND inventoryId=?2",
                params![line.id, inventory_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !belongs_to_inventory {
            return Err(AppError::new(ErrorCode::ProductNotInInventory));
        }
        allocate_line(transaction, &sale_id, &line.id, line, OnProblem::Refuse)?;
    }
    record_batch_changes(
        transaction,
        actor,
        &sale_id,
        MovementType::Sale,
        OnProblem::Refuse,
    )?;

    sale_by_id(transaction, &sale_id)
}

/// Copies this sale's current per-batch totals into `temp._sale_edit_held` (research R2). The table
/// is empty for a new sale. `record_batch_changes` drops it before the transaction commits, and a
/// rollback removes it with the rest of the transaction.
fn start_held_totals(transaction: &Transaction<'_>, sale_id: &str) -> Result<(), AppError> {
    transaction.execute_batch(
        "DROP TABLE IF EXISTS temp._sale_edit_held;
         CREATE TEMP TABLE _sale_edit_held (batchId TEXT PRIMARY KEY, quantity INTEGER NOT NULL);",
    )?;
    transaction.execute(
        "INSERT INTO temp._sale_edit_held (batchId, quantity) SELECT batchId, SUM(quantity) FROM SaleItem WHERE saleId = ?1 GROUP BY batchId ORDER BY MIN(rowid)",
        [sale_id],
    )?;
    Ok(())
}

/// Writes one movement per batch whose total changed (FR-013): the old total minus the new one, so
/// a batch that the sale no longer uses gives its whole old total back. Then drops the held table.
/// Create and edit share this path; a new sale has no old totals, so every movement is `kind`.
fn record_batch_changes(
    transaction: &Transaction<'_>,
    actor: &Actor,
    sale_id: &str,
    kind: MovementType,
    on: OnProblem,
) -> Result<Vec<Problem>, AppError> {
    let new_totals = transaction
        .prepare("SELECT batchId, SUM(quantity) FROM SaleItem WHERE saleId = ?1 GROUP BY batchId ORDER BY MIN(rowid)")?
        .query_map([sale_id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let held = transaction
        .prepare("SELECT batchId, quantity FROM temp._sale_edit_held ORDER BY rowid")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut changes: Vec<(&str, i64)> = new_totals
        .iter()
        .map(|(batch_id, new_total)| {
            let old_total = held
                .iter()
                .find(|(held_batch, _)| held_batch == batch_id)
                .map_or(0, |(_, quantity)| *quantity);
            (batch_id.as_str(), old_total - *new_total)
        })
        .collect();
    for (batch_id, old_total) in &held {
        if !new_totals
            .iter()
            .any(|(new_batch, _)| new_batch == batch_id)
        {
            changes.push((batch_id, *old_total));
        }
    }

    let link = MovementLink::Sale(sale_id);
    let mut problems = Vec::new();
    for (batch_id, change) in changes {
        let units = record_movement_on(transaction, actor, batch_id, change, kind, link, on)?;
        if units > 0 {
            problems.push(Problem::MissingUnits {
                batch_id: batch_id.to_owned(),
                units,
            });
        }
    }
    transaction.execute_batch("DROP TABLE temp._sale_edit_held")?;
    Ok(problems)
}

/// Takes `line.quantity` from the product's batches in FIFO order by expiry. A batch offers its
/// stock, plus what this sale held in it before an edit, minus what this sale has already taken from
/// it on earlier lines. Only `SaleItem` rows are written here; the stock moves through the ledger.
///
/// With [`OnProblem::Report`], what no batch offers goes to one batch all the same: the last one that
/// the sale held, else the last of the product. The ledger then reports it as missing there.
fn allocate_line(
    transaction: &Transaction<'_>,
    sale_id: &str,
    product_id: &str,
    line: &SaleLineInput,
    on: OnProblem,
) -> Result<(), AppError> {
    if line.quantity <= 0 {
        return Ok(());
    }

    let batches = transaction
        .prepare(
            "SELECT b.id, b.quantity + COALESCE(h.quantity, 0) - COALESCE((SELECT SUM(i.quantity) FROM SaleItem i WHERE i.saleId = ?2 AND i.batchId = b.id), 0), h.batchId IS NOT NULL FROM ProductBatch b LEFT JOIN temp._sale_edit_held h ON h.batchId = b.id WHERE b.productId = ?1 ORDER BY CASE WHEN b.expirationDate IS NULL THEN 1 ELSE 0 END, b.expirationDate ASC, CASE WHEN b.productionDate IS NULL THEN 1 ELSE 0 END, b.productionDate ASC, b.createdAt ASC",
        )?
        .query_map(params![product_id, sale_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let available = batches
        .iter()
        .filter(|(_, quantity, _)| *quantity > 0)
        .try_fold(0_i64, |sum, (_, quantity, _)| {
            sum.checked_add(*quantity)
                .ok_or_else(|| AppError::internal("product batch quantity sum overflow"))
        })?;
    let refused = || {
        AppError::with_detail(
            ErrorCode::InsufficientStock,
            format!("{product_id}:{available}"),
        )
    };
    if available < i64::from(line.quantity) && on == OnProblem::Refuse {
        return Err(refused());
    }

    let mut remaining = i64::from(line.quantity);
    let mut allocations: Vec<(&str, i64)> = Vec::new();
    for (batch_id, batch_available, _) in &batches {
        let allocated = remaining.min(*batch_available);
        if allocated > 0 {
            allocations.push((batch_id, allocated));
            remaining -= allocated;
        }
    }
    if remaining > 0 {
        let (short, ..) = batches
            .iter()
            .rev()
            .find(|(_, _, held)| *held)
            .or_else(|| batches.last())
            .ok_or_else(refused)?;
        match allocations
            .iter_mut()
            .find(|(batch_id, _)| batch_id == short)
        {
            Some((_, allocated)) => *allocated += remaining,
            None => allocations.push((short, remaining)),
        }
    }
    for (batch_id, allocated) in allocations {
        let allocated = i32::try_from(allocated).map_err(|_| {
            AppError::internal("allocated sale quantity exceeds the supported range")
        })?;
        insert_line(
            transaction,
            sale_id,
            product_id,
            batch_id,
            allocated,
            line.unit_price,
        )?;
    }
    Ok(())
}

fn insert_line(
    transaction: &Transaction<'_>,
    sale_id: &str,
    product_id: &str,
    batch_id: &str,
    quantity: i32,
    unit_price: f64,
) -> Result<(), AppError> {
    transaction.execute(
        "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            Uuid::new_v4().to_string(),
            sale_id,
            product_id,
            batch_id,
            quantity,
            unit_price
        ],
    )?;
    Ok(())
}

pub fn update_with_items(
    connection: &Connection,
    inventory_id: &str,
    id: &str,
    input: &SaleInput,
) -> Result<Sale, AppError> {
    // The sale is checked before the user, and again once the write lock is held.
    require_sale_in_inventory(connection, inventory_id, id)?;
    let actor = acting_user(connection, &input.user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let (updated, _) = update_with_items_in(
        &transaction,
        &actor,
        inventory_id,
        id,
        input,
        OnProblem::Refuse,
    )?;
    transaction.commit()?;
    Ok(updated)
}

/// The inner part of [`update_with_items`], in the caller's change (spec 012, research R6).
/// With [`OnProblem::Report`], units that no batch holds and money above the new total are saved as
/// far as they can be and returned as problems (FR-026).
pub fn update_with_items_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    inventory_id: &str,
    id: &str,
    input: &SaleInput,
    on: OnProblem,
) -> Result<(Sale, Vec<Problem>), AppError> {
    require_sale_in_inventory(transaction, inventory_id, id)?;
    require_admin_when_flagged(transaction, actor, id)?;
    require_prices(transaction, id, &input.products)?;
    let (current_cents, requested_cents) = edited_paid_cents(transaction, id, input)?;
    let extra = extra_money(id, requested_cents, total_of(input), on)?;

    let customer_id = match input
        .customer_id
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        Some(customer_id) => {
            let belongs = transaction
                .query_row(
                    "SELECT 1 FROM Customer WHERE id=?1 AND inventoryId=?2",
                    params![customer_id, inventory_id],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !belongs {
                return Err(AppError::new(ErrorCode::CustomerNotInInventory));
            }
            customer_id.to_owned()
        }
        None => {
            customers::repo::create_in_transaction(
                transaction,
                inventory_id,
                &CustomerInput {
                    firstname: input.customer_firstname.clone().unwrap_or_default(),
                    lastname: input.customer_lastname.clone().unwrap_or_default(),
                    phone: input.customer_phone.clone(),
                    address: input.customer_address.clone(),
                },
            )?
            .id
        }
    };

    // The old totals are copied first (research R2). Stock is not touched here: the movements written
    // at the end carry the net change per batch.
    start_held_totals(transaction, id)?;
    replace_lines(transaction, inventory_id, id, &input.products, on)?;

    let date = storage_date(&input.date)?;
    let pay_due_date = storage_date(&input.pay_due_date)?;
    transaction.execute(
        "UPDATE Sale SET discount=?1, date=?2, payDueDate=?3, customerId=?4, updatedAt=?5 WHERE id=?6",
        params![input.discount.unwrap_or(0.0), date, pay_due_date, customer_id, time::current_db_time(), id],
    ).map_err(map_foreign_key_error)?;
    // A change of the paid amount is one correction payment; earlier payments are never edited.
    let correction = requested_cents - current_cents;
    if correction != 0 {
        record_payment(
            transaction,
            actor,
            PaymentTarget::Sale(id),
            correction,
            PaymentKind::Correction,
        )?;
    }
    let problems = record_batch_changes(transaction, actor, id, MovementType::SaleEdited, on)?;
    finish_edit(transaction, actor, id, problems, extra)
}

/// Adds the money problem after the stock ones. A paid amount within the new total also fixes a
/// flagged one.
fn finish_edit(
    transaction: &Transaction<'_>,
    actor: &Actor,
    sale_id: &str,
    mut problems: Vec<Problem>,
    extra: Option<Problem>,
) -> Result<(Sale, Vec<Problem>), AppError> {
    match extra {
        Some(extra) => problems.push(extra),
        None => {
            close_paid_out_of_range_issue(transaction, actor, PaymentTarget::Sale(sale_id))?;
        }
    }
    Ok((sale_by_id(transaction, sale_id)?, problems))
}

/// Stores `lines` exactly, without choosing batches: what reducing a sale or taking its units from
/// another batch needs (research R4). The discount and the payments stay.
pub fn replace_exact_lines_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    id: &str,
    lines: &[ExactLine],
    on: OnProblem,
) -> Result<(Sale, Vec<Problem>), AppError> {
    let (inventory_id, discount): (String, f64) = transaction
        .query_row(
            "SELECT inventoryId, discount FROM Sale WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    require_admin_when_flagged(transaction, actor, id)?;
    let priced: Vec<SaleLineInput> = lines
        .iter()
        .map(|line| SaleLineInput {
            id: line.product_id.clone(),
            quantity: line.quantity,
            unit_price: line.unit_price,
        })
        .collect();
    require_prices(transaction, id, &priced)?;

    start_held_totals(transaction, id)?;
    let kept: Vec<&ExactLine> = lines.iter().filter(|line| line.quantity > 0).collect();
    let wanted: Vec<StoredLine> = kept
        .iter()
        .map(|line| {
            (
                line.product_id.clone(),
                line.batch_id.clone(),
                i64::from(line.quantity),
                line.unit_price,
            )
        })
        .collect();
    let changed = stored_lines(transaction, id)? != wanted;
    if changed {
        transaction.execute("DELETE FROM SaleItem WHERE saleId=?1", [id])?;
        for line in &kept {
            require_batch(transaction, &inventory_id, line)?;
            insert_line(
                transaction,
                id,
                &line.product_id,
                &line.batch_id,
                line.quantity,
                line.unit_price,
            )?;
        }
    }
    let problems = record_batch_changes(transaction, actor, id, MovementType::SaleEdited, on)?;
    if changed {
        transaction.execute(
            "UPDATE Sale SET updatedAt=?1 WHERE id=?2",
            params![time::current_db_time(), id],
        )?;
    }
    let gross: f64 = kept
        .iter()
        .map(|line| f64::from(line.quantity) * line.unit_price)
        .sum();
    let extra = extra_money(id, paid_cents(transaction, id)?, gross - discount, on)?;
    finish_edit(transaction, actor, id, problems, extra)
}

/// The line's product must be of the sale's inventory, and its batch of that product.
fn require_batch(
    transaction: &Transaction<'_>,
    inventory_id: &str,
    line: &ExactLine,
) -> Result<(), AppError> {
    let belongs: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM Product WHERE id=?1 AND inventoryId=?2)",
        params![line.product_id, inventory_id],
        |row| row.get(0),
    )?;
    if !belongs {
        return Err(AppError::new(ErrorCode::ProductNotInInventory));
    }
    transaction
        .query_row(
            "SELECT 1 FROM ProductBatch WHERE id=?1 AND productId=?2",
            params![line.batch_id, line.product_id],
            |_| Ok(()),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))
}

fn require_sale_in_inventory(
    connection: &Connection,
    inventory_id: &str,
    id: &str,
) -> Result<(), AppError> {
    connection
        .query_row(
            "SELECT 1 FROM Sale WHERE id=?1 AND inventoryId=?2",
            params![id, inventory_id],
            |_| Ok(()),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::SaleNotInInventory))
}

/// One line as it is to be stored: this many units from this batch.
#[derive(Clone, Debug, PartialEq)]
pub struct ExactLine {
    pub product_id: String,
    pub batch_id: String,
    pub quantity: i32,
    pub unit_price: f64,
}

/// A sale line without its id: product, batch, quantity and unit price.
type StoredLine = (String, String, i64, f64);

fn stored_lines(transaction: &Transaction<'_>, sale_id: &str) -> Result<Vec<StoredLine>, AppError> {
    let lines = transaction
        .prepare("SELECT productId, batchId, quantity, unitPrice FROM SaleItem WHERE saleId=?1 ORDER BY rowid")?
        .query_map([sale_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(lines)
}

/// Allocates the edited lines again. When that gives the same lines from the same batches, the
/// replacement is undone, so the old rows stay and no `items` operation is logged (research R2).
fn replace_lines(
    transaction: &Transaction<'_>,
    inventory_id: &str,
    sale_id: &str,
    lines: &[SaleLineInput],
    on: OnProblem,
) -> Result<(), AppError> {
    let old_lines = stored_lines(transaction, sale_id)?;
    // An error leaves the savepoint open; the whole transaction is then rolled back.
    transaction.execute_batch("SAVEPOINT sale_lines")?;
    transaction.execute("DELETE FROM SaleItem WHERE saleId=?1", [sale_id])?;

    for line in lines {
        let belongs_to_inventory = transaction
            .query_row(
                "SELECT 1 FROM Product WHERE id=?1 AND inventoryId=?2",
                params![line.id, inventory_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !belongs_to_inventory {
            return Err(AppError::new(ErrorCode::ProductNotInInventory));
        }
        allocate_line(transaction, sale_id, &line.id, line, on)?;
    }

    if stored_lines(transaction, sale_id)? == old_lines {
        transaction.execute_batch("ROLLBACK TO sale_lines")?;
    }
    transaction.execute_batch("RELEASE sale_lines")?;
    Ok(())
}

/// Records a new payment of the amount entered. The payment must be above 0 and no more than the
/// remaining amount (story 2, AC3). Earlier payments are never changed.
pub fn update_payment(
    connection: &Connection,
    id: &str,
    input: &SalePaymentInput,
) -> Result<Sale, AppError> {
    let actor = acting_user(connection, &input.user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let updated = update_payment_in(&transaction, &actor, id, input)?;
    transaction.commit()?;
    Ok(updated)
}

/// The inner part of [`update_payment`], in the caller's change (spec 012, research R6).
pub fn update_payment_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    id: &str,
    input: &SalePaymentInput,
) -> Result<Sale, AppError> {
    let (gross, discount): (f64, f64) = transaction
        .query_row(
            "SELECT COALESCE((SELECT SUM(i.unitPrice * i.quantity) FROM SaleItem i WHERE i.saleId = s.id), 0), s.discount FROM Sale s WHERE s.id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    require_admin_when_flagged(transaction, actor, id)?;

    let cents = to_cents(input.amount)?;
    let remaining = gross - discount - cents_to_units(paid_cents(transaction, id)?);
    if cents <= 0 || cents_to_units(cents) > remaining + MONEY_TOLERANCE {
        return Err(AppError::new(ErrorCode::InvalidPaymentAmount));
    }
    record_payment(
        transaction,
        actor,
        PaymentTarget::Sale(id),
        cents,
        PaymentKind::Payment,
    )?;

    let pay_due_date = storage_date(&input.pay_due_date)?;
    transaction.execute(
        "UPDATE Sale SET payDueDate=?1, updatedAt=?2 WHERE id=?3",
        params![pay_due_date, time::current_db_time(), id],
    )?;
    sale_by_id(transaction, id)
}

/// Deletes a sale. Its stock returns through `sale_deleted` movements (FR-031). The movements keep
/// the sale's id and a readable reference (FR-015), so the original sale movements stay visible.
pub fn delete(connection: &Connection, id: &str, user_id: &str) -> Result<Sale, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let deleted = delete_rows(&transaction, &actor, id)?;
    transaction.commit()?;
    bridge_sale(deleted)
}

/// The inner part of [`delete`], in the caller's change (spec 012, research R6).
pub fn delete_in(transaction: &Transaction<'_>, actor: &Actor, id: &str) -> Result<Sale, AppError> {
    bridge_sale(delete_rows(transaction, actor, id)?)
}

/// Deletes the sale and returns its row as stored.
fn delete_rows(transaction: &Transaction<'_>, actor: &Actor, id: &str) -> Result<Sale, AppError> {
    transaction
        .query_row("SELECT 1 FROM Sale WHERE id=?1", [id], |_| Ok(()))
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    require_admin_when_flagged(transaction, actor, id)?;
    let batch_totals = transaction.prepare(
        "SELECT batchId, SUM(quantity) FROM SaleItem WHERE saleId=?1 GROUP BY batchId ORDER BY MIN(rowid)",
    )?.query_map([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (batch_id, quantity) in batch_totals {
        record_movement(
            transaction,
            actor,
            &batch_id,
            quantity,
            MovementType::SaleDeleted,
            None,
            MovementLink::Sale(id),
        )?;
    }
    let deleted = transaction.query_row(
        "DELETE FROM Sale WHERE id=?1 RETURNING id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt",
        [id], read_sale,
    )?;
    Ok(deleted)
}
