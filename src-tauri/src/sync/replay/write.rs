//! Makes the database agree with a replayed [`State`], writing only what differs, in capture mode
//! `apply`: nothing is captured and the ledger triggers are silent, so quantities and paid amounts are
//! set here, each once.
//!
//! Rows the log does not know are left alone. A row is removed only when the log deletes it, or when it
//! is a line of a sale or purchase whose lines changed.

use std::collections::{BTreeMap, HashSet};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection, Transaction};

use crate::error::AppError;
use crate::ledger;
use crate::sync::capture::current_row;
use crate::sync::compose::{lines, movement, payment};
use crate::sync::replay::payments::Paid;
use crate::sync::replay::{invalid, stock, Key, Record, State, RECORD_TABLES};

/// The values a surviving record must hold, derived columns included.
struct Wanted<'a> {
    record: &'a Record,
    fields: BTreeMap<String, SqlValue>,
}

/// Writes the difference between `state` and the database, inside `transaction`.
pub(super) fn apply(transaction: &Transaction<'_>, state: &State) -> Result<(), AppError> {
    // Records are removed and repointed in steps, so references are checked at commit.
    transaction.pragma_update(None, "defer_foreign_keys", "ON")?;
    set_mode(transaction, "apply")?;
    let (kept, removed): (Vec<&Record>, Vec<&Record>) = state
        .records
        .iter()
        .partition(|record| !state.is_removed(record.key.0, &record.key.1));
    let wanted = wanted(state, kept)?;

    // Before any batch: the insert trigger allows a negative one only with its baseline.
    baselines_and_remainders(transaction, state)?;
    delete_records(transaction, &removed, &["Sale", "Purchase"])?;
    let changed_units = delete_changed_lines(transaction, state)?;
    for wanted in &wanted {
        if matches!(wanted.record.key.0, "Sale" | "Purchase") {
            update(transaction, wanted)?;
        }
    }
    // After the lines and the repointed sales and purchases, so nothing refers to what goes.
    delete_records(
        transaction,
        &removed,
        &[
            "ProductBatch",
            "Product",
            "Customer",
            "Provider",
            "Inventory",
            "User",
        ],
    )?;
    for table in RECORD_TABLES {
        for wanted in wanted.iter().filter(|wanted| wanted.record.key.0 == table) {
            if !update(transaction, wanted)? {
                insert(transaction, state, wanted)?;
            }
        }
    }
    insert_lines(transaction, state, &changed_units)?;
    insert_movements(transaction, state)?;
    insert_payments(transaction, state)?;
    field_heads(transaction, state)?;

    set_mode(transaction, "none")
}

fn set_mode(connection: &Connection, mode: &str) -> Result<(), AppError> {
    let updated = connection.execute("UPDATE SyncState SET mode = ?1 WHERE id = 1", [mode])?;
    if updated != 1 {
        return Err(AppError::internal("SyncState has no row"));
    }
    Ok(())
}

fn wanted<'a>(state: &State, records: Vec<&'a Record>) -> Result<Vec<Wanted<'a>>, AppError> {
    let quantities = stock::quantities(state)?;
    let paid = Paid::of(state)?;
    Ok(records
        .into_iter()
        .map(|record| {
            let (table, id) = (record.key.0, record.key.1.as_str());
            let mut fields = record.fields.clone();
            match table {
                "ProductBatch" => {
                    let quantity = quantities.get(id).copied().unwrap_or_default();
                    fields.insert("quantity".to_owned(), SqlValue::Integer(quantity));
                }
                "Sale" | "Purchase" => {
                    fields.insert("paidAmount".to_owned(), SqlValue::Real(paid.amount(id)));
                }
                _ => {}
            }
            Wanted { record, fields }
        })
        .collect())
}

fn baselines_and_remainders(connection: &Connection, state: &State) -> Result<(), AppError> {
    for (batch, quantity) in &state.baselines {
        connection.execute(
            "INSERT INTO BatchBaseline (batchId, quantity) VALUES (?1, ?2)
             ON CONFLICT(batchId) DO UPDATE SET quantity = excluded.quantity
             WHERE quantity IS NOT excluded.quantity",
            params![batch, quantity],
        )?;
    }
    for (record, amount) in &state.remainders {
        connection.execute(
            "INSERT INTO PaidRemainder (recordId, amount) VALUES (?1, ?2)
             ON CONFLICT(recordId) DO UPDATE SET amount = excluded.amount
             WHERE amount IS NOT excluded.amount",
            params![record, amount],
        )?;
    }
    Ok(())
}

/// Deletes the removed records of `tables`, in that order.
fn delete_records(
    connection: &Connection,
    removed: &[&Record],
    tables: &[&str],
) -> Result<(), AppError> {
    for table in tables {
        for record in removed.iter().filter(|record| record.key.0 == *table) {
            connection.execute(
                &format!("DELETE FROM \"{table}\" WHERE id = ?1"),
                [&record.key.1],
            )?;
        }
    }
    Ok(())
}

fn line_table(record: &str) -> (&'static str, &'static str) {
    if record == "Sale" {
        ("SaleItem", "saleId")
    } else {
        ("PurchaseItem", "purchaseId")
    }
}

/// Removes the lines of every surviving sale and purchase whose lines differ, and names them.
fn delete_changed_lines(connection: &Connection, state: &State) -> Result<HashSet<Key>, AppError> {
    let mut changed = HashSet::new();
    for (key, wanted) in &state.units {
        if state.is_removed(key.0, &key.1) || lines(connection, key.0, &key.1)? == *wanted {
            continue;
        }
        let (table, column) = line_table(key.0);
        connection.execute(
            &format!("DELETE FROM \"{table}\" WHERE \"{column}\" = ?1"),
            [&key.1],
        )?;
        changed.insert(key.clone());
    }
    Ok(changed)
}

