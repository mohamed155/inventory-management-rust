use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};

use super::{Page, Provider, ProviderInput, ProviderListParams, ProviderPick};

pub fn list_paginated(
    _connection: &Connection,
    _inventory_id: &str,
    _params: &ProviderListParams,
) -> Result<Page<Provider>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn list_all(
    _connection: &Connection,
    _inventory_id: &str,
) -> Result<Vec<ProviderPick>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn get_by_id(_connection: &Connection, _id: &str) -> Result<Option<Provider>, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn create(
    _connection: &Connection,
    _inventory_id: &str,
    _input: &ProviderInput,
) -> Result<Provider, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn update(
    _connection: &Connection,
    _id: &str,
    _input: &ProviderInput,
) -> Result<Provider, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}

pub fn delete(_connection: &Connection, _id: &str) -> Result<Provider, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}
