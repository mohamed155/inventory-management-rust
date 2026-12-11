use rusqlite::types::Value;
use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

use super::{
    commands::validate_setting, LocalClock, LowStockProduct, OverduePayments, UpcomingPayment,
};

pub fn total_sales_amount(connection: &Connection, inventory_id: &str) -> Result<f64, AppError> {
    paid_amount(connection, "Sale", inventory_id)
}

pub fn total_purchases_amount(
    connection: &Connection,
    inventory_id: &str,
) -> Result<f64, AppError> {
    paid_amount(connection, "Purchase", inventory_id)
}

pub fn total_profit(connection: &Connection, inventory_id: &str) -> Result<f64, AppError> {
    let query = format!(
        "SELECT SUM({}) FROM Sale s LEFT JOIN (SELECT saleId, SUM(quantity * unitPrice) AS gross FROM SaleItem GROUP BY saleId) a ON a.saleId = s.id WHERE s.inventoryId = ?1",
        super::sql::sale_gross_profit_expression()
    );
    sum_or_zero(connection, &query, inventory_id)
}

pub fn due_from_customers(connection: &Connection, inventory_id: &str) -> Result<f64, AppError> {
    due_amount(connection, inventory_id, true)
}

pub fn due_to_providers(connection: &Connection, inventory_id: &str) -> Result<f64, AppError> {
    due_amount(connection, inventory_id, false)
}

pub fn all_overdue_payments(
    connection: &Connection,
    inventory_id: &str,
    clock: &LocalClock,
) -> Result<OverduePayments, AppError> {
    let query = format!(
        "SELECT s.payDueDate, {} FROM Sale s LEFT JOIN (SELECT saleId, SUM(quantity * unitPrice) AS gross FROM SaleItem GROUP BY saleId) a ON a.saleId = s.id WHERE s.inventoryId = ?1 AND {} >= 0.005",
        super::sql::SALE_REMAINING,
        super::sql::SALE_REMAINING
    );
    let mut statement = connection.prepare(&query)?;
    let rows = statement.query_map([inventory_id], |row| {
        Ok((row.get::<_, Value>(0)?, row.get::<_, f64>(1)?))
    })?;
    let mut overdue = OverduePayments {
        total_remaining_amount: 0.0,
        count: 0,
    };
    for row in rows {
        let (due_value, remaining) = row?;
        let due = crate::time::parse_db(&due_value)
            .map_err(|error| AppError::internal(error.to_string()))?;
        if super::dates::is_overdue(due, clock) {
            overdue.count = overdue
                .count
                .checked_add(1)
                .ok_or_else(|| AppError::new(ErrorCode::Internal))?;
            overdue.total_remaining_amount += remaining;
        }
    }
    Ok(overdue)
}

