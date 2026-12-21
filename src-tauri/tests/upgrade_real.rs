#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010 SC-001 on real databases. Ignored by default; the databases stay outside the repository
//! (research R11). Run with:
//!
//!     IM_REAL_DB_DIR=~/im-real-dbs cargo test --manifest-path src-tauri/Cargo.toml \
//!         --test upgrade_real -- --ignored --nocapture
//!
//! Each `*.db` in the folder is copied (with its WAL and shared-memory files, if any) into a
//! temporary folder; the folder itself is never opened or written.

mod common;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::Connection;

const FOLDER_VARIABLE: &str = "IM_REAL_DB_DIR";
const MAX_PRINTED_DIFFERENCES: usize = 50;

fn real_database_paths(folder: &Path) -> Vec<PathBuf> {
    let mut paths = fs::read_dir(folder)
        .expect("real database folder is readable")
        .map(|entry| entry.expect("folder entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "db"))
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

/// Copies a database with its WAL and shared-memory files, so the copy reads what the original would.
fn copy_with_sidecars(source: &Path, target_directory: &Path) -> PathBuf {
    let target = target_directory.join(source.file_name().expect("database file name"));
    fs::copy(source, &target).expect("copy database");
    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", source.display()));
        if sidecar.exists() {
            fs::copy(&sidecar, format!("{}{suffix}", target.display())).expect("copy sidecar");
        }
    }
    target
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let value = work();
    (value, started.elapsed())
}

fn count_by_kind(connection: &Connection) -> Vec<(String, i64)> {
    connection
        .prepare(
            "SELECT kind, COUNT(*) FROM DataIssue WHERE resolvedAt IS NULL GROUP BY kind ORDER BY kind",
        )
        .expect("prepare issue counts")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("query issue counts")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect issue counts")
}

fn table_count(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
            row.get(0)
        })
        .expect("count rows")
}

#[test]
#[ignore = "reads real databases from IM_REAL_DB_DIR; run with --ignored --nocapture"]
fn real_databases_keep_every_figure_through_the_upgrade() {
    let folder = PathBuf::from(
        env::var_os(FOLDER_VARIABLE)
            .unwrap_or_else(|| panic!("set {FOLDER_VARIABLE} to the folder of real databases")),
    );
    let folder = fs::canonicalize(&folder).expect("real database folder exists");
    let repository = fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join(".."))
        .expect("repository root");
    assert!(
        !folder.starts_with(&repository),
        "real databases must stay outside the repository"
    );
    let paths = real_database_paths(&folder);
    assert!(!paths.is_empty(), "no .db files in {}", folder.display());

    let mut failed = Vec::new();
    for source in paths {
        let name = source
            .file_name()
            .expect("database file name")
            .to_string_lossy()
            .into_owned();
        println!("== {name}");
        let directory = common::temp_dir().expect("temporary directory");
        let path = copy_with_sidecars(&source, &directory);
        let connection = Connection::open(&path).expect("copy opens");

        let (prepared, prepare_time) = timed(|| {
            common::migrate_to_before_upgrade(&connection)
                .and_then(|()| common::upgrade_figures(&connection))
        });
        let before = match prepared {
            Ok(figures) => figures,
            Err(error) => {
                println!("  before the upgrade: {error}");
                failed.push(name);
                continue;
            }
        };
        println!("  prepare and read figures: {prepare_time:?}");

        let (applied, upgrade_time) = timed(|| common::apply_stock_payment_upgrade(&connection));
        if let Err(error) = applied {
            println!("  upgrade: {error}");
            failed.push(name);
            continue;
        }
        println!("  upgrade: {upgrade_time:?}");

        let (after_figures, after_time) = timed(|| common::upgrade_figures(&connection));
        let after = match after_figures {
            Ok(figures) => figures,
            Err(error) => {
                println!("  figures after the upgrade: {error}");
                failed.push(name);
                continue;
            }
        };
        println!("  read figures after: {after_time:?}");

        let differences = common::upgrade_differences(&before, &after);
        println!("  differences: {}", differences.len());
        for line in differences.iter().take(MAX_PRINTED_DIFFERENCES) {
            println!("    {line}");
        }
        println!(
            "  movements: {}, payments: {}",
            table_count(&connection, "StockMovement"),
            table_count(&connection, "Payment")
        );
        println!("  open issues by kind: {:?}", count_by_kind(&connection));

        common::assert_ledger_consistent(&connection)
            .unwrap_or_else(|error| panic!("{name}: ledger after upgrade: {error}"));
        if !differences.is_empty() {
            failed.push(name);
        }
        drop(connection);
        fs::remove_dir_all(directory).expect("remove temporary directory");
    }
    assert!(
        failed.is_empty(),
        "databases with differences or errors: {failed:?}"
    );
}
