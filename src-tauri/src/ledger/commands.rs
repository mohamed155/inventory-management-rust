//! IPC commands of the ledger (spec 010, contracts/ipc-commands.md). Each one is a thin wrapper over a
//! function in `movements`, `payments` or `issues`, which the tests call directly.

use tauri::State;

use crate::db::Db;
use crate::error::AppError;

use super::issues;
use super::movements;
use super::payments;
use super::{BatchMovement, DataIssue, PaymentRecord};

#[tauri::command]
#[specta::specta]
pub async fn get_batch_history(
    db: State<'_, Db>,
    batch_id: String,
) -> Result<Vec<BatchMovement>, AppError> {
    db.run("get_batch_history", move |connection| {
        movements::batch_history(connection, &batch_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_sale_payments(
    db: State<'_, Db>,
    sale_id: String,
) -> Result<Vec<PaymentRecord>, AppError> {
    db.run("get_sale_payments", move |connection| {
        payments::sale_payments(connection, &sale_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_purchase_payments(
    db: State<'_, Db>,
    purchase_id: String,
) -> Result<Vec<PaymentRecord>, AppError> {
    db.run("get_purchase_payments", move |connection| {
        payments::purchase_payments(connection, &purchase_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_data_issues(
    db: State<'_, Db>,
    inventory_id: String,
    user_id: String,
) -> Result<Vec<DataIssue>, AppError> {
    db.run("list_data_issues", move |connection| {
        issues::list_data_issues(connection, &inventory_id, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn acknowledge_data_issue(
    db: State<'_, Db>,
    id: String,
    user_id: String,
) -> Result<DataIssue, AppError> {
    db.run("acknowledge_data_issue", move |connection| {
        issues::acknowledge_data_issue(connection, &id, &user_id)
    })
    .await
}
