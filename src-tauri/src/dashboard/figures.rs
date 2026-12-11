use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

use super::{
    commands::validate_setting, ExpiredBatch, ExpiringBatch, LocalClock, LowStockProduct,
    MonthlyPoint, OverduePayments, UpcomingPayment,
};

fn not_implemented<T>() -> Result<T, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn total_sales_amount(_connection: &Connection, _inventory_id: &str) -> Result<f64, AppError> {
    not_implemented()
}

pub fn total_purchases_amount(
    _connection: &Connection,
    _inventory_id: &str,
) -> Result<f64, AppError> {
    not_implemented()
}

pub fn total_profit(_connection: &Connection, _inventory_id: &str) -> Result<f64, AppError> {
    not_implemented()
}

pub fn due_from_customers(_connection: &Connection, _inventory_id: &str) -> Result<f64, AppError> {
    not_implemented()
}

pub fn due_to_providers(_connection: &Connection, _inventory_id: &str) -> Result<f64, AppError> {
    not_implemented()
}

pub fn all_overdue_payments(
    _connection: &Connection,
    _inventory_id: &str,
    _clock: &LocalClock,
) -> Result<OverduePayments, AppError> {
    not_implemented()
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

pub fn low_stock_products(
    _connection: &Connection,
    _inventory_id: &str,
    threshold: f64,
) -> Result<Vec<LowStockProduct>, AppError> {
    validate_setting(threshold, "threshold")?;
    not_implemented()
}

pub fn top_upcoming_paying_customers(
    _connection: &Connection,
    _inventory_id: &str,
    _clock: &LocalClock,
) -> Result<Vec<UpcomingPayment>, AppError> {
    not_implemented()
}

pub fn top_upcoming_paying_providers(
    _connection: &Connection,
    _inventory_id: &str,
    _clock: &LocalClock,
) -> Result<Vec<UpcomingPayment>, AppError> {
    not_implemented()
}

pub fn monthly_chart_data(
    _connection: &Connection,
    _inventory_id: &str,
    _clock: &LocalClock,
) -> Result<Vec<MonthlyPoint>, AppError> {
    not_implemented()
}
