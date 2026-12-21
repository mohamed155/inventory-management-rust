use serde::{Deserialize, Serialize};
use specta::Type;

pub use crate::contacts::{Page, SortDirection};
use crate::products::DayRange;

pub mod commands;
pub mod list;
pub mod write;

/// Sale header fields returned over IPC.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Sale {
    pub id: String,
    pub user_id: String,
    pub customer_id: String,
    pub inventory_id: String,
    pub paid_amount: f64,
    pub discount: f64,
    pub date: String,
    pub pay_due_date: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Payment state derived from a sale's remaining amount.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum SaleStatus {
    Paid,
    Partial,
}

/// Sale row displayed in the sales page.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SaleRow {
    pub id: String,
    pub user_id: String,
    pub customer_id: String,
    pub inventory_id: String,
    pub paid_amount: f64,
    pub discount: f64,
    pub date: String,
    pub pay_due_date: String,
    pub created_at: String,
    pub updated_at: String,
    pub sold_by: String,
    pub customer_name: String,
    pub items_count: i32,
    pub gross: f64,
    pub total_cost: f64,
    pub remaining_cost: f64,
    pub status: SaleStatus,
    /// Whether the sale has an open data issue (spec 010, T043).
    pub has_issue: bool,
}

/// Allowed sale list sort columns.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SaleSort {
    Date,
    PayDueDate,
    PaidAmount,
    Discount,
    CreatedAt,
    CustomerName,
    SoldBy,
    ItemsCount,
    TotalCost,
    RemainingCost,
}

/// Closed filter set for the sales list.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SaleFilter {
    pub date: Option<DayRange>,
    pub customer_name: Option<String>,
    pub items_count: Option<i32>,
    pub total_cost: Option<f64>,
    pub paid_amount: Option<f64>,
    pub remaining_cost: Option<f64>,
    pub status: Option<SaleStatus>,
}

/// Closed request for one page of sales.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SaleListParams {
    pub page: u32,
    pub sort: Option<SaleSort>,
    pub direction: Option<SortDirection>,
    pub filter: SaleFilter,
}

/// One product line submitted when creating or editing a sale.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SaleLineInput {
    pub id: String,
    pub quantity: i32,
    pub unit_price: f64,
}

/// Sale header and lines accepted by create and edit commands.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SaleInput {
    pub user_id: String,
    pub paid_amount: f64,
    pub discount: Option<f64>,
    pub date: String,
    pub pay_due_date: String,
    pub customer_id: Option<String>,
    pub customer_firstname: Option<String>,
    pub customer_lastname: Option<String>,
    pub customer_phone: Option<String>,
    pub customer_address: Option<String>,
    pub products: Vec<SaleLineInput>,
}

/// Payment amount, the user recording it (spec 010 R10), and new due date.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SalePaymentInput {
    pub user_id: String,
    pub amount: f64,
    pub pay_due_date: String,
}

/// Sale item merged with its product and batch fields.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SaleItemRow {
    pub id: String,
    pub sale_id: String,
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

/// A sale summary shown in customer history.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CustomerSale {
    pub id: String,
    pub date: String,
    pub pay_due_date: String,
    pub total_cost: f64,
    pub paid_amount: f64,
    pub remaining_cost: f64,
    pub status: SaleStatus,
    pub items: Vec<CustomerSaleItem>,
}

/// Product name and quantity shown in customer history.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CustomerSaleItem {
    pub name: String,
    pub quantity: i32,
}
