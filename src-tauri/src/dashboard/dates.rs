use chrono::Days;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rusqlite::types::Value;
use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};
use crate::time;

use super::{commands::validate_setting, ExpiredBatch, ExpiringBatch, LocalClock, MonthlyPoint};

/// Converts a UTC instant to a fixed-offset value.
pub fn utc_to_local(instant: DateTime<Utc>, clock: &LocalClock) -> DateTime<FixedOffset> {
    (clock.utc_to_local)(instant)
}

/// Converts a UTC instant to its local calendar date.
pub fn local_date(instant: DateTime<Utc>, clock: &LocalClock) -> NaiveDate {
    utc_to_local(instant, clock).date_naive()
}

/// Reports whether a due instant falls before the injected local calendar day.
pub fn is_overdue(due: DateTime<Utc>, clock: &LocalClock) -> bool {
    local_date(due, clock) < clock.today
}

struct ExpirationRow {
    batch_id: String,
    name: String,
    expiration: DateTime<Utc>,
    quantity: i32,
}

fn not_implemented<T>() -> Result<T, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

fn inventory_expiration_rows(
    connection: &Connection,
    inventory_id: &str,
) -> Result<Vec<ExpirationRow>, AppError> {
    let mut statement = connection.prepare(
        "SELECT b.id, p.name, b.expirationDate, b.quantity
         FROM ProductBatch b
         JOIN Product p ON p.id = b.productId
         WHERE p.inventoryId = ?1 AND b.expirationDate IS NOT NULL AND b.quantity > 0",
    )?;
    let rows = statement.query_map([inventory_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Value>(2)?,
            row.get::<_, i64>(3)?,
        ))
    })?;
    rows.map(|row| {
        let (batch_id, name, stored_expiration, quantity) = row?;
        let expiration = time::parse_db(&stored_expiration)
            .map_err(|error| AppError::internal(error.to_string()))?;
        let quantity =
            i32::try_from(quantity).map_err(|error| AppError::internal(error.to_string()))?;
        Ok(ExpirationRow {
            batch_id,
            name,
            expiration,
            quantity,
        })
    })
    .collect()
}

fn expiration_order(left: &ExpirationRow, right: &ExpirationRow) -> std::cmp::Ordering {
    left.expiration
        .cmp(&right.expiration)
        .then_with(|| left.name.cmp(&right.name))
        .then_with(|| left.batch_id.cmp(&right.batch_id))
}

pub fn expiring_products(
    connection: &Connection,
    inventory_id: &str,
    days: f64,
    clock: &LocalClock,
) -> Result<Vec<ExpiringBatch>, AppError> {
    validate_setting(days, "days")?;
    let upper = clock.today.checked_add_days(Days::new(days as u64));
    let mut rows = inventory_expiration_rows(connection, inventory_id)?
        .into_iter()
        .filter(|row| {
            let expiry_date = local_date(row.expiration, clock);
            expiry_date >= clock.today && upper.is_none_or(|last_day| expiry_date <= last_day)
        })
        .collect::<Vec<_>>();
    rows.sort_by(expiration_order);
    Ok(rows
        .into_iter()
        .map(|row| ExpiringBatch {
            name: row.name,
            expiration_date: time::to_bridge(row.expiration),
            quantity: row.quantity,
        })
        .collect())
}

pub fn expired_products(
    connection: &Connection,
    inventory_id: &str,
    clock: &LocalClock,
) -> Result<Vec<ExpiredBatch>, AppError> {
    let mut rows = inventory_expiration_rows(connection, inventory_id)?
        .into_iter()
        .filter(|row| local_date(row.expiration, clock) < clock.today)
        .collect::<Vec<_>>();
    rows.sort_by(expiration_order);
    rows.into_iter()
        .map(|row| {
            let days_since_expiry = clock
                .today
                .signed_duration_since(local_date(row.expiration, clock))
                .num_days();
            let days_since_expiry = i32::try_from(days_since_expiry)
                .map_err(|error| AppError::internal(error.to_string()))?;
            Ok(ExpiredBatch {
                name: row.name,
                expiration_date: time::to_bridge(row.expiration),
                quantity: row.quantity,
                days_since_expiry,
            })
        })
        .collect()
}

pub fn monthly_chart_data(
    _connection: &Connection,
    _inventory_id: &str,
    _clock: &LocalClock,
) -> Result<Vec<MonthlyPoint>, AppError> {
    not_implemented()
}
