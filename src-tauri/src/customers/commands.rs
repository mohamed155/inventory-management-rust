use tauri::State;

use crate::db::{ipc_count, Db};
use crate::error::AppError;

use super::repo;
use super::{Customer, CustomerInput, CustomerListParams, CustomerPick, Page};

#[tauri::command]
#[specta::specta]
pub async fn get_customers_paginated(
    db: State<'_, Db>,
    inventory_id: String,
    params: CustomerListParams,
) -> Result<Page<Customer>, AppError> {
    db.run("get_customers_paginated", move |connection| {
        let mut page = repo::list_paginated(connection, &inventory_id, &params)?;
        page.total = ipc_count(i64::from(page.total))?;
        Ok(page)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_customers(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<Vec<CustomerPick>, AppError> {
    db.run("get_customers", move |connection| {
        repo::list_all(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_customer_by_id(
    db: State<'_, Db>,
    id: String,
) -> Result<Option<Customer>, AppError> {
    db.run("get_customer_by_id", move |connection| {
        repo::get_by_id(connection, &id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_customer(
    db: State<'_, Db>,
    inventory_id: String,
    input: CustomerInput,
    user_id: String,
) -> Result<Customer, AppError> {
    db.run("create_customer", move |connection| {
        repo::create(connection, &inventory_id, &input, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn update_customer(
    db: State<'_, Db>,
    id: String,
    input: CustomerInput,
    user_id: String,
) -> Result<Customer, AppError> {
    db.run("update_customer", move |connection| {
        repo::update(connection, &id, &input, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_customer(
    db: State<'_, Db>,
    id: String,
    user_id: String,
) -> Result<Customer, AppError> {
    db.run("delete_customer", move |connection| {
        repo::delete(connection, &id, &user_id)
    })
    .await
}
