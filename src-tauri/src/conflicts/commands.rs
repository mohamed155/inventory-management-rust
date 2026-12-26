//! The IPC layer of spec 012 (contracts/ipc-and-ui.md "New commands"): thin wrappers over functions in
//! `view` and `history`, which the tests call directly. `user_id` is the signed-in user and must exist.

use tauri::State;

use crate::db::Db;
use crate::error::AppError;
use crate::sync::actor::acting_user;

use super::effects::Choice;
use super::ResolutionPreview;
use super::{history, view};
use super::{
    ConflictDetails, ConflictFilter, ConflictListItem, ConflictMark, ConflictSummary,
    HistoryDetails, HistoryItem, HistoryPage,
};

#[tauri::command]
#[specta::specta]
pub async fn get_conflict_summary(
    db: State<'_, Db>,
    user_id: String,
) -> Result<ConflictSummary, AppError> {
    db.run("get_conflict_summary", move |connection| {
        view::summary(connection, &acting_user(connection, &user_id)?)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_conflict_marks(
    db: State<'_, Db>,
    user_id: String,
) -> Result<Vec<ConflictMark>, AppError> {
    db.run("get_conflict_marks", move |connection| {
        view::marks(connection, &acting_user(connection, &user_id)?)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_conflicts(
    db: State<'_, Db>,
    user_id: String,
    filter: ConflictFilter,
) -> Result<Vec<ConflictListItem>, AppError> {
    db.run("list_conflicts", move |connection| {
        view::list(connection, &acting_user(connection, &user_id)?, &filter)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn list_conflict_history(
    db: State<'_, Db>,
    user_id: String,
    page: u32,
    page_size: u32,
    filter: ConflictFilter,
) -> Result<HistoryPage, AppError> {
    db.run("list_conflict_history", move |connection| {
        let actor = acting_user(connection, &user_id)?;
        history::list(connection, &actor, page, page_size, &filter)
    })
    .await
}

/// `entry_id` may also be a conflict ID: the batch and payment history link by it.
#[tauri::command]
#[specta::specta]
pub async fn get_conflict_history(
    db: State<'_, Db>,
    user_id: String,
    entry_id: String,
) -> Result<HistoryDetails, AppError> {
    db.run("get_conflict_history", move |connection| {
        history::details(connection, &acting_user(connection, &user_id)?, &entry_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_record_history(
    db: State<'_, Db>,
    user_id: String,
    record_type: String,
    record_id: String,
) -> Result<Vec<HistoryItem>, AppError> {
    db.run("get_record_history", move |connection| {
        let actor = acting_user(connection, &user_id)?;
        history::record(connection, &actor, &record_type, &record_id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_conflict(
    db: State<'_, Db>,
    user_id: String,
    id: String,
) -> Result<ConflictDetails, AppError> {
    db.run("get_conflict", move |connection| {
        view::details(connection, &acting_user(connection, &user_id)?, &id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn get_uncovered_units(
    db: State<'_, Db>,
    user_id: String,
    id: String,
    choice: Choice,
) -> Result<i32, AppError> {
    db.run("get_uncovered_units", move |connection| {
        let actor = acting_user(connection, &user_id)?;
        view::uncovered_units(connection, &actor, &id, &choice)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn preview_resolution(
    db: State<'_, Db>,
    user_id: String,
    id: String,
    token: String,
    choice: Choice,
) -> Result<ResolutionPreview, AppError> {
    db.run("preview_resolution", move |connection| {
        let actor = acting_user(connection, &user_id)?;
        view::preview(connection, &actor, &id, &token, &choice)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_conflict(
    db: State<'_, Db>,
    user_id: String,
    id: String,
    token: String,
    choice: Choice,
) -> Result<HistoryDetails, AppError> {
    db.run("resolve_conflict", move |connection| {
        let actor = acting_user(connection, &user_id)?;
        view::save(connection, &actor, &id, &token, &choice)
    })
    .await
}
