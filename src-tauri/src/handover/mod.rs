//! Durable one-time records for preferences import and the old-app removal offer.

pub mod old_app;
pub mod preferences;

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

const STATE_FILE: &str = "handover-state.json";
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The durable handover state stored next to the adopted database.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoverState {
    #[serde(default)]
    pub preferences_import: Option<PreferencesImportRecord>,
    #[serde(default)]
    pub old_app_removal_offer: Option<OldAppRemovalOfferRecord>,
}

/// Outcome recorded after the one-time preferences import attempt.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PreferencesImportOutcome {
    Imported,
    Missing,
    Unreadable,
    UnsupportedVersion,
}

/// Import outcome and the time it was recorded.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferencesImportRecord {
    pub outcome: PreferencesImportOutcome,
    pub at: String,
}

/// The user's answer to the one-time old-app removal offer.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OldAppRemovalAnswer {
    Accepted,
    Declined,
}

/// Removal answer and the time it was recorded.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OldAppRemovalOfferRecord {
    pub answer: OldAppRemovalAnswer,
    pub at: String,
}

/// Result of loading the state file. A present but invalid file is never treated as empty.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Loaded {
    Empty,
    Loaded(HandoverState),
    Unreadable,
}

/// Loads the state file from `dir` without changing the filesystem.
pub fn load(dir: &Path) -> Loaded {
    match fs::read(state_path(dir)) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(state) => Loaded::Loaded(state),
            Err(_) => Loaded::Unreadable,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Loaded::Empty,
        Err(_) => Loaded::Unreadable,
    }
}

/// Records the first preferences import outcome and preserves any removal answer.
pub fn record_preferences_import(dir: &Path, outcome: PreferencesImportOutcome) -> io::Result<()> {
    let mut state = editable_state(dir)?;
    if state.preferences_import.is_none() {
        state.preferences_import = Some(PreferencesImportRecord {
            outcome,
            at: crate::time::current_db_time(),
        });
        save_atomic(dir, &state)?;
    }
    Ok(())
}

/// Records the first removal answer and preserves any preferences import outcome.
pub fn record_removal_answer(dir: &Path, answer: OldAppRemovalAnswer) -> io::Result<()> {
    let mut state = editable_state(dir)?;
    if state.old_app_removal_offer.is_none() {
        state.old_app_removal_offer = Some(OldAppRemovalOfferRecord {
            answer,
            at: crate::time::current_db_time(),
        });
        save_atomic(dir, &state)?;
    }
    Ok(())
}

fn editable_state(dir: &Path) -> io::Result<HandoverState> {
    match load(dir) {
        Loaded::Empty => Ok(HandoverState::default()),
        Loaded::Loaded(state) => Ok(state),
        Loaded::Unreadable => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "handover state exists but is unreadable",
        )),
    }
}

fn state_path(dir: &Path) -> PathBuf {
    dir.join(STATE_FILE)
}

fn save_atomic(dir: &Path, state: &HandoverState) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = dir.join(format!(
        ".{STATE_FILE}.{}.{}.tmp",
        std::process::id(),
        counter
    ));
    write_temp(&temp_path, state)?;
    if let Err(error) = fs::rename(&temp_path, state_path(dir)) {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    Ok(())
}

fn write_temp(path: &Path, state: &HandoverState) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let result = (|| {
        serde_json::to_writer(&mut file, state).map_err(io::Error::other)?;
        file.write_all(b"\n")?;
        file.sync_all()
    })();
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}
