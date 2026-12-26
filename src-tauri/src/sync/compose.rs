//! Turns the rows a logged transaction wrote into the operations of a version 1 change body, the
//! writes they replace and the records they touch (spec 011, research R2 and R4,
//! contracts/change-format.md, data-model.md "Records and scopes" and "Fields").

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::error::AppError;
use crate::sync::capture::{before_row, current_row, PendingRow, Row};
use crate::sync::format::{
    Change, Delete, FieldChange, Items, Line, Movement, MovementOp, Operation, PaymentOp, Replaces,
    Touch, WriteRef,
};
use crate::time;

/// Field names in `FieldHead` for the units and registers that are not columns (data-model.md "Fields").
pub(super) const ITEMS: &str = "items";
pub(super) const COUNT_CORRECTION: &str = "count_correction";
pub(super) const PAID_CORRECTION: &str = "paid_correction";

/// The id of the inventory every new install already has (research R10).
pub(super) const BUILTIN_INVENTORY: &str = "default";

/// The content of one change.
#[derive(Debug, Default)]
pub(super) struct Composed {
    pub ops: Vec<Operation>,
    pub touches: Vec<Touch>,
    /// `(recordId, field)` pairs this change wrote, for `FieldHead`.
    pub heads: Vec<(String, String)>,
}

/// What a movement or payment of a resolution holds besides the version 1 columns (spec 012). The
/// conflict's ID is the resolution's own, so it is not carried.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Extra {
    pub purpose: Option<String>,
    /// The payment that a `removed` entry cancels.
    pub removes: Option<String>,
}

/// The [`Extra`] of each movement and payment that has one, by its id.
pub(super) type Extras = BTreeMap<String, Extra>;

/// What happened to a row, comparing the database before and after the transaction.
enum Outcome {
    Created(Row),
    /// The changed columns with their new values.
    Updated(BTreeMap<String, Value>, Row),
    Deleted(Row),
    /// Inserted and deleted again, or written back to what it was.
    Nothing,
}

/// A sale or purchase, and the movements and payment that belong to its `items` unit.
struct Unit {
    record_type: &'static str,
    id: String,
    created: bool,
    movements: Vec<Movement>,
    payment: Option<PaymentOp>,
}

/// A column that the app derives and never logs (data-model.md "Derived, not logged").
pub(super) fn is_derived(table: &str, column: &str) -> bool {
    matches!(
        (table, column),
        ("ProductBatch", "quantity") | ("Sale" | "Purchase", "paidAmount")
    )
}

fn outcome(connection: &Connection, row: &PendingRow) -> Result<Outcome, AppError> {
    let after = current_row(connection, row.table, &row.id)?;
    if row.inserted {
        return Ok(after.map_or(Outcome::Nothing, Outcome::Created));
    }
    let before = before_row(connection, row.table, &row.id)?
        .ok_or_else(|| AppError::internal("no earlier values for a written row"))?;
    let Some(after) = after else {
        return Ok(Outcome::Deleted(before));
    };
    let changed: BTreeMap<String, Value> = after
        .iter()
        .filter(|(column, value)| {
            column.as_str() != "id"
                && !is_derived(row.table, column)
                && before.get(column.as_str()) != Some(value)
        })
        .map(|(column, value)| (column.clone(), value.clone()))
        .collect();
    if changed.is_empty() {
        Ok(Outcome::Nothing)
    } else {
        Ok(Outcome::Updated(changed, after))
    }
}

pub(super) fn to_json(value: &Value) -> Result<Json, AppError> {
    match value {
        Value::Null => Ok(Json::Null),
        Value::Integer(number) => Ok(Json::from(*number)),
        Value::Real(number) => serde_json::Number::from_f64(*number)
            .map(Json::Number)
            .ok_or_else(|| AppError::internal("a stored number is not finite")),
        Value::Text(text) => Ok(Json::from(text.clone())),
        Value::Blob(_) => Err(AppError::internal("a business column holds a blob")),
    }
}

fn optional_text(row: &Row, column: &str) -> Result<Option<String>, AppError> {
    match row.get(column) {
        Some(Value::Text(text)) => Ok(Some(text.clone())),
        Some(Value::Null) => Ok(None),
        _ => Err(AppError::internal(format!("column {column} is not text"))),
    }
}

