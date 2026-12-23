//! Spec 011 SC-007: an empty database that receives every change of an upgraded one must end with the
//! same business data. Shared by `sync_upgrade.rs` and `upgrade_real.rs`.
//!
//! Differences name tables, ids and columns, never stored values.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection};

use inventory_management::startup::migrate;
use inventory_management::sync::replay::rebuild_all;

/// Each table whose content must follow from the log, with the columns that identify a row.
const TABLES: [(&str, &[&str]); 15] = [
    ("User", &["id"]),
    ("Inventory", &["id"]),
    ("Customer", &["id"]),
    ("Provider", &["id"]),
    ("Product", &["id"]),
    ("ProductBatch", &["id"]),
    ("Purchase", &["id"]),
    ("PurchaseItem", &["id"]),
    ("Sale", &["id"]),
    ("SaleItem", &["id"]),
    ("StockMovement", &["id"]),
    ("Payment", &["id"]),
    ("BatchBaseline", &["batchId"]),
    ("PaidRemainder", &["recordId"]),
    ("FieldHead", &["recordId", "field"]),
];

type Rows = BTreeMap<String, BTreeMap<String, Value>>;

/// The rows of `table` by their key columns.
fn rows(connection: &Connection, table: &str, key: &[&str]) -> rusqlite::Result<Rows> {
    let mut statement = connection.prepare(&format!("SELECT * FROM \"{table}\""))?;
    let names = statement
        .column_names()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut found = Rows::new();
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let columns = names
            .iter()
            .enumerate()
            .map(|(index, name)| Ok((name.clone(), row.get::<_, Value>(index)?)))
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        let id = key
            .iter()
            .map(|column| match columns.get(*column) {
                Some(Value::Text(text)) => text.clone(),
                other => format!("{other:?}"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        found.insert(id, columns);
    }
    Ok(found)
}

/// Where the business data of `rebuilt` differs from `source`. Values compare as stored, so a real
/// that differs in its last bit shows.
pub fn differences(source: &Connection, rebuilt: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut found = Vec::new();
    for (table, key) in TABLES {
        let expected = rows(source, table, key)?;
        let actual = rows(rebuilt, table, key)?;
        for (id, columns) in &expected {
            let Some(other) = actual.get(id) else {
                found.push(format!("{table} {id}: missing"));
                continue;
            };
            for (column, value) in columns {
                // Debug text, so that -0.0 and 0.0 are told apart.
                if format!("{:?}", Some(value)) != format!("{:?}", other.get(column)) {
                    found.push(format!("{table} {id}: {column} differs"));
                }
            }
        }
        for id in actual.keys().filter(|id| !expected.contains_key(*id)) {
            found.push(format!("{table} {id}: not in the source"));
        }
    }
    Ok(found)
}

/// Copies the rows of `table` as they are.
fn copy_rows(source: &Connection, target: &Connection, table: &str) -> rusqlite::Result<()> {
    let mut statement = source.prepare(&format!("SELECT * FROM \"{table}\""))?;
    let count = statement.column_count();
    let names = statement
        .column_names()
        .map(|name| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let marks = vec!["?"; count].join(", ");
    let insert = format!("INSERT INTO \"{table}\" ({names}) VALUES ({marks})");
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let values = (0..count)
            .map(|index| row.get::<_, Value>(index))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        target.execute(&insert, params_from_iter(values))?;
    }
    Ok(())
}

/// Creates a new install in `directory` (which must be empty), gives it only the log of `source`,
/// rebuilds it from that log and returns what differs.
pub fn rebuild_from_log(source: &Connection, directory: &Path) -> Result<Vec<String>, String> {
    fn text(error: impl std::fmt::Debug) -> String {
        format!("{error:?}")
    }
    let path = directory.join("rebuilt.db");
    let target = Connection::open(&path).map_err(text)?;
    migrate::ensure_bookkeeping(&target).map_err(text)?;
    migrate::apply_pending(&target).map_err(text)?;
    target
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(text)?;
    copy_rows(source, &target, "Device").map_err(text)?;
    copy_rows(source, &target, "Change").map_err(text)?;
    rebuild_all(&target).map_err(text)?;

    let mut found = differences(source, &target).map_err(text)?;
    let violations: i64 = target
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .map_err(text)?;
    if violations != 0 {
        found.push(format!("{violations} foreign key violations"));
    }
    drop(target);
    fs::remove_file(path).map_err(text)?;
    Ok(found)
}
