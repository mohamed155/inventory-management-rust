//! Source test for spec 010 research R1: the ledger (`src/ledger/`) is the only code that writes
//! stock movements, payments and data issues, and no code sets a batch quantity or a paid amount
//! directly. The database triggers keep these values in step; this test keeps new code from
//! bypassing them.
//!
//! The check reads the Rust sources as text. Whitespace is collapsed and case is ignored, so an SQL
//! statement split over several lines is still found. The migration lives outside `src/` and is
//! not scanned.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const SOURCE_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
const LEDGER_DIR: &str = "ledger";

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

#[test]
fn only_the_ledger_writes_movements_payments_and_batch_quantities() -> io::Result<()> {
    let mut files = Vec::new();
    collect_rust_files(Path::new(SOURCE_ROOT), &mut files)?;
    files.sort();

    let mut violations = Vec::new();
    for path in &files {
        let relative = path.strip_prefix(SOURCE_ROOT).unwrap_or(path);
        let in_ledger = relative
            .components()
            .next()
            .is_some_and(|component| component.as_os_str() == LEDGER_DIR);
        let text = normalized(&fs::read_to_string(path)?);

        for pattern in NEVER {
            for start in occurrences(&text, pattern) {
                violations.push(format!(
                    "{}: `{pattern}` => {}",
                    relative.display(),
                    snippet(&text, start)
                ));
            }
        }
        if !in_ledger {
            for pattern in LEDGER_ONLY {
                for start in occurrences(&text, pattern) {
                    violations.push(format!(
                        "{}: `{pattern}` outside src/ledger/ => {}",
                        relative.display(),
                        snippet(&text, start)
                    ));
                }
            }
        }
        for start in occurrences(&text, BATCH_INSERT) {
            let rest = &text[start + BATCH_INSERT.len()..];
            if !quantity_is_literal_zero(rest) {
                violations.push(format!(
                    "{}: `{BATCH_INSERT}` with a quantity that is not a literal 0 => {}",
                    relative.display(),
                    snippet(&text, start)
                ));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "spec 010 single-writer rule (research R1) is broken:\n{}",
        violations.join("\n")
    );
    Ok(())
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
