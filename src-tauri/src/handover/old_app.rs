//! Close-the-old-app wait and removal offer (spec 007, T031).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use specta::Type;
use tauri::State;

use crate::db::Db;
use crate::error::AppError;
use crate::win::ElevatedOutcome;

use super::{HandoverState, Loaded, OldAppRemovalAnswer};

pub const OLD_APP_IMAGE_NAME: &str = "Inventory Management.exe";
const OLD_APP_UNINSTALL_KEY: &str = r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\fc82edd6-7b54-5f8e-8608-0a18c69841f7";
const OLD_APP_UNINSTALL_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\fc82edd6-7b54-5f8e-8608-0a18c69841f7";
const POLL_INTERVAL: Duration = Duration::from_millis(500);
const WAIT_LIMIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitAction {
    Retry,
    Quit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartupWaitOutcome {
    Continue,
    Quit,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OldAppStatus {
    pub installed: bool,
    pub offer_answered: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum OldAppRemoval {
    Declined,
    Removed,
    Cancelled,
    Failed,
}

/// Polls for the old app, prompting with Retry or Quit once five seconds expire.
pub fn wait_for_old_app<P, D, S, C>(
    mut probe: P,
    mut dialog: D,
    mut sleep: S,
    mut clock: C,
) -> StartupWaitOutcome
where
    P: FnMut() -> Result<bool, AppError>,
    D: FnMut() -> WaitAction,
    S: FnMut(Duration),
    C: FnMut() -> Duration,
{
    loop {
        let started = clock();
        loop {
            // REPORT: a failed tasklist probe must not strand the user outside the app.
            let running = matches!(probe(), Ok(true));
            if !running {
                return StartupWaitOutcome::Continue;
            }

            let elapsed = clock().saturating_sub(started);
            if elapsed >= WAIT_LIMIT {
                break;
            }
            sleep(POLL_INTERVAL.min(WAIT_LIMIT - elapsed));
        }

        match dialog() {
            WaitAction::Retry => continue,
            WaitAction::Quit => return StartupWaitOutcome::Quit,
        }
    }
}

/// Computes the old-app status using an injected registry reader and an explicit data directory.
pub fn get_old_app_status_with<F>(
    data_dir: &Path,
    mut registry_reader: F,
) -> Result<OldAppStatus, AppError>
where
    F: FnMut(&str, &str) -> Result<Option<String>, AppError>,
{
    let installed = registry_reader(OLD_APP_UNINSTALL_KEY, "DisplayVersion")?.is_some();
    let offer_answered = match super::load(data_dir) {
        Loaded::Empty => false,
        Loaded::Loaded(state) => state.old_app_removal_offer.is_some(),
        Loaded::Unreadable => true,
    };
    Ok(OldAppStatus {
        installed,
        offer_answered,
    })
}

/// Returns the offer state and its answer timestamp when one has been recorded.
fn removal_answer(data_dir: &Path) -> Result<Option<OldAppRemovalAnswer>, AppError> {
    match super::load(data_dir) {
        Loaded::Empty => Ok(None),
        Loaded::Loaded(HandoverState {
            old_app_removal_offer,
            ..
        }) => Ok(old_app_removal_offer.map(|record| record.answer)),
        Loaded::Unreadable => Err(AppError::internal(
            "handover state exists but is unreadable",
        )),
    }
}

/// Records a decline or runs the single elevated removal script and records only success.
pub fn answer_old_app_removal_with<R, E>(
    data_dir: &Path,
    accept: bool,
    new_app_exe: &Path,
    mut registry_reader: R,
    mut elevated_runner: E,
) -> Result<OldAppRemoval, AppError>
where
    R: FnMut(&str, &str) -> Result<Option<String>, AppError>,
    E: FnMut(&str) -> Result<ElevatedOutcome, AppError>,
{
    if let Some(answer) = removal_answer(data_dir)? {
        return Ok(match answer {
            OldAppRemovalAnswer::Accepted => OldAppRemoval::Removed,
            OldAppRemovalAnswer::Declined => OldAppRemoval::Declined,
        });
    }

    if !accept {
        super::record_removal_answer(data_dir, OldAppRemovalAnswer::Declined).map_err(|error| {
            AppError::internal(format!("could not record removal decline: {error}"))
        })?;
        return Ok(OldAppRemoval::Declined);
    }

    let quiet_uninstall = registry_reader(OLD_APP_UNINSTALL_KEY, "QuietUninstallString")?;
    let Some(quiet_uninstall) = quiet_uninstall else {
        return Ok(OldAppRemoval::Failed);
    };
    let script = build_removal_script(new_app_exe, &quiet_uninstall);
    match elevated_runner(&script)? {
        ElevatedOutcome::Exited(0) => {
            super::record_removal_answer(data_dir, OldAppRemovalAnswer::Accepted).map_err(
                |error| {
                    AppError::internal(format!(
                        "old app was removed but its answer could not be recorded: {error}"
                    ))
                },
            )?;
            Ok(OldAppRemoval::Removed)
        }
        ElevatedOutcome::Cancelled => Ok(OldAppRemoval::Cancelled),
        ElevatedOutcome::Exited(_) => Ok(OldAppRemoval::Failed),
    }
}

/// Builds the one-shot elevated uninstaller and shortcut restoration script.
pub fn build_removal_script(new_app_exe: &Path, quiet_uninstall: &str) -> String {
    let executable = quote_powershell(&new_app_exe.to_string_lossy());
    let uninstall = quote_powershell(quiet_uninstall);
    format!(
        r#"$ErrorActionPreference = 'Stop'
$QuietUninstallString = {uninstall}
$newAppExe = {executable}
$subKey = '{OLD_APP_UNINSTALL_SUBKEY}'
$views = @([Microsoft.Win32.RegistryView]::Registry64, [Microsoft.Win32.RegistryView]::Registry32)
$installed = $false
foreach ($view in $views) {{
    $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine, $view)
    $key = $base.OpenSubKey($subKey)
    if ($key) {{ $installed = $true; $key.Close() }}
    $base.Close()
    if ($installed) {{ break }}
}}
if ($installed) {{
    if ($QuietUninstallString -notmatch '^\s*"(?<exe>[^"]+)"\s*(?<args>.*)$') {{ exit 3 }}
    $uninstaller = $Matches['exe']
    $arguments = $Matches['args']
    try {{ Start-Process -FilePath $uninstaller -ArgumentList $arguments -Wait -PassThru | Out-Null }} catch {{ exit 3 }}
    $deadline = [DateTime]::UtcNow.AddMinutes(2)
    do {{
        $installed = $false
        foreach ($view in $views) {{
            $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine, $view)
            $key = $base.OpenSubKey($subKey)
            if ($key) {{ $installed = $true; $key.Close() }}
            $base.Close()
            if ($installed) {{ break }}
        }}
        if ($installed) {{ Start-Sleep -Milliseconds 500 }}
    }} while ($installed -and [DateTime]::UtcNow -lt $deadline)
    if ($installed) {{ exit 2 }}
}}
try {{
    $shell = New-Object -ComObject WScript.Shell
    $workingDirectory = Split-Path -Parent $newAppExe
    foreach ($folder in @([Environment]::GetFolderPath('CommonDesktopDirectory'), [Environment]::GetFolderPath('CommonPrograms'))) {{
        $shortcut = $shell.CreateShortcut((Join-Path $folder 'Inventory Management.lnk'))
        $shortcut.TargetPath = $newAppExe
        $shortcut.WorkingDirectory = $workingDirectory
        $shortcut.Save()
    }}
}} catch {{ exit 3 }}
exit 0"#
    )
}

fn quote_powershell(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn data_dir(db: &Db) -> Result<PathBuf, AppError> {
    let connection =
        db.0.lock()
            .map_err(|_| AppError::internal("database connection mutex is poisoned"))?;
    let path = connection
        .path()
        .ok_or_else(|| AppError::internal("database connection has no filesystem path"))?;
    Path::new(path)
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| AppError::internal("database path has no parent directory"))
}

/// Gets whether the old app is installed and whether the removal offer was already answered.
#[tauri::command]
#[specta::specta]
pub async fn get_old_app_status(db: State<'_, Db>) -> Result<OldAppStatus, AppError> {
    // Spec 009 FR-003: the Electron app never existed on a phone, so there is nothing to offer.
    if cfg!(mobile) {
        return Ok(OldAppStatus {
            installed: false,
            offer_answered: true,
        });
    }
    let directory = data_dir(&db)?;
    let result = tauri::async_runtime::spawn_blocking(move || {
        get_old_app_status_with(&directory, crate::win::reg_query_value)
    })
    .await
    .map_err(|error| AppError::internal(format!("old app status task failed: {error}")))
    .and_then(|result| result);
    reported(result)
}

/// Answers the old-app removal offer and starts the safe uninstaller only on acceptance.
#[tauri::command]
#[specta::specta]
pub async fn answer_old_app_removal(
    db: State<'_, Db>,
    accept: bool,
) -> Result<OldAppRemoval, AppError> {
    if cfg!(mobile) {
        let _ = accept;
        return Ok(OldAppRemoval::Declined);
    }
    let directory = data_dir(&db)?;
    let result = tauri::async_runtime::spawn_blocking(move || {
        let executable = std::env::current_exe().map_err(|error| {
            AppError::internal(format!("could not resolve app executable: {error}"))
        })?;
        answer_old_app_removal_with(
            &directory,
            accept,
            &executable,
            crate::win::reg_query_value,
            crate::win::run_powershell_elevated_and_wait,
        )
    })
    .await
    .map_err(|error| AppError::internal(format!("old app removal task failed: {error}")))
    .and_then(|result| result);
    reported(result)
}

/// These commands do not go through `Db::run`, so they report their own unexpected errors (FR-021).
fn reported<T>(result: Result<T, AppError>) -> Result<T, AppError> {
    if let Err(error) = &result {
        crate::reporting::capture_app_error(error);
    }
    result
}
