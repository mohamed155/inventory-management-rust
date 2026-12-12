#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use inventory_management::updater::{
    UpdateClock, UpdateEmitter, UpdateErrorStage, UpdateEvent, UpdateManager, UpdateSchedule,
    UpdateSource, UpdateStatus,
};

struct FakeUpdateSource {
    check_results: Mutex<VecDeque<Result<bool, String>>>,
    download_results: Mutex<VecDeque<Result<(), String>>>,
    install_results: Mutex<VecDeque<Result<(), String>>>,
    download_gate: Mutex<Option<(Sender<()>, Receiver<()>)>>,
    check_calls: AtomicUsize,
    download_calls: AtomicUsize,
    install_calls: AtomicUsize,
}

impl FakeUpdateSource {
    fn new(
        checks: impl IntoIterator<Item = Result<bool, String>>,
        downloads: impl IntoIterator<Item = Result<(), String>>,
        installs: impl IntoIterator<Item = Result<(), String>>,
    ) -> Self {
        Self {
            check_results: Mutex::new(checks.into_iter().collect()),
            download_results: Mutex::new(downloads.into_iter().collect()),
            install_results: Mutex::new(installs.into_iter().collect()),
            download_gate: Mutex::new(None),
            check_calls: AtomicUsize::new(0),
            download_calls: AtomicUsize::new(0),
            install_calls: AtomicUsize::new(0),
        }
    }

    fn block_next_download(&self) -> (Receiver<()>, Sender<()>) {
        let (started_tx, started_rx) = mpsc::channel();
        let (continue_tx, continue_rx) = mpsc::channel();
        *self.download_gate.lock().unwrap() = Some((started_tx, continue_rx));
        (started_rx, continue_tx)
    }
}

impl UpdateSource for FakeUpdateSource {
    fn check(&self) -> Result<bool, String> {
        self.check_calls.fetch_add(1, Ordering::SeqCst);
        self.check_results
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(false))
    }

    fn download(&self) -> Result<(), String> {
        self.download_calls.fetch_add(1, Ordering::SeqCst);
        if let Some((started, proceed)) = self.download_gate.lock().unwrap().take() {
            started.send(()).unwrap();
            proceed.recv().unwrap();
        }
        self.download_results
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(()))
    }

    fn install(&self) -> Result<(), String> {
        self.install_calls.fetch_add(1, Ordering::SeqCst);
        self.install_results
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok(()))
    }
}

#[derive(Default)]
struct FakeEmitter(Mutex<Vec<UpdateEvent>>);

impl UpdateEmitter for FakeEmitter {
    fn emit(&self, event: UpdateEvent) {
        self.0.lock().unwrap().push(event);
    }
}

impl FakeEmitter {
    fn events(&self) -> Vec<UpdateEvent> {
        self.0.lock().unwrap().clone()
    }
}

fn new_manager(source: Arc<FakeUpdateSource>, emitter: Arc<FakeEmitter>) -> UpdateManager {
    UpdateManager::new(source, emitter)
}

fn wait_for_status(manager: &UpdateManager, expected: UpdateStatus) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if manager.get_update_status() == expected {
            return;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(manager.get_update_status(), expected);
}

