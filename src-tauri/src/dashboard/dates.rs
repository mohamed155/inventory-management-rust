use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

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

fn not_implemented<T>() -> Result<T, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn expiring_products(
    _connection: &Connection,
    _inventory_id: &str,
    days: f64,
    _clock: &LocalClock,
) -> Result<Vec<ExpiringBatch>, AppError> {
    validate_setting(days, "days")?;
    not_implemented()
}

pub fn expired_products(
    _connection: &Connection,
    _inventory_id: &str,
    _clock: &LocalClock,
) -> Result<Vec<ExpiredBatch>, AppError> {
    not_implemented()
}

pub fn monthly_chart_data(
    _connection: &Connection,
    _inventory_id: &str,
    _clock: &LocalClock,
) -> Result<Vec<MonthlyPoint>, AppError> {
    not_implemented()
}
