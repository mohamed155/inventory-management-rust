//! Source test for two single-writer rules.
//!
//! Spec 010 research R1: the ledger (`src/ledger/`) is the only code that writes stock movements,
//! payments and data issues, and no code sets a batch quantity or a paid amount directly. The
//! database triggers keep these values in step; this test keeps new code from bypassing them.
//!
//! Spec 011 research R1: business data is written only through `LoggedTransaction`, and only
//! `src/sync/` sets `SyncState.mode` or writes the log tables. The replay in `src/sync/` runs with the
//! triggers silent, so `src/sync/` is also exempt from the spec 010 rule: it may write the ledger
//! tables, quantities and paid amounts. It does so through writers that take the table and column as
//! values, which a text scan cannot follow, so such writers are not allowed anywhere else.
//!
//! The check reads the Rust sources as text. Whitespace is collapsed and case is ignored, so an SQL
//! statement split over several lines is still found. The migration lives outside `src/` and is
//! not scanned.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const SOURCE_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
const LEDGER_DIR: &str = "ledger";
/// Exempt from the spec 010 rule, and the owner of the mode and the log tables (spec 011).
const SYNC_DIR: &str = "sync";

/// The tables of the change log and merge state (spec 011 data-model.md), lowercase. `SyncState` is
/// handled on its own: only writes that can change `mode` count.
const LOG_TABLES: &[&str] = &[
    "device",
    "change",
    "changetouch",
    "syncdataset",
    "batchbaseline",
    "paidremainder",
    "appliedamount",
    "fieldhead",
    "conflict",
    "conflictpart",
    "signinblock",
    "deviceself",
    "pendingop",
    "conflictnote",
    "syncdiagnostic",
];

/// The start of a statement that writes the table named next.
const WRITE_VERBS: &[&str] = &[
    "insert into ",
    "insert or ignore into ",
    "insert or abort into ",
    "insert or fail into ",
    "insert or rollback into ",
    "replace into ",
    "update ",
    "delete from ",
];

/// Every way to start a transaction or a savepoint.
const TRANSACTION_STARTS: &[&str] = &[
    "new_unchecked(",
    "unchecked_transaction(",
    ".transaction()",
    ".transaction_with_behavior(",
    ".savepoint(",
    "savepoint_with_name(",
    "begin;",
    "begin immediate",
    "begin exclusive",
    "begin deferred",
    "begin transaction",
    "(begin)",
    "(begin,",
    "transaction::new(",
    "(savepoint ",
];

/// Writes allowed outside `src/sync/`: the file and the exact statement (normalized), once each.
const WRITE_EXCEPTIONS: &[(&str, &str)] = &[
    // Opening a connection puts the mode back to `none` after a raw commit (research R1).
    ("db.rs", "update syncstate set mode = 'none'"),
    // An exported backup carries no device identity (research R11).
    ("backup/export.rs", "delete from deviceself"),
    // The safety copy's own metadata table, in the copy, not in the app database.
    ("backup/safety.rs", "insert into {metadata_table}"),
];

