use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::AppError;

const PAGE_SIZE: u32 = 10;
const FILTER_COLUMNS: [&str; 5] = ["firstname", "lastname", "phone", "address", "name"];

/// Safe SQL fragments and values for a contact list's fixed filters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FilterClause {
    pub sql: String,
    pub params: Vec<String>,
}

/// Trims a phone and maps absent or whitespace-only values to `None`.
pub fn normalize_phone(phone: Option<&str>) -> Option<String> {
    phone
        .map(str::trim)
        .filter(|phone| !phone.is_empty())
        .map(str::to_owned)
}

/// Converts a one-based page to a checked SQLite offset.
pub fn page_offset(page: u32) -> Result<u32, AppError> {
    page.checked_sub(1)
        .and_then(|page_index| page_index.checked_mul(PAGE_SIZE))
        .ok_or_else(|| AppError::internal("page number cannot be converted to an offset"))
}

/// Builds the inventory-scoped filter clause in the caller's fixed column order.
pub fn build_filter_clause(inventory_id: &str, filters: &[(&str, Option<&str>)]) -> FilterClause {
    let mut sql = String::from("inventoryId = ?1");
    let mut params = vec![inventory_id.to_owned()];

    for (column, value) in filters {
        if !FILTER_COLUMNS.contains(column) {
            continue;
        }
        if let Some(value) = value {
            let parameter = params.len() + 1;
            sql.push_str(&format!(" AND {column} LIKE ('%' || ?{parameter} || '%')"));
            params.push((*value).to_owned());
        }
    }

    FilterClause { sql, params }
}

/// Direction used by the closed customer and provider sort enums.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    Desc,
}

/// A page of results and its total count.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub data: Vec<T>,
    pub total: i32,
}

/// Classifies only the constraint violations with domain-specific mappings.
pub fn classify_constraint(error: &rusqlite::Error) -> Option<ConstraintKind> {
    let rusqlite::Error::SqliteFailure(failure, _) = error else {
        return None;
    };

    match failure.extended_code {
        rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => Some(ConstraintKind::Unique),
        rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY => Some(ConstraintKind::ForeignKey),
        _ => None,
    }
}

/// Constraint categories mapped by customer and provider repositories.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConstraintKind {
    Unique,
    ForeignKey,
}
