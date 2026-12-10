use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

use super::{CustomerSale, Page, SaleItemRow, SaleListParams, SaleRow};

pub fn list_paginated(
    _connection: &Connection,
    _inventory_id: &str,
    _params: &SaleListParams,
) -> Result<Page<SaleRow>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn get_sale_items(
    _connection: &Connection,
    _sale_id: &str,
) -> Result<Vec<SaleItemRow>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn get_customer_sales(
    _connection: &Connection,
    _inventory_id: &str,
    _customer_id: &str,
) -> Result<Vec<CustomerSale>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}
