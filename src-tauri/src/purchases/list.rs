use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

use super::{Page, ProviderPurchase, PurchaseItemRow, PurchaseListParams, PurchaseRow};

pub fn list_paginated(
    _connection: &Connection,
    _inventory_id: &str,
    _params: &PurchaseListParams,
) -> Result<Page<PurchaseRow>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn get_purchase_items(
    _connection: &Connection,
    _purchase_id: &str,
) -> Result<Vec<PurchaseItemRow>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn get_provider_purchases(
    _connection: &Connection,
    _inventory_id: &str,
    _provider_id: &str,
) -> Result<Vec<ProviderPurchase>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}
