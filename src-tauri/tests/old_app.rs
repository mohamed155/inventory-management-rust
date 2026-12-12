#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use inventory_management::error::AppError;
use inventory_management::handover::{self, old_app};
use inventory_management::handover::{Loaded, OldAppRemovalAnswer};
use inventory_management::win::ElevatedOutcome;

fn test_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "inventory-old-app-{name}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn cleanup(path: &Path) {
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn startup_wait_continues_without_dialog_when_old_app_stops_within_five_seconds() {
    let calls = Cell::new(0);
    let elapsed = Cell::new(Duration::ZERO);
    let dialogs = Cell::new(0);
    let result = old_app::wait_for_old_app(
        || {
            let call = calls.get();
            calls.set(call + 1);
            Ok::<_, AppError>(call < 10)
        },
        || {
            dialogs.set(dialogs.get() + 1);
            old_app::WaitAction::Quit
        },
        |duration| elapsed.set(elapsed.get() + duration),
        || elapsed.get(),
    );

    assert_eq!(result, old_app::StartupWaitOutcome::Continue);
    assert_eq!(dialogs.get(), 0);
    assert_eq!(elapsed.get(), Duration::from_secs(5));
}

#[test]
fn startup_wait_retries_after_dialog_and_rechecks_the_process() {
    let calls = Cell::new(0);
    let elapsed = Cell::new(Duration::ZERO);
    let dialogs = Cell::new(0);
    let result = old_app::wait_for_old_app(
        || {
            let call = calls.get();
            calls.set(call + 1);
            Ok::<_, AppError>(call < 11)
        },
        || {
            dialogs.set(dialogs.get() + 1);
            old_app::WaitAction::Retry
        },
        |duration| elapsed.set(elapsed.get() + duration),
        || elapsed.get(),
    );

    assert_eq!(result, old_app::StartupWaitOutcome::Continue);
    assert_eq!(dialogs.get(), 1);
    assert_eq!(calls.get(), 12);
}

#[test]
fn startup_wait_quit_stops_startup_before_the_database_can_open() {
    let elapsed = Cell::new(Duration::ZERO);
    let database_opened = Cell::new(false);
    let result = old_app::wait_for_old_app(
        || Ok::<_, AppError>(true),
        || old_app::WaitAction::Quit,
        |duration| elapsed.set(elapsed.get() + duration),
        || elapsed.get(),
    );
    if result == old_app::StartupWaitOutcome::Continue {
        database_opened.set(true);
    }

    assert_eq!(result, old_app::StartupWaitOutcome::Quit);
    assert!(!database_opened.get());
}

#[test]
fn status_uses_the_old_app_uninstall_key_and_hides_offer_for_answered_or_unreadable_state() {
    let directory = test_dir("status");
    let queried = RefCell::new(Vec::new());
    let installed = old_app::get_old_app_status_with(&directory, |path, name| {
        queried
            .borrow_mut()
            .push((path.to_owned(), name.to_owned()));
        Ok(Some("2.3.0".to_owned()))
    })
    .unwrap();
    assert!(installed.installed);
    assert!(!installed.offer_answered);
    assert_eq!(queried.borrow()[0].1, "DisplayVersion");
    assert!(queried.borrow()[0]
        .0
        .ends_with("fc82edd6-7b54-5f8e-8608-0a18c69841f7"));

    handover::record_removal_answer(&directory, OldAppRemovalAnswer::Declined).unwrap();
    let answered =
        old_app::get_old_app_status_with(&directory, |_, _| Ok(Some("2.3.0".into()))).unwrap();
    assert!(answered.offer_answered);

    fs::write(directory.join("handover-state.json"), "{invalid json").unwrap();
    assert_eq!(handover::load(&directory), Loaded::Unreadable);
    let unreadable =
        old_app::get_old_app_status_with(&directory, |_, _| Ok(Some("2.3.0".into()))).unwrap();
    assert!(unreadable.installed);
    assert!(unreadable.offer_answered);
    cleanup(&directory);
}

#[test]
fn declining_records_declined_and_accepting_records_only_successful_removal() {
    let decline_dir = test_dir("decline");
    assert_eq!(
        old_app::answer_old_app_removal_with(
            &decline_dir,
            false,
            Path::new("new-app.exe"),
            |_, _| panic!("declining must not read the registry"),
            |_| panic!("declining must not launch an elevated process"),
        )
        .unwrap(),
        old_app::OldAppRemoval::Declined
    );
    assert!(matches!(handover::load(&decline_dir), Loaded::Loaded(state)
        if state.old_app_removal_offer.as_ref().is_some_and(|record|
            record.answer == OldAppRemovalAnswer::Declined)));
    cleanup(&decline_dir);

    for (exit, expected, recorded) in [
        (
            ElevatedOutcome::Exited(0),
            old_app::OldAppRemoval::Removed,
            true,
        ),
        (
            ElevatedOutcome::Cancelled,
            old_app::OldAppRemoval::Cancelled,
            false,
        ),
        (
            ElevatedOutcome::Exited(2),
            old_app::OldAppRemoval::Failed,
            false,
        ),
        (
            ElevatedOutcome::Exited(3),
            old_app::OldAppRemoval::Failed,
            false,
        ),
        (
            ElevatedOutcome::Exited(17),
            old_app::OldAppRemoval::Failed,
            false,
        ),
    ] {
        let directory = test_dir("accept");
        let script = RefCell::new(String::new());
        let result = old_app::answer_old_app_removal_with(
            &directory,
            true,
            Path::new(r"C:\Program Files\Inventory Management App\inventory-management.exe"),
            |_, name| {
                assert_eq!(name, "QuietUninstallString");
                Ok(Some(
                    "\"C:\\Program Files\\Inventory Management\\Uninstall Inventory Management.exe\" /allusers /S".to_owned(),
                ))
            },
            |generated| {
                *script.borrow_mut() = generated.to_owned();
                Ok(exit)
            },
        )
        .unwrap();
        assert_eq!(result, expected);
        let loaded = handover::load(&directory);
        assert_eq!(
            matches!(loaded, Loaded::Loaded(state)
                if state.old_app_removal_offer.as_ref().is_some_and(|record|
                    record.answer == OldAppRemovalAnswer::Accepted)),
            recorded
        );
        assert!(script.borrow().contains("QuietUninstallString"));
        cleanup(&directory);
    }
}

#[test]
fn removal_script_uninstalls_silently_polls_and_restores_both_shortcuts_safely() {
    let script = old_app::build_removal_script(
        Path::new(r"C:\O'Brien\Inventory Management App\inventory-management.exe"),
        r#""C:\Program Files\Inventory Management\Uninstall Inventory Management.exe" /allusers /S"#,
    );
    assert!(script.contains("QuietUninstallString"));
    assert!(script.contains("/allusers /S"));
    assert!(script.contains("Start-Sleep -Milliseconds 500"));
    assert!(script.contains("AddMinutes(2)"));
    assert!(script.contains("CommonDesktopDirectory"));
    assert!(script.contains("CommonPrograms"));
    assert!(script.contains("Inventory Management.lnk"));
    assert!(script.contains("C:\\O''Brien\\Inventory Management App\\inventory-management.exe"));
    assert!(!script.contains("--delete-app-data"));
}
