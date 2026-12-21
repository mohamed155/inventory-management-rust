use serde::{Deserialize, Serialize};
use specta::Type;

pub use crate::contacts::{Page, SortDirection};
use crate::products::DayRange;

pub mod commands;
pub mod list;
pub mod write;

/// Purchase header fields returned over IPC.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Purchase {
    pub id: String,
    pub user_id: String,
    pub provider_id: String,
    pub inventory_id: String,
    pub paid_amount: f64,
    pub discount: f64,
    pub date: String,
    pub pay_due_date: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Payment state derived from a purchase's remaining amount.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum PurchaseStatus {
    Paid,
    Partial,
}

/// Purchase row displayed in the purchases page.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PurchaseRow {
    pub id: String,
    pub user_id: String,
    pub provider_id: String,
    pub inventory_id: String,
    pub paid_amount: f64,
    pub discount: f64,
    pub date: String,
    pub pay_due_date: String,
    pub created_at: String,
    pub updated_at: String,
    pub purchased_by: String,
    pub provider_name: String,
    pub items_count: i32,
    pub total_cost: f64,
    #[specta(type = specta_typescript::Number)]
    pub net_total: f64,
    pub remaining_cost: f64,
    pub status: PurchaseStatus,
    /// Whether the purchase has an open data issue (spec 010, T043).
    pub has_issue: bool,
}

/// Allowed purchase list sort columns.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PurchaseSort {
    Date,
    PayDueDate,
    PaidAmount,
    Discount,
    CreatedAt,
    ProviderName,
    PurchasedBy,
    ItemsCount,
    TotalCost,
    RemainingCost,
}

/// Closed filter set for the purchase list.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PurchaseFilter {
    pub date: Option<DayRange>,
    pub provider_name: Option<String>,
    pub items_count: Option<i32>,
    pub total_cost: Option<f64>,
    pub paid_amount: Option<f64>,
    pub remaining_cost: Option<f64>,
    pub status: Option<PurchaseStatus>,
}

/// Closed request for one page of purchases.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PurchaseListParams {
    pub page: u32,
    pub sort: Option<PurchaseSort>,
    pub direction: Option<SortDirection>,
    pub filter: PurchaseFilter,
}

/// One product line submitted when creating or editing a purchase.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PurchaseLineInput {
    pub id: Option<String>,
    pub name: Option<String>,
    pub is_expirable: Option<bool>,
    pub quantity: i32,
    pub unit_price: f64,
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
}

/// Purchase header and lines submitted to create or edit a purchase.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PurchaseInput {
    pub user_id: String,
    pub paid_amount: f64,
    pub discount: Option<f64>,
    pub date: String,
    pub pay_due_date: String,
    pub provider_id: Option<String>,
    pub provider_name: Option<String>,
    pub provider_phone: Option<String>,
    pub provider_address: Option<String>,
    pub products: Vec<PurchaseLineInput>,
}

/// Payment amount and new due date, with the user who records the payment (spec 010, research R10).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PurchasePaymentInput {
    pub user_id: String,
    pub amount: f64,
    pub pay_due_date: String,
}

/// Purchase item merged with its product and batch fields.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PurchaseItemRow {
    pub id: String,
    pub purchase_id: String,
    pub product_id: String,
    pub batch_id: String,
    pub quantity: i32,
    pub unit_price: f64,
    pub name: String,
    pub description: Option<String>,
    pub is_expirable: bool,
    pub inventory_id: String,
    pub updated_at: String,
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
    pub created_at: String,
}

/// A purchase summary shown in provider history.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProviderPurchase {
    pub id: String,
    pub date: String,
    pub pay_due_date: String,
    pub total_cost: f64,
    pub paid_amount: f64,
    pub remaining_cost: f64,
    pub status: PurchaseStatus,
    pub items: Vec<ProviderPurchaseItem>,
}

/// Product name and quantity in provider history.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProviderPurchaseItem {
    pub name: String,
    pub quantity: i32,
}