fn wait_for_event_count(emitter: &FakeEmitter, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if emitter.events().len() >= expected {
            return;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(emitter.events().len(), expected);
}

#[test]
fn newer_version_becomes_available_without_downloading() {
    let source = Arc::new(FakeUpdateSource::new([Ok(true)], [], []));
    let emitter = Arc::new(FakeEmitter::default());
    let manager = new_manager(Arc::clone(&source), Arc::clone(&emitter));

    manager.check_for_update();

    assert_eq!(manager.get_update_status(), UpdateStatus::Available);
    assert_eq!(source.check_calls.load(Ordering::SeqCst), 1);
    assert_eq!(source.download_calls.load(Ordering::SeqCst), 0);
    assert_eq!(emitter.events(), [UpdateEvent::Available]);
}

#[test]
fn failed_or_empty_update_check_keeps_state_and_emits_nothing() {
    let source = Arc::new(FakeUpdateSource::new(
        [Err("offline".to_owned()), Ok(false)],
        [],
        [],
    ));
    let emitter = Arc::new(FakeEmitter::default());
    let manager = new_manager(source, Arc::clone(&emitter));

    manager.check_for_update();
    manager.check_for_update();

    assert_eq!(manager.get_update_status(), UpdateStatus::Idle);
    assert!(emitter.events().is_empty());
}

#[test]
fn download_runs_in_background_only_when_available_and_emits_completion() {
    let source = Arc::new(FakeUpdateSource::new([Ok(true)], [Ok(())], []));
    let emitter = Arc::new(FakeEmitter::default());
    let manager = new_manager(Arc::clone(&source), Arc::clone(&emitter));
    manager.download_update();
    assert_eq!(manager.get_update_status(), UpdateStatus::Idle);
    assert_eq!(source.download_calls.load(Ordering::SeqCst), 0);

    let (started, proceed) = source.block_next_download();
    manager.check_for_update();
    manager.download_update();
    assert_eq!(manager.get_update_status(), UpdateStatus::Downloading);
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(emitter.events(), [UpdateEvent::Available]);

    proceed.send(()).unwrap();
    wait_for_status(&manager, UpdateStatus::Downloaded);
    wait_for_event_count(&emitter, 2);
    assert_eq!(source.download_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        emitter.events(),
        [UpdateEvent::Available, UpdateEvent::Downloaded]
    );
}

#[test]
fn download_and_signature_verification_failures_return_to_available() {
    let source = Arc::new(FakeUpdateSource::new(
        [Ok(true)],
        [
            Err("network failure".to_owned()),
            Err("signature verification failure".to_owned()),
        ],
        [],
    ));
    let emitter = Arc::new(FakeEmitter::default());
    let manager = new_manager(source, Arc::clone(&emitter));
    manager.check_for_update();

    manager.download_update();
    wait_for_event_count(&emitter, 2);
    assert_eq!(manager.get_update_status(), UpdateStatus::Available);
    manager.download_update();
    wait_for_event_count(&emitter, 3);

    assert_eq!(manager.get_update_status(), UpdateStatus::Available);
    assert_eq!(
        emitter.events(),
        [
            UpdateEvent::Available,
            UpdateEvent::Error(UpdateErrorStage::Download),
            UpdateEvent::Error(UpdateErrorStage::Download),
        ]
    );
}

#[test]
fn install_is_only_attempted_after_download_and_failure_allows_retry() {
    let source = Arc::new(FakeUpdateSource::new(
        [Ok(true)],
        [Ok(())],
        [Err("installer failed".to_owned())],
    ));
    let emitter = Arc::new(FakeEmitter::default());
    let manager = new_manager(Arc::clone(&source), Arc::clone(&emitter));

    manager.install_update();
    manager.check_for_update();
    manager.install_update();
    assert_eq!(source.install_calls.load(Ordering::SeqCst), 0);

    manager.download_update();
    wait_for_status(&manager, UpdateStatus::Downloaded);
    manager.install_update();

    assert_eq!(source.install_calls.load(Ordering::SeqCst), 1);
    assert_eq!(manager.get_update_status(), UpdateStatus::Available);
    assert_eq!(
        emitter.events(),
        [
            UpdateEvent::Available,
            UpdateEvent::Downloaded,
            UpdateEvent::Error(UpdateErrorStage::Install),
        ]
    );
}

#[test]
fn checks_are_skipped_while_downloading_and_after_download() {
    let source = Arc::new(FakeUpdateSource::new([Ok(true), Ok(true)], [Ok(())], []));
    let emitter = Arc::new(FakeEmitter::default());
    let manager = new_manager(Arc::clone(&source), Arc::clone(&emitter));
    manager.check_for_update();
    let (started, proceed) = source.block_next_download();
    manager.download_update();
    started.recv_timeout(Duration::from_secs(2)).unwrap();

    manager.check_for_update();
    assert_eq!(source.check_calls.load(Ordering::SeqCst), 1);
    proceed.send(()).unwrap();
    wait_for_status(&manager, UpdateStatus::Downloaded);
    manager.check_for_update();

    assert_eq!(source.check_calls.load(Ordering::SeqCst), 1);
    assert_eq!(manager.get_update_status(), UpdateStatus::Downloaded);
}

#[derive(Default)]
struct FakeClock(Mutex<Duration>);

impl UpdateClock for FakeClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }

    fn sleep(&self, duration: Duration) {
        *self.0.lock().unwrap() += duration;
    }
}

#[test]
fn schedule_checks_at_start_and_every_six_hours() {
    let clock = FakeClock::default();
    let mut schedule = UpdateSchedule::default();

    assert!(schedule.check_due(&clock));
    clock.sleep(Duration::from_secs(5 * 60 * 60 + 59 * 60));
    assert!(!schedule.check_due(&clock));
    clock.sleep(Duration::from_secs(60));
    assert!(schedule.check_due(&clock));
    clock.sleep(Duration::from_secs(6 * 60 * 60));
    assert!(schedule.check_due(&clock));
}

#[test]
fn get_update_status_returns_the_current_state() {
    let source = Arc::new(FakeUpdateSource::new([Ok(true)], [], []));
    let emitter = Arc::new(FakeEmitter::default());
    let manager = new_manager(source, emitter);

    assert_eq!(manager.get_update_status(), UpdateStatus::Idle);
    manager.check_for_update();
    assert_eq!(manager.get_update_status(), UpdateStatus::Available);
}
