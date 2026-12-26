use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use uuid::Uuid;

use crate::error::{AppError, ErrorCode};
use crate::ledger::issues::close_paid_out_of_range_issue;
use crate::ledger::movements::{record_movement, record_movement_on, MovementLink};
use crate::ledger::payments::{record_payment, to_cents, PaymentTarget};
use crate::ledger::{self, Actor, MovementType, OnProblem, PaymentKind, Problem};
use crate::providers::{self, ProviderInput};
use crate::sync::transaction::LoggedTransaction;
use crate::time;

use super::{Purchase, PurchaseInput, PurchaseLineInput, PurchasePaymentInput};

#[derive(Clone, Debug, Eq, PartialEq)]
struct PurchaseLineKey {
    product_id: String,
    production_millis: Option<i64>,
    expiration_millis: Option<i64>,
}

struct OldPurchaseKey {
    key: PurchaseLineKey,
    batch_id: String,
    quantity: i32,
}

struct ResolvedPurchaseLine {
    key: PurchaseLineKey,
    production_date: Option<String>,
    expiration_date: Option<String>,
    line: PurchaseLineInput,
}

struct NewPurchaseKey {
    key: PurchaseLineKey,
    production_date: Option<String>,
    expiration_date: Option<String>,
    quantity: i32,
    /// The batch the group's lines go to, set while its stock is moved.
    batch_id: String,
}

/// The stored content of one `PurchaseItem`, without its id.
#[derive(PartialEq)]
struct StoredLine {
    product_id: String,
    batch_id: String,
    quantity: i32,
    unit_price: f64,
}

