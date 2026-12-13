//! Native pieces the phone builds need (spec 009, research R9). It is called only from the app's own Rust
//! commands, never from the WebView, and it does nothing on Windows.
//!
//! This crate cannot forbid `unsafe_code` like the main crate: Tauri's iOS plugin binding macro expands to an
//! `extern "C"` declaration. No `unsafe` is written by hand here.

use std::marker::PhantomData;

use serde::Serialize;
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime};

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_native_shell);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[cfg(mobile)]
    #[error("native call failed: {0}")]
    Native(#[from] tauri::plugin::mobile::PluginInvokeError),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExcludeFromBackup {
    paths: Vec<String>,
}

/// Handle to the native side. Methods are no-ops on desktop.
pub struct NativeShell<R: Runtime> {
    #[cfg(mobile)]
    handle: tauri::plugin::PluginHandle<R>,
    #[cfg(desktop)]
    _runtime: PhantomData<fn() -> R>,
}

impl<R: Runtime> NativeShell<R> {
    /// Android: moves the app to the background, which is what back from the first screen does.
    pub fn leave_app(&self) -> Result<()> {
        #[cfg(mobile)]
        {
            self.handle.run_mobile_plugin::<()>("leaveApp", ())?;
        }
        Ok(())
    }

    /// iOS: marks each path as excluded from iCloud and device backups (FR-005). Android handles this in its
    /// manifest rules, so its side does nothing.
    pub fn exclude_from_backup(&self, paths: Vec<String>) -> Result<()> {
        #[cfg(mobile)]
        {
            self.handle
                .run_mobile_plugin::<()>("excludeFromBackup", ExcludeFromBackup { paths })?;
        }
        #[cfg(desktop)]
        {
            let _ = ExcludeFromBackup { paths };
        }
        Ok(())
    }
}

/// Reaches the plugin from an `AppHandle` or a `Window`.
pub trait NativeShellExt<R: Runtime> {
    fn native_shell(&self) -> &NativeShell<R>;
}

impl<R: Runtime, T: Manager<R>> NativeShellExt<R> for T {
    fn native_shell(&self) -> &NativeShell<R> {
        self.state::<NativeShell<R>>().inner()
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("native-shell")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            let handle = api.register_android_plugin("com.mohamed155.nativeshell", "NativeShellPlugin")?;
            #[cfg(target_os = "ios")]
            let handle = api.register_ios_plugin(init_plugin_native_shell)?;
            #[cfg(mobile)]
            app.manage(NativeShell { handle });
            #[cfg(desktop)]
            {
                let _ = api;
                app.manage(NativeShell::<R> {
                    _runtime: PhantomData,
                });
            }
            Ok(())
        })
        .build()
}
