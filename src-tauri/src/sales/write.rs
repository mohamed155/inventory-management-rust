use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

use super::{Sale, SaleInput, SalePaymentInput};

pub fn create(
    _connection: &Connection,
    _inventory_id: &str,
    _input: &SaleInput,
) -> Result<Sale, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn update_with_items(
    _connection: &Connection,
    _inventory_id: &str,
    _id: &str,
    _input: &SaleInput,
) -> Result<Sale, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn update_payment(
    _connection: &Connection,
    _id: &str,
    _input: &SalePaymentInput,
) -> Result<Sale, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn delete(_connection: &Connection, _id: &str) -> Result<Sale, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}
