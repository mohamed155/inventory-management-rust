use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use specta::Type;
use tauri::{Manager, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_fs::{FsExt, OpenOptions};

use super::auth::{self, AdminCredentials};
use super::{export, restore, safety};
use crate::db::Db;
use crate::error::{AppError, ErrorCode};

#[derive(Clone, Debug, Serialize, Type)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum BackupOutcome {
    Saved,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum RestoreCommandOutcome {
    Restored {
        #[specta(type = std::collections::BTreeMap<String, specta_typescript::Number>)]
        counts: std::collections::BTreeMap<String, i64>,
    },
    Cancelled,
}

fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    app.path()
        .app_data_dir()
        .map_err(|_| AppError::new(ErrorCode::RestoreFailed))
}

fn spawn_failure() -> AppError {
    AppError::new(ErrorCode::RestoreFailed)
}

fn stage_selected_file<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    selected: FilePath,
    destination: &Path,
) -> Result<(), AppError> {
    let mut read_options = OpenOptions::new();
    read_options.read(true);
    let mut source = app
        .fs()
        .open(selected, read_options)
        .map_err(|_| AppError::new(ErrorCode::BackupDamaged))?;
    let mut target = File::create(destination).map_err(|_| spawn_failure())?;
    io::copy(&mut source, &mut target).map_err(|_| AppError::new(ErrorCode::BackupDamaged))?;
    target.sync_all().map_err(|_| spawn_failure())
}

fn write_to_selected_file<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    source: &Path,
    selected: FilePath,
) -> Result<(), AppError> {
    let mut source = File::open(source).map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
    let mut write_options = OpenOptions::new();
    write_options.write(true).create(true).truncate(true);
    let mut target = app
        .fs()
        .open(selected, write_options)
        .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
    io::copy(&mut source, &mut target).map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
    target
        .sync_all()
        .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn export_backup(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    admin: AdminCredentials,
    backup_password: String,
) -> Result<BackupOutcome, AppError> {
    let credentials = admin.clone();
    db.run("export_backup", move |connection| {
        auth::check_admin(connection, Some(&credentials))
    })
    .await?;
    super::format::validate_password(&backup_password)?;

    let dialog_app = app.clone();
    let selected = tauri::async_runtime::spawn_blocking(move || {
        dialog_app
            .dialog()
            .file()
            .set_file_name("inventory-backup.imsbackup")
            .add_filter("Inventory backup", &["imsbackup"])
            .blocking_save_file()
    })
    .await
    .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
    let Some(selected) = selected else {
        return Ok(BackupOutcome::Cancelled);
    };

    let directory = data_dir(&app)?;
    let temp = directory.join(format!(
        "backup-export-{}.imsbackup.part",
        uuid::Uuid::new_v4()
    ));
    let temp_for_export = temp.clone();
    let version = env!("CARGO_PKG_VERSION").to_owned();
    let export_result = db
        .run("export_backup", move |connection| {
            export::export_to(connection, &temp_for_export, &backup_password, &version)
        })
        .await;
    if let Err(error) = export_result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    let copy_app = app.clone();
    let copy_temp = temp.clone();
    let copy_result = tauri::async_runtime::spawn_blocking(move || {
        write_to_selected_file(&copy_app, &copy_temp, selected)
    })
    .await
    .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
    let _ = fs::remove_file(&temp);
    copy_result?;
    Ok(BackupOutcome::Saved)
}

#[tauri::command]
#[specta::specta]
pub async fn restore_backup(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    admin: Option<AdminCredentials>,
    backup_password: String,
) -> Result<RestoreCommandOutcome, AppError> {
    let dialog_app = app.clone();
    let selected = tauri::async_runtime::spawn_blocking(move || {
        dialog_app
            .dialog()
            .file()
            .add_filter("Inventory backup", &["imsbackup"])
            .blocking_pick_file()
    })
    .await
    .map_err(|_| spawn_failure())?;
    let Some(selected) = selected else {
        return Ok(RestoreCommandOutcome::Cancelled);
    };
    let directory = data_dir(&app)?;
    let input = directory.join(format!(
        "restore-input-{}.imsbackup.part",
        uuid::Uuid::new_v4()
    ));
    let copy_app = app.clone();
    let copy_input = input.clone();
    tauri::async_runtime::spawn_blocking(move || {
        stage_selected_file(&copy_app, selected, &copy_input)
    })
    .await
    .map_err(|_| spawn_failure())??;

    let db = crate::db::Db(std::sync::Arc::clone(&db.0));
    let result = tauri::async_runtime::spawn_blocking(move || {
        let result =
            restore::restore_from(&db, &directory, &input, &backup_password, admin.as_ref());
        let _ = fs::remove_file(input);
        result
    })
    .await
    .map_err(|_| spawn_failure())??;
    let restore::RestoreOutcome::Restored { counts } = result;
    Ok(RestoreCommandOutcome::Restored { counts })
}

#[tauri::command]
#[specta::specta]
pub async fn get_safety_copy(
    app: tauri::AppHandle,
) -> Result<Option<safety::SafetyCopyInfo>, AppError> {
    let directory = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || safety::get_safety_copy(&directory))
        .await
        .map_err(|_| spawn_failure())?
}

#[tauri::command]
#[specta::specta]
pub async fn restore_safety_copy(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    admin: AdminCredentials,
) -> Result<RestoreCommandOutcome, AppError> {
    let directory = data_dir(&app)?;
    let db = crate::db::Db(std::sync::Arc::clone(&db.0));
    let result = tauri::async_runtime::spawn_blocking(move || {
        safety::restore_safety_copy(&db, &directory, &admin)
    })
    .await
    .map_err(|_| spawn_failure())??;
    let restore::RestoreOutcome::Restored { counts } = result;
    Ok(RestoreCommandOutcome::Restored { counts })
}

#[tauri::command]
#[specta::specta]
pub async fn delete_safety_copy(
    app: tauri::AppHandle,
    db: State<'_, Db>,
    admin: AdminCredentials,
) -> Result<(), AppError> {
    let credentials = admin.clone();
    db.run("delete_safety_copy", move |connection| {
        auth::check_admin(connection, Some(&credentials))
    })
    .await?;
    let directory = data_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || safety::delete_safety_copy(&directory))
        .await
        .map_err(|_| spawn_failure())?
}
