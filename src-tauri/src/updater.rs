//! Update state machine and schedule (spec 007, T037).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, State};
#[cfg(desktop)]
use tauri_plugin_updater::{Update, UpdaterExt};
use tauri_specta::Event;

const UPDATE_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum UpdateStatus {
    Idle,
    Available,
    Downloading,
    Downloaded,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum UpdateErrorStage {
    Download,
    Install,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type, Event)]
#[tauri_specta(event_name = "update-error")]
pub struct UpdateError {
    pub stage: UpdateErrorStage,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type, Event)]
#[tauri_specta(event_name = "update-available")]
pub struct UpdateAvailable;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type, Event)]
#[tauri_specta(event_name = "update-downloaded")]
pub struct UpdateDownloaded;

/// Synchronous boundary around the updater plugin, allowing the state machine to use fakes.
pub trait UpdateSource: Send + Sync + 'static {
    fn check(&self) -> Result<bool, String>;
    fn download(&self) -> Result<(), String>;
    fn install(&self) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateEvent {
    Available,
    Downloaded,
    Error(UpdateErrorStage),
}

/// Receives state-machine events; the production implementation emits typed Tauri events.
pub trait UpdateEmitter: Send + Sync + 'static {
    fn emit(&self, event: UpdateEvent);
}

struct TauriUpdateEmitter(AppHandle);

impl UpdateEmitter for TauriUpdateEmitter {
    fn emit(&self, event: UpdateEvent) {
        match event {
            UpdateEvent::Available => {
                let _ = UpdateAvailable.emit(&self.0);
            }
            UpdateEvent::Downloaded => {
                let _ = UpdateDownloaded.emit(&self.0);
            }
            UpdateEvent::Error(stage) => {
                let _ = UpdateError { stage }.emit(&self.0);
            }
        }
    }
}

struct ManagerInner {
    status: Mutex<UpdateStatus>,
    installing: AtomicBool,
    source: Arc<dyn UpdateSource>,
    emitter: Arc<dyn UpdateEmitter>,
}

/// Manages updater state independently from Tauri, for deterministic tests.
#[derive(Clone)]
pub struct UpdateManager {
    inner: Arc<ManagerInner>,
}

impl UpdateManager {
    pub fn new(source: Arc<dyn UpdateSource>, emitter: Arc<dyn UpdateEmitter>) -> Self {
        Self {
            inner: Arc::new(ManagerInner {
                status: Mutex::new(UpdateStatus::Idle),
                installing: AtomicBool::new(false),
                source,
                emitter,
            }),
        }
    }

    pub fn from_app(app: AppHandle) -> Self {
        // Spec 009 FR-033: phones update only through the app stores, so their source never finds one.
        #[cfg(desktop)]
        let source: Arc<dyn UpdateSource> = Arc::new(TauriUpdateSource::new(app.clone()));
        #[cfg(mobile)]
        let source: Arc<dyn UpdateSource> = Arc::new(StoreOnlyUpdateSource);
        Self::new(source, Arc::new(TauriUpdateEmitter(app)))
    }

    pub fn get_update_status(&self) -> UpdateStatus {
        self.inner
            .status
            .lock()
            .map(|status| *status)
            .unwrap_or(UpdateStatus::Idle)
    }

    /// A failed or empty check is intentionally silent (FR-017).
    pub fn check_for_update(&self) {
        if matches!(
            self.get_update_status(),
            UpdateStatus::Downloading | UpdateStatus::Downloaded
        ) {
            return;
        }

        if self.inner.source.check() != Ok(true) {
            return;
        }

        let Ok(mut status) = self.inner.status.lock() else {
            return;
        };
        if matches!(
            *status,
            UpdateStatus::Downloading | UpdateStatus::Downloaded
        ) {
            return;
        }
        *status = UpdateStatus::Available;
        drop(status);
        self.inner.emitter.emit(UpdateEvent::Available);
    }

    /// Starts a download in a detached worker; the IPC command returns immediately.
    pub fn download_update(&self) {
        let Ok(mut status) = self.inner.status.lock() else {
            return;
        };
        if *status != UpdateStatus::Available {
            return;
        }
        *status = UpdateStatus::Downloading;
        drop(status);

        let manager = self.clone();
        if thread::Builder::new()
            .name("updater-download".to_owned())
            .spawn(move || manager.finish_download())
            .is_err()
        {
            self.finish_download_failure();
        }
    }

    fn finish_download(&self) {
        if self.inner.source.download().is_ok() {
            let Ok(mut status) = self.inner.status.lock() else {
                return;
            };
            if *status != UpdateStatus::Downloading {
                return;
            }
            *status = UpdateStatus::Downloaded;
            drop(status);
            self.inner.emitter.emit(UpdateEvent::Downloaded);
        } else {
            self.finish_download_failure();
        }
    }

    fn finish_download_failure(&self) {
        let Ok(mut status) = self.inner.status.lock() else {
            return;
        };
        if *status != UpdateStatus::Downloading {
            return;
        }
        *status = UpdateStatus::Available;
        drop(status);
        self.inner
            .emitter
            .emit(UpdateEvent::Error(UpdateErrorStage::Download));
    }

    /// Installs only a verified download; plugin errors are represented by a typed event.
    pub fn install_update(&self) {
        if self.get_update_status() != UpdateStatus::Downloaded
            || self
                .inner
                .installing
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return;
        }

