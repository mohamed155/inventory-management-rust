use tauri::State;

use crate::db::{ipc_count, Db};
use crate::error::AppError;

use super::repo;
use super::{
    BatchWithProduct, Page, ProductBatch, ProductBatchInput, ProductBatchListParams, ProductPick,
    StockRow,
};

#[tauri::command]
#[specta::specta]
pub async fn get_product_batches_paginated(
    db: State<'_, Db>,
    inventory_id: String,
    params: ProductBatchListParams,
) -> Result<Page<StockRow>, AppError> {
    db.run("get_product_batches_paginated", move |connection| {
        let mut page = repo::list_paginated(connection, &inventory_id, &params)?;
        page.total = ipc_count(i64::from(page.total))?;
        Ok(page)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_product_batches(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<Vec<BatchWithProduct>, AppError> {
    db.run("get_product_batches", move |connection| {
        repo::list_batches(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_products(
    db: State<'_, Db>,
    inventory_id: String,
) -> Result<Vec<ProductPick>, AppError> {
    db.run("get_products", move |connection| {
        repo::list_products(connection, &inventory_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_product_batch(
    db: State<'_, Db>,
    inventory_id: String,
    input: ProductBatchInput,
) -> Result<ProductBatch, AppError> {
    db.run("create_product_batch", move |connection| {
        repo::create(connection, &inventory_id, &input)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn update_product_batch(
    db: State<'_, Db>,
    id: String,
    input: ProductBatchInput,
) -> Result<ProductBatch, AppError> {
    db.run("update_product_batch", move |connection| {
        repo::update(connection, &id, &input)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_product_batch(
    db: State<'_, Db>,
    id: String,
    user_id: String,
) -> Result<ProductBatch, AppError> {
    db.run("delete_product_batch", move |connection| {
        repo::delete(connection, &id, &user_id)
    })
    .await
}
