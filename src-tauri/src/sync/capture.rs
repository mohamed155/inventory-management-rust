//! What a logged transaction wrote (spec 011, research R1 and R2): the `PendingOp` rows the capture
//! triggers recorded, and the values each row had before its first update or delete.
//!
//! `PendingOp` holds no values and no parent ids, and a deleted row cannot be read at commit. So the
//! transaction creates TEMP tables and TEMP `BEFORE` triggers that keep a copy of each old row. They
//! belong to this connection only, and a rollback removes them with everything else.

use std::collections::HashMap;

use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppError;

/// The twelve tables with business data (research R1).
const TABLES: [&str; 12] = [
    "User",
    "Inventory",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Purchase",
    "PurchaseItem",
    "Sale",
    "SaleItem",
    "StockMovement",
    "Payment",
];

/// A row as stored, by column name.
pub(super) type Row = HashMap<String, Value>;

/// One row that was written, with whether its first write inserted it.
#[derive(Debug)]
pub(super) struct PendingRow {
    pub table: &'static str,
    pub id: String,
    pub inserted: bool,
}

fn column_names(connection: &Connection, table: &str) -> Result<Vec<String>, AppError> {
    let mut statement = connection.prepare("SELECT name FROM pragma_table_info(?1, 'main')")?;
    let names = statement
        .query_map([table], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(names)
}

/// Starts keeping the old values of updated and deleted rows.
pub(super) fn install(connection: &Connection) -> Result<(), AppError> {
    let mut script = String::new();
    for table in TABLES {
        let columns = column_names(connection, table)?;
        let list = columns
            .iter()
            .map(|column| format!("\"{column}\""))
            .collect::<Vec<_>>();
        // No column types, so every value is kept exactly as it was stored.
        let definition = list
            .iter()
            .map(|column| {
                if column == "\"id\"" {
                    format!("{column} TEXT PRIMARY KEY")
                } else {
                    column.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let old = columns
            .iter()
            .map(|column| format!("OLD.\"{column}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let names = list.join(", ");
        let copy = format!("_sync_before_{table}");
        script.push_str(&format!("CREATE TEMP TABLE \"{copy}\" ({definition});\n"));
        for event in ["UPDATE", "DELETE"] {
            script.push_str(&format!(
                "CREATE TEMP TRIGGER \"{copy}_{event}\" BEFORE {event} ON main.\"{table}\" BEGIN
                    INSERT INTO \"{copy}\" ({names}) SELECT {old}
                    WHERE NOT EXISTS (SELECT 1 FROM \"{copy}\" WHERE \"id\" = OLD.\"id\");
                 END;\n"
            ));
        }
    }
    connection.execute_batch(&script)?;
    Ok(())
}

/// Removes what [`install`] created.
pub(super) fn remove(connection: &Connection) -> Result<(), AppError> {
    let mut script = String::new();
    for table in TABLES {
        let copy = format!("_sync_before_{table}");
        for event in ["UPDATE", "DELETE"] {
            script.push_str(&format!("DROP TRIGGER temp.\"{copy}_{event}\";\n"));
        }
        script.push_str(&format!("DROP TABLE temp.\"{copy}\";\n"));
    }
    connection.execute_batch(&script)?;
    Ok(())
}

/// The rows written for `change_id`, each once, in the order of their first write.
pub(super) fn pending_rows(
    connection: &Connection,
    change_id: i64,
) -> Result<Vec<PendingRow>, AppError> {
    let mut statement = connection
        .prepare("SELECT tableName, rowId, op FROM PendingOp WHERE changeId = ?1 ORDER BY n")?;
    let written = statement
        .query_map(params![change_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut seen = HashMap::new();
    let mut rows = Vec::new();
    for (table_name, id, op) in written {
        let table = TABLES
            .into_iter()
            .find(|table| *table == table_name)
            .ok_or_else(|| AppError::internal("unknown table in PendingOp"))?;
        if seen.insert((table, id.clone()), ()).is_none() {
            rows.push(PendingRow {
                table,
                id,
                inserted: op == "insert",
            });
        }
    }
    Ok(rows)
}

fn read_row(connection: &Connection, sql: &str, id: &str) -> Result<Option<Row>, AppError> {
    let mut statement = connection.prepare_cached(sql)?;
    let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let row = statement
        .query_row([id], |row| {
            names
                .iter()
                .enumerate()
                .map(|(index, name)| Ok((name.clone(), row.get::<_, Value>(index)?)))
                .collect::<rusqlite::Result<Row>>()
        })
        .optional()?;
    Ok(row)
}

/// The row as it is now, or `None` when it no longer exists. `table` is one of [`TABLES`].
pub(super) fn current_row(
    connection: &Connection,
    table: &str,
    id: &str,
) -> Result<Option<Row>, AppError> {
    read_row(
        connection,
        &format!("SELECT * FROM main.\"{table}\" WHERE id = ?1"),
        id,
    )
}

/// The row as it was before this transaction first updated or deleted it.
pub(super) fn before_row(
    connection: &Connection,
    table: &str,
    id: &str,
) -> Result<Option<Row>, AppError> {
    read_row(
        connection,
        &format!("SELECT * FROM temp.\"_sync_before_{table}\" WHERE id = ?1"),
        id,
    )
}
