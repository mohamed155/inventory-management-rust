//! Computes the business data from the log (spec 011, research R4): [`rebuild_all`] folds every ready
//! change, in agreed order, into an in-memory [`State`], and [`write`] stores what differs from the
//! database.
//!
//! This is the frame for a log without conflicts. Fields take the latest write, the lines of a sale or
//! purchase the latest `items`, and every movement and payment counts, so the paid corrections of one
//! change apply together. Held values and deletes, shortages and uniqueness belong to later tasks.

mod payments;
mod stock;
mod write;

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::Value as Json;

use crate::error::AppError;
use crate::sync::compose::{
    is_derived, BUILTIN_INVENTORY, COUNT_CORRECTION, ITEMS, PAID_CORRECTION,
};
use crate::sync::format::{
    Change, Items, Line, Movement, MovementOp, Operation, PaymentOp, Replaces,
};
use crate::sync::start::{BUILTIN_CURRENCY, BUILTIN_DATE, BUILTIN_NAME, PAID_REMAINDER};

/// The tables whose rows are records, each after the tables its rows are contained in or refer to.
const RECORD_TABLES: [&str; 8] = [
    "User",
    "Inventory",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Purchase",
    "Sale",
];

/// A record by table and id.
type Key = (&'static str, String);

/// The columns of a record that the log holds, so not the derived ones.
#[derive(Debug)]
struct Record {
    key: Key,
    fields: BTreeMap<String, SqlValue>,
}

/// A stock movement, and whether it changes the batch quantity. The history in a `baseline` does not:
/// its effect is in the baseline quantity.
#[derive(Debug)]
struct Moved {
    movement: Movement,
    counted: bool,
}

/// What the log says the database holds. Lists keep the order of creation, which is the order rows are
/// inserted in, because lists and histories break ties on `rowid`.
#[derive(Debug, Default)]
struct State {
    /// The columns a change may write, by table.
    columns: HashMap<&'static str, HashSet<String>>,
    records: Vec<Record>,
    index: HashMap<Key, usize>,
    deleted: HashSet<Key>,
    /// The lines of each sale and purchase, in the order their first `items` came.
    units: Vec<(Key, Vec<Line>)>,
    unit_index: HashMap<Key, usize>,
    movements: Vec<Moved>,
    movement_index: HashMap<String, usize>,
    payments: Vec<PaymentOp>,
    payment_ids: HashSet<String>,
    baselines: BTreeMap<String, i64>,
    remainders: BTreeMap<String, f64>,
    /// `(recordId, field)` to the local device number and `seq` of its newest write.
    heads: BTreeMap<(String, String), (i64, i64)>,
}

/// Replays the whole log and makes the database agree with it, in one transaction. Only what differs is
/// written, so it changes nothing when the database already agrees.
pub fn rebuild_all(connection: &Connection) -> Result<(), AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    let state = State::from_log(&transaction)?;
    write::apply(&transaction, &state)?;
    transaction.commit()?;
    Ok(())
}

fn invalid(what: &str) -> AppError {
    // Ids and values are left out: these texts reach the log.
    AppError::internal(format!("the change log cannot be replayed: {what}"))
}

fn record_table(record_type: &str) -> Result<&'static str, AppError> {
    RECORD_TABLES
        .into_iter()
        .find(|table| *table == record_type)
        .ok_or_else(|| invalid("unknown record type"))
}

/// The table and column of the record that contains a record of `table`.
fn parent_of(table: &str) -> Option<(&'static str, &'static str)> {
    match table {
        "ProductBatch" => Some(("Product", "productId")),
        "Product" | "Customer" | "Provider" | "Sale" | "Purchase" => {
            Some(("Inventory", "inventoryId"))
        }
        _ => None,
    }
}

fn sql_value(value: &Json) -> Result<SqlValue, AppError> {
    match value {
        Json::Null => Ok(SqlValue::Null),
        Json::Number(number) => number
            .as_i64()
            .map(SqlValue::Integer)
            .or_else(|| {
                number
                    .is_f64()
                    .then(|| number.as_f64())
                    .flatten()
                    .map(SqlValue::Real)
            })
            .ok_or_else(|| invalid("a number is out of range")),
        Json::String(text) => Ok(SqlValue::Text(text.clone())),
        _ => Err(invalid("a field value has a wrong type")),
    }
}

