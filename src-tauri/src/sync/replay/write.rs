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
use crate::sync::capture::{current_row, Row};
use crate::sync::compose::{lines, movement, payment};
use crate::sync::format::{Mark, Movement, PaymentOp};
use crate::sync::replay::payments::Paid;
use crate::sync::replay::{stock, unique, Key, Record, State, RECORD_TABLES};
use crate::sync::start;

/// The values a surviving record must hold, derived columns included.
pub(super) struct Wanted<'a> {
    pub(super) record: &'a Record,
    pub(super) fields: BTreeMap<String, SqlValue>,
}

/// Writes the difference between `state` and the database, inside `transaction`. Returns the users
/// whose delete applies but whom a left out row still names, so they are kept.
pub(super) fn apply(transaction: &Transaction<'_>, state: &State) -> Result<Vec<String>, AppError> {
    // Records are removed and repointed in steps, so references are checked at commit.
    transaction.pragma_update(None, "defer_foreign_keys", "ON")?;
    set_mode(transaction, "apply")?;
    let (kept, removed): (Vec<&Record>, Vec<&Record>) = state
        .records
        .iter()
        .filter(|record| state.wants(record.key.0, &record.key.1))
        .partition(|record| !state.is_removed(record.key.0, &record.key.1));
    let wanted = wanted(state, kept)?;

    // Before any batch: the insert trigger allows a negative one only with its baseline.
    baselines_and_remainders(transaction, state)?;
    let dropped = state.dropped();
    let removed: Vec<Key> = removed
        .iter()
        .map(|record| record.key.clone())
        .chain(dropped)
        .collect();
    delete_left_out_of(transaction, &removed)?;
    delete_records(transaction, &removed, &["Sale", "Purchase"])?;
    let changed_units = delete_changed_lines(transaction, state)?;
    for wanted in &wanted {
        if matches!(wanted.record.key.0, "Sale" | "Purchase") {
            update(transaction, wanted)?;
        }
    }
    // After the lines and the repointed sales and purchases, so nothing but a left out row refers to
    // what goes.
    let kept_users = delete_records(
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
    // Before any is set: a value may move from one row to another, or two rows may swap theirs.
    unique::clear(transaction, &wanted)?;
    for table in RECORD_TABLES {
        for wanted in wanted.iter().filter(|wanted| wanted.record.key.0 == table) {
            if !update(transaction, wanted)? {
                insert(transaction, state, wanted)?;
            }
        }
    }
    insert_lines(transaction, state, &changed_units)?;
    applied_amounts(transaction, state)?;
    delete_skipped_rows(transaction, state)?;
    insert_movements(transaction, state)?;
    insert_payments(transaction, state)?;
    field_heads(transaction, state)?;

    set_mode(transaction, "none")?;
    Ok(kept_users)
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
    for (batch, quantity) in state.baselines.iter().filter(|one| state.wants_id(one.0)) {
        connection.execute(
            "INSERT INTO BatchBaseline (batchId, quantity) VALUES (?1, ?2)
             ON CONFLICT(batchId) DO UPDATE SET quantity = excluded.quantity
             WHERE quantity IS NOT excluded.quantity",
            params![batch, quantity],
        )?;
    }
    for (record, amount) in state.remainders.iter().filter(|one| state.wants_id(one.0)) {
        connection.execute(
            "INSERT INTO PaidRemainder (recordId, amount) VALUES (?1, ?2)
             ON CONFLICT(recordId) DO UPDATE SET amount = excluded.amount
             WHERE amount IS NOT excluded.amount",
            params![record, amount],
        )?;
    }
    Ok(())
}

/// The sales and purchases that the log does not hold go with the inventory that goes.
fn delete_left_out_of(connection: &Connection, removed: &[Key]) -> Result<(), AppError> {
    for (_, inventory) in removed.iter().filter(|key| key.0 == "Inventory") {
        for table in ["Sale", "Purchase"] {
            let ids = connection
                .prepare(&format!(
                    "SELECT id FROM \"{table}\" WHERE inventoryId = ?1"
                ))?
                .query_map([inventory], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in ids {
                if start::left_out(connection, table, &id)? {
                    connection.execute(&format!("DELETE FROM \"{table}\" WHERE id = ?1"), [&id])?;
                }
            }
        }
    }
    Ok(())
}

/// Whether a row that stays still refers to the record, which only a left out one can.
fn referred(connection: &Connection, table: &str, id: &str) -> Result<bool, AppError> {
    let sql = match table {
        "Customer" => "SELECT EXISTS (SELECT 1 FROM Sale WHERE customerId = ?1)",
        "Provider" => "SELECT EXISTS (SELECT 1 FROM Purchase WHERE providerId = ?1)",
        "User" => {
            "SELECT EXISTS (SELECT 1 FROM Sale WHERE userId = ?1)
                 OR EXISTS (SELECT 1 FROM Purchase WHERE userId = ?1)"
        }
        "ProductBatch" => {
            "SELECT EXISTS (SELECT 1 FROM SaleItem WHERE batchId = ?1)
                 OR EXISTS (SELECT 1 FROM PurchaseItem WHERE batchId = ?1)"
        }
        "Product" => {
            "SELECT EXISTS (SELECT 1 FROM SaleItem WHERE productId = ?1
                     OR batchId IN (SELECT id FROM ProductBatch WHERE productId = ?1))
                 OR EXISTS (SELECT 1 FROM PurchaseItem WHERE productId = ?1
                     OR batchId IN (SELECT id FROM ProductBatch WHERE productId = ?1))"
        }
        "Inventory" => {
            "SELECT EXISTS (SELECT 1 FROM Customer WHERE inventoryId = ?1)
                 OR EXISTS (SELECT 1 FROM Provider WHERE inventoryId = ?1)
                 OR EXISTS (SELECT 1 FROM Product WHERE inventoryId = ?1)"
        }
        _ => return Ok(false),
    };
    Ok(connection.query_row(sql, [id], |row| row.get(0))?)
}

/// Deletes the removed records of `tables`, in that order. One that a left out row refers to stays in
/// this database, without the value that another record may now take. Returns the users kept that way.
fn delete_records(
    connection: &Connection,
    removed: &[Key],
    tables: &[&str],
) -> Result<Vec<String>, AppError> {
    let mut kept_users = Vec::new();
    for table in tables {
        for (_, id) in removed.iter().filter(|key| key.0 == *table) {
            if !referred(connection, table, id)? {
                connection.execute(&format!("DELETE FROM \"{table}\" WHERE id = ?1"), [id])?;
                continue;
            }
            match *table {
                "Customer" | "Provider" => {
                    connection.execute(
                        &format!("UPDATE \"{table}\" SET phone = NULL WHERE id = ?1"),
                        [id],
                    )?;
                }
                "User" => {
                    connection.execute(
                        "UPDATE User SET username = username || '#' || id
                         WHERE id = ?1 AND instr(username, '#' || id) = 0",
                        [id],
                    )?;
                    kept_users.push(id.clone());
                }
                _ => {}
            }
        }
    }
    Ok(kept_users)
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
        if !state.wants(key.0, &key.1)
            || state.is_removed(key.0, &key.1)
            || lines(connection, key.0, &key.1)? == *wanted
        {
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

/// Makes `AppliedAmount` hold exactly the held movements: nothing applied, `held` 1. A movement keeps
/// its row although its batch is gone, as a baseline does.
fn applied_amounts(connection: &Connection, state: &State) -> Result<(), AppError> {
    let held: HashSet<&str> = state
        .movements
        .iter()
        .filter(|moved| moved.held && state.wants_id(&moved.movement.batch_id))
        .map(|moved| moved.movement.id.as_str())
        .collect();
    for id in &held {
        connection.execute(
            "INSERT INTO AppliedAmount (recordId, applied, held) VALUES (?1, 0, 1)
             ON CONFLICT(recordId) DO UPDATE SET applied = 0, held = 1
             WHERE applied IS NOT 0 OR held IS NOT 1",
            [id],
        )?;
    }
    let stored = connection
        .prepare("SELECT recordId FROM AppliedAmount")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Only part of the log says nothing about the rows of the records it did not select.
    let own = state.affected.as_ref().map(|_| state.own_amounts());
    for id in stored.iter().filter(|id| {
        !held.contains(id.as_str()) && own.as_ref().is_none_or(|own| own.contains(id.as_str()))
    }) {
        connection.execute("DELETE FROM AppliedAmount WHERE recordId = ?1", [id])?;
    }
    Ok(())
}

/// Whether a stored row holds what `mark` says, in the columns only a resolution writes.
pub(super) fn same_mark(row: &Row, mark: &Mark) -> bool {
    let text = |column: &str| match row.get(column) {
        Some(SqlValue::Text(text)) => Some(text.as_str()),
        _ => None,
    };
    text("conflictId") == mark.conflict_id.as_deref()
        && text("purpose") == mark.purpose.as_deref()
        && text("removesId") == mark.removes.as_deref()
}

/// Whether a stored movement is the one the log holds. A link to a record that the log does not hold is
/// only in this database.
pub(super) fn same_movement(
    connection: &Connection,
    mut stored: Movement,
    logged: &Movement,
) -> Result<bool, AppError> {
    for (table, link, wanted) in [
        ("Sale", &mut stored.sale_id, &logged.sale_id),
        ("Purchase", &mut stored.purchase_id, &logged.purchase_id),
    ] {
        if let Some(id) = link.as_deref() {
            if wanted.is_none() && start::left_out(connection, table, id)? {
                *link = None;
            }
        }
    }
    Ok(stored == *logged)
}

/// Removes the rows that only decisions without effect write: the same decision as one that counts,
/// which may have needed fewer of them (research R3), or one that was not allowed.
fn delete_skipped_rows(connection: &Connection, state: &State) -> Result<(), AppError> {
    let written: HashSet<&str> = state
        .payments
        .iter()
        .map(|payment| payment.id.as_str())
        .collect();
    for id in &state.resolutions.skipped_rows {
        if state.movement_index.contains_key(id) || written.contains(id.as_str()) {
            continue;
        }
        for (table, trigger, links) in [
            (
                "StockMovement",
                "stock_movement_no_delete",
                &["batchId"][..],
            ),
            (
                "Payment",
                "payment_no_delete",
                &["saleId", "purchaseId"][..],
            ),
        ] {
            let Some(row) = current_row(connection, table, id)? else {
                continue;
            };
            // Part of the log says nothing about the rows of the records it did not select.
            let own = links.iter().any(|link| {
                matches!(row.get(*link), Some(SqlValue::Text(record)) if state.wants_id(record))
            });
            if own {
                replace_row(connection, table, trigger, id)?;
                connection.execute("DELETE FROM AppliedAmount WHERE recordId = ?1", [id])?;
            }
        }
    }
    Ok(())
}

/// Removes a movement or payment row: one whose id the log gives to another one, which only a
/// received change that used a taken id can have written, or one that no change writes now. The rows
/// are otherwise never removed, which `trigger` sees to; it is put back at once, in the same
/// transaction.
fn replace_row(
    connection: &Connection,
    table: &str,
    trigger: &str,
    id: &str,
) -> Result<(), AppError> {
    let definition: String = connection.query_row(
        "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
        [trigger],
        |row| row.get(0),
    )?;
    connection.execute_batch(&format!("DROP TRIGGER \"{trigger}\""))?;
    connection.execute(&format!("DELETE FROM \"{table}\" WHERE id = ?1"), [id])?;
    connection.execute_batch(&definition)?;
    Ok(())
}

/// Whether a stored payment is the one the log holds. What a correction replaces is not stored.
fn stored_payment(row: &Row, logged: &PaymentOp) -> Result<bool, AppError> {
    let mut logged = logged.clone();
    logged.replaces = None;
    Ok(payment(row)? == logged)
}

/// Adds the movements that are missing. A stored movement is never edited: one that differs from the log
/// is replaced.
fn insert_movements(connection: &Connection, state: &State) -> Result<(), AppError> {
    for moved in &state.movements {
        if !state.wants_id(&moved.movement.batch_id)
            || state.is_removed("ProductBatch", &moved.movement.batch_id)
        {
            continue;
        }
        match current_row(connection, "StockMovement", &moved.movement.id)? {
            None => ledger::movements::restore(connection, &moved.movement, &moved.mark)?,
            Some(row)
                if same_mark(&row, &moved.mark)
                    && same_movement(connection, movement(&row)?, &moved.movement)? => {}
            Some(_) => {
                let id = &moved.movement.id;
                replace_row(connection, "StockMovement", "stock_movement_no_delete", id)?;
                ledger::movements::restore(connection, &moved.movement, &moved.mark)?;
            }
        }
    }
    Ok(())
}

fn insert_payments(connection: &Connection, state: &State) -> Result<(), AppError> {
    for (wanted, mark) in state.payments.iter().zip(&state.payment_marks) {
        let removed = match (&wanted.sale_id, &wanted.purchase_id) {
            (Some(id), _) => state.is_removed("Sale", id),
            (_, Some(id)) => state.is_removed("Purchase", id),
            _ => true,
        };
        let record = wanted.sale_id.as_deref().or(wanted.purchase_id.as_deref());
        if removed || !record.is_some_and(|id| state.wants_id(id)) {
            continue;
        }
        match current_row(connection, "Payment", &wanted.id)? {
            None => ledger::payments::restore(connection, wanted, mark)?,
            Some(row) if same_mark(&row, mark) && stored_payment(&row, wanted)? => {}
            Some(_) => {
                replace_row(connection, "Payment", "payment_no_delete", &wanted.id)?;
                ledger::payments::restore(connection, wanted, mark)?;
            }
        }
    }
    Ok(())
}

/// Makes `FieldHead` hold exactly the newest writes of the log.
fn field_heads(connection: &Connection, state: &State) -> Result<(), AppError> {
    let heads = state.heads.iter().filter(|head| state.wants_id(&head.0 .0));
    for ((record, field), (device, seq)) in heads {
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
        if state.wants_id(&record) && !wanted.contains(&(record.as_str(), field.as_str())) {
            connection.execute(
                "DELETE FROM FieldHead WHERE recordId = ?1 AND field = ?2",
                params![record, field],
            )?;
        }
    }
    Ok(())
}
