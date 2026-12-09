use serde::{Deserialize, Serialize};
use specta::Type;

pub use crate::contacts::Page;
use crate::contacts::SortDirection;

pub mod commands;
pub mod repo;

/// Provider contact fields returned across the IPC boundary.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub phone: Option<String>,
    pub address: Option<String>,
    pub inventory_id: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Provider fields accepted by create and update commands.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProviderInput {
    pub name: String,
    pub phone: Option<String>,
    pub address: Option<String>,
}

/// Allowed provider sort columns.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum ProviderSort {
    Name,
    Phone,
    Address,
}

/// Closed provider filter set.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProviderFilter {
    pub name: Option<String>,
    pub phone: Option<String>,
    pub address: Option<String>,
}

/// Closed provider list request.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProviderListParams {
    pub page: u32,
    pub sort: Option<ProviderSort>,
    pub direction: Option<SortDirection>,
    pub filter: ProviderFilter,
}

/// Provider fields used in selection lists.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ProviderPick {
    pub id: String,
    pub name: String,
}