impl State {
    fn from_log(connection: &Connection) -> Result<Self, AppError> {
        let mut state = Self::new(connection)?;
        let mut statement = connection.prepare(
            "SELECT c.payload, c.device, c.seq FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE c.status = 'ready' ORDER BY c.clockMs, c.counter, d.deviceId",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let payload: Vec<u8> = row.get(0)?;
            let write = (row.get(1)?, row.get(2)?);
            let change = Change::parse(&payload).map_err(|_| invalid("a change cannot be read"))?;
            let operations = change
                .operations()
                .map_err(|_| invalid("a change body cannot be read"))?;
            for operation in operations {
                state.apply(operation, write)?;
            }
        }
        Ok(state)
    }

    /// A state holding only the built-in inventory, which every device has (research R10).
    fn new(connection: &Connection) -> Result<Self, AppError> {
        let mut state = Self::default();
        let mut statement = connection.prepare("SELECT name FROM pragma_table_info(?1, 'main')")?;
        for table in RECORD_TABLES {
            let columns = statement
                .query_map([table], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter(|column| column != "id" && !is_derived(table, column))
                .collect();
            state.columns.insert(table, columns);
        }
        let builtin = [
            ("name", BUILTIN_NAME),
            ("createdAt", BUILTIN_DATE),
            ("updatedAt", BUILTIN_DATE),
            ("currency", BUILTIN_CURRENCY),
        ]
        .into_iter()
        .map(|(column, value)| (column.to_owned(), SqlValue::Text(value.to_owned())))
        .collect();
        state.insert(("Inventory", BUILTIN_INVENTORY.to_owned()), builtin)?;
        Ok(state)
    }

    fn insert(&mut self, key: Key, fields: BTreeMap<String, SqlValue>) -> Result<(), AppError> {
        if self.index.contains_key(&key) {
            return Err(invalid("a record is created twice"));
        }
        self.index.insert(key.clone(), self.records.len());
        self.records.push(Record { key, fields });
        Ok(())
    }

    fn record(&self, table: &'static str, id: &str) -> Option<&Record> {
        self.index
            .get(&(table, id.to_owned()))
            .and_then(|&position| self.records.get(position))
    }

    fn require(&self, table: &'static str, id: &str) -> Result<(), AppError> {
        self.record(table, id)
            .map(|_| ())
            .ok_or_else(|| invalid("an operation names an unknown record"))
    }

    /// Whether the record is deleted, itself or with a record that contains it.
    fn is_removed(&self, table: &'static str, id: &str) -> bool {
        if self.deleted.contains(&(table, id.to_owned())) {
            return true;
        }
        let Some((parent, column)) = parent_of(table) else {
            return false;
        };
        match self
            .record(table, id)
            .and_then(|record| record.fields.get(column))
        {
            Some(SqlValue::Text(parent_id)) => self.is_removed(parent, parent_id),
            _ => false,
        }
    }

    fn head(&mut self, record_id: &str, field: &str, write: (i64, i64)) {
        self.heads
            .insert((record_id.to_owned(), field.to_owned()), write);
    }

    fn fields(
        &self,
        table: &'static str,
        fields: impl IntoIterator<Item = (String, Json)>,
    ) -> Result<BTreeMap<String, SqlValue>, AppError> {
        fields
            .into_iter()
            .map(|(column, value)| {
                if !self
                    .columns
                    .get(table)
                    .is_some_and(|columns| columns.contains(&column))
                {
                    return Err(invalid("unknown field"));
                }
                Ok((column, sql_value(&value)?))
            })
            .collect()
    }

    fn movement(&mut self, movement: Movement, counted: bool) -> Result<(), AppError> {
        self.require("ProductBatch", &movement.batch_id)?;
        if !self.movement_index.contains_key(&movement.id) {
            self.movement_index
                .insert(movement.id.clone(), self.movements.len());
            self.movements.push(Moved { movement, counted });
        }
        Ok(())
    }

    fn payment(&mut self, mut payment: PaymentOp, write: (i64, i64)) -> Result<(), AppError> {
        let (table, id) = match (&payment.sale_id, &payment.purchase_id) {
            (Some(id), None) => ("Sale", id.clone()),
            (None, Some(id)) => ("Purchase", id.clone()),
            _ => return Err(invalid("a payment needs one sale or purchase")),
        };
        self.require(table, &id)?;
        if payment.replaces.take().is_some() {
            self.head(&id, PAID_CORRECTION, write);
        }
        if self.payment_ids.insert(payment.id.clone()) {
            self.payments.push(payment);
        }
        Ok(())
    }

    fn items(&mut self, items: Items, write: (i64, i64)) -> Result<(), AppError> {
        let table = match items.record_type.as_str() {
            "Sale" => "Sale",
            "Purchase" => "Purchase",
            _ => return Err(invalid("items of a record that has none")),
        };
        self.require(table, &items.id)?;
        if items.replaces != Replaces::Writes(Vec::new()) {
            self.head(&items.id, ITEMS, write);
        }
        for movement in items.movements {
            self.movement(movement, true)?;
        }
        if let Some(payment) = items.payment {
            self.payment(payment, write)?;
        }
        let key = (table, items.id);
        match self.unit_index.get(&key) {
            Some(&position) => self.units[position].1 = items.lines,
            None => {
                self.unit_index.insert(key.clone(), self.units.len());
                self.units.push((key, items.lines));
            }
        }
        Ok(())
    }

    fn apply(&mut self, operation: Operation, write: (i64, i64)) -> Result<(), AppError> {
        match operation {
            Operation::Create {
                record_type,
                id,
                mut fields,
            } => {
                let table = record_table(&record_type)?;
                if matches!(table, "Sale" | "Purchase") {
                    if let Some(remainder) = fields.remove(PAID_REMAINDER) {
                        let remainder = remainder
                            .as_f64()
                            .ok_or_else(|| invalid("a paid remainder is not a number"))?;
                        self.remainders.insert(id.clone(), remainder);
                    }
                }
                let fields = self.fields(table, fields)?;
                self.insert((table, id), fields)?;
            }
            Operation::Set {
                record_type,
                id,
                fields,
            } => {
                let table = record_table(&record_type)?;
                let values = self.fields(
                    table,
                    fields
                        .iter()
                        .map(|(column, change)| (column.clone(), change.value.clone())),
                )?;
                for column in fields.keys() {
                    self.head(&id, column, write);
                }
                let position = *self
                    .index
                    .get(&(table, id))
                    .ok_or_else(|| invalid("an operation names an unknown record"))?;
                self.records[position].fields.extend(values);
            }
            Operation::Items(items) => self.items(items, write)?,
            Operation::Movement(MovementOp {
                id,
                batch_id,
                change,
                kind,
                sale_id,
                purchase_id,
                note,
                reference,
                created_at,
                user_id,
                user_name,
                before_upgrade,
                replaces,
            }) => {
                if replaces.is_some() {
                    self.head(&batch_id, COUNT_CORRECTION, write);
                }
                let movement = Movement {
                    id,
                    batch_id,
                    change,
                    kind,
                    sale_id,
                    purchase_id,
                    note,
                    reference,
                    created_at,
                    user_id,
                    user_name,
                    before_upgrade,
                };
                self.movement(movement, true)?;
            }
            Operation::Payment(payment) => self.payment(payment, write)?,
            Operation::Delete(delete) => {
                let table = record_table(&delete.record_type)?;
                self.require(table, &delete.id)?;
                for movement in delete.movements {
                    self.movement(movement, true)?;
                }
                self.deleted.insert((table, delete.id));
            }
            Operation::Baseline(baseline) => {
                for movement in baseline.movements {
                    self.movement(movement, false)?;
                }
                self.require("ProductBatch", &baseline.batch_id)?;
                // Set, not added: a long history repeats the whole quantity in several changes.
                self.baselines.insert(baseline.batch_id, baseline.quantity);
            }
            Operation::Resolve(_) => return Err(invalid("resolutions are not replayed yet")),
        }
        Ok(())
    }
}
