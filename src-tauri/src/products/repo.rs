use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

use super::{
    BatchWithProduct, Page, ProductBatch, ProductBatchInput, ProductBatchListParams, ProductPick,
    StockRow,
};

pub fn list_paginated(
    _connection: &Connection,
    _inventory_id: &str,
    _params: &ProductBatchListParams,
) -> Result<Page<StockRow>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn list_batches(
    _connection: &Connection,
    _inventory_id: &str,
) -> Result<Vec<BatchWithProduct>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn list_products(
    _connection: &Connection,
    _inventory_id: &str,
) -> Result<Vec<ProductPick>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn create(
    _connection: &Connection,
    _inventory_id: &str,
    _input: &ProductBatchInput,
) -> Result<ProductBatch, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn update(
    _connection: &Connection,
    _id: &str,
    _input: &ProductBatchInput,
) -> Result<ProductBatch, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn delete(_connection: &Connection, _id: &str) -> Result<ProductBatch, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}
