use tauri::State;

use crate::db::{ipc_count, Db};
use crate::error::AppError;

use super::list;
use super::write;
use super::{
    Page, ProviderPurchase, Purchase, PurchaseInput, PurchaseItemRow, PurchaseListParams,
    PurchasePaymentInput, PurchaseRow,
};

#[tauri::command]
#[specta::specta]
pub async fn get_purchases_paginated(
    db: State<'_, Db>,
    inventory_id: String,
    params: PurchaseListParams,
) -> Result<Page<PurchaseRow>, AppError> {
    db.run("get_purchases_paginated", move |connection| {
        let mut page = list::list_paginated(connection, &inventory_id, &params)?;
        page.total = ipc_count(i64::from(page.total))?;
        Ok(page)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_purchase(
    db: State<'_, Db>,
    inventory_id: String,
    input: PurchaseInput,
) -> Result<Purchase, AppError> {
    db.run("create_purchase", move |connection| {
        write::create(connection, &inventory_id, &input)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn update_purchase_with_items(
    db: State<'_, Db>,
    inventory_id: String,
    id: String,
    input: PurchaseInput,
) -> Result<Purchase, AppError> {
    db.run("update_purchase_with_items", move |connection| {
        write::update_with_items(connection, &inventory_id, &id, &input)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn update_purchase(
    db: State<'_, Db>,
    id: String,
    input: PurchasePaymentInput,
) -> Result<Purchase, AppError> {
    db.run("update_purchase", move |connection| {
        write::update_payment(connection, &id, &input)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_purchase(
    db: State<'_, Db>,
    id: String,
    user_id: String,
) -> Result<Purchase, AppError> {
    db.run("delete_purchase", move |connection| {
        write::delete(connection, &id, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_purchase_items(
    db: State<'_, Db>,
    purchase_id: String,
) -> Result<Vec<PurchaseItemRow>, AppError> {
    db.run("get_purchase_items", move |connection| {
        list::get_purchase_items(connection, &purchase_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_provider_purchases(
    db: State<'_, Db>,
    inventory_id: String,
    provider_id: String,
) -> Result<Vec<ProviderPurchase>, AppError> {
    db.run("get_provider_purchases", move |connection| {
        list::get_provider_purchases(connection, &inventory_id, &provider_id)
    })
    .await
}
