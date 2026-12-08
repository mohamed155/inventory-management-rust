use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::Connection;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackupKind {
    Adoption,
    Premigration,
}

const BACKUP_TIMEOUT: Duration = Duration::from_secs(5);
const BACKUP_RETRY_PAUSE: Duration = Duration::from_millis(25);

impl BackupKind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Adoption => "app.db.backup-adoption-",
            Self::Premigration => "app.db.backup-premigration-",
        }
    }
}

/// Writes an online backup next to the database and returns its path.
pub fn backup(connection: &Connection, kind: BackupKind) -> io::Result<PathBuf> {
    let database_file: String = connection
        .query_row("PRAGMA database_list", [], |row| row.get(2))
        .map_err(io::Error::other)?;
    let database_path = PathBuf::from(database_file);
    let directory = database_path
        .parent()
        .ok_or_else(|| io::Error::other("database path has no parent directory"))?;
    let temporary_path = unique_temporary_path(directory)?;

    let mut destination = match Connection::open(&temporary_path) {
        Ok(connection) => connection,
        Err(error) => {
            let _ = fs::remove_file(&temporary_path);
            return Err(io::Error::other(error));
        }
    };
    let backup_result = (|| {
        let backup = Backup::new(connection, &mut destination).map_err(sqlite_io_error)?;
        run_steps_until_complete(BACKUP_TIMEOUT, || backup.step(64))
    })();
    drop(destination);

    if let Err(error) = backup_result {
        let _ = fs::remove_file(&temporary_path);
        return Err(error);
    }

    let publish_result = publish_completed_backup(&temporary_path, directory, kind);
    if publish_result.is_err() {
        let _ = fs::remove_file(&temporary_path);
    }
    publish_result
}

fn unique_temporary_path(directory: &Path) -> io::Result<PathBuf> {
    let stem = format!(
        ".inventory-management-backup-{}-{}",
        chrono::Utc::now().format("%Y%m%d-%H%M%S-%3f"),
        uuid::Uuid::new_v4()
    );
    for suffix in 0_u64.. {
        let filename = if suffix == 0 {
            format!("{stem}.tmp")
        } else {
            format!("{stem}-{suffix}.tmp")
        };
        let candidate = directory.join(filename);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                drop(file);
                return Ok(candidate);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(
        "could not allocate a unique temporary backup name",
    ))
}

fn publish_completed_backup(
    temporary_path: &Path,
    directory: &Path,
    kind: BackupKind,
) -> io::Result<PathBuf> {
    let timestamp = chrono::Utc::now().format("%Y%m%d-%H%M%S-%3f");
    publish_completed_backup_at(temporary_path, directory, kind, &timestamp.to_string())
}

fn publish_completed_backup_at(
    temporary_path: &Path,
    directory: &Path,
    kind: BackupKind,
    timestamp: &str,
) -> io::Result<PathBuf> {
    publish_completed_backup_with(
        |from, to| fs::hard_link(from, to),
        temporary_path,
        directory,
        kind,
        timestamp,
    )
}

fn publish_completed_backup_with(
    link: impl Fn(&Path, &Path) -> io::Result<()>,
    temporary_path: &Path,
    directory: &Path,
    kind: BackupKind,
    timestamp: &str,
) -> io::Result<PathBuf> {
    let stem = format!("{}{timestamp}", kind.prefix());
    for suffix in 0_u64.. {
        let filename = if suffix == 0 {
            stem.clone()
        } else {
            format!("{stem}-{suffix}")
        };
        let candidate = directory.join(filename);
        // Linking publishes the completed file atomically and fails rather than replacing
        // an existing backup, including one created concurrently by another process.
        match link(temporary_path, &candidate) {
            Ok(()) => {
                let _ = fs::remove_file(temporary_path);
                return Ok(candidate);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            // FAT, exFAT and some network shares have no hard links. Rename instead; the
            // app is single-instance, so checking for the name first is enough.
            Err(_) => {
                if candidate.try_exists()? {
                    continue;
                }
                fs::rename(temporary_path, &candidate)?;
                return Ok(candidate);
            }
        }
    }
    Err(io::Error::other("could not allocate a unique backup name"))
}

fn run_steps_until_complete<F>(timeout: Duration, mut step: F) -> io::Result<()>
where
    F: FnMut() -> rusqlite::Result<StepResult>,
{
    let mut blocked_since: Option<Instant> = None;
    loop {
        match step().map_err(io::Error::other)? {
            StepResult::Done => return Ok(()),
            StepResult::More => blocked_since = None,
            StepResult::Busy | StepResult::Locked => {
                if blocked_since.get_or_insert_with(Instant::now).elapsed() >= timeout {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "SQLite backup remained busy or locked past the startup deadline",
                    ));
                }
                thread::sleep(BACKUP_RETRY_PAUSE);
            }
            _ => return Err(io::Error::other("unexpected SQLite backup step result")),
        }
    }
}

