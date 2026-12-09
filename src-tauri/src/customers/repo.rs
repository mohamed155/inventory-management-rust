use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

use super::{Customer, CustomerInput, CustomerListParams, CustomerPick, Page};

pub fn list_paginated(
    _connection: &Connection,
    _inventory_id: &str,
    _params: &CustomerListParams,
) -> Result<Page<Customer>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn list_all(
    _connection: &Connection,
    _inventory_id: &str,
) -> Result<Vec<CustomerPick>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn get_by_id(_connection: &Connection, _id: &str) -> Result<Option<Customer>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn create(
    _connection: &Connection,
    _inventory_id: &str,
    _input: &CustomerInput,
) -> Result<Customer, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn update(
    _connection: &Connection,
    _id: &str,
    _input: &CustomerInput,
) -> Result<Customer, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn delete(_connection: &Connection, _id: &str) -> Result<Customer, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}