fn insert_lines(
    connection: &Connection,
    state: &State,
    changed: &HashSet<Key>,
) -> Result<(), AppError> {
    for (key, wanted) in state.units.iter().filter(|(key, _)| changed.contains(key)) {
        let (table, column) = line_table(key.0);
        let mut statement = connection.prepare(&format!(
            "INSERT INTO \"{table}\" (id, \"{column}\", productId, batchId, quantity, unitPrice)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
        ))?;
        for line in wanted {
            statement.execute(params![
                line.id,
                key.1,
                line.product_id,
                line.batch_id,
                line.quantity,
                line.unit_price,
            ])?;
        }
    }
    Ok(())
}

/// Writes the columns of an existing row that differ. Returns whether the row exists. Column names come
/// from the state, which holds only columns of the table.
fn update(connection: &Connection, wanted: &Wanted<'_>) -> Result<bool, AppError> {
    let (table, id) = (wanted.record.key.0, &wanted.record.key.1);
    let Some(current) = current_row(connection, table, id)? else {
        return Ok(false);
    };
    let changed: Vec<(&String, &SqlValue)> = wanted
        .fields
        .iter()
        .filter(|(column, value)| current.get(column.as_str()) != Some(value))
        .collect();
    if changed.is_empty() {
        return Ok(true);
    }
    let assignments = changed
        .iter()
        .enumerate()
        .map(|(index, (column, _))| format!("\"{column}\" = ?{}", index + 2))
        .collect::<Vec<_>>()
        .join(", ");
    let id = SqlValue::Text(id.clone());
    connection.execute(
        &format!("UPDATE \"{table}\" SET {assignments} WHERE id = ?1"),
        params_from_iter(std::iter::once(&id).chain(changed.iter().map(|(_, value)| *value))),
    )?;
    Ok(true)
}

fn insert(connection: &Connection, state: &State, wanted: &Wanted<'_>) -> Result<(), AppError> {
    let (table, id) = (wanted.record.key.0, &wanted.record.key.1);
    let id_value = SqlValue::Text(id.clone());
    let mut fields = wanted.fields.clone();
    // The insert trigger allows a negative batch only at its baseline. One that has risen since, and is
    // still below zero, is inserted at the baseline and then raised.
    let mut raise = false;
    if table == "ProductBatch" {
        if let (Some(&SqlValue::Integer(quantity)), Some(&baseline)) =
            (fields.get("quantity"), state.baselines.get(id))
        {
            if quantity < 0 && quantity != baseline {
                fields.insert("quantity".to_owned(), SqlValue::Integer(baseline));
                raise = true;
            }
        }
    }
    let names = fields
        .keys()
        .map(|column| format!(", \"{column}\""))
        .collect::<String>();
    let marks = (0..fields.len())
        .map(|index| format!(", ?{}", index + 2))
        .collect::<String>();
    connection.execute(
        &format!("INSERT INTO \"{table}\" (id{names}) VALUES (?1{marks})"),
        params_from_iter(std::iter::once(&id_value).chain(fields.values())),
    )?;
    if raise {
        update(connection, wanted)?;
    }
    Ok(())
}

/// Adds the movements that are missing. A stored movement is never edited, so one that differs from the
/// log is an error.
fn insert_movements(connection: &Connection, state: &State) -> Result<(), AppError> {
    for moved in &state.movements {
        if state.is_removed("ProductBatch", &moved.movement.batch_id) {
            continue;
        }
        match current_row(connection, "StockMovement", &moved.movement.id)? {
            None => ledger::movements::restore(connection, &moved.movement)?,
            Some(row) if movement(&row)? == moved.movement => {}
            Some(_) => return Err(invalid("a stored movement differs from its change")),
        }
    }
    Ok(())
}

fn insert_payments(connection: &Connection, state: &State) -> Result<(), AppError> {
    for wanted in &state.payments {
        let removed = match (&wanted.sale_id, &wanted.purchase_id) {
            (Some(id), _) => state.is_removed("Sale", id),
            (_, Some(id)) => state.is_removed("Purchase", id),
            _ => true,
        };
        if removed {
            continue;
        }
        match current_row(connection, "Payment", &wanted.id)? {
            None => ledger::payments::restore(connection, wanted)?,
            Some(row) if payment(&row)? == *wanted => {}
            Some(_) => return Err(invalid("a stored payment differs from its change")),
        }
    }
    Ok(())
}

/// Makes `FieldHead` hold exactly the newest writes of the log.
fn field_heads(connection: &Connection, state: &State) -> Result<(), AppError> {
    for ((record, field), (device, seq)) in &state.heads {
        connection.execute(
            "INSERT INTO FieldHead (recordId, field, device, seq) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(recordId, field) DO UPDATE SET device = excluded.device, seq = excluded.seq
             WHERE device IS NOT excluded.device OR seq IS NOT excluded.seq",
            params![record, field, device, seq],
        )?;
    }
    let stored = connection
        .prepare("SELECT recordId, field FROM FieldHead")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let wanted: HashSet<(&str, &str)> = state
        .heads
        .keys()
        .map(|(record, field)| (record.as_str(), field.as_str()))
        .collect();
    for (record, field) in stored {
        if !wanted.contains(&(record.as_str(), field.as_str())) {
            connection.execute(
                "DELETE FROM FieldHead WHERE recordId = ?1 AND field = ?2",
                params![record, field],
            )?;
        }
    }
    Ok(())
}
