use tauri::State;

use crate::db::{ipc_count, Db};
use crate::error::AppError;

use super::repo::{self, Inventory};

#[tauri::command]
#[specta::specta]
pub async fn get_all_inventories(db: State<'_, Db>) -> Result<Vec<Inventory>, AppError> {
    db.run("get_all_inventories", repo::get_all).await
}

#[tauri::command]
#[specta::specta]
pub async fn create_inventory(
    db: State<'_, Db>,
    name: String,
    user_id: String,
) -> Result<Inventory, AppError> {
    db.run("create_inventory", move |connection| {
        repo::create(connection, &name, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_inventory_by_id(
    db: State<'_, Db>,
    id: String,
) -> Result<Option<Inventory>, AppError> {
    db.run("get_inventory_by_id", move |connection| {
        repo::get_by_id(connection, &id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_inventories_count(db: State<'_, Db>) -> Result<i32, AppError> {
    db.run("get_inventories_count", |connection| {
        ipc_count(repo::count(connection)?)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn update_inventory(
    db: State<'_, Db>,
    id: String,
    name: String,
    user_id: String,
) -> Result<Inventory, AppError> {
    db.run("update_inventory", move |connection| {
        repo::update(connection, &id, &name, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_inventory(
    db: State<'_, Db>,
    id: String,
    user_id: String,
) -> Result<(), AppError> {
    db.run("delete_inventory", move |connection| {
        repo::delete(connection, &id, &user_id)
    })
    .await
}
