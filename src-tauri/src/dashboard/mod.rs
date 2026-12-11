use std::sync::Arc;

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use specta::Type;

pub mod commands;
pub mod dates;
pub mod figures;
pub mod sql;

/// Converts a stored UTC instant to the operating system's local offset.
pub type UtcToLocal = dyn Fn(DateTime<Utc>) -> DateTime<FixedOffset> + Send + Sync;

/// Local calendar context injected into dashboard calculations.
#[derive(Clone)]
pub struct LocalClock {
    pub today: NaiveDate,
    pub utc_to_local: Arc<UtcToLocal>,
}

impl LocalClock {
    pub fn new<F>(today: NaiveDate, utc_to_local: F) -> Self
    where
        F: Fn(DateTime<Utc>) -> DateTime<FixedOffset> + Send + Sync + 'static,
    {
        Self {
            today,
            utc_to_local: Arc::new(utc_to_local),
        }
    }
}

/// Total remaining balance and count of overdue sales.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OverduePayments {
    pub total_remaining_amount: f64,
    pub count: i32,
}

/// A product batch expiring within the configured window.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ExpiringBatch {
    pub name: String,
    pub expiration_date: String,
    pub quantity: i32,
}

/// A product batch whose expiration date has passed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ExpiredBatch {
    pub name: String,
    pub expiration_date: String,
    pub quantity: i32,
    pub days_since_expiry: i32,
}

/// A product whose total stock is at or below the configured threshold.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct LowStockProduct {
    pub name: String,
    pub total_quantity: i32,
}

/// A customer or provider with an upcoming unpaid balance.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UpcomingPayment {
    pub name: String,
    pub phone: Option<String>,
    pub pay_due_date: String,
    pub amount_due: f64,
    pub overdue: bool,
}

/// Paid amounts and gross profit for one local calendar month.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct MonthlyPoint {
    pub month: String,
    pub sales: f64,
    pub purchases: f64,
    pub profit: f64,
}
