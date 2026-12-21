use tauri::State;

use crate::db::{ipc_count, Db};
use crate::error::AppError;

use super::{list, write};
use super::{
    CustomerSale, Page, Sale, SaleInput, SaleItemRow, SaleListParams, SalePaymentInput, SaleRow,
};

#[tauri::command]
#[specta::specta]
pub async fn get_sales_paginated(
    db: State<'_, Db>,
    inventory_id: String,
    params: SaleListParams,
) -> Result<Page<SaleRow>, AppError> {
    db.run("get_sales_paginated", move |connection| {
        let mut page = list::list_paginated(connection, &inventory_id, &params)?;
        page.total = ipc_count(i64::from(page.total))?;
        Ok(page)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_sale(
    db: State<'_, Db>,
    inventory_id: String,
    input: SaleInput,
) -> Result<Sale, AppError> {
    db.run("create_sale", move |connection| {
        write::create(connection, &inventory_id, &input)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn update_sale_with_items(
    db: State<'_, Db>,
    inventory_id: String,
    id: String,
    input: SaleInput,
) -> Result<Sale, AppError> {
    db.run("update_sale_with_items", move |connection| {
        write::update_with_items(connection, &inventory_id, &id, &input)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn update_sale(
    db: State<'_, Db>,
    id: String,
    input: SalePaymentInput,
) -> Result<Sale, AppError> {
    db.run("update_sale", move |connection| {
        write::update_payment(connection, &id, &input)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_sale(db: State<'_, Db>, id: String, user_id: String) -> Result<Sale, AppError> {
    db.run("delete_sale", move |connection| {
        write::delete(connection, &id, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_sale_items(
    db: State<'_, Db>,
    sale_id: String,
) -> Result<Vec<SaleItemRow>, AppError> {
    db.run("get_sale_items", move |connection| {
        list::get_sale_items(connection, &sale_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_customer_sales(
    db: State<'_, Db>,
    inventory_id: String,
    customer_id: String,
) -> Result<Vec<CustomerSale>, AppError> {
    db.run("get_customer_sales", move |connection| {
        list::get_customer_sales(connection, &inventory_id, &customer_id)
    })
    .await
}
