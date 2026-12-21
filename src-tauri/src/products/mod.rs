use serde::{Deserialize, Serialize};
use specta::Type;

pub use crate::contacts::{Page, SortDirection};

pub mod commands;
pub mod repo;

/// Product fields exposed on the IPC boundary.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Product {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub unit_price: f64,
    pub is_expirable: bool,
    pub inventory_id: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Batch fields exposed on the IPC boundary.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProductBatch {
    pub id: String,
    pub product_id: String,
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
    pub quantity: i32,
    pub created_at: String,
}

/// A batch row joined with its product for the Inventory page.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct StockRow {
    pub id: String,
    pub product_id: String,
    pub name: String,
    pub description: Option<String>,
    pub unit_price: f64,
    pub is_expirable: bool,
    pub inventory_id: String,
    pub updated_at: String,
    pub quantity: i32,
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
    pub created_at: String,
    /// Whether the batch has an open data issue (spec 010, T043).
    pub has_issue: bool,
    pub total_quantity: i32,
}

/// Minimal product fields used by product pickers.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProductPick {
    pub id: String,
    pub name: String,
    pub is_expirable: bool,
}

/// A batch and its complete product for batch pickers.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct BatchWithProduct {
    pub id: String,
    pub product_id: String,
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
    pub quantity: i32,
    pub created_at: String,
    pub product: Product,
}

/// Inclusive UTC instants bounding one local calendar day.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct DayRange {
    pub from: String,
    pub to: String,
}

/// Allowed stock-row sort columns.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ProductBatchSort {
    Name,
    Description,
    Quantity,
    ProductionDate,
    ExpirationDate,
    CreatedAt,
}

/// Closed set of filters for the stock-row list.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProductBatchFilter {
    pub name: Option<String>,
    pub description: Option<String>,
    pub quantity: Option<i32>,
    pub production_date: Option<DayRange>,
    pub expiration_date: Option<DayRange>,
}

/// Closed stock-row list request.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProductBatchListParams {
    pub page: u32,
    pub sort: Option<ProductBatchSort>,
    pub direction: Option<SortDirection>,
    pub filter: ProductBatchFilter,
}

/// Closed product and batch fields accepted by create and update.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProductBatchInput {
    pub id: Option<String>,
    pub product_id: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub unit_price: Option<f64>,
    pub is_expirable: Option<bool>,
    pub quantity: i32,
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
    /// The user who makes the change (research R10); an unknown user is `NOT_FOUND`.
    pub user_id: String,
    /// Optional note for a quantity change, saved with the stock correction (FR-014).
    pub note: Option<String>,
}
