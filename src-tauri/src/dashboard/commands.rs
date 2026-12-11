use chrono::Local;
use rusqlite::Connection;
use tauri::State;

use crate::db::Db;
use crate::error::{AppError, ErrorCode};

use super::{
    dates, figures, ExpiredBatch, ExpiringBatch, LocalClock, LowStockProduct, MonthlyPoint,
    OverduePayments, UpcomingPayment,
};

/// Validates a dashboard day window or stock threshold.
pub fn validate_setting(value: f64, field: &str) -> Result<(), AppError> {
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 {
        return Err(AppError::with_detail(
            ErrorCode::InvalidDashboardSetting,
            field,
        ));
    }
    Ok(())
}

fn local_clock() -> LocalClock {
    LocalClock::new(Local::now().date_naive(), |instant| {
        instant.with_timezone(&Local).fixed_offset()
    })
}

#[tauri::command]
#[specta::specta]
pub async fn get_total_sales_amount(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<f64, AppError> {
    db.run("get_total_sales_amount", move |connection| {
        figures::total_sales_amount(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_total_purchases_amount(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<f64, AppError> {
    db.run("get_total_purchases_amount", move |connection| {
        figures::total_purchases_amount(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_total_profit(db: State<'_, Db>, inventory_id: String) -> Result<f64, AppError> {
    db.run("get_total_profit", move |connection| {
        figures::total_profit(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_due_from_customers(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<f64, AppError> {
    db.run("get_due_from_customers", move |connection| {
        figures::due_from_customers(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_due_to_providers(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<f64, AppError> {
    db.run("get_due_to_providers", move |connection| {
        figures::due_to_providers(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_all_overdue_payments(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<OverduePayments, AppError> {
    let clock = local_clock();
    db.run("get_all_overdue_payments", move |connection| {
        figures::all_overdue_payments(connection, &inventory_id, &clock)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_expiring_products(
    db: State<'_, Db>,
    inventory_id: String,
    days: f64,
) -> Result<Vec<ExpiringBatch>, AppError> {
    let clock = local_clock();
    db.run("get_expiring_products", move |connection| {
        dates::expiring_products(connection, &inventory_id, days, &clock)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_expired_products(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<Vec<ExpiredBatch>, AppError> {
    let clock = local_clock();
    db.run("get_expired_products", move |connection| {
        dates::expired_products(connection, &inventory_id, &clock)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_low_stock_products(
    db: State<'_, Db>,
    inventory_id: String,
    threshold: f64,
) -> Result<Vec<LowStockProduct>, AppError> {
    db.run("get_low_stock_products", move |connection: &Connection| {
        figures::low_stock_products(connection, &inventory_id, threshold)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_top_upcoming_paying_customers(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<Vec<UpcomingPayment>, AppError> {
    let clock = local_clock();
    db.run("get_top_upcoming_paying_customers", move |connection| {
        figures::top_upcoming_paying_customers(connection, &inventory_id, &clock)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_top_upcoming_paying_providers(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<Vec<UpcomingPayment>, AppError> {
    let clock = local_clock();
    db.run("get_top_upcoming_paying_providers", move |connection| {
        figures::top_upcoming_paying_providers(connection, &inventory_id, &clock)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_monthly_chart_data(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<Vec<MonthlyPoint>, AppError> {
    let clock = local_clock();
    db.run("get_monthly_chart_data", move |connection| {
        dates::monthly_chart_data(connection, &inventory_id, &clock)
    })
    .await
}