fn text(row: &Row, column: &str) -> Result<String, AppError> {
    optional_text(row, column)?
        .ok_or_else(|| AppError::internal(format!("column {column} is empty")))
}

fn integer(row: &Row, column: &str) -> Result<i64, AppError> {
    match row.get(column) {
        Some(Value::Integer(number)) => Ok(*number),
        _ => Err(AppError::internal(format!(
            "column {column} is not a number"
        ))),
    }
}

/// The columns that only a resolution writes (spec 012 data-model.md). `resolving` is the conflict a
/// resolution is about, `None` for ordinary work, which may set none of them: its change stays version 1.
/// A row of a database that is not upgraded yet has no such column.
fn resolution_columns(row: &Row, resolving: Option<&str>) -> Result<Extra, AppError> {
    let read = |column: &str| match row.get(column) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => optional_text(row, column),
    };
    let (conflict, purpose, removes) = (read("conflictId")?, read("purpose")?, read("removesId")?);
    let allowed = match resolving {
        Some(resolving) => conflict.is_none_or(|conflict| conflict == resolving),
        None => conflict.is_none() && purpose.is_none() && removes.is_none(),
    };
    if !allowed {
        return Err(AppError::internal(
            "only a resolution writes its conflict, purpose and removed payment",
        ));
    }
    Ok(Extra { purpose, removes })
}

/// A stored date as text; older rows may hold milliseconds.
fn date(row: &Row, column: &str) -> Result<String, AppError> {
    match row.get(column) {
        Some(Value::Text(text)) => Ok(text.clone()),
        Some(value) => time::parse_db(value)
            .map(time::now_db)
            .map_err(|error| AppError::internal(error.to_string())),
        None => Err(AppError::internal(format!("column {column} is missing"))),
    }
}

pub(super) fn movement(row: &Row) -> Result<Movement, AppError> {
    Ok(Movement {
        id: text(row, "id")?,
        batch_id: text(row, "batchId")?,
        change: integer(row, "change")?,
        kind: text(row, "type")?,
        sale_id: optional_text(row, "saleId")?,
        purchase_id: optional_text(row, "purchaseId")?,
        note: optional_text(row, "note")?,
        reference: optional_text(row, "reference")?,
        created_at: date(row, "createdAt")?,
        user_id: optional_text(row, "userId")?,
        user_name: optional_text(row, "userName")?,
        before_upgrade: integer(row, "beforeUpgrade")? != 0,
    })
}

pub(super) fn payment(row: &Row) -> Result<PaymentOp, AppError> {
    Ok(PaymentOp {
        id: text(row, "id")?,
        sale_id: optional_text(row, "saleId")?,
        purchase_id: optional_text(row, "purchaseId")?,
        cents: integer(row, "amountCents")?,
        kind: text(row, "kind")?,
        created_at: date(row, "createdAt")?,
        user_id: optional_text(row, "userId")?,
        user_name: optional_text(row, "userName")?,
        replaces: None,
    })
}

/// The sale or purchase a movement or payment row names.
fn link(row: &Row) -> Result<Option<(&'static str, String)>, AppError> {
    if let Some(id) = optional_text(row, "saleId")? {
        return Ok(Some(("Sale", id)));
    }
    Ok(optional_text(row, "purchaseId")?.map(|id| ("Purchase", id)))
}

/// The record that contains a record of this table, and the column that names it.
fn parent_of(table: &str) -> Option<(&'static str, &'static str)> {
    match table {
        "ProductBatch" => Some(("Product", "productId")),
        "Product" | "Customer" | "Provider" | "Sale" | "Purchase" => {
            Some(("Inventory", "inventoryId"))
        }
        _ => None,
    }
}

/// Whether the record that contains this one is gone, so this delete is part of that one.
fn parent_deleted(connection: &Connection, table: &str, row: &Row) -> Result<bool, AppError> {
    let Some((parent, column)) = parent_of(table) else {
        return Ok(false);
    };
    Ok(current_row(connection, parent, &text(row, column)?)?.is_none())
}