/// Every transaction that may be started: the file and the function, once per entry. `src/sync/` is not
/// exempt. None of the entries other than `begin_with_time`, `replace_lines`, `rebuild_all` and `receive` writes business data, and
/// the capture triggers refuse an unlogged write of it.
const TRANSACTIONS: &[(&str, &str)] = &[
    // `LoggedTransaction` itself.
    ("sync/transaction.rs", "begin_with_time"),
    // A savepoint inside a `LoggedTransaction`: a resolution's effects are run, read and undone
    // (spec 012 R6). Nothing it writes outside the resolution's own change is kept.
    ("sync/resolve.rs", "start_effects"),
    // A savepoint inside a `LoggedTransaction`: the disputed decisions are set aside, the data
    // without them is read, and they are put back.
    ("sync/resolve.rs", "on_set_aside"),
    // Two savepoints inside a `LoggedTransaction`: before the disputed decisions are set aside, for
    // a staged answer that sets them aside itself, and after, so that they are set aside once. Both
    // are undone with the effects.
    ("sync/resolve.rs", "set_aside"),
    ("sync/resolve.rs", "set_aside"),
    // A savepoint inside a `LoggedTransaction`, to undo an edit that leaves the lines unchanged.
    ("sales/write.rs", "replace_lines"),
    // The replay writes business data in mode `apply`: the result of changes already logged.
    ("sync/replay/mod.rs", "rebuild_all"),
    // Read-only: one consistent view of the log.
    ("sync/receive.rs", "summary"),
    ("sync/receive.rs", "missing_for"),
    // Stores received changes (log tables) and replays them in the same transaction.
    ("sync/receive.rs", "receive_with"),
    // Gives set-aside changes a status and replays them in the same transaction.
    ("sync/receive.rs", "take_up_with"),
    // Device identity only.
    ("sync/identity.rs", "check_at_startup"),
    ("backup/restore.rs", "assign_new_identity"),
    // `DataIssue` only, which is not business data (research R1).
    ("ledger/check.rs", "run"),
    ("ledger/issues.rs", "acknowledge_data_issue"),
    // Migrations, which run with the guard inactive (research R1).
    ("startup/migrate.rs", "apply_migration_inner"),
];

/// Statements that only the ledger may run outside the database (normalized: lowercase, one space).
const LEDGER_ONLY: &[&str] = &[
    "insert into stockmovement",
    "insert into payment",
    "insert into dataissue",
    "update stockmovement",
    "update payment",
    "update dataissue",
    "delete from stockmovement",
    "delete from payment",
    "delete from dataissue",
];

/// The only functions that may write the columns a resolution adds to a movement or a payment
/// (spec 012 R4, R8): the file and the function.
const RESOLUTION_WRITERS: &[(&str, &str)] = &[
    ("ledger/movements.rs", "record_covering"),
    // Called only by `remove_payment` and `return_payment`.
    ("ledger/payments.rs", "insert_settlement"),
    // Replay writes back what a logged resolution holds; only `sync/replay` calls these.
    ("ledger/movements.rs", "restore"),
    ("ledger/payments.rs", "restore"),
];

/// The columns that only a resolution fills.
const RESOLUTION_COLUMNS: &[&str] = &["purpose", "conflictid", "removesid"];

/// Writes that no Rust code may make. `paidamount = paidamount` is the increment that the database
/// now replaces; `set paidamount =` also catches any direct set of the stored paid amount.
const NEVER: &[&str] = &[
    "update productbatch set quantity",
    "paidamount = paidamount",
    "set paidamount =",
];

const BATCH_INSERT: &str = "insert into productbatch";

