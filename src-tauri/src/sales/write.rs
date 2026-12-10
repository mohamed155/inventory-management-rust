use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use uuid::Uuid;

use crate::contacts::{classify_constraint, ConstraintKind};
use crate::customers::{self, CustomerInput};
use crate::error::{AppError, ErrorCode};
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

pub fn create(
    connection: &Connection,
    inventory_id: &str,
    input: &SaleInput,
) -> Result<Sale, AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    match create_in_transaction(&transaction, inventory_id, input) {
        Ok(sale) => {
            transaction.commit()?;
            Ok(sale)
        }
        Err(error) => Err(error),
    }
}

fn create_in_transaction(
    transaction: &Transaction<'_>,
    inventory_id: &str,
    input: &SaleInput,
) -> Result<Sale, AppError> {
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
                input.paid_amount,
                input.discount.unwrap_or(0.0),
                date,
                pay_due_date,
                now
            ],
        )
        .map_err(map_foreign_key_error)?;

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
        allocate_line(transaction, &sale_id, &line.id, line)?;
    }

    sale_by_id(transaction, &sale_id)
}

fn allocate_line(
    transaction: &Transaction<'_>,
    sale_id: &str,
    product_id: &str,
    line: &SaleLineInput,
) -> Result<(), AppError> {
    if line.quantity <= 0 {
        return Ok(());
    }

    let batches = transaction
        .prepare(
            "SELECT id, quantity FROM ProductBatch WHERE productId = ?1 AND quantity > 0 ORDER BY CASE WHEN expirationDate IS NULL THEN 1 ELSE 0 END, expirationDate ASC, CASE WHEN productionDate IS NULL THEN 1 ELSE 0 END, productionDate ASC, createdAt ASC",
        )?
        .query_map([product_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let available = batches.iter().try_fold(0_i64, |sum, (_, quantity)| {
        sum.checked_add(i64::from(*quantity))
            .ok_or_else(|| AppError::internal("product batch quantity sum overflow"))
    })?;
    if available < i64::from(line.quantity) {
        return Err(AppError::with_detail(
            ErrorCode::InsufficientStock,
            format!("{product_id}:{available}"),
        ));
    }

    let mut remaining = i64::from(line.quantity);
    for (batch_id, batch_quantity) in batches {
        if remaining == 0 {
            break;
        }
        let allocated = remaining.min(i64::from(batch_quantity));
        let allocated_i32 = i32::try_from(allocated).map_err(|_| {
            AppError::internal("allocated sale quantity exceeds the supported range")
        })?;
        let changed = transaction.execute(
            "UPDATE ProductBatch SET quantity = quantity - ?1 WHERE id = ?2 AND quantity >= ?1",
            params![allocated_i32, batch_id],
        )?;
        if changed == 0 {
            // Cannot happen under BEGIN IMMEDIATE: the guard only keeps stock from going below 0.
            return Err(AppError::internal(
                "guarded batch decrement changed no rows",
            ));
        }
        transaction.execute(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                Uuid::new_v4().to_string(),
                sale_id,
                product_id,
                batch_id,
                allocated_i32,
                line.unit_price
            ],
        )?;
        remaining -= allocated;
    }
    Ok(())
}

pub fn update_with_items(
    connection: &Connection,
    inventory_id: &str,
    id: &str,
    input: &SaleInput,
) -> Result<Sale, AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    transaction
        .query_row(
            "SELECT 1 FROM Sale WHERE id=?1 AND inventoryId=?2",
            params![id, inventory_id],
            |_| Ok(()),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::SaleNotInInventory))?;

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
                &transaction,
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

    let old_items = transaction
        .prepare("SELECT batchId, quantity FROM SaleItem WHERE saleId=?1 ORDER BY rowid")?
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (batch_id, quantity) in old_items {
        transaction.execute(
            "UPDATE ProductBatch SET quantity = quantity + ?1 WHERE id = ?2",
            params![quantity, batch_id],
        )?;
    }
    transaction.execute("DELETE FROM SaleItem WHERE saleId=?1", [id])?;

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
        allocate_line(&transaction, id, &line.id, line)?;
    }

    let date = storage_date(&input.date)?;
    let pay_due_date = storage_date(&input.pay_due_date)?;
    transaction.execute(
        "UPDATE Sale SET paidAmount=?1, discount=?2, date=?3, payDueDate=?4, customerId=?5, updatedAt=?6 WHERE id=?7",
        params![input.paid_amount, input.discount.unwrap_or(0.0), date, pay_due_date, customer_id, time::current_db_time(), id],
    ).map_err(map_foreign_key_error)?;
    let updated = sale_by_id(&transaction, id)?;
    transaction.commit()?;
    Ok(updated)
}

pub fn update_payment(
    connection: &Connection,
    id: &str,
    input: &SalePaymentInput,
) -> Result<Sale, AppError> {
    let pay_due_date = storage_date(&input.pay_due_date)?;
    let updated = connection.query_row(
        "UPDATE Sale SET paidAmount = paidAmount + ?1, payDueDate=?2, updatedAt=?3 WHERE id=?4 RETURNING id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt",
        params![input.amount, pay_due_date, time::current_db_time(), id],
        read_sale,
    ).optional()?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    bridge_sale(updated)
}

pub fn delete(connection: &Connection, id: &str) -> Result<Sale, AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    transaction
        .query_row("SELECT 1 FROM Sale WHERE id=?1", [id], |_| Ok(()))
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    let batch_totals = transaction.prepare(
        "SELECT batchId, SUM(quantity) FROM SaleItem WHERE saleId=?1 GROUP BY batchId ORDER BY MIN(rowid)",
    )?.query_map([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (batch_id, quantity) in batch_totals {
        transaction.execute(
            "UPDATE ProductBatch SET quantity=quantity + ?1 WHERE id=?2",
            params![quantity, batch_id],
        )?;
    }
    let deleted = transaction.query_row(
        "DELETE FROM Sale WHERE id=?1 RETURNING id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt",
        [id], read_sale,
    )?;
    transaction.commit()?;
    bridge_sale(deleted)
}
