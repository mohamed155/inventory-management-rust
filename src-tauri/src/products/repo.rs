use std::collections::HashMap;

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row, Transaction};

use crate::contacts::{page_offset, Page, SortDirection};
use crate::error::{AppError, ErrorCode};
use crate::ledger::issues::{close_negative_stock_issue, has_open_negative_stock};
use crate::ledger::movements::{record_movement, MovementLink};
use crate::ledger::{acting_user, require_admin, Actor, MovementType};
use crate::sync::transaction::LoggedTransaction;
use crate::time;

use super::{
    BatchWithProduct, Product, ProductBatch, ProductBatchFilter, ProductBatchInput,
    ProductBatchListParams, ProductBatchSort, ProductPick, StockRow,
};

struct BatchRecord {
    id: String,
    product_id: String,
    production_date: Option<String>,
    expiration_date: Option<String>,
    quantity: i32,
    created_at: String,
}

struct ProductRecord {
    id: String,
    name: String,
    description: Option<String>,
    unit_price: f64,
    is_expirable: bool,
    inventory_id: String,
    created_at: String,
    updated_at: String,
}

struct ListQuery {
    join_product_filter: bool,
    where_clause: String,
    values: Vec<Value>,
}

fn read_batch(row: &Row<'_>) -> rusqlite::Result<BatchRecord> {
    Ok(BatchRecord {
        id: row.get(0)?,
        product_id: row.get(1)?,
        production_date: row.get(2)?,
        expiration_date: row.get(3)?,
        quantity: row.get(4)?,
        created_at: row.get(5)?,
    })
}

