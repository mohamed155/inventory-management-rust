#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use inventory_management::handover::{
    load, record_preferences_import, record_removal_answer, Loaded, OldAppRemovalAnswer,
    PreferencesImportOutcome,
};

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "inventory-management-handover-{}-{id}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create temp directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn missing_handover_state_loads_as_empty_without_creating_a_file() {
    let dir = TempDir::new();

    assert!(matches!(load(dir.path()), Loaded::Empty));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn import_outcomes_round_trip_with_iso_8601_timestamps() {
    for (outcome, expected_json) in [
        (PreferencesImportOutcome::Imported, "imported"),
        (PreferencesImportOutcome::Missing, "missing"),
        (PreferencesImportOutcome::Unreadable, "unreadable"),
        (
            PreferencesImportOutcome::UnsupportedVersion,
            "unsupportedVersion",
        ),
    ] {
        let dir = TempDir::new();
        record_preferences_import(dir.path(), outcome).unwrap();

        let Loaded::Loaded(state) = load(dir.path()) else {
            panic!("recorded state should load");
        };
        let record = state
            .preferences_import
            .expect("import outcome is recorded");
        assert_eq!(record.outcome, outcome);
        chrono::DateTime::parse_from_rfc3339(&record.at).expect("timestamp is ISO-8601");
        assert!(state.old_app_removal_offer.is_none());
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join("handover-state.json")).unwrap())
                .unwrap();
        assert_eq!(json["preferencesImport"]["outcome"], expected_json);
        assert!(json["preferencesImport"]["at"].is_string());
        assert!(json["oldAppRemovalOffer"].is_null());
    }
}

#[test]
fn removal_answers_round_trip_with_iso_8601_timestamps() {
    for (answer, expected_json) in [
        (OldAppRemovalAnswer::Accepted, "accepted"),
        (OldAppRemovalAnswer::Declined, "declined"),
    ] {
        let dir = TempDir::new();
        record_removal_answer(dir.path(), answer).unwrap();

        let Loaded::Loaded(state) = load(dir.path()) else {
            panic!("recorded state should load");
        };
        let record = state
            .old_app_removal_offer
            .expect("removal answer is recorded");
        assert_eq!(record.answer, answer);
        chrono::DateTime::parse_from_rfc3339(&record.at).expect("timestamp is ISO-8601");
        assert!(state.preferences_import.is_none());
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join("handover-state.json")).unwrap())
                .unwrap();
        assert_eq!(json["oldAppRemovalOffer"]["answer"], expected_json);
        assert!(json["oldAppRemovalOffer"]["at"].is_string());
        assert!(json["preferencesImport"].is_null());
    }
}

#[test]
fn atomic_writes_leave_only_the_state_file_and_no_temporary_files() {
    let dir = TempDir::new();

    record_preferences_import(dir.path(), PreferencesImportOutcome::Imported).unwrap();
    record_removal_answer(dir.path(), OldAppRemovalAnswer::Declined).unwrap();

    let entries = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(entries, vec!["handover-state.json"]);
    let Loaded::Loaded(state) = load(dir.path()) else {
        panic!("atomically saved state should load");
    };
    assert!(state.preferences_import.is_some());
    assert!(state.old_app_removal_offer.is_some());
}

#[test]
fn invalid_json_is_unreadable_and_never_overwritten_by_load_or_record_helpers() {
    let dir = TempDir::new();
    let path = dir.path().join("handover-state.json");
    let invalid = br#"{"preferencesImport": "not-an-object""#;
    fs::write(&path, invalid).unwrap();

    assert!(matches!(load(dir.path()), Loaded::Unreadable));
    assert_eq!(fs::read(&path).unwrap(), invalid);
    assert!(record_preferences_import(dir.path(), PreferencesImportOutcome::Missing).is_err());
    assert!(record_removal_answer(dir.path(), OldAppRemovalAnswer::Accepted).is_err());
    assert_eq!(fs::read(&path).unwrap(), invalid);
}

#[test]
fn recording_the_other_field_preserves_each_already_set_field() {
    let dir = TempDir::new();
    record_preferences_import(dir.path(), PreferencesImportOutcome::UnsupportedVersion).unwrap();
    record_removal_answer(dir.path(), OldAppRemovalAnswer::Declined).unwrap();
    record_preferences_import(dir.path(), PreferencesImportOutcome::Imported).unwrap();

    let Loaded::Loaded(state) = load(dir.path()) else {
        panic!("state should load");
    };
    assert_eq!(
        state.preferences_import.unwrap().outcome,
        PreferencesImportOutcome::UnsupportedVersion,
        "an already recorded import result remains set"
    );
    assert_eq!(
        state.old_app_removal_offer.unwrap().answer,
        OldAppRemovalAnswer::Declined,
        "recording import state must preserve the removal answer"
    );

    let other_dir = TempDir::new();
    record_removal_answer(other_dir.path(), OldAppRemovalAnswer::Accepted).unwrap();
    record_preferences_import(other_dir.path(), PreferencesImportOutcome::Missing).unwrap();
    let Loaded::Loaded(other_state) = load(other_dir.path()) else {
        panic!("state should load");
    };
    assert_eq!(
        other_state.old_app_removal_offer.unwrap().answer,
        OldAppRemovalAnswer::Accepted,
        "recording import state must preserve the removal answer"
    );
    assert_eq!(
        other_state.preferences_import.unwrap().outcome,
        PreferencesImportOutcome::Missing
    );
}