/// The newest write of a field, or `None` when the record has no applied write of it.
fn field_head(
    connection: &Connection,
    record_id: &str,
    field: &str,
) -> Result<Option<WriteRef>, AppError> {
    let head = connection
        .query_row(
            "SELECT d.deviceId, h.seq FROM FieldHead h JOIN Device d ON d.localId = h.device WHERE h.recordId = ?1 AND h.field = ?2",
            params![record_id, field],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    head.map(|(device, seq)| write_ref(device, seq)).transpose()
}

fn write_ref(device: String, seq: i64) -> Result<WriteRef, AppError> {
    let seq = u64::try_from(seq).map_err(|_| AppError::internal("a change seq is negative"))?;
    Ok(WriteRef(device, seq))
}

/// The change that created a record: the first one, in agreed order, whose body creates it.
fn creating_change(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Option<WriteRef>, AppError> {
    let mut statement = connection.prepare(
        "SELECT c.payload, d.deviceId, c.seq FROM ChangeTouch t
         JOIN Change c ON c.device = t.device AND c.seq = t.seq
         JOIN Device d ON d.localId = c.device
         WHERE t.recordType = ?1 AND t.recordId = ?2 AND t.role = 'write' AND c.status = 'ready'
         ORDER BY c.clockMs, c.counter, d.deviceId",
    )?;
    let mut rows = statement.query(params![record_type, id])?;
    while let Some(row) = rows.next()? {
        let payload: Vec<u8> = row.get(0)?;
        let change = Change::from_stored(&payload)
            .map_err(|_| AppError::internal("a stored change cannot be read"))?;
        // A decision can create a record too.
        let operations = change
            .envelope
            .effects()
            .map_err(|_| AppError::internal("a stored change body cannot be read"))?;
        let creates = operations.iter().any(|operation| {
            matches!(operation, Operation::Create { record_type: created, id: created_id, .. }
                if created == record_type && created_id == id)
        });
        if creates {
            return Ok(Some(write_ref(row.get(1)?, row.get(2)?)?));
        }
    }
    Ok(None)
}

/// What a write of `field` replaces: the newest write, else the creating change (data-model.md
/// `FieldHead`), else `builtin` for the built-in inventory. Every other record has a creating change,
/// written when it was made or by the upgrade's starting changes.
pub(super) fn replaces(
    connection: &Connection,
    record_type: &str,
    id: &str,
    field: &str,
) -> Result<Replaces, AppError> {
    if let Some(head) = field_head(connection, id, field)? {
        return Ok(Replaces::Write(head));
    }
    if let Some(creation) = creating_change(connection, record_type, id)? {
        return Ok(Replaces::Write(creation));
    }
    if record_type == "Inventory" && id == BUILTIN_INVENTORY {
        return Ok(Replaces::Builtin);
    }
    Err(AppError::internal(format!(
        "no creating change for a {record_type}"
    )))
}

/// The touched records, kept sorted and without repeats (research R2).
pub(super) struct Touches<'a> {
    connection: &'a Connection,
    set: BTreeSet<(&'static str, String, &'static str)>,
    /// Whether this is existing data (the starting changes), with no earlier values to read and
    /// possibly rows whose containing record is missing.
    existing: bool,
}

impl<'a> Touches<'a> {
    /// Touches of data that was there before the change log, read as it is now.
    pub(super) fn of_existing(connection: &'a Connection) -> Self {
        Self {
            connection,
            set: BTreeSet::new(),
            existing: true,
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.set.extend(other.set);
    }

    /// Adds a record with `role` (`write` or `child`) and every record that contains it as `child`.
    pub(super) fn add(
        &mut self,
        record_type: &'static str,
        id: &str,
        role: &'static str,
    ) -> Result<(), AppError> {
        self.set.insert((record_type, id.to_owned(), role));
        let mut record = (record_type, id.to_owned());
        while let Some((parent, column)) = parent_of(record.0) {
            let row = match current_row(self.connection, record.0, &record.1)? {
                Some(row) => row,
                // An old database can hold a row whose containing record is gone.
                None if self.existing => break,
                None => before_row(self.connection, record.0, &record.1)?
                    .ok_or_else(|| AppError::internal("a touched record cannot be found"))?,
            };
            record = (parent, text(&row, column)?);
            self.set.insert((record.0, record.1.clone(), "child"));
        }
        Ok(())
    }

    pub(super) fn refer(&mut self, record_type: &'static str, id: &str) {
        self.set.insert((record_type, id.to_owned(), "refer"));
    }

    /// References held in fields of a sale or purchase.
    pub(super) fn refer_fields<'f>(
        &mut self,
        fields: impl Iterator<Item = (&'f String, &'f Value)>,
    ) {
        for (column, value) in fields {
            let record_type = match column.as_str() {
                "customerId" => "Customer",
                "providerId" => "Provider",
                "userId" => "User",
                _ => continue,
            };
            if let Value::Text(id) = value {
                self.refer(record_type, id);
            }
        }
    }

    fn movement_batches(&mut self, movements: &[Movement]) -> Result<(), AppError> {
        for movement in movements {
            self.add("ProductBatch", &movement.batch_id, "child")?;
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Vec<Touch> {
        self.set
            .into_iter()
            .map(|(record_type, id, role)| Touch(record_type.to_owned(), id, role.to_owned()))
            .collect()
    }
}

fn record_type(table: &str) -> Option<&'static str> {
    [
        "User",
        "Inventory",
        "Customer",
        "Provider",
        "Product",
        "ProductBatch",
        "Purchase",
        "Sale",
    ]
    .into_iter()
    .find(|record| *record == table)
}

fn unit_index(
    units: &mut Vec<Unit>,
    indexes: &mut HashMap<(&'static str, String), usize>,
    record_type: &'static str,
    id: &str,
) -> usize {
    *indexes
        .entry((record_type, id.to_owned()))
        .or_insert_with(|| {
            units.push(Unit {
                record_type,
                id: id.to_owned(),
                created: false,
                movements: Vec::new(),
                payment: None,
            });
            units.len() - 1
        })
}

pub(super) fn lines(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Vec<Line>, AppError> {
    let sql = match record_type {
        "Sale" => "SELECT id, productId, batchId, quantity, unitPrice FROM SaleItem WHERE saleId = ?1 ORDER BY rowid",
        _ => "SELECT id, productId, batchId, quantity, unitPrice FROM PurchaseItem WHERE purchaseId = ?1 ORDER BY rowid",
    };
    let mut statement = connection.prepare(sql)?;
    let lines = statement
        .query_map([id], |row| {
            Ok(Line {
                id: row.get(0)?,
                product_id: row.get(1)?,
                batch_id: row.get(2)?,
                quantity: row.get(3)?,
                unit_price: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(lines)
}

/// Builds the operations, touches and field heads for the rows written. Creates and updates of records
/// come first, then the `items` units, then the movements and payments that belong to no unit.
pub(super) fn compose(connection: &Connection, rows: &[PendingRow]) -> Result<Composed, AppError> {
    compose_rows(connection, rows, None).map(|(composed, _)| composed)
}

/// [`compose`] for the effects of a resolution of `conflict`, with the purposes and removed payments of
/// its movements and payments. A payment with a purpose stays an operation of its own.
// Saving a resolution (spec 012 T054) is its caller.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn compose_resolution(
    connection: &Connection,
    rows: &[PendingRow],
    conflict: &str,
) -> Result<(Composed, Extras), AppError> {
    compose_rows(connection, rows, Some(conflict))
}

fn compose_rows(
    connection: &Connection,
    rows: &[PendingRow],
    resolving: Option<&str>,
) -> Result<(Composed, Extras), AppError> {
    let mut extras = Extras::new();
    let mut composed = Composed::default();
    let mut touches = Touches {
        connection,
        set: BTreeSet::new(),
        existing: false,
    };
    let mut units: Vec<Unit> = Vec::new();
    let mut unit_of: HashMap<(&'static str, String), usize> = HashMap::new();
    // The position in `composed.ops` of each delete, which collects the movements made for it.
    let mut deletes: HashMap<(&'static str, String), usize> = HashMap::new();
    let mut created: BTreeSet<(&'static str, String)> = BTreeSet::new();
    let mut movements = Vec::new();
    let mut payments = Vec::new();

    for pending in rows {
        let outcome = outcome(connection, pending)?;
        if matches!(outcome, Outcome::Nothing) {
            continue;
        }
        match pending.table {
            "SaleItem" | "PurchaseItem" => {
                let (record, column) = if pending.table == "SaleItem" {
                    ("Sale", "saleId")
                } else {
                    ("Purchase", "purchaseId")
                };
                let line = match &outcome {
                    Outcome::Created(row) | Outcome::Updated(_, row) | Outcome::Deleted(row) => row,
                    Outcome::Nothing => continue,
                };
                let parent = text(line, column)?;
                // A line removed with its sale or purchase is part of that delete.
                if current_row(connection, record, &parent)?.is_some() {
                    unit_index(&mut units, &mut unit_of, record, &parent);
                }
            }
            // Movements and payments are only ever inserted; a delete goes with its parent.
            "StockMovement" => {
                if let Outcome::Created(row) = outcome {
                    movements.push(row);
                }
            }
            "Payment" => {
                if let Outcome::Created(row) = outcome {
                    payments.push(row);
                }
            }
            table => {
                let record =
                    record_type(table).ok_or_else(|| AppError::internal("unknown record table"))?;
                let id = pending.id.clone();
                match outcome {
                    Outcome::Created(row) => {
                        let mut fields = BTreeMap::new();
                        for (column, value) in &row {
                            if column != "id" && !is_derived(table, column) {
                                fields.insert(column.clone(), to_json(value)?);
                            }
                        }
                        touches.add(record, &id, "write")?;
                        if record == "Sale" || record == "Purchase" {
                            touches.refer_fields(row.iter());
                            let index = unit_index(&mut units, &mut unit_of, record, &id);
                            units[index].created = true;
                        }
                        created.insert((record, id.clone()));
                        composed.ops.push(Operation::Create {
                            record_type: record.to_owned(),
                            id,
                            fields,
                        });
                    }
                    Outcome::Updated(changed, _) => {
                        let mut fields = BTreeMap::new();
                        for (column, value) in &changed {
                            fields.insert(
                                column.clone(),
                                FieldChange {
                                    value: to_json(value)?,
                                    replaces: replaces(connection, record, &id, column)?,
                                },
                            );
                            composed.heads.push((id.clone(), column.clone()));
                        }
                        touches.add(record, &id, "write")?;
                        if record == "Sale" || record == "Purchase" {
                            touches.refer_fields(changed.iter());
                        }
                        composed.ops.push(Operation::Set {
                            record_type: record.to_owned(),
                            id,
                            fields,
                        });
                    }
                    Outcome::Deleted(row) => {
                        if parent_deleted(connection, table, &row)? {
                            continue;
                        }
                        // A delete is not an edit inside the containing records, so only the record
                        // itself is listed.
                        touches.set.insert((record, id.clone(), "write"));
                        deletes.insert((record, id.clone()), composed.ops.len());
                        composed.ops.push(Operation::Delete(Delete {
                            record_type: record.to_owned(),
                            id,
                            movements: Vec::new(),
                        }));
                    }
                    Outcome::Nothing => {}
                }
            }
        }
    }

    let mut loose_movements = Vec::new();
    for row in &movements {
        let movement = movement(row)?;
        let extra = resolution_columns(row, resolving)?;
        if extra != Extra::default() {
            extras.insert(movement.id.clone(), extra);
        }
        let linked = link(row)?;
        if let Some((record, id)) = &linked {
            if let Some(&index) = unit_of.get(&(*record, id.clone())) {
                units[index].movements.push(movement);
                continue;
            }
            if let Some(&position) = deletes.get(&(*record, id.clone())) {
                if let Some(Operation::Delete(delete)) = composed.ops.get_mut(position) {
                    delete.movements.push(movement);
                    continue;
                }
            }
        }
        loose_movements.push(movement);
    }
    for &position in deletes.values() {
        if let Some(Operation::Delete(delete)) = composed.ops.get(position) {
            touches.movement_batches(&delete.movements)?;
        }
    }

    let mut loose_payments = Vec::new();
    for row in &payments {
        let payment = payment(row)?;
        let target =
            link(row)?.ok_or_else(|| AppError::internal("a payment has no sale or purchase"))?;
        let extra = resolution_columns(row, resolving)?;
        let purposed = extra != Extra::default();
        if purposed {
            extras.insert(payment.id.clone(), extra);
        }
        if payment.kind == "correction" && !purposed {
            if let Some(&index) = unit_of.get(&target) {
                if units[index].payment.is_none() {
                    units[index].payment = Some(payment);
                    continue;
                }
            }
        }
        loose_payments.push((target, payment));
    }

    for unit in units {
        let lines = lines(connection, unit.record_type, &unit.id)?;
        let replaces = if unit.created {
            Replaces::Writes(Vec::new())
        } else {
            replaces(connection, unit.record_type, &unit.id, ITEMS)?
        };
        touches.add(unit.record_type, &unit.id, "write")?;
        for line in &lines {
            touches.refer("Product", &line.product_id);
            touches.refer("ProductBatch", &line.batch_id);
        }
        touches.movement_batches(&unit.movements)?;
        let mut payment = unit.payment;
        if !unit.created {
            composed.heads.push((unit.id.clone(), ITEMS.to_owned()));
            if let Some(payment) = &mut payment {
                payment.replaces = Some(self::replaces(
                    connection,
                    unit.record_type,
                    &unit.id,
                    PAID_CORRECTION,
                )?);
                composed
                    .heads
                    .push((unit.id.clone(), PAID_CORRECTION.to_owned()));
            }
        }
        composed.ops.push(Operation::Items(Items {
            record_type: unit.record_type.to_owned(),
            id: unit.id,
            lines,
            movements: unit.movements,
            payment,
            replaces,
        }));
    }

    for movement in loose_movements {
        let batch = movement.batch_id.clone();
        // Only a count correction of an existing batch replaces an earlier write. Handing over and
        // taking from another batch are not counts.
        let corrects = movement.kind == "stock_correction"
            && !created.contains(&("ProductBatch", batch.clone()))
            && extras
                .get(&movement.id)
                .and_then(|extra| extra.purpose.as_deref())
                .is_none_or(|purpose| purpose == "recount");
        let replaces = if corrects {
            composed
                .heads
                .push((batch.clone(), COUNT_CORRECTION.to_owned()));
            Some(replaces(
                connection,
                "ProductBatch",
                &batch,
                COUNT_CORRECTION,
            )?)
        } else {
            None
        };
        touches.add(
            "ProductBatch",
            &batch,
            if corrects { "write" } else { "child" },
        )?;
        composed.ops.push(Operation::Movement(MovementOp {
            id: movement.id,
            batch_id: movement.batch_id,
            change: movement.change,
            kind: movement.kind,
            sale_id: movement.sale_id,
            purchase_id: movement.purchase_id,
            note: movement.note,
            reference: movement.reference,
            created_at: movement.created_at,
            user_id: movement.user_id,
            user_name: movement.user_name,
            before_upgrade: movement.before_upgrade,
            replaces,
        }));
    }

    for ((record, id), payment) in loose_payments {
        // A removed or returned payment is no paid correction.
        let corrects = payment.kind == "correction"
            && !created.contains(&(record, id.clone()))
            && extras
                .get(&payment.id)
                .is_none_or(|extra| extra.purpose.is_none());
        let replaces = if corrects {
            composed
                .heads
                .push((id.clone(), PAID_CORRECTION.to_owned()));
            Some(replaces(connection, record, &id, PAID_CORRECTION)?)
        } else {
            None
        };
        touches.add(record, &id, if corrects { "write" } else { "child" })?;
        composed.ops.push(Operation::Payment(PaymentOp {
            replaces,
            ..payment
        }));
    }

    composed.touches = touches.finish();
    Ok((composed, extras))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startup::migrate;
    use crate::sync::actor::Actor;
    use crate::sync::capture::pending_rows;
    use crate::sync::transaction::LoggedTransaction;

    const AT: &str = "2026-06-10T20:30:00.000+00:00";
    // A logged change takes only UUIDs as new ids.
    const U: &str = "00000000-0000-4000-8000-000000000001";
    const C: &str = "00000000-0000-4000-8000-000000000002";
    const P: &str = "00000000-0000-4000-8000-000000000003";
    const B: &str = "00000000-0000-4000-8000-000000000004";
    const S: &str = "00000000-0000-4000-8000-000000000005";
    const M: &str = "00000000-0000-4000-8000-000000000006";
    const R: &str = "00000000-0000-4000-8000-000000000007";
    const OTHER: &str = "00000000-0000-4000-8000-000000000008";

    /// A database with a sale of one unit, and the batch it came from.
    fn shop() -> (Connection, Actor) {
        let connection = Connection::open_in_memory().unwrap();
        migrate::ensure_bookkeeping(&connection).unwrap();
        migrate::apply_pending(&connection).unwrap();
        let actor = Actor {
            id: U.to_owned(),
            user_name: "owner".to_owned(),
            is_admin: true,
        };
        let transaction = LoggedTransaction::begin(&connection, &actor).unwrap();
        transaction
            .execute_batch(&format!(
                "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
                     VALUES ('{U}', 'a', '{B}', 'owner', 'x', 'admin', '{AT}', '{AT}');
                 INSERT INTO Customer (id, firstname, lastname, inventoryId, createdAt, updatedAt)
                     VALUES ('{C}', 'a', '{B}', 'default', '{AT}', '{AT}');
                 INSERT INTO Product (id, name, unitPrice, inventoryId, createdAt, updatedAt, isExpirable)
                     VALUES ('{P}', 'rice', 1, 'default', '{AT}', '{AT}', 0);
                 INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES ('{B}', '{P}', 0, '{AT}');
                 INSERT INTO Sale (id, userId, customerId, inventoryId, date, payDueDate, discount,
                         paidAmount, createdAt, updatedAt)
                     VALUES ('{S}', '{U}', '{C}', 'default', '{AT}', '{AT}', 0, 0, '{AT}', '{AT}');"
            ))
            .unwrap();
        transaction.commit().unwrap();
        (connection, actor)
    }

    #[test]
    fn a_resolution_carries_purposes_and_an_ordinary_save_refuses_them() {
        let (connection, actor) = shop();
        let transaction = LoggedTransaction::begin(&connection, &actor).unwrap();
        transaction
            .execute_batch(&format!(
                "INSERT INTO StockMovement (id, batchId, change, type, createdAt, beforeUpgrade,
                         conflictId, purpose)
                     VALUES ('{M}', '{B}', 2, 'stock_correction', '{AT}', 0, 'k', 'handed_over');
                 INSERT INTO Payment (id, saleId, amountCents, kind, createdAt, conflictId, purpose,
                         removesId)
                     VALUES ('{R}', '{S}', -1, 'correction', '{AT}', 'k', 'removed', '{OTHER}');"
            ))
            .unwrap();
        let change: i64 = transaction
            .query_row("SELECT changeId FROM PendingOp LIMIT 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        let rows = pending_rows(&transaction, change).unwrap();

        assert!(compose(&transaction, &rows).is_err());
        assert!(compose_resolution(&transaction, &rows, "another").is_err());
        let (composed, extras) = compose_resolution(&transaction, &rows, "k").unwrap();

        let extra = |purpose: &str, removes: Option<&str>| Extra {
            purpose: Some(purpose.to_owned()),
            removes: removes.map(str::to_owned),
        };
        assert_eq!(
            extras,
            Extras::from([
                (M.to_owned(), extra("handed_over", None)),
                (R.to_owned(), extra("removed", Some(OTHER))),
            ])
        );
        // Neither is a correction that replaces an earlier one.
        assert!(composed.ops.iter().all(|op| match op {
            Operation::Movement(movement) => movement.replaces.is_none(),
            Operation::Payment(payment) => payment.replaces.is_none(),
            _ => false,
        }));
        assert_eq!(composed.ops.len(), 2);
        assert!(composed.heads.is_empty());
    }
}
