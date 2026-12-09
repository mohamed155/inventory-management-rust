use serde::{Deserialize, Serialize};
use specta::Type;

pub use crate::contacts::Page;
use crate::contacts::SortDirection;

pub mod commands;
pub mod repo;

/// Customer contact fields returned across the IPC boundary.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Customer {
    pub id: String,
    pub firstname: String,
    pub lastname: String,
    pub phone: Option<String>,
    pub address: Option<String>,
    pub inventory_id: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Customer fields accepted by create and update commands.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CustomerInput {
    pub firstname: String,
    pub lastname: String,
    pub phone: Option<String>,
    pub address: Option<String>,
}

/// Allowed customer sort columns.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum CustomerSort {
    Firstname,
    Lastname,
    Phone,
    Address,
}

/// Closed customer filter set.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CustomerFilter {
    pub firstname: Option<String>,
    pub lastname: Option<String>,
    pub phone: Option<String>,
    pub address: Option<String>,
}

/// Closed customer list request.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CustomerListParams {
    pub page: u32,
    pub sort: Option<CustomerSort>,
    pub direction: Option<SortDirection>,
    pub filter: CustomerFilter,
}

/// Customer fields used in selection lists.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CustomerPick {
    pub id: String,
    pub firstname: String,
    pub lastname: String,
}