fn sqlite_io_error(error: rusqlite::Error) -> io::Error {
    if matches!(&error, rusqlite::Error::SqliteFailure(failure, _)
        if matches!(failure.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
    {
        io::Error::new(io::ErrorKind::WouldBlock, error)
    } else {
        io::Error::other(error)
    }
}

/// Keeps the newest `keep` pre-migration backups and leaves adoption backups alone.
pub fn prune_premigration(directory: &Path, keep: usize) -> io::Result<()> {
    let mut backups = fs::read_dir(directory)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(BackupKind::Premigration.prefix()))
        })
        .collect::<Vec<_>>();
    backups.sort();

    let remove_count = backups.len().saturating_sub(keep);
    for backup in backups.into_iter().take(remove_count) {
        fs::remove_file(backup)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;
    use std::time::{Duration, Instant};

    use rusqlite::backup::StepResult;

    use super::{
        publish_completed_backup_at, publish_completed_backup_with, run_steps_until_complete,
        unique_temporary_path, BackupKind, BACKUP_TIMEOUT,
    };

    #[test]
    fn busy_backup_steps_stop_at_the_configured_deadline() {
        let started = Instant::now();
        let mut calls = 0;
        let result = run_steps_until_complete(Duration::from_millis(100), || {
            calls += 1;
            Ok(StepResult::Busy)
        });

        assert_eq!(
            result.err().map(|error| error.kind()),
            Some(io::ErrorKind::TimedOut)
        );
        assert!(calls > 1);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn production_backup_busy_deadline_maps_to_database_busy() {
        assert_eq!(BACKUP_TIMEOUT, Duration::from_secs(5));
        let result = run_steps_until_complete(BACKUP_TIMEOUT, || Ok(StepResult::Locked));

        let error = result.expect_err("persistent lock must time out");
        assert_eq!(super::super::backup_error_code(&error), "DB_BUSY");
    }

    #[test]
    fn in_progress_name_is_not_a_real_backup_name() {
        let directory = std::env::temp_dir().join(format!(
            "inventory-backup-temp-name-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&directory).expect("create temporary directory");
        let temporary = unique_temporary_path(&directory).expect("temporary backup path");
        let filename = temporary.file_name().and_then(|name| name.to_str());
        assert!(filename.is_some_and(|name| name.starts_with(".inventory-management-backup-")));
        assert!(filename.is_some_and(|name| !name.starts_with("app.db.backup-")));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn completed_backup_publication_never_overwrites_an_existing_backup() {
        let directory = std::env::temp_dir().join(format!(
            "inventory-backup-publish-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&directory).expect("create temporary directory");
        let timestamp = "fixed-test-time";
        let existing = directory.join(format!("{}{}", BackupKind::Adoption.prefix(), timestamp));
        fs::write(&existing, b"existing backup").expect("seed existing backup");
        let temporary = directory.join(".complete.tmp");
        fs::write(&temporary, b"completed database").expect("write completed backup");

        let published =
            publish_completed_backup_at(&temporary, &directory, BackupKind::Adoption, timestamp)
                .expect("publish with collision suffix");

        assert_eq!(
            fs::read(&existing).expect("existing backup bytes"),
            b"existing backup"
        );
        assert_eq!(
            fs::read(&published).expect("published backup bytes"),
            b"completed database"
        );
        assert!(!temporary.exists());
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn publication_works_on_filesystems_without_hard_links() {
        let directory = std::env::temp_dir().join(format!(
            "inventory-backup-no-links-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&directory).expect("create temporary directory");
        let existing = directory.join(format!("{}fixed", BackupKind::Adoption.prefix()));
        fs::write(&existing, b"existing backup").expect("seed existing backup");
        let temporary = directory.join(".complete.tmp");
        fs::write(&temporary, b"completed database").expect("write completed backup");

        let published = publish_completed_backup_with(
            |_, _| Err(io::Error::from(io::ErrorKind::Unsupported)),
            &temporary,
            &directory,
            BackupKind::Adoption,
            "fixed",
        )
        .expect("publish without hard links");

        assert_eq!(fs::read(&existing).expect("existing"), b"existing backup");
        assert_eq!(
            fs::read(&published).expect("published"),
            b"completed database"
        );
        assert!(!temporary.exists());
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn deadline_counts_only_time_spent_blocked() {
        let mut calls = 0;
        let result = run_steps_until_complete(Duration::from_millis(100), || {
            calls += 1;
            Ok(match calls {
                // A slow but progressing backup, longer than the deadline in total.
                1..=4 => {
                    std::thread::sleep(Duration::from_millis(40));
                    StepResult::More
                }
                5 => StepResult::Busy,
                _ => StepResult::Done,
            })
        });

        assert!(result.is_ok(), "{result:?}");
    }
}