fn read_purchase(row: &Row<'_>) -> rusqlite::Result<Purchase> {
    Ok(Purchase {
        id: row.get(0)?,
        user_id: row.get(1)?,
        provider_id: row.get(2)?,
        inventory_id: row.get(3)?,
        paid_amount: row.get(4)?,
        discount: row.get(5)?,
        date: row.get(6)?,
        pay_due_date: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn purchase_by_id(connection: &Connection, id: &str) -> Result<Purchase, AppError> {
    let purchase = connection
        .query_row(
            "SELECT id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt FROM Purchase WHERE id = ?1",
            [id],
            read_purchase,
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    bridge_purchase(purchase)
}

fn bridge_purchase(mut purchase: Purchase) -> Result<Purchase, AppError> {
    purchase.date = bridge_date(&purchase.date)?;
    purchase.pay_due_date = bridge_date(&purchase.pay_due_date)?;
    purchase.created_at = bridge_date(&purchase.created_at)?;
    purchase.updated_at = bridge_date(&purchase.updated_at)?;
    Ok(purchase)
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

fn map_foreign_key_error(error: rusqlite::Error) -> AppError {
    if error.to_string() == "FOREIGN KEY constraint failed" {
        AppError::new(ErrorCode::NotFound)
    } else {
        AppError::from(error)
    }
}

fn find_batch_id(
    connection: &Connection,
    product_id: &str,
    production_date: Option<&str>,
    expiration_date: Option<&str>,
) -> Result<Option<String>, AppError> {
    let result = match (production_date, expiration_date) {
        (Some(production_date), Some(expiration_date)) => connection.query_row(
            "SELECT id FROM ProductBatch WHERE productId = ?1 AND productionDate = ?2 AND expirationDate = ?3 LIMIT 1",
            params![product_id, production_date, expiration_date],
            |row| row.get(0),
        ),
        (Some(production_date), None) => connection.query_row(
            "SELECT id FROM ProductBatch WHERE productId = ?1 AND productionDate = ?2 AND expirationDate IS NULL LIMIT 1",
            params![product_id, production_date],
            |row| row.get(0),
        ),
        (None, Some(expiration_date)) => connection.query_row(
            "SELECT id FROM ProductBatch WHERE productId = ?1 AND productionDate IS NULL AND expirationDate = ?2 LIMIT 1",
            params![product_id, expiration_date],
            |row| row.get(0),
        ),
        (None, None) => connection.query_row(
            "SELECT id FROM ProductBatch WHERE productId = ?1 AND productionDate IS NULL AND expirationDate IS NULL LIMIT 1",
            [product_id],
            |row| row.get(0),
        ),
    };
    Ok(result.optional()?)
}

/// Saves the paid amount given at creation as the first payment (FR-020). Nothing is saved for 0.
fn record_first_payment(
    transaction: &Transaction<'_>,
    actor: &Actor,
    purchase_id: &str,
    paid: f64,
) -> Result<(), AppError> {
    if paid < 0.0 {
        return Err(AppError::new(ErrorCode::PaidBelowZero));
    }
    let cents = to_cents(paid)?;
    if cents == 0 {
        return Ok(());
    }
    record_payment(
        transaction,
        actor,
        PaymentTarget::Purchase(purchase_id),
        cents,
        PaymentKind::Payment,
    )
}

/// Refuses a change by a non-admin when the purchase has a flagged paid amount (spec 010, FR-044).
fn require_admin_when_flagged(
    transaction: &Transaction<'_>,
    actor: &Actor,
    purchase_id: &str,
) -> Result<(), AppError> {
    let flagged: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM DataIssue WHERE purchaseId = ?1 AND kind IN ('paid_out_of_range', 'rounded') AND resolvedAt IS NULL)",
        [purchase_id],
        |row| row.get(0),
    )?;
    if flagged {
        ledger::require_admin(actor)
    } else {
        Ok(())
    }
}

/// Saves the difference between an edited paid amount and the recorded payments as one correction
/// (FR-022). An unchanged paid amount saves nothing, so a sub-cent amount kept from before the upgrade
/// is not converted again.
fn record_paid_change(
    transaction: &Transaction<'_>,
    actor: &Actor,
    purchase_id: &str,
    paid: f64,
) -> Result<(), AppError> {
    let stored: f64 = transaction.query_row(
        "SELECT paidAmount FROM Purchase WHERE id = ?1",
        [purchase_id],
        |row| row.get(0),
    )?;
    if (paid - stored).abs() < 1e-9 {
        return Ok(());
    }
    // The applied amounts: a merge can hold a payment, which `AppliedAmount` records.
    let recorded: i64 = transaction.query_row(
        "SELECT COALESCE(SUM(COALESCE(a.applied, p.amountCents)), 0) FROM Payment p
         LEFT JOIN AppliedAmount a ON a.recordId = p.id WHERE p.purchaseId = ?1",
        [purchase_id],
        |row| row.get(0),
    )?;
    record_payment(
        transaction,
        actor,
        PaymentTarget::Purchase(purchase_id),
        to_cents(paid)? - recorded,
        PaymentKind::Correction,
    )
}

pub fn create(
    connection: &Connection,
    inventory_id: &str,
    input: &PurchaseInput,
) -> Result<Purchase, AppError> {
    let actor = ledger::acting_user(connection, &input.user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let purchase = create_in(&transaction, &actor, inventory_id, input)?;
    transaction.commit()?;
    Ok(purchase)
}

/// The inner part of [`create`], in the caller's change (spec 012, research R6).
pub fn create_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    inventory_id: &str,
    input: &PurchaseInput,
) -> Result<Purchase, AppError> {
    // A new purchase cannot start with a paid amount above its total, as for a new sale (FR-023).
    let gross: f64 = input
        .products
        .iter()
        .map(|line| line.unit_price * f64::from(line.quantity))
        .sum();
    if input.products.iter().any(|line| line.unit_price < 0.0) {
        return Err(AppError::new(ErrorCode::PriceBelowZero));
    }
    if input.paid_amount < 0.0 {
        return Err(AppError::new(ErrorCode::PaidBelowZero));
    }
    if input.paid_amount - (gross - input.discount.unwrap_or(0.0)) > 0.005 {
        return Err(AppError::new(ErrorCode::PaidExceedsTotal));
    }
    let provider_id = match input
        .provider_id
        .as_deref()
        .filter(|provider_id| !provider_id.is_empty())
    {
        Some(provider_id) => {
            let belongs_to_inventory = transaction
                .query_row(
                    "SELECT 1 FROM Provider WHERE id = ?1 AND inventoryId = ?2",
                    params![provider_id, inventory_id],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !belongs_to_inventory {
                return Err(AppError::new(ErrorCode::ProviderNotInInventory));
            }
            provider_id.to_owned()
        }
        None => {
            let provider = providers::repo::create_in_transaction(
                transaction,
                inventory_id,
                &ProviderInput {
                    name: input.provider_name.clone().unwrap_or_default(),
                    phone: input.provider_phone.clone(),
                    address: input.provider_address.clone(),
                },
            )?;
            provider.id
        }
    };

    let purchase_id = Uuid::new_v4().to_string();
    let now = time::current_db_time();
    let date = storage_date(&input.date)?;
    let pay_due_date = storage_date(&input.pay_due_date)?;
    // The header starts at 0 paid; the paid amount is saved as the first payment (FR-020).
    if let Err(error) = transaction.execute(
        "INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?9)",
        params![
            purchase_id,
            input.user_id,
            provider_id,
            inventory_id,
            input.discount.unwrap_or(0.0),
            date,
            pay_due_date,
            now,
            now
        ],
    ) {
        return Err(map_foreign_key_error(error));
    }
    record_first_payment(transaction, actor, &purchase_id, input.paid_amount)?;

    let mut received: Vec<(String, i64)> = Vec::new();
    for line in &input.products {
        let product_id = match line.id.as_deref().filter(|id| !id.is_empty()) {
            Some(product_id) => {
                let belongs_to_inventory = transaction
                    .query_row(
                        "SELECT 1 FROM Product WHERE id = ?1 AND inventoryId = ?2",
                        params![product_id, inventory_id],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if !belongs_to_inventory {
                    return Err(AppError::new(ErrorCode::ProductNotInInventory));
                }
                product_id.to_owned()
            }
            None => {
                let product_id = Uuid::new_v4().to_string();
                let name = line
                    .name
                    .as_deref()
                    .filter(|name| !name.is_empty())
                    .unwrap_or("Unnamed Product");
                transaction
                    .execute(
                        "INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                        params![
                            product_id,
                            name,
                            line.unit_price,
                            line.is_expirable.unwrap_or(true),
                            inventory_id,
                            now
                        ],
                    )
                    .map_err(map_foreign_key_error)?;
                product_id
            }
        };

        let production_date = line
            .production_date
            .as_deref()
            .map(storage_date)
            .transpose()?;
        let expiration_date = line
            .expiration_date
            .as_deref()
            .map(storage_date)
            .transpose()?;
        let existing_batch_id = find_batch_id(
            transaction,
            &product_id,
            production_date.as_deref(),
            expiration_date.as_deref(),
        )?;
        // A new batch starts at 0; the stock arrives as one movement per batch below (research R1).
        let batch_id = if let Some(batch_id) = existing_batch_id {
            batch_id
        } else {
            let batch_id = Uuid::new_v4().to_string();
            transaction.execute(
                "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES (?1, ?2, ?3, ?4, 0, ?5)",
                params![batch_id, product_id, production_date, expiration_date, now],
            )?;
            batch_id
        };
        match received.iter_mut().find(|(id, _)| *id == batch_id) {
            Some((_, quantity)) => *quantity += i64::from(line.quantity),
            None => received.push((batch_id.clone(), i64::from(line.quantity))),
        }

        let item_id = Uuid::new_v4().to_string();
        transaction.execute(
            "INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![item_id, purchase_id, product_id, batch_id, line.quantity, line.unit_price],
        )?;
        transaction.execute(
            "UPDATE Product SET unitPrice = ?1, isExpirable = COALESCE(?2, isExpirable), updatedAt = ?3 WHERE id = ?4",
            params![line.unit_price, line.is_expirable, now, product_id],
        )?;
    }

    for (batch_id, quantity) in &received {
        record_movement(
            transaction,
            actor,
            batch_id,
            *quantity,
            MovementType::PurchaseReceived,
            None,
            MovementLink::Purchase(&purchase_id),
        )?;
    }
    purchase_by_id(transaction, &purchase_id)
}

pub fn update_with_items(
    connection: &Connection,
    inventory_id: &str,
    id: &str,
    input: &PurchaseInput,
) -> Result<Purchase, AppError> {
    let actor = ledger::acting_user(connection, &input.user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let (purchase, _) = update_with_items_in(
        &transaction,
        &actor,
        inventory_id,
        id,
        input,
        OnProblem::Refuse,
    )?;
    transaction.commit()?;
    Ok(purchase)
}

fn instant_millis(value: Option<&str>) -> Result<Option<i64>, AppError> {
    value
        .map(|value| {
            time::parse_db(&Value::Text(value.to_owned()))
                .map(|parsed| parsed.timestamp_millis())
                .map_err(|error| AppError::internal(error.to_string()))
        })
        .transpose()
}

fn line_key(
    product_id: &str,
    production_date: Option<&str>,
    expiration_date: Option<&str>,
) -> Result<PurchaseLineKey, AppError> {
    Ok(PurchaseLineKey {
        product_id: product_id.to_owned(),
        production_millis: instant_millis(production_date)?,
        expiration_millis: instant_millis(expiration_date)?,
    })
}

/// The instant of a date as stored. Data from before the upgrade may write it as other text than
/// this app does, or as milliseconds.
fn stored_millis(value: &Value) -> Result<Option<i64>, AppError> {
    match value {
        Value::Null => Ok(None),
        value => time::parse_db(value)
            .map(|parsed| Some(parsed.timestamp_millis()))
            .map_err(|error| AppError::internal(error.to_string())),
    }
}

fn read_old_purchase_keys(
    transaction: &Transaction<'_>,
    purchase_id: &str,
) -> Result<Vec<OldPurchaseKey>, AppError> {
    let mut statement = transaction.prepare(
        "SELECT i.productId, i.batchId, b.productionDate, b.expirationDate, i.quantity FROM PurchaseItem i LEFT JOIN ProductBatch b ON b.id = i.batchId WHERE i.purchaseId = ?1",
    )?;
    let rows = statement
        .query_map([purchase_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Value>(2)?,
                row.get::<_, Value>(3)?,
                row.get::<_, i32>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut groups: Vec<OldPurchaseKey> = Vec::new();
    for (product_id, batch_id, production_date, expiration_date, quantity) in rows {
        let key = PurchaseLineKey {
            product_id,
            production_millis: stored_millis(&production_date)?,
            expiration_millis: stored_millis(&expiration_date)?,
        };
        if let Some(group) = groups.iter_mut().find(|group| group.key == key) {
            group.quantity = group
                .quantity
                .checked_add(quantity)
                .ok_or_else(|| AppError::internal("purchase line quantity overflow"))?;
        } else {
            groups.push(OldPurchaseKey {
                key,
                batch_id,
                quantity,
            });
        }
    }
    Ok(groups)
}

fn read_stored_lines(
    transaction: &Transaction<'_>,
    purchase_id: &str,
) -> Result<Vec<StoredLine>, AppError> {
    let mut statement = transaction.prepare(
        "SELECT productId, batchId, quantity, unitPrice FROM PurchaseItem WHERE purchaseId = ?1 ORDER BY rowid",
    )?;
    let lines = statement
        .query_map([purchase_id], |row| {
            Ok(StoredLine {
                product_id: row.get(0)?,
                batch_id: row.get(1)?,
                quantity: row.get(2)?,
                unit_price: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(lines)
}

/// A negative price is allowed only on a line that the purchase already holds for that product at
/// that price: old data may have one, and editing the purchase must not be refused for it. A line
/// that makes a new product has no old price.
fn require_prices(
    transaction: &Transaction<'_>,
    purchase_id: &str,
    lines: &[PurchaseLineInput],
) -> Result<(), AppError> {
    if lines.iter().all(|line| line.unit_price >= 0.0) {
        return Ok(());
    }
    let stored = read_stored_lines(transaction, purchase_id)?;
    let unchanged = |line: &PurchaseLineInput| {
        stored.iter().any(|old| {
            line.id.as_deref() == Some(old.product_id.as_str()) && old.unit_price == line.unit_price
        })
    };
    if lines
        .iter()
        .any(|line| line.unit_price < 0.0 && !unchanged(line))
    {
        return Err(AppError::new(ErrorCode::PriceBelowZero));
    }
    Ok(())
}

fn create_product_for_edit(
    transaction: &Transaction<'_>,
    inventory_id: &str,
    line: &PurchaseLineInput,
    now: &str,
) -> Result<String, AppError> {
    let product_id = Uuid::new_v4().to_string();
    let name = line
        .name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or("Unnamed Product");
    transaction
        .execute(
            "INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![
                product_id,
                name,
                line.unit_price,
                line.is_expirable.unwrap_or(true),
                inventory_id,
                now
            ],
        )
        .map_err(map_foreign_key_error)?;
    Ok(product_id)
}

/// The inner part of [`update_with_items`], in the caller's change (spec 012, research R6).
/// With [`OnProblem::Report`], units that were already sold and money above the new total are saved
/// as far as they can be and returned as problems (FR-026).
pub fn update_with_items_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    inventory_id: &str,
    purchase_id: &str,
    input: &PurchaseInput,
    on: OnProblem,
) -> Result<(Purchase, Vec<Problem>), AppError> {
    let mut problems = Vec::new();
    let exists = transaction
        .query_row(
            "SELECT 1 FROM Purchase WHERE id = ?1 AND inventoryId = ?2",
            params![purchase_id, inventory_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !exists {
        return Err(AppError::new(ErrorCode::PurchaseNotInInventory));
    }
    require_prices(transaction, purchase_id, &input.products)?;

    let provider_id = match input
        .provider_id
        .as_deref()
        .filter(|provider_id| !provider_id.is_empty())
    {
        Some(provider_id) => {
            let belongs_to_inventory = transaction
                .query_row(
                    "SELECT 1 FROM Provider WHERE id = ?1 AND inventoryId = ?2",
                    params![provider_id, inventory_id],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !belongs_to_inventory {
                return Err(AppError::new(ErrorCode::ProviderNotInInventory));
            }
            provider_id.to_owned()
        }
        None => {
            providers::repo::create_in_transaction(
                transaction,
                inventory_id,
                &ProviderInput {
                    name: input.provider_name.clone().unwrap_or_default(),
                    phone: input.provider_phone.clone(),
                    address: input.provider_address.clone(),
                },
            )?
            .id
        }
    };

    let now = time::current_db_time();
    require_admin_when_flagged(transaction, actor, purchase_id)?;
    // The header is saved before the stock movements so that their references show the new date and provider.
    let date = storage_date(&input.date)?;
    let pay_due_date = storage_date(&input.pay_due_date)?;
    transaction.execute(
        "UPDATE Purchase SET discount = ?1, date = ?2, payDueDate = ?3, updatedAt = ?4, providerId = ?5 WHERE id = ?6",
        params![
            input.discount.unwrap_or(0.0),
            date,
            pay_due_date,
            now,
            provider_id,
            purchase_id
        ],
    )?;
    let old_groups = read_old_purchase_keys(transaction, purchase_id)?;
    let mut resolved_lines = Vec::with_capacity(input.products.len());
    for line in &input.products {
        let product_id = match line.id.as_deref().filter(|id| !id.is_empty()) {
            Some(product_id) => {
                let belongs_to_inventory = transaction
                    .query_row(
                        "SELECT 1 FROM Product WHERE id = ?1 AND inventoryId = ?2",
                        params![product_id, inventory_id],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if !belongs_to_inventory {
                    return Err(AppError::new(ErrorCode::ProductNotInInventory));
                }
                product_id.to_owned()
            }
            None => create_product_for_edit(transaction, inventory_id, line, &now)?,
        };
        let production_date = line
            .production_date
            .as_deref()
            .map(storage_date)
            .transpose()?;
        let expiration_date = line
            .expiration_date
            .as_deref()
            .map(storage_date)
            .transpose()?;
        let key = line_key(
            &product_id,
            production_date.as_deref(),
            expiration_date.as_deref(),
        )?;
        resolved_lines.push(ResolvedPurchaseLine {
            key,
            production_date,
            expiration_date,
            line: line.clone(),
        });
        if let Some(resolved) = resolved_lines.last_mut() {
            resolved.line.id = Some(product_id);
        }
    }

    let mut new_groups: Vec<NewPurchaseKey> = Vec::new();
    for resolved in &resolved_lines {
        if let Some(group) = new_groups
            .iter_mut()
            .find(|group| group.key == resolved.key)
        {
            group.quantity = group
                .quantity
                .checked_add(resolved.line.quantity)
                .ok_or_else(|| AppError::internal("purchase line quantity overflow"))?;
        } else {
            new_groups.push(NewPurchaseKey {
                key: resolved.key.clone(),
                production_date: resolved.production_date.clone(),
                expiration_date: resolved.expiration_date.clone(),
                quantity: resolved.line.quantity,
                batch_id: String::new(),
            });
        }
    }

    for group in &mut new_groups {
        let old_group = old_groups.iter().find(|old| old.key == group.key);
        let old_quantity = old_group.map_or(0, |old| old.quantity);
        let delta = group
            .quantity
            .checked_sub(old_quantity)
            .ok_or_else(|| AppError::internal("purchase stock delta overflow"))?;
        // The lines already name their batch. A search by date text misses one whose dates are
        // stored differently, so it is only for dates the purchase did not have.
        let old_batch_id = match old_group {
            Some(old) => transaction
                .query_row(
                    "SELECT id FROM ProductBatch WHERE id = ?1",
                    [&old.batch_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?,
            None => None,
        };
        let existing_batch_id = match old_batch_id {
            Some(batch_id) => Some(batch_id),
            None => find_batch_id(
                transaction,
                &group.key.product_id,
                group.production_date.as_deref(),
                group.expiration_date.as_deref(),
            )?,
        };
        if let Some(batch_id) = existing_batch_id {
            group.batch_id.clone_from(&batch_id);
            if delta == 0 {
                continue;
            }
            let current_quantity: i32 = transaction.query_row(
                "SELECT quantity FROM ProductBatch WHERE id = ?1",
                [&batch_id],
                |row| row.get(0),
            )?;
            if on == OnProblem::Refuse
                && current_quantity
                    .checked_add(delta)
                    .is_none_or(|quantity| quantity < 0)
            {
                let floor = old_quantity.saturating_sub(current_quantity).max(0);
                return Err(AppError::with_detail(
                    ErrorCode::InsufficientStock,
                    format!("{}:{floor}", group.key.product_id),
                ));
            }
            let missing = record_movement_on(
                transaction,
                actor,
                &batch_id,
                i64::from(delta),
                MovementType::PurchaseEdited,
                MovementLink::Purchase(purchase_id),
                on,
            )?;
            note_missing(&mut problems, &batch_id, missing);
        } else {
            let batch_id = Uuid::new_v4().to_string();
            group.batch_id.clone_from(&batch_id);
            transaction.execute(
                "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES (?1, ?2, ?3, ?4, 0, ?5)",
                params![batch_id, group.key.product_id, group.production_date, group.expiration_date, now],
            )?;
            record_movement(
                transaction,
                actor,
                &batch_id,
                i64::from(delta.max(0)),
                MovementType::PurchaseEdited,
                None,
                MovementLink::Purchase(purchase_id),
            )?;
        }
    }

    for old in &old_groups {
        if new_groups.iter().any(|group| group.key == old.key) {
            continue;
        }
        let current_quantity: Option<i32> = transaction
            .query_row(
                "SELECT quantity FROM ProductBatch WHERE id = ?1",
                [&old.batch_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(current_quantity) = current_quantity else {
            continue;
        };
        if on == OnProblem::Refuse && current_quantity < old.quantity {
            let floor = (old.quantity - current_quantity).max(0);
            return Err(AppError::with_detail(
                ErrorCode::InsufficientStock,
                format!("{}:{floor}", old.key.product_id),
            ));
        }
        let missing = record_movement_on(
            transaction,
            actor,
            &old.batch_id,
            -i64::from(old.quantity),
            MovementType::PurchaseEdited,
            MovementLink::Purchase(purchase_id),
            on,
        )?;
        note_missing(&mut problems, &old.batch_id, missing);
    }

    let mut lines = Vec::with_capacity(resolved_lines.len());
    for resolved in &resolved_lines {
        let product_id = resolved
            .line
            .id
            .as_deref()
            .ok_or_else(|| AppError::internal("resolved purchase product id is missing"))?;
        let batch_id = new_groups
            .iter()
            .find(|group| group.key == resolved.key)
            .map(|group| group.batch_id.clone())
            .ok_or_else(|| AppError::internal("resolved purchase batch is missing"))?;
        lines.push(StoredLine {
            product_id: product_id.to_owned(),
            batch_id,
            quantity: resolved.line.quantity,
            unit_price: resolved.line.unit_price,
        });
    }
    // Unchanged lines keep their rows, so an edit of the header alone is not logged as an item edit
    // (spec 011, research R2).
    let lines_changed = read_stored_lines(transaction, purchase_id)? != lines;
    if lines_changed {
        transaction.execute(
            "DELETE FROM PurchaseItem WHERE purchaseId = ?1",
            [purchase_id],
        )?;
    }
    for (resolved, line) in resolved_lines.iter().zip(&lines) {
        if lines_changed {
            transaction.execute(
                "INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    Uuid::new_v4().to_string(),
                    purchase_id,
                    line.product_id,
                    line.batch_id,
                    line.quantity,
                    line.unit_price
                ],
            )?;
        }
        transaction.execute(
            // An old negative line keeps the product's own price, which may be a later one.
            "UPDATE Product SET unitPrice = CASE WHEN ?1 < 0 THEN unitPrice ELSE ?1 END, isExpirable = COALESCE(?2, isExpirable), updatedAt = ?3 WHERE id = ?4",
            params![
                line.unit_price,
                resolved.line.is_expirable,
                now,
                line.product_id
            ],
        )?;
    }

    // The paid checks run after the stock writes, so a stock refusal keeps its own code.
    let gross: f64 = input
        .products
        .iter()
        .map(|line| line.unit_price * f64::from(line.quantity))
        .sum();
    if input.paid_amount < 0.0 {
        return Err(AppError::new(ErrorCode::PaidBelowZero));
    }
    let total = gross - input.discount.unwrap_or(0.0);
    let extra = input.paid_amount - total;
    // No change of the payments settles a total below 0, so that is refused in every mode (FR-025).
    if extra > 0.005 && (on == OnProblem::Refuse || total < -0.005) {
        return Err(AppError::new(ErrorCode::PaidExceedsTotal));
    }
    record_paid_change(transaction, actor, purchase_id, input.paid_amount)?;
    if extra > 0.005 {
        problems.push(Problem::ExtraMoney {
            record_type: "Purchase",
            record_id: purchase_id.to_owned(),
            cents: (extra * 100.0).round() as i64,
        });
    } else {
        // The paid amount is within the new total, so a flagged paid amount is fixed.
        close_paid_out_of_range_issue(transaction, actor, PaymentTarget::Purchase(purchase_id))?;
    }
    Ok((purchase_by_id(transaction, purchase_id)?, problems))
}

fn note_missing(problems: &mut Vec<Problem>, batch_id: &str, units: i64) {
    if units > 0 {
        problems.push(Problem::MissingUnits {
            batch_id: batch_id.to_owned(),
            units,
        });
    }
}

/// Saves a new payment for a purchase (FR-021): `amount`, which must be above 0 and at most the
/// remaining amount (total minus paid). The stored paid amount is recomputed by the database.
pub fn update_payment(
    connection: &Connection,
    id: &str,
    input: &PurchasePaymentInput,
) -> Result<Purchase, AppError> {
    let actor = ledger::acting_user(connection, &input.user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let purchase = update_payment_in(&transaction, &actor, id, input)?;
    transaction.commit()?;
    Ok(purchase)
}

/// The inner part of [`update_payment`], in the caller's change (spec 012, research R6).
pub fn update_payment_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    id: &str,
    input: &PurchasePaymentInput,
) -> Result<Purchase, AppError> {
    let (paid, discount, gross): (f64, f64, f64) = transaction
        .query_row(
            "SELECT p.paidAmount, p.discount, COALESCE((SELECT SUM(unitPrice * quantity) FROM PurchaseItem WHERE purchaseId = p.id), 0) FROM Purchase p WHERE p.id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    require_admin_when_flagged(transaction, actor, id)?;

    let amount = to_cents(input.amount)?;
    let remaining_cents = ((gross - discount - paid) * 100.0).round();
    if amount <= 0 || amount as f64 > remaining_cents {
        return Err(AppError::new(ErrorCode::InvalidPaymentAmount));
    }
    record_payment(
        transaction,
        actor,
        PaymentTarget::Purchase(id),
        amount,
        PaymentKind::Payment,
    )?;

    let pay_due_date = storage_date(&input.pay_due_date)?;
    transaction.execute(
        "UPDATE Purchase SET payDueDate = ?1, updatedAt = ?2 WHERE id = ?3",
        params![pay_due_date, time::current_db_time(), id],
    )?;
    purchase_by_id(transaction, id)
}

pub fn delete(connection: &Connection, id: &str, user_id: &str) -> Result<Purchase, AppError> {
    let actor = ledger::acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let purchase = delete_in(&transaction, &actor, id)?;
    transaction.commit()?;
    Ok(purchase)
}

/// The inner part of [`delete`], in the caller's change (spec 012, research R6).
pub fn delete_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    purchase_id: &str,
) -> Result<Purchase, AppError> {
    let exists = transaction
        .query_row(
            "SELECT 1 FROM Purchase WHERE id = ?1",
            [purchase_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !exists {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    require_admin_when_flagged(transaction, actor, purchase_id)?;

    let batches = transaction
        .prepare(
            "SELECT i.batchId, SUM(i.quantity), b.quantity FROM PurchaseItem i JOIN ProductBatch b ON b.id = i.batchId WHERE i.purchaseId = ?1 GROUP BY i.batchId, b.quantity",
        )?
        .query_map([purchase_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    for (batch_id, purchased_quantity, available_quantity) in batches {
        if available_quantity < purchased_quantity {
            return Err(AppError::new(ErrorCode::PurchaseStockSold));
        }
        record_movement(
            transaction,
            actor,
            &batch_id,
            -purchased_quantity,
            MovementType::PurchaseDeleted,
            None,
            MovementLink::Purchase(purchase_id),
        )?;
    }

    let purchase = transaction
        .query_row(
            "DELETE FROM Purchase WHERE id = ?1 RETURNING id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt",
            [purchase_id],
            read_purchase,
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    bridge_purchase(purchase)
}