        if self.inner.source.install().is_err() {
            if let Ok(mut status) = self.inner.status.lock() {
                *status = UpdateStatus::Available;
            }
            self.inner
                .emitter
                .emit(UpdateEvent::Error(UpdateErrorStage::Install));
        }
        self.inner.installing.store(false, Ordering::Release);
    }
}

/// Clock and sleeper injected into the periodic updater for cadence tests.
pub trait UpdateClock: Send + Sync + 'static {
    fn now(&self) -> Duration;
    fn sleep(&self, duration: Duration);
}

/// First check is immediate; later checks are spaced six hours from the prior check.
#[derive(Default)]
pub struct UpdateSchedule {
    next_check: Option<Duration>,
}

impl UpdateSchedule {
    pub fn check_due(&mut self, clock: &(impl UpdateClock + ?Sized)) -> bool {
        let now = clock.now();
        match self.next_check {
            None => {
                self.next_check = Some(now + UPDATE_INTERVAL);
                true
            }
            Some(next_check) if now >= next_check => {
                self.next_check = Some(now + UPDATE_INTERVAL);
                true
            }
            Some(_) => false,
        }
    }

    fn sleep_duration(&self, now: Duration) -> Duration {
        self.next_check
            .map(|next_check| next_check.saturating_sub(now))
            .unwrap_or(Duration::ZERO)
    }
}

struct SystemUpdateClock(Instant);

impl Default for SystemUpdateClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl UpdateClock for SystemUpdateClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&self, duration: Duration) {
        thread::sleep(duration);
    }
}

/// Starts the startup and six-hour checks. Call after the main window is shown in release builds.
pub fn spawn_schedule(manager: UpdateManager) -> std::io::Result<JoinHandle<()>> {
    spawn_schedule_with_clock(manager, Arc::new(SystemUpdateClock::default()))
}

pub fn spawn_schedule_with_clock(
    manager: UpdateManager,
    clock: Arc<dyn UpdateClock>,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("updater-schedule".to_owned())
        .spawn(move || {
            let mut schedule = UpdateSchedule::default();
            loop {
                if schedule.check_due(clock.as_ref()) {
                    manager.check_for_update();
                }
                clock.sleep(schedule.sleep_duration(clock.now()));
            }
        })
}

/// Spec 009 FR-033: on phones the app never offers its own update.
#[cfg(mobile)]
struct StoreOnlyUpdateSource;

#[cfg(mobile)]
impl UpdateSource for StoreOnlyUpdateSource {
    fn check(&self) -> Result<bool, String> {
        Ok(false)
    }

    fn download(&self) -> Result<(), String> {
        Err("updates come from the app store".to_owned())
    }

    fn install(&self) -> Result<(), String> {
        Err("updates come from the app store".to_owned())
    }
}

#[cfg(desktop)]
struct TauriUpdateSource {
    app: AppHandle,
    update: Mutex<Option<Update>>,
    bytes: Mutex<Option<Vec<u8>>>,
}

#[cfg(desktop)]
impl TauriUpdateSource {
    fn new(app: AppHandle) -> Self {
        Self {
            app,
            update: Mutex::new(None),
            bytes: Mutex::new(None),
        }
    }
}

#[cfg(desktop)]
impl UpdateSource for TauriUpdateSource {
    fn check(&self) -> Result<bool, String> {
        let update = tauri::async_runtime::block_on(async {
            self.app
                .updater()
                .map_err(|_| "update check failed".to_owned())?
                .check()
                .await
                .map_err(|_| "update check failed".to_owned())
        })?;

        if let Some(update) = update {
            *self
                .update
                .lock()
                .map_err(|_| "update state unavailable".to_owned())? = Some(update);
            *self
                .bytes
                .lock()
                .map_err(|_| "update state unavailable".to_owned())? = None;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn download(&self) -> Result<(), String> {
        let update = self
            .update
            .lock()
            .map_err(|_| "update state unavailable".to_owned())?
            .clone()
            .ok_or_else(|| "no update available".to_owned())?;
        let bytes = tauri::async_runtime::block_on(update.download(|_, _| {}, || {}))
            .map_err(|_| "update download or verification failed".to_owned())?;
        *self
            .bytes
            .lock()
            .map_err(|_| "update state unavailable".to_owned())? = Some(bytes);
        Ok(())
    }

    fn install(&self) -> Result<(), String> {
        let update = self
            .update
            .lock()
            .map_err(|_| "update state unavailable".to_owned())?
            .clone()
            .ok_or_else(|| "no update available".to_owned())?;
        let bytes = self
            .bytes
            .lock()
            .map_err(|_| "update state unavailable".to_owned())?
            .clone()
            .ok_or_else(|| "update has not been downloaded".to_owned())?;
        update
            .install(bytes)
            .map_err(|_| "update installation failed".to_owned())
    }
}

#[tauri::command]
#[specta::specta]
pub fn get_update_status(manager: State<'_, UpdateManager>) -> UpdateStatus {
    manager.get_update_status()
}

#[tauri::command]
#[specta::specta]
pub fn download_update(manager: State<'_, UpdateManager>) {
    manager.download_update();
}

#[tauri::command]
#[specta::specta]
pub fn install_update(manager: State<'_, UpdateManager>) {
    manager.install_update();
}