/// Collapses whitespace and lowercases, so SQL split over several source lines still matches.
fn normalized(source: &str) -> String {
    source
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Byte offsets where `pattern` occurs as a whole word at its end (the next character is not part
/// of an identifier), so `update payment` does not match `update payments_log`.
fn occurrences(text: &str, pattern: &str) -> Vec<usize> {
    text.match_indices(pattern)
        .filter(|(index, _)| {
            text[index + pattern.len()..]
                .chars()
                .next()
                .is_none_or(|next| !(next.is_ascii_alphanumeric() || next == '_'))
        })
        .map(|(index, _)| index)
        .collect()
}

/// Whether an `INSERT INTO ProductBatch` statement sets `quantity` to a literal 0 (or not at all).
/// `rest` starts just after the table name. Any other shape, such as a bound parameter, fails.
fn quantity_is_literal_zero(rest: &str) -> bool {
    let rest = rest.to_ascii_lowercase();
    let Some(after_open) = rest.trim_start().strip_prefix('(') else {
        return false;
    };
    let Some(close) = after_open.find(')') else {
        return false;
    };
    let columns: Vec<&str> = after_open[..close].split(',').map(str::trim).collect();
    let Some(index) = columns.iter().position(|column| *column == "quantity") else {
        return true;
    };
    let Some(after_columns) = after_open[close + 1..].trim_start().strip_prefix("values") else {
        return false;
    };
    let Some(values_open) = after_columns.trim_start().strip_prefix('(') else {
        return false;
    };
    let Some(end) = values_open.find(')') else {
        return false;
    };
    let values: Vec<&str> = values_open[..end].split(',').map(str::trim).collect();
    values.get(index).is_some_and(|value| *value == "0")
}

fn collect_rust_files(directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_rust_files(&path, files)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    Ok(())
}

fn snippet(text: &str, start: usize) -> String {
    text[start..].chars().take(100).collect()
}

fn in_directory(relative: &str, directory: &str) -> bool {
    relative
        .split('/')
        .next()
        .is_some_and(|first| first == directory)
}

/// The source without its test modules. rustfmt puts a module's closing brace at the indentation of its
/// `mod` line, so a top-level module ends at the first line that is only `}`. A `cfg(test)` item that is
/// not such a module stays.
fn without_test_modules(source: &str) -> String {
    let mut kept = Vec::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        let opens_module = |next: &&str| {
            (next.starts_with("mod ") || next.starts_with("pub(crate) mod ")) && next.ends_with('{')
        };
        if line == "#[cfg(test)]" && lines.peek().is_some_and(opens_module) {
            for inner in lines.by_ref() {
                if inner == "}" {
                    break;
                }
            }
            continue;
        }
        kept.push(line);
    }
    kept.join("\n")
}

/// The code of a file as the spec 011 rules read it: no test modules, no comment lines, no string line
/// continuations and no quotes around SQL names.
fn production_sql(source: &str) -> String {
    let code = without_test_modules(source)
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\\\n", " ")
        .replace("\\\"", "")
        .replace('"', "");
    normalized(&code)
}

/// The table a statement writes: a name, or `{...` when the code supplies it.
fn target(rest: &str) -> &str {
    // `update or ignore <table>` and its relatives.
    let rest = match rest.strip_prefix("or ") {
        Some(after) => after.split_once(' ').map_or("", |(_, table)| table),
        None => rest,
    };
    let rest = rest.strip_prefix("main.").unwrap_or(rest);
    let end = rest
        .find(|next: char| !(next.is_ascii_alphanumeric() || next == '_' || next == '{'))
        .unwrap_or(rest.len());
    &rest[..end]
}

/// Whether the table is a format placeholder (`{table}`, `{}`), so not the brace that opens a block.
fn is_placeholder(rest: &str) -> bool {
    rest.strip_prefix('{')
        .and_then(|after| after.chars().next())
        .is_some_and(|next| next == '}' || next == '_' || next.is_ascii_alphanumeric())
}

/// Whether a write of `SyncState` can change `mode`: any insert or delete, or an update that assigns it.
fn can_set_mode(verb: &str, rest: &str) -> bool {
    if verb != "update " {
        return true;
    }
    let assignments = rest.split(" where ").next().unwrap_or(rest);
    occurrences(assignments, "mode").into_iter().any(|start| {
        assignments[start + "mode".len()..]
            .trim_start()
            .starts_with('=')
    })
}

/// The name of the last function declared before `end`.
fn enclosing_function(text: &str, end: usize) -> &str {
    text[..end]
        .rfind("fn ")
        .map_or("", |start| target(&text[start + "fn ".len()..]))
}

/// The spec 011 rules that the production code of one source file breaks.
fn sync_violations(relative: &str, source: &str) -> Vec<String> {
    let text = production_sql(source);
    let mut violations = Vec::new();

    if !in_directory(relative, SYNC_DIR) {
        let mut unused: Vec<&str> = WRITE_EXCEPTIONS
            .iter()
            .filter(|(file, _)| *file == relative)
            .map(|(_, statement)| *statement)
            .collect();
        for verb in WRITE_VERBS {
            for (start, _) in text.match_indices(verb) {
                let rest = &text[start + verb.len()..];
                let table = target(rest);
                let why = if is_placeholder(rest) {
                    "a write whose table the scan cannot see"
                } else if LOG_TABLES.contains(&table) {
                    "a write of a log table"
                } else if table == "syncstate" && can_set_mode(verb, rest) {
                    "a write that sets SyncState.mode"
                } else {
                    continue;
                };
                let allowed = unused.iter().position(|statement| {
                    occurrences(&text[start..], statement).first() == Some(&0)
                });
                match allowed {
                    Some(index) => {
                        unused.remove(index);
                    }
                    None => violations.push(format!(
                        "{relative}: {why} outside src/sync/ => {}",
                        snippet(&text, start)
                    )),
                }
            }
        }
    }

    let mut unused: Vec<&str> = TRANSACTIONS
        .iter()
        .filter(|(file, _)| *file == relative)
        .map(|(_, function)| *function)
        .collect();
    for pattern in TRANSACTION_STARTS {
        for (start, _) in text.match_indices(pattern) {
            let function = enclosing_function(&text, start);
            match unused.iter().position(|allowed| *allowed == function) {
                Some(index) => {
                    unused.remove(index);
                }
                None => violations.push(format!(
                    "{relative}: a transaction started in `{function}` outside LoggedTransaction => {}",
                    snippet(&text, start)
                )),
            }
        }
    }
    violations
}

/// The spec 010 rules that one source file breaks. They read the whole file, test modules included.
fn ledger_violations(relative: &str, source: &str) -> Vec<String> {
    let mut violations = Vec::new();
    if in_directory(relative, SYNC_DIR) {
        return violations;
    }
    let in_ledger = in_directory(relative, LEDGER_DIR);
    let text = normalized(source);

    for pattern in NEVER {
        for start in occurrences(&text, pattern) {
            violations.push(format!(
                "{relative}: `{pattern}` => {}",
                snippet(&text, start)
            ));
        }
    }
    if !in_ledger {
        for pattern in LEDGER_ONLY {
            for start in occurrences(&text, pattern) {
                violations.push(format!(
                    "{relative}: `{pattern}` outside src/ledger/ => {}",
                    snippet(&text, start)
                ));
            }
        }
    }
    for start in occurrences(&text, BATCH_INSERT) {
        let rest = &text[start + BATCH_INSERT.len()..];
        if !quantity_is_literal_zero(rest) {
            violations.push(format!(
                "{relative}: `{BATCH_INSERT}` with a quantity that is not a literal 0 => {}",
                snippet(&text, start)
            ));
        }
    }
    violations
}

/// The inserts that fill a resolution's column: where each starts, and in which function.
fn resolution_inserts(text: &str) -> Vec<(usize, &str)> {
    ["insert into stockmovement", "insert into payment"]
        .iter()
        .flat_map(|insert| {
            occurrences(text, insert)
                .into_iter()
                .map(move |at| (at, insert))
        })
        .filter(|(start, insert)| {
            let columns = text[start + insert.len()..].split(')').next().unwrap_or("");
            RESOLUTION_COLUMNS
                .iter()
                .any(|column| !occurrences(columns, column).is_empty())
        })
        .map(|(start, _)| (start, enclosing_function(text, start)))
        .collect()
}

/// The spec 012 rule that the production code of one file outside `src/sync/` breaks: an insert that
/// fills a resolution's column, in a function that is not listed.
fn resolution_violations(relative: &str, source: &str) -> Vec<String> {
    if in_directory(relative, SYNC_DIR) {
        return Vec::new();
    }
    let text = production_sql(source);
    resolution_inserts(&text)
        .into_iter()
        .filter(|(_, function)| !RESOLUTION_WRITERS.contains(&(relative, *function)))
        .map(|(start, function)| {
            format!(
                "{relative}: a resolution's column written in `{function}` => {}",
                snippet(&text, start)
            )
        })
        .collect()
}

/// Every source file under `src/`, as its path there (with `/`) and its contents.
fn sources() -> io::Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    collect_rust_files(Path::new(SOURCE_ROOT), &mut files)?;
    files.sort();
    files
        .iter()
        .map(|path| {
            let relative = path.strip_prefix(SOURCE_ROOT).unwrap_or(path);
            let relative = relative.to_string_lossy().replace('\\', "/");
            Ok((relative, fs::read_to_string(path)?))
        })
        .collect()
}

