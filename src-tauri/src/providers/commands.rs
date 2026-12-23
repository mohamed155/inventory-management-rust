use tauri::State;

use crate::db::{ipc_count, Db};
use crate::error::AppError;

use super::repo;
use super::{Page, Provider, ProviderInput, ProviderListParams, ProviderPick};

#[tauri::command]
#[specta::specta]
pub async fn get_providers_paginated(
    db: State<'_, Db>,
    inventory_id: String,
    params: ProviderListParams,
) -> Result<Page<Provider>, AppError> {
    db.run("get_providers_paginated", move |connection| {
        let page = repo::list_paginated(connection, &inventory_id, &params)?;
        let total = ipc_count(i64::from(page.total))?;
        Ok(Page {
            data: page.data,
            total,
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_providers(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<Vec<ProviderPick>, AppError> {
    db.run("get_providers", move |connection| {
        repo::list_all(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_provider_by_id(
    db: State<'_, Db>,
    id: String,
) -> Result<Option<Provider>, AppError> {
    db.run("get_provider_by_id", move |connection| {
        repo::get_by_id(connection, &id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_provider(
    db: State<'_, Db>,
    inventory_id: String,
    input: ProviderInput,
    user_id: String,
) -> Result<Provider, AppError> {
    db.run("create_provider", move |connection| {
        repo::create(connection, &inventory_id, &input, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn update_provider(
    db: State<'_, Db>,
    id: String,
    input: ProviderInput,
    user_id: String,
) -> Result<Provider, AppError> {
    db.run("update_provider", move |connection| {
        repo::update(connection, &id, &input, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_provider(
    db: State<'_, Db>,
    id: String,
    user_id: String,
) -> Result<Provider, AppError> {
    db.run("delete_provider", move |connection| {
        repo::delete(connection, &id, &user_id)
    })
    .await
}
