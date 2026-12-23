//! Exchanges changes between two database files, for checking merging by hand (spec 011,
//! quickstart section 3). Built only with `--features sync-testing`; no release has it.
//!
//! Usage: `exchange_changes <a.db> <b.db>`
//!
//! A file that does not exist is made as a new install makes it, and an older one is upgraded. Each
//! database receives what it is missing from the other, and then both print their sales, batch
//! quantities and conflicts. It prints IDs and counts only, never names, phones or amounts.

use std::env;
use std::path::Path;
use std::process;

use inventory_management::db::Db;
use inventory_management::startup::migrate;
use inventory_management::sync::conflicts::{conflicts, ConflictFilter};
use inventory_management::sync::receive::{missing_for, receive, summary, ReceiveReport};
use rusqlite::Connection;

const USAGE: &str = "usage: exchange_changes <a.db> <b.db>";

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>) -> Result<T, String> {
    result.map_err(|error| format!("{error:?}"))
}

fn open(path: &Path) -> Result<Connection, String> {
    let connection = ok(Connection::open(path))?;
    ok(migrate::ensure_bookkeeping(&connection))?;
    ok(migrate::apply_pending(&connection))?;
    drop(connection);
    let db = ok(Db::open_existing(path))?;
    let shared = db.0;
    let mutex =
        std::sync::Arc::into_inner(shared).ok_or("the database connection is still shared")?;
    ok(mutex.into_inner())
}

/// Sends `to` everything `from` holds that it does not.
fn send(from: &Connection, to: &Connection, label: &str) -> Result<(), String> {
    let has = ok(summary(to))?;
    // One line per direction, also when there is nothing to send.
    let mut total = ReceiveReport::default();
    for set in ok(missing_for(from, &has))? {
        let report = ok(receive(to, &set))?;
        total.applied += report.applied;
        total.known += report.known;
        total.waiting += report.waiting;
        total.needs_update += report.needs_update;
        total.rejected += report.rejected;
        total.not_stored += report.not_stored;
    }
    println!(
        "{label}: applied {}, known {}, waiting {}, needs update {}, rejected {}, not stored {}",
        total.applied,
        total.known,
        total.waiting,
        total.needs_update,
        total.rejected,
        total.not_stored,
    );
    Ok(())
}

fn print_state(connection: &Connection, label: &str) -> Result<(), String> {
    let sales: i64 = ok(connection.query_row("SELECT count(*) FROM Sale", [], |row| row.get(0)))?;
    println!("{label}: {sales} sales");
    let mut statement =
        ok(connection.prepare("SELECT id, quantity FROM ProductBatch ORDER BY id"))?;
    let batches = ok(statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    }))?;
    for batch in batches {
        let (id, quantity) = ok(batch)?;
        println!("{label}: batch {id} quantity {quantity}");
    }
    for conflict in ok(conflicts(connection, &ConflictFilter::default()))? {
        let units = conflict
            .units
            .map_or_else(String::new, |units| format!(", {units} units"));
        println!(
            "{label}: conflict {} {} {}{units}",
            conflict.id, conflict.conflict_type, conflict.state
        );
    }
    Ok(())
}

fn run(a_path: &Path, b_path: &Path) -> Result<(), String> {
    let a = open(a_path)?;
    let b = open(b_path)?;
    // A refused set changes nothing, so a refusal here leaves both files as they were.
    send(&a, &b, "a to b")?;
    send(&b, &a, "b to a")?;
    print_state(&a, "a")?;
    print_state(&b, "b")
}

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [a, b] = arguments.as_slice() else {
        eprintln!("{USAGE}");
        process::exit(2);
    };
    if let Err(error) = run(Path::new(a), Path::new(b)) {
        eprintln!("{error}");
        process::exit(1);
    }
}
