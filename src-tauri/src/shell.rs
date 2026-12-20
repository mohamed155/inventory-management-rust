use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{Emitter, Manager, Runtime, WebviewWindow, Window};

use crate::error::AppError;
use crate::startup::report;

/// Logs a shell command's private technical detail and returns a generic IPC error.
pub fn log_shell_error(command: &str, detail: impl Into<String>) -> AppError {
    let error = AppError::internal(detail);
    report::log_runtime_error(command, &error);
    error
}

/// Tracks the last maximize state emitted by the main window.
#[derive(Default)]
pub struct MaximizedState(Mutex<Option<bool>>);

/// Maps Rust's platform names to Electron's `process.platform` values.
pub fn platform_name(platform: &str) -> &'static str {
    match platform {
        "windows" => "win32",
        "macos" => "darwin",
        "linux" => "linux",
        "android" => "android",
        "ios" => "ios",
        _ => "linux",
    }
}

/// Returns the new value only when it differs from the last emitted state.
pub fn next_emit(last: Option<bool>, now: bool) -> Option<bool> {
    (last != Some(now)).then_some(now)
}

/// Handles a resize event and emits the maximize state only when it changes.
pub fn handle_resize<R: Runtime>(window: &Window<R>) {
    if window.label() != "main" {
        return;
    }
    let Ok(now) = window.is_maximized() else {
        return;
    };
    let state = window.state::<MaximizedState>();
    let Ok(mut last) = state.0.lock() else {
        return;
    };
    if let Some(value) = next_emit(*last, now) {
        if window.emit("window-maximized", value).is_ok() {
            *last = Some(value);
        }
    }
}

#[derive(Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum PlatformValue {
    Win32,
    Darwin,
    Linux,
    Android,
    Ios,
}

impl From<&'static str> for PlatformValue {
    fn from(value: &'static str) -> Self {
        match value {
            "win32" => Self::Win32,
            "darwin" => Self::Darwin,
            "android" => Self::Android,
            "ios" => Self::Ios,
            _ => Self::Linux,
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn platform() -> PlatformValue {
    platform_name(std::env::consts::OS).into()
}

/// Android back from the first screen (spec 009 FR-020): sends the app to the background. Does nothing on
/// Windows and iOS.
#[tauri::command]
#[specta::specta]
pub fn leave_app(app: tauri::AppHandle) -> Result<(), AppError> {
    use tauri_plugin_native_shell::NativeShellExt;
    app.native_shell()
        .leave_app()
        .map_err(|error| log_shell_error("leave_app", error.to_string()))
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PrintPageLabels {
    prefix: String,
    middle: String,
    suffix: String,
}

/// Starts the native invoice print flow on mobile; desktop platforms intentionally no-op.
#[tauri::command]
#[specta::specta]
pub async fn print_webview(
    app: tauri::AppHandle,
    job_name: String,
    header: Option<String>,
    page_labels: Option<PrintPageLabels>,
) -> Result<(), AppError> {
    use tauri_plugin_native_shell::NativeShellExt;
    app.native_shell()
        .print_webview(
            job_name,
            header,
            page_labels.map(|labels| tauri_plugin_native_shell::PrintPageLabels {
                prefix: labels.prefix,
                middle: labels.middle,
                suffix: labels.suffix,
            }),
        )
        .await
        .map_err(|error| log_shell_error("print_webview", error.to_string()))
}

#[tauri::command]
#[specta::specta]
pub fn is_maximized(window: WebviewWindow) -> Result<bool, AppError> {
    // Spec 009 FR-003: a phone has no window frame, so there is nothing to maximize.
    #[cfg(mobile)]
    {
        let _ = window;
        Ok(false)
    }
    #[cfg(desktop)]
    window.is_maximized().map_err(|error| {
        log_shell_error(
            "is_maximized",
            format!("failed to read maximize state: {error}"),
        )
    })
}

#[tauri::command]
#[specta::specta]
pub fn restore_window(window: WebviewWindow) -> Result<(), AppError> {
    #[cfg(mobile)]
    {
        let _ = window;
        Ok(())
    }
    #[cfg(desktop)]
    {
        restore_desktop_window(window)
    }
}

#[cfg(desktop)]
fn restore_desktop_window(window: WebviewWindow) -> Result<(), AppError> {
    let result = if window.is_maximized().map_err(|error| {
        log_shell_error(
            "restore_window",
            format!("failed to read maximize state: {error}"),
        )
    })? {
        window.unmaximize()
    } else {
        window.unminimize()
    };
    result.map_err(|error| {
        log_shell_error(
            "restore_window",
            format!("failed to restore window: {error}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{next_emit, platform_name};

    #[test]
    fn platform_names_match_the_electron_values() {
        assert_eq!(platform_name("windows"), "win32");
        assert_eq!(platform_name("macos"), "darwin");
        assert_eq!(platform_name("linux"), "linux");
    }

    #[test]
    fn phone_platform_names_are_reported_as_themselves() {
        // Spec 009 contracts/platform-adapter.md: the adapter learns it runs on a phone.
        assert_eq!(platform_name("android"), "android");
        assert_eq!(platform_name("ios"), "ios");
        assert!(matches!(
            super::PlatformValue::from(platform_name("android")),
            super::PlatformValue::Android
        ));
        assert!(matches!(
            super::PlatformValue::from(platform_name("ios")),
            super::PlatformValue::Ios
        ));
    }

    #[test]
    fn maximized_state_emits_only_when_it_changes() {
        assert_eq!(next_emit(None, false), Some(false));
        assert_eq!(next_emit(Some(false), false), None);
        assert_eq!(next_emit(Some(false), true), Some(true));
        assert_eq!(next_emit(Some(true), true), None);
        assert_eq!(next_emit(Some(true), false), Some(false));
    }
}