pub fn low_stock_products(
    connection: &Connection,
    inventory_id: &str,
    threshold: f64,
) -> Result<Vec<LowStockProduct>, AppError> {
    validate_setting(threshold, "threshold")?;
    let mut statement = connection.prepare(
        "SELECT p.name, COALESCE(SUM(b.quantity), 0) AS total_quantity
         FROM Product p LEFT JOIN ProductBatch b ON b.productId = p.id
         WHERE p.inventoryId = ?1
         GROUP BY p.id, p.name
         HAVING COALESCE(SUM(b.quantity), 0) <= ?2
         ORDER BY total_quantity, p.name, p.id",
    )?;
    let rows = statement.query_map((inventory_id, threshold), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    rows.map(|row| {
        let (name, total) = row?;
        let total_quantity =
            i32::try_from(total).map_err(|_| AppError::new(ErrorCode::Internal))?;
        Ok(LowStockProduct {
            name,
            total_quantity,
        })
    })
    .collect()
}

pub fn top_upcoming_paying_customers(
    connection: &Connection,
    inventory_id: &str,
    clock: &LocalClock,
) -> Result<Vec<UpcomingPayment>, AppError> {
    top_upcoming_payments(connection, inventory_id, clock, true)
}

pub fn top_upcoming_paying_providers(
    connection: &Connection,
    inventory_id: &str,
    clock: &LocalClock,
) -> Result<Vec<UpcomingPayment>, AppError> {
    top_upcoming_payments(connection, inventory_id, clock, false)
}

fn top_upcoming_payments(
    connection: &Connection,
    inventory_id: &str,
    clock: &LocalClock,
    customers: bool,
) -> Result<Vec<UpcomingPayment>, AppError> {
    let (
        entity_table,
        entity_alias,
        id_column,
        display_name,
        inventory_column,
        due_column,
        gross_table,
        gross_fk,
        gross_alias,
        remaining_expr,
    ) = if customers {
        (
            "Customer",
            "c",
            "s.customerId",
            "c.firstname || ' ' || c.lastname",
            "s.inventoryId",
            "payDueDate",
            "SaleItem",
            "saleId",
            "gross",
            super::sql::SALE_REMAINING,
        )
    } else {
        (
            "Provider",
            "v",
            "p.providerId",
            "v.name",
            "p.inventoryId",
            "payDueDate",
            "PurchaseItem",
            "purchaseId",
            "totalCost",
            super::sql::PURCHASE_REMAINING,
        )
    };
    let record_table = if customers { "Sale" } else { "Purchase" };
    let record_alias = if customers { "s" } else { "p" };
    let query = format!(
        "SELECT {display_name} AS name, {entity_alias}.phone, MIN({due_ms}) AS due_ms, SUM({remaining_expr}) AS amount_due, {entity_alias}.id
         FROM {record_table} {record_alias}
         JOIN {entity_table} {entity_alias} ON {entity_alias}.id = {id_column}
         LEFT JOIN (SELECT {gross_fk}, SUM(quantity * unitPrice) AS {gross_alias} FROM {gross_table} GROUP BY {gross_fk}) a ON a.{gross_fk} = {record_alias}.id
         WHERE {inventory_column} = ?1 AND {remaining_expr} >= 0.005
         GROUP BY {entity_alias}.id, name, {entity_alias}.phone
         ORDER BY due_ms, name, {entity_alias}.id
         LIMIT 5",
        due_ms = super::sql::instant_ms(&format!("{record_alias}.{due_column}")),
    );
    let mut statement = connection.prepare(&query)?;
    let rows = statement.query_map([inventory_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, f64>(3)?,
        ))
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(name, phone, due_ms, amount_due)| {
            let due = crate::time::parse_db(&Value::Integer(due_ms))
                .map_err(|error| AppError::internal(error.to_string()))?;
            Ok(UpcomingPayment {
                name,
                phone,
                pay_due_date: crate::time::to_bridge(due),
                amount_due,
                overdue: super::dates::is_overdue(due, clock),
            })
        })
        .collect()
}

fn paid_amount(connection: &Connection, table: &str, inventory_id: &str) -> Result<f64, AppError> {
    let query = format!("SELECT SUM(paidAmount) FROM {table} WHERE inventoryId = ?1");
    sum_or_zero(connection, &query, inventory_id)
}

fn sum_or_zero(connection: &Connection, query: &str, inventory_id: &str) -> Result<f64, AppError> {
    let amount = connection.query_row(query, [inventory_id], |row| row.get::<_, Option<f64>>(0))?;
    Ok(amount.unwrap_or(0.0))
}

fn due_amount(
    connection: &Connection,
    inventory_id: &str,
    customers: bool,
) -> Result<f64, AppError> {
    let (table, alias, item_table, item_fk, gross_alias, remaining) = if customers {
        (
            "Sale",
            "s",
            "SaleItem",
            "saleId",
            "gross",
            super::sql::SALE_REMAINING,
        )
    } else {
        (
            "Purchase",
            "p",
            "PurchaseItem",
            "purchaseId",
            "totalCost",
            super::sql::PURCHASE_REMAINING,
        )
    };
    let query = format!(
        "SELECT SUM({remaining}) FROM {table} {alias} LEFT JOIN (SELECT {item_fk}, SUM(quantity * unitPrice) AS {gross_alias} FROM {item_table} GROUP BY {item_fk}) a ON a.{item_fk} = {alias}.id WHERE {alias}.inventoryId = ?1 AND {remaining} >= 0.005"
    );
    sum_or_zero(connection, &query, inventory_id)
}
