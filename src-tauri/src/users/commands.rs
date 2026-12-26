use tauri::State;

use crate::db::{ipc_count, Db};
use crate::error::AppError;

use super::repo::{self, NewUser, SafeUser, UserUpdate};

#[tauri::command]
#[specta::specta]
pub async fn sign_in(
    db: State<'_, Db>,
    username: String,
    password: String,
) -> Result<Option<SafeUser>, AppError> {
    db.run("sign_in", move |connection| {
        repo::sign_in(connection, &username, &password)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn unlock_session(
    db: State<'_, Db>,
    user_id: String,
    password: String,
) -> Result<Option<SafeUser>, AppError> {
    db.run("unlock_session", move |connection| {
        repo::unlock_session(connection, &user_id, &password)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_users_count(db: State<'_, Db>) -> Result<i32, AppError> {
    db.run("get_users_count", |connection| {
        ipc_count(repo::count(connection)?)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_user_by_id(db: State<'_, Db>, id: String) -> Result<Option<SafeUser>, AppError> {
    db.run("get_user_by_id", move |connection| {
        repo::get_by_id(connection, &id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_user_by_username(
    db: State<'_, Db>,
    username: String,
) -> Result<Option<SafeUser>, AppError> {
    db.run("get_user_by_username", move |connection| {
        repo::get_by_username(connection, &username)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn create_user(
    db: State<'_, Db>,
    user: NewUser,
    user_id: Option<String>,
) -> Result<SafeUser, AppError> {
    db.run("create_user", move |connection| {
        repo::create(connection, user, user_id.as_deref())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_users(db: State<'_, Db>) -> Result<Vec<SafeUser>, AppError> {
    db.run("get_users", repo::get_all).await
}

#[tauri::command]
#[specta::specta]
pub async fn update_user(
    db: State<'_, Db>,
    id: String,
    data: UserUpdate,
    user_id: String,
) -> Result<SafeUser, AppError> {
    db.run("update_user", move |connection| {
        repo::update(connection, &id, data, &user_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_user(
    db: State<'_, Db>,
    id: String,
    user_id: String,
) -> Result<SafeUser, AppError> {
    db.run("delete_user", move |connection| {
        repo::delete(connection, &id, &user_id)
    })
    .await
}