fn read_product(row: &Row<'_>) -> rusqlite::Result<ProductRecord> {
    Ok(ProductRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        unit_price: row.get(3)?,
        is_expirable: row.get(4)?,
        inventory_id: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn bridge_product(record: ProductRecord) -> Result<Product, AppError> {
    Ok(Product {
        id: record.id,
        name: record.name,
        description: record.description,
        unit_price: record.unit_price,
        is_expirable: record.is_expirable,
        inventory_id: record.inventory_id,
        created_at: bridge_date(&record.created_at)?,
        updated_at: bridge_date(&record.updated_at)?,
    })
}

fn bridge_batch(record: BatchRecord) -> Result<ProductBatch, AppError> {
    Ok(ProductBatch {
        id: record.id,
        product_id: record.product_id,
        production_date: record
            .production_date
            .as_deref()
            .map(bridge_date)
            .transpose()?,
        expiration_date: record
            .expiration_date
            .as_deref()
            .map(bridge_date)
            .transpose()?,
        quantity: record.quantity,
        created_at: bridge_date(&record.created_at)?,
    })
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

fn add_value(values: &mut Vec<Value>, value: Value) -> String {
    values.push(value);
    format!("?{}", values.len())
}

fn add_text_filter(
    conditions: &mut Vec<String>,
    values: &mut Vec<Value>,
    column: &str,
    value: &str,
) {
    if value.is_empty() {
        return;
    }
    let parameter = add_value(values, Value::Text(value.to_owned()));
    conditions.push(format!("{column} LIKE ('%' || {parameter} || '%')"));
}

fn build_list_query(
    inventory_id: &str,
    filter: &ProductBatchFilter,
) -> Result<ListQuery, AppError> {
    let has_product_filter = filter
        .name
        .as_deref()
        .is_some_and(|value| !value.is_empty())
        || filter
            .description
            .as_deref()
            .is_some_and(|value| !value.is_empty());
    let mut values = vec![Value::Text(inventory_id.to_owned())];
    let mut conditions = vec!["(j0.inventoryId = ?1 AND (j0.id IS NOT NULL))".to_owned()];

    if let Some(quantity) = filter.quantity {
        let parameter = add_value(&mut values, Value::Integer(i64::from(quantity)));
        conditions.push(format!("b.quantity = {parameter}"));
    }
    for (column, range) in [
        ("b.productionDate", filter.production_date.as_ref()),
        ("b.expirationDate", filter.expiration_date.as_ref()),
    ] {
        if let Some(range) = range {
            let from = storage_date(&range.from)?;
            let to = storage_date(&range.to)?;
            let from_parameter = add_value(&mut values, Value::Text(from));
            let to_parameter = add_value(&mut values, Value::Text(to));
            conditions.push(format!(
                "{column} >= {from_parameter} AND {column} <= {to_parameter}"
            ));
        }
    }
    if has_product_filter {
        let mut product_conditions = Vec::new();
        if let Some(name) = filter.name.as_deref() {
            add_text_filter(&mut product_conditions, &mut values, "j1.name", name);
        }
        if let Some(description) = filter.description.as_deref() {
            add_text_filter(
                &mut product_conditions,
                &mut values,
                "j1.description",
                description,
            );
        }
        product_conditions.push("j1.id IS NOT NULL".to_owned());
        conditions.push(format!("({})", product_conditions.join(" AND ")));
    }

    Ok(ListQuery {
        join_product_filter: has_product_filter,
        where_clause: conditions.join(" AND "),
        values,
    })
}

fn list_from(query: &ListQuery, needs_sort_join: bool) -> String {
    let mut from = String::from("FROM ProductBatch b ");
    if needs_sort_join {
        from.push_str("LEFT JOIN Product AS orderby_1 ON orderby_1.id = b.productId ");
    }
    from.push_str("LEFT JOIN Product AS j0 ON j0.id = b.productId ");
    if query.join_product_filter {
        from.push_str("LEFT JOIN Product AS j1 ON j1.id = b.productId ");
    }
    from
}

fn sort_expression(
    sort: Option<ProductBatchSort>,
    direction: Option<SortDirection>,
) -> (&'static str, &'static str, bool) {
    let direction = match direction {
        Some(SortDirection::Desc) => "DESC",
        Some(SortDirection::Asc) | None => "ASC",
    };
    match sort {
        Some(ProductBatchSort::Name) => ("orderby_1.name", direction, true),
        Some(ProductBatchSort::Description) => ("orderby_1.description", direction, true),
        Some(ProductBatchSort::Quantity) => ("b.quantity", direction, false),
        Some(ProductBatchSort::ProductionDate) => ("b.productionDate", direction, false),
        Some(ProductBatchSort::ExpirationDate) => ("b.expirationDate", direction, false),
        Some(ProductBatchSort::CreatedAt) => ("b.createdAt", direction, false),
        None => ("b.id", "ASC", false),
    }
}

fn placeholders(count: usize, first: usize) -> String {
    (first..first + count)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn read_product_map(
    connection: &Connection,
    product_ids: &[String],
) -> Result<HashMap<String, Product>, AppError> {
    if product_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = placeholders(product_ids.len(), 1);
    let sql = format!(
        "SELECT id, name, description, unitPrice, isExpirable, inventoryId, createdAt, updatedAt FROM Product WHERE id IN ({placeholders})"
    );
    let values = product_ids
        .iter()
        .cloned()
        .map(Value::Text)
        .collect::<Vec<_>>();
    let mut statement = connection.prepare(&sql)?;
    let rows = statement
        .query_map(params_from_iter(values.iter()), read_product)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|record| {
            let product = bridge_product(record)?;
            Ok((product.id.clone(), product))
        })
        .collect()
}

fn read_total_quantity_map(
    connection: &Connection,
    product_ids: &[String],
) -> Result<HashMap<String, i64>, AppError> {
    if product_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = placeholders(product_ids.len(), 1);
    let sql = format!(
        "SELECT SUM(quantity), productId FROM ProductBatch WHERE productId IN ({placeholders}) GROUP BY productId"
    );
    let values = product_ids
        .iter()
        .cloned()
        .map(Value::Text)
        .collect::<Vec<_>>();
    let mut statement = connection.prepare(&sql)?;
    let rows = statement
        .query_map(params_from_iter(values.iter()), |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, i64>(0)?))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    Ok(rows)
}

pub fn list_paginated(
    connection: &Connection,
    inventory_id: &str,
    params: &ProductBatchListParams,
) -> Result<Page<StockRow>, AppError> {
    let offset = page_offset(params.page)?;
    let query = build_list_query(inventory_id, &params.filter)?;
    let (sort_column, direction, needs_sort_join) = sort_expression(params.sort, params.direction);
    let has_issue_sql = crate::ledger::issues::has_open_issue_sql("b.id");
    let from = list_from(&query, needs_sort_join);
    let page_sql = format!(
        "SELECT b.id, b.productId, b.productionDate, b.expirationDate, b.quantity, b.createdAt, {has_issue_sql} AS hasIssue {from}WHERE {} ORDER BY {sort_column} {direction} LIMIT 10 OFFSET ?{}",
        query.where_clause,
        query.values.len() + 1
    );
    let mut page_values = query.values.clone();
    page_values.push(Value::Integer(i64::from(offset)));
    let mut statement = connection.prepare(&page_sql)?;
    let batches = statement
        .query_map(params_from_iter(page_values.iter()), |row| {
            Ok((read_batch(row)?, row.get::<_, bool>(6)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let count_from = list_from(&query, false);
    let count_sql = format!(
        "SELECT COUNT(*) FROM (SELECT b.id {count_from}WHERE {} LIMIT -1 OFFSET 0)",
        query.where_clause
    );
    let total = connection.query_row(&count_sql, params_from_iter(query.values.iter()), |row| {
        row.get::<_, i64>(0)
    })?;
    let total = i32::try_from(total)
        .map_err(|_| AppError::internal("product batch count exceeds IPC number range"))?;

    let product_ids = batches
        .iter()
        .map(|(batch, _)| batch.product_id.clone())
        .collect::<Vec<_>>();
    let products = read_product_map(connection, &product_ids)?;
    let total_quantities = read_total_quantity_map(connection, &product_ids)?;
    let data = batches
        .into_iter()
        .map(|(batch, has_issue)| {
            let product = products
                .get(&batch.product_id)
                .ok_or_else(|| AppError::internal("product row missing for a product batch"))?;
            let total_quantity = total_quantities
                .get(&batch.product_id)
                .copied()
                .unwrap_or(0);
            let total_quantity = i32::try_from(total_quantity).map_err(|_| {
                AppError::internal("product total quantity exceeds IPC number range")
            })?;
            Ok(StockRow {
                id: batch.id,
                product_id: batch.product_id.clone(),
                name: product.name.clone(),
                description: product.description.clone(),
                unit_price: product.unit_price,
                is_expirable: product.is_expirable,
                inventory_id: product.inventory_id.clone(),
                updated_at: product.updated_at.clone(),
                quantity: batch.quantity,
                has_issue,
                production_date: batch
                    .production_date
                    .as_deref()
                    .map(bridge_date)
                    .transpose()?,
                expiration_date: batch
                    .expiration_date
                    .as_deref()
                    .map(bridge_date)
                    .transpose()?,
                created_at: bridge_date(&batch.created_at)?,
                total_quantity,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;

    Ok(Page { data, total })
}

pub fn list_batches(
    connection: &Connection,
    inventory_id: &str,
) -> Result<Vec<BatchWithProduct>, AppError> {
    let mut statement = connection.prepare(
        "SELECT b.* FROM ProductBatch b LEFT JOIN Product AS j0 ON j0.id = b.productId WHERE (j0.inventoryId = ?1 AND (j0.id IS NOT NULL)) LIMIT -1 OFFSET 0",
    )?;
    let batches = statement
        .query_map([inventory_id], read_batch)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let product_ids = batches
        .iter()
        .map(|batch| batch.product_id.clone())
        .collect::<Vec<_>>();
    let products = read_product_map(connection, &product_ids)?;
    batches
        .into_iter()
        .map(|batch| {
            let product = products
                .get(&batch.product_id)
                .cloned()
                .ok_or_else(|| AppError::internal("product row missing for a product batch"))?;
            let bridged_batch = bridge_batch(batch)?;
            Ok(BatchWithProduct {
                id: bridged_batch.id,
                product_id: bridged_batch.product_id,
                production_date: bridged_batch.production_date,
                expiration_date: bridged_batch.expiration_date,
                quantity: bridged_batch.quantity,
                created_at: bridged_batch.created_at,
                product,
            })
        })
        .collect()
}

pub fn list_products(
    connection: &Connection,
    inventory_id: &str,
) -> Result<Vec<ProductPick>, AppError> {
    let mut statement = connection.prepare(
        "SELECT id, name, isExpirable FROM Product WHERE inventoryId = ?1 LIMIT -1 OFFSET 0",
    )?;
    let products = statement
        .query_map([inventory_id], |row| {
            Ok(ProductPick {
                id: row.get(0)?,
                name: row.get(1)?,
                is_expirable: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(products)
}

pub fn create(
    connection: &Connection,
    inventory_id: &str,
    input: &ProductBatchInput,
) -> Result<ProductBatch, AppError> {
    let actor = acting_user(connection, &input.user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let batch = create_in(&transaction, &actor, inventory_id, input)?;
    transaction.commit()?;
    Ok(batch)
}

/// The inner part of [`create`], in the caller's change (spec 012, research R6).
pub fn create_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    inventory_id: &str,
    input: &ProductBatchInput,
) -> Result<ProductBatch, AppError> {
    let now = time::current_db_time();
    let product_id = match input.product_id.as_deref().filter(|id| !id.is_empty()) {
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
            if let Some(is_expirable) = input.is_expirable {
                transaction.execute(
                    "UPDATE Product SET isExpirable = ?1, updatedAt = ?2 WHERE id = ?3",
                    params![is_expirable, now, product_id],
                )?;
            }
            product_id.to_owned()
        }
        None => {
            let name = input
                .name
                .as_deref()
                .filter(|name| !name.is_empty())
                .ok_or_else(|| AppError::new(ErrorCode::Internal))?;
            if input.unit_price.is_some_and(|price| price < 0.0) {
                return Err(AppError::new(ErrorCode::PriceBelowZero));
            }
            let product_id = uuid::Uuid::new_v4().to_string();
            let result = transaction.execute(
                "INSERT INTO Product (id, name, description, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    product_id,
                    name,
                    input.description,
                    input.unit_price.unwrap_or(0.0),
                    input.is_expirable.unwrap_or(true),
                    inventory_id,
                    now,
                    now
                ],
            );
            if let Err(error) = result {
                return Err(map_product_insert_error(error));
            }
            product_id
        }
    };

    let batch_id = match input.product_id.as_deref().filter(|id| !id.is_empty()) {
        Some(_) => input
            .id
            .as_deref()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        None => uuid::Uuid::new_v4().to_string(),
    };
    let production_date = input
        .production_date
        .as_deref()
        .map(storage_date)
        .transpose()?;
    let expiration_date = input
        .expiration_date
        .as_deref()
        .map(storage_date)
        .transpose()?;
    // The batch starts at 0 and its starting quantity is recorded as a movement (research R1). The
    // database trigger applies the movement to `quantity`.
    transaction.execute(
        "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES (?1, ?2, ?3, ?4, 0, ?5)",
        params![batch_id, product_id, production_date, expiration_date, now],
    )?;
    record_movement(
        transaction,
        actor,
        &batch_id,
        i64::from(input.quantity),
        MovementType::StartingQuantity,
        None,
        MovementLink::None,
    )?;
    load_batch(transaction, &batch_id)
}

/// Reads one batch of the transaction, after its movements were applied.
fn load_batch(transaction: &Transaction<'_>, id: &str) -> Result<ProductBatch, AppError> {
    let record = transaction
        .query_row(
            "SELECT id, productId, productionDate, expirationDate, quantity, createdAt FROM ProductBatch WHERE id = ?1",
            [id],
            read_batch,
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    bridge_batch(record)
}

fn map_product_insert_error(error: rusqlite::Error) -> AppError {
    match error {
        rusqlite::Error::SqliteFailure(failure, _)
            if failure.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY =>
        {
            AppError::new(ErrorCode::NotFound)
        }
        error => error.into(),
    }
}

pub fn update(
    connection: &Connection,
    id: &str,
    input: &ProductBatchInput,
) -> Result<ProductBatch, AppError> {
    let actor = acting_user(connection, &input.user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let batch = update_in(&transaction, &actor, id, input)?;
    transaction.commit()?;
    Ok(batch)
}

/// The inner part of [`update`], in the caller's change (spec 012, research R6).
pub fn update_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    id: &str,
    input: &ProductBatchInput,
) -> Result<ProductBatch, AppError> {
    let product_id = input
        .product_id
        .as_deref()
        .filter(|product_id| !product_id.is_empty())
        .ok_or_else(|| AppError::new(ErrorCode::Internal))?;
    let production_date = input
        .production_date
        .as_deref()
        .map(storage_date)
        .transpose()?;
    let expiration_date = input
        .expiration_date
        .as_deref()
        .map(storage_date)
        .transpose()?;
    let now = time::current_db_time();
    let current: i64 = transaction
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    // A batch with an open negative-stock issue is fixed by an admin only (FR-014, FR-044).
    let flagged = has_open_negative_stock(transaction, id)?;
    if flagged {
        require_admin(actor)?;
    }
    // A negative price from old data may stay, but no save writes a new one.
    let price = input.unit_price.unwrap_or(0.0);
    if price < 0.0 {
        let stored: Option<f64> = transaction
            .query_row(
                "SELECT unitPrice FROM Product WHERE id = ?1",
                [product_id],
                |row| row.get(0),
            )
            .optional()?;
        if stored.is_some_and(|stored| stored != price) {
            return Err(AppError::new(ErrorCode::PriceBelowZero));
        }
    }
    let product_changed = transaction.execute(
        "UPDATE Product SET name = COALESCE(?1, name), description = ?2, unitPrice = ?3, isExpirable = COALESCE(?4, isExpirable), updatedAt = ?5 WHERE id = ?6",
        params![
            input.name,
            input.description,
            price,
            input.is_expirable,
            now,
            product_id
        ],
    )?;
    if product_changed == 0 {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    let batch_changed = transaction.execute(
        "UPDATE ProductBatch SET productionDate = ?1, expirationDate = ?2 WHERE id = ?3",
        params![production_date, expiration_date, id],
    )?;
    if batch_changed == 0 {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    // A quantity change is one stock correction with its note; dates-only edits save no movement
    // (story 1, AC5 and AC6). `quantity` itself is only written by the movement trigger.
    record_movement(
        transaction,
        actor,
        id,
        i64::from(input.quantity) - current,
        MovementType::StockCorrection,
        input.note.as_deref(),
        MovementLink::None,
    )?;
    if flagged && input.quantity >= 0 {
        close_negative_stock_issue(transaction, actor, id)?;
    }
    load_batch(transaction, id)
}

/// Deletes an unused batch. Its movements go with it (they are not separately recorded, FR-011).
/// An unknown user is `NOT_FOUND` and nothing changes; a batch with an open negative-stock issue
/// needs an admin (`NOT_ADMIN` for anyone else).
pub fn delete(connection: &Connection, id: &str, user_id: &str) -> Result<ProductBatch, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let deleted = delete_in(&transaction, &actor, id)?;
    transaction.commit()?;
    Ok(deleted)
}

/// The inner part of [`delete`], in the caller's change (spec 012, research R6).
pub fn delete_in(
    transaction: &Transaction<'_>,
    actor: &Actor,
    id: &str,
) -> Result<ProductBatch, AppError> {
    let exists = transaction
        .query_row("SELECT 1 FROM ProductBatch WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some();
    if !exists {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    // A batch with an open negative-stock issue is removed by an admin only (FR-044), like its correction.
    if has_open_negative_stock(transaction, id)? {
        require_admin(actor)?;
    }
    let in_use = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM PurchaseItem WHERE batchId = ?1) OR EXISTS(SELECT 1 FROM SaleItem WHERE batchId = ?1)",
        [id],
        |row| row.get::<_, bool>(0),
    )?;
    if in_use {
        return Err(AppError::new(ErrorCode::BatchInUse));
    }
    let deleted = transaction.query_row(
        "DELETE FROM ProductBatch WHERE id = ?1 RETURNING id, productId, productionDate, expirationDate, quantity, createdAt",
        [id],
        read_batch,
    )?;
    let deleted = bridge_batch(deleted)?;
    Ok(deleted)
}