#[test]
fn only_the_ledger_writes_movements_payments_and_batch_quantities() -> io::Result<()> {
    let violations: Vec<String> = sources()?
        .iter()
        .flat_map(|(relative, source)| ledger_violations(relative, source))
        .collect();
    assert!(
        violations.is_empty(),
        "spec 010 single-writer rule (research R1) is broken:\n{}",
        violations.join("\n")
    );
    Ok(())
}

#[test]
fn only_sync_writes_the_log_and_every_transaction_is_listed() -> io::Result<()> {
    let sources = sources()?;
    let mut violations: Vec<String> = sources
        .iter()
        .flat_map(|(relative, source)| sync_violations(relative, source))
        .collect();
    // An exception that no longer matches anything would let a new write or transaction take its place.
    for (file, statement) in WRITE_EXCEPTIONS {
        if !sources.iter().any(|(relative, source)| {
            relative == file && !occurrences(&production_sql(source), statement).is_empty()
        }) {
            violations.push(format!("{file}: unused write exception `{statement}`"));
        }
    }
    for (index, (file, function)) in TRANSACTIONS.iter().enumerate() {
        let listed = TRANSACTIONS[..=index]
            .iter()
            .filter(|entry| **entry == (*file, *function))
            .count();
        let started = sources
            .iter()
            .filter(|(relative, _)| relative == file)
            .flat_map(|(_, source)| {
                let text = production_sql(source);
                TRANSACTION_STARTS
                    .iter()
                    .flat_map(|pattern| {
                        text.match_indices(pattern)
                            .filter(|(start, _)| enclosing_function(&text, *start) == *function)
                            .map(|(start, _)| start)
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
            .count();
        if started < listed {
            violations.push(format!("{file}: unused transaction entry for `{function}`"));
        }
    }
    assert!(
        violations.is_empty(),
        "spec 011 single-writer rule (research R1) is broken:\n{}",
        violations.join("\n")
    );
    Ok(())
}

#[test]
fn only_the_listed_writers_fill_the_columns_of_a_resolution() -> io::Result<()> {
    let sources = sources()?;
    let violations: Vec<String> = sources
        .iter()
        .flat_map(|(relative, source)| resolution_violations(relative, source))
        .collect();
    assert!(
        violations.is_empty(),
        "spec 012 rule is broken:\n{}",
        violations.join("\n")
    );
    // A listed function that writes none of these would let another take its place.
    for (file, function) in RESOLUTION_WRITERS {
        let writes = sources
            .iter()
            .filter(|(relative, _)| relative == file)
            .any(|(_, source)| {
                resolution_inserts(&production_sql(source))
                    .iter()
                    .any(|(_, name)| name == function)
            });
        assert!(writes, "{file}: unused writer entry for `{function}`");
    }
    Ok(())
}

#[test]
fn a_resolution_column_written_elsewhere_is_found() {
    for source in [
        r#"fn record_movement() { "INSERT INTO StockMovement (id, purpose) VALUES (?1, ?2)" }"#,
        r#"fn save() { "INSERT INTO Payment (id, conflictId) VALUES (?1, ?2)" }"#,
        "fn save() { \"INSERT INTO Payment (id,\n removesId) VALUES (?1, ?2)\" }",
    ] {
        assert_eq!(
            resolution_violations("ledger/movements.rs", source).len(),
            1,
            "{source}"
        );
        assert!(
            resolution_violations("sync/replay/write.rs", source).is_empty(),
            "{source}"
        );
    }
    for (file, source) in [
        (
            "ledger/movements.rs",
            r#"fn record_covering() { "INSERT INTO StockMovement (id, purpose) VALUES (?1, ?2)" }"#,
        ),
        (
            "ledger/movements.rs",
            r#"fn record_movement() { "INSERT INTO StockMovement (id, change) VALUES (?1, ?2)" }"#,
        ),
    ] {
        assert!(resolution_violations(file, source).is_empty(), "{source}");
    }
}

#[test]
fn batch_insert_rule_accepts_only_a_literal_zero_quantity() {
    assert!(quantity_is_literal_zero(
        " (id, productId, quantity, createdAt) VALUES (?1, ?2, 0, ?3)"
    ));
    assert!(quantity_is_literal_zero(
        " (id, productId, createdAt) VALUES (?1, ?2, ?3)"
    ));
    assert!(!quantity_is_literal_zero(
        " (id, productId, quantity, createdAt) VALUES (?1, ?2, ?3, ?4)"
    ));
    assert!(!quantity_is_literal_zero(
        " SELECT id, productId, quantity FROM Other"
    ));
}

#[test]
fn whole_word_matching_ignores_longer_identifiers() {
    assert_eq!(occurrences("update payment set", "update payment").len(), 1);
    assert!(occurrences("update payments_log set", "update payment").is_empty());
}

#[test]
fn only_sync_may_set_the_mode_or_write_the_log() {
    for source in [
        r#"c.execute("UPDATE SyncState SET mode = 'apply' WHERE id = 1", [])"#,
        "c.execute(\"UPDATE SyncState SET currentChange = ?1,\n     mode = 'local'\", [])",
        r#"c.execute("DELETE FROM SyncState", [])"#,
        r#"c.execute("INSERT OR REPLACE INTO SyncState (id, mode) VALUES (1, ?1)", [])"#,
        r#"c.execute("INSERT INTO \"Change\" (id) VALUES (1)", [])"#,
        r#"c.execute(r"UPDATE OR IGNORE FieldHead SET seq = 1", [])"#,
        r#"c.execute("DELETE FROM PendingOp", [])"#,
        "c.execute(\"INSERT INTO \\\n     ChangeTouch (recordId) VALUES (?1)\", [])",
        r#"c.execute("REPLACE INTO Device (deviceId) VALUES (?1)", [])"#,
    ] {
        assert_eq!(
            sync_violations("sales/write.rs", source).len(),
            1,
            "{source}"
        );
        assert!(
            sync_violations("sync/write.rs", source).is_empty(),
            "{source}"
        );
    }
    for source in [
        r#"c.execute("UPDATE SyncState SET currencyPending = 0 WHERE id = 1", [])"#,
        r#"c.query_row("SELECT mode FROM SyncState", [], |row| row.get(0))"#,
        r#"c.execute("UPDATE Customer SET name = ?1", [])"#,
        "// c.execute(\"DELETE FROM PendingOp\", [])",
    ] {
        assert!(
            sync_violations("sales/write.rs", source).is_empty(),
            "{source}"
        );
    }
}

#[test]
fn the_exceptions_outside_sync_are_narrow() {
    let reset = r#"c.execute("UPDATE SyncState SET mode = 'none' WHERE id = 1", [])"#;
    assert!(sync_violations("db.rs", reset).is_empty());
    let other = r#"c.execute("UPDATE SyncState SET mode = 'apply' WHERE id = 1", [])"#;
    assert_eq!(
        sync_violations("db.rs", &format!("{reset};{other}")).len(),
        1
    );
    let clear = r#"c.execute("DELETE FROM DeviceSelf", [])"#;
    assert!(sync_violations("backup/export.rs", clear).is_empty());
    assert_eq!(
        sync_violations("backup/export.rs", &format!("{clear};{clear}")).len(),
        1
    );
}

#[test]
fn a_generic_table_writer_is_allowed_only_in_sync() {
    for source in [
        r#"format!("INSERT INTO \"{table}\" (id) VALUES (?1)")"#,
        r#"format!("UPDATE \"{table}\" SET {assignments}")"#,
        r#"format!("DELETE FROM {table}")"#,
    ] {
        assert_eq!(
            sync_violations("products/repo.rs", source).len(),
            1,
            "{source}"
        );
        assert!(
            sync_violations("sync/replay/write.rs", source).is_empty(),
            "{source}"
        );
    }
}

#[test]
fn a_block_after_the_word_update_is_not_a_writer() {
    for source in [
        "if let Some(update) = update { install(update) }",
        "pub struct Update { pub name: String }",
    ] {
        assert!(sync_violations("updater.rs", source).is_empty(), "{source}");
    }
}

#[test]
fn a_raw_transaction_is_allowed_only_where_it_is_listed() {
    let start = "Transaction::new_unchecked(c, TransactionBehavior::Immediate)?;";
    let rebuild = format!("pub fn rebuild_all(c: &Connection) {{ {start} }}");
    assert!(sync_violations("sync/replay/mod.rs", &rebuild).is_empty());
    // A second one in the same function, or one in another function of the same file.
    let twice = format!("pub fn rebuild_all() {{ {start} {start} }}");
    assert_eq!(sync_violations("sync/replay/mod.rs", &twice).len(), 1);
    let other = format!("{rebuild} fn patch() {{ {start} }}");
    assert_eq!(sync_violations("sync/replay/mod.rs", &other).len(), 1);
    // The sync exemption does not cover transactions.
    for source in [
        start,
        "c.unchecked_transaction()?;",
        "c.transaction()?;",
        "c.transaction_with_behavior(behavior)?;",
        "c.savepoint()?;",
        r#"c.execute_batch("BEGIN IMMEDIATE")?;"#,
        r#"c.execute_batch("BEGIN")?;"#,
        r#"c.execute("BEGIN", [])?;"#,
        "Transaction::new(c, behavior)?;",
        r#"c.execute_batch("SAVEPOINT repair")?;"#,
    ] {
        let source = format!("fn save() {{ {source} }}");
        assert_eq!(
            sync_violations("sync/compose.rs", &source).len(),
            1,
            "{source}"
        );
        assert_eq!(
            sync_violations("sales/write.rs", &source).len(),
            1,
            "{source}"
        );
    }
}

#[test]
fn only_a_test_module_is_left_out() {
    let write = r#"fn f(c: &Connection) { c.execute("DELETE FROM PendingOp", []); }"#;
    let tests = format!("#[cfg(test)]\nmod tests {{\n    {write}\n}}\n");
    assert!(sync_violations("db.rs", &tests).is_empty());
    let support = format!("#[cfg(test)]\npub(crate) mod support {{\n    {write}\n}}\n");
    assert!(sync_violations("db.rs", &support).is_empty());
    // Code after the module, and a `cfg(test)` item that is not a module, are still read.
    assert_eq!(
        sync_violations("db.rs", &format!("{tests}{write}\n")).len(),
        1
    );
    assert_eq!(
        sync_violations("db.rs", &format!("#[cfg(test)]\n{write}\n")).len(),
        1
    );
}

#[test]
fn sync_may_write_the_ledger_tables_and_quantities() {
    for source in [
        r#""INSERT INTO StockMovement (id) VALUES (?1)""#,
        r#""UPDATE ProductBatch SET quantity = ?1""#,
        r#""UPDATE Sale SET paidAmount = ?1""#,
        r#""INSERT INTO ProductBatch (id, quantity) VALUES (?1, ?2)""#,
    ] {
        assert_eq!(
            ledger_violations("sales/write.rs", source).len(),
            1,
            "{source}"
        );
        assert!(
            ledger_violations("sync/replay/write.rs", source).is_empty(),
            "{source}"
        );
    }
}
