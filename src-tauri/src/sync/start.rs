//! The starting changes of an upgraded database (spec 011, research R10): the Rust step of the change-log
//! migration. It describes the data that already exists as `start` changes, so another device can rebuild
//! it, and changes no business row.
//!
//! It runs inside the migration runner's transaction, so it never begins, commits or rolls back. Its error
//! texts reach the startup log and must never contain row data.

use std::collections::{BTreeMap, HashSet};

use chrono::{TimeZone, Utc};
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::error::AppError;
use crate::startup::report;
use crate::sync::capture::{current_row, Row};
use crate::sync::clock::{next_clock, Clock, SystemClock, TimeSource};
use crate::sync::compose::{
    is_derived, lines, movement, payment, to_json, Touches, BUILTIN_INVENTORY,
};
use crate::sync::diagnostics;
use crate::sync::format::{
    body_value, Baseline, Change, Delete, Envelope, FieldChange, Items, Movement, Operation,
    Replaces, Touch,
};
use crate::time;

/// The version of the change body this step writes (contracts/change-format.md).
const BODY_VERSION: u32 = 1;

/// The most movements in one starting change (research R10).
const MAX_MOVEMENTS_PER_CHANGE: usize = 1_000;

/// Where a starting change is closed, well below the 4 MiB limit of one change (research R13). Small
/// changes also keep the search for a record's creating change short.
const TARGET_CHANGE_BYTES: usize = 256 * 1024;

/// The built-in inventory that every new install has, the same on every device (research R10).
pub(super) const BUILTIN_NAME: &str = "المخزن الرئيسي";
pub(super) const BUILTIN_DATE: &str = "2026-01-01T00:00:00.000+00:00";
pub(super) const BUILTIN_CURRENCY: &str = "EGP";

/// The field of a sale's or purchase's `create` that carries `PaidRemainder.amount`.
pub(super) const PAID_REMAINDER: &str = "paidRemainder";

/// Operations that stay in one change, with what they touch.
struct Chunk<'a> {
    ops: Vec<Operation>,
    touches: Touches<'a>,
    movements: usize,
    /// `(recordId, field)` pairs for `FieldHead`.
    heads: Vec<(String, String)>,
}

impl<'a> Chunk<'a> {
    fn new(connection: &'a Connection) -> Self {
        Self {
            ops: Vec::new(),
            touches: Touches::of_existing(connection),
            movements: 0,
            heads: Vec::new(),
        }
    }
}

/// Collects chunks into changes and writes each change to the log.
struct Writer<'a> {
    connection: &'a Connection,
    local_id: i64,
    device_id: String,
    seq: u64,
    clock: Option<Clock>,
    /// The `(table, id)` of the rows that no receiver could hold (see [`left_out`]).
    left_out: HashSet<(&'static str, String)>,
    pending: Chunk<'a>,
    bytes: usize,
}

impl<'a> Writer<'a> {
    /// Creates this device. It writes the rows that `identity::ensure_this_device` writes: that function
    /// takes a `Transaction`, and a migration step only has the runner's connection.
    fn new(connection: &'a Connection) -> Result<Self, AppError> {
        let device_id = uuid::Uuid::new_v4().to_string();
        connection.execute("INSERT INTO Device (deviceId) VALUES (?1)", [&device_id])?;
        let local_id = connection.last_insert_rowid();
        Ok(Self {
            connection,
            local_id,
            device_id,
            seq: 0,
            clock: None,
            left_out: HashSet::new(),
            pending: Chunk::new(connection),
            bytes: 0,
        })
    }

    fn add(&mut self, chunk: Chunk<'a>) -> Result<(), AppError> {
        let bytes = serde_json::to_vec(&chunk.ops)
            .map_err(|error| AppError::internal(error.to_string()))?
            .len();
        let full = self.pending.movements + chunk.movements > MAX_MOVEMENTS_PER_CHANGE
            || self.bytes + bytes > TARGET_CHANGE_BYTES;
        if full {
            self.flush()?;
        }
        self.pending.ops.extend(chunk.ops);
        self.pending.touches.merge(chunk.touches);
        self.pending.movements += chunk.movements;
        self.pending.heads.extend(chunk.heads);
        self.bytes += bytes;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), AppError> {
        if self.pending.ops.is_empty() {
            return Ok(());
        }
        let chunk = std::mem::replace(&mut self.pending, Chunk::new(self.connection));
        self.bytes = 0;
        self.seq += 1;
        let now_ms = SystemClock.now_ms();
        let clock = next_clock(now_ms, self.clock);
        if !clock.in_range() {
            return Err(AppError::internal("the change clock is out of range"));
        }
        self.clock = Some(clock);
        let at = Utc
            .timestamp_millis_opt(now_ms)
            .single()
            .map(time::now_db)
            .ok_or_else(|| AppError::internal("the device time is out of range"))?;
        let touches: Vec<Touch> = chunk.touches.finish();
        let change = Change::from_envelope(Envelope {
            v: BODY_VERSION,
            app: env!("CARGO_PKG_VERSION").to_owned(),
            device: self.device_id.clone(),
            seq: self.seq,
            clock,
            at: at.clone(),
            user: None,
            seen: BTreeMap::new(),
            unapplied: Vec::new(),
            touches: touches.clone(),
            start: true,
            proof: None,
            body: body_value(chunk.ops).map_err(|error| AppError::internal(error.to_string()))?,
            extra: BTreeMap::new(),
        })
        .map_err(|error| AppError::internal(error.to_string()))?;

        let seq = i64::try_from(self.seq).map_err(|_| AppError::internal("seq is too large"))?;
        self.connection.execute(
            "INSERT INTO \"Change\" (device, seq, clockMs, counter, formatVersion, appVersion, userId, userName, recordedAt, resolves, payload, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, ?7, ?8, ?9, 'ready')",
            params![
                self.local_id,
                seq,
                clock.ms,
                clock.counter,
                BODY_VERSION,
                env!("CARGO_PKG_VERSION"),
                at,
                change.mentions_resolve(),
                change
                    .to_stored()
                    .map_err(|error| AppError::internal(error.to_string()))?,
            ],
        )?;
        for touch in &touches {
            self.connection.execute(
                "INSERT INTO ChangeTouch (recordType, recordId, device, seq, role) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![touch.0, touch.1, self.local_id, seq, touch.2],
            )?;
        }
        for (record_id, field) in &chunk.heads {
            self.connection.execute(
                "INSERT INTO FieldHead (recordId, field, device, seq) VALUES (?1, ?2, ?3, ?4)",
                params![record_id, field, self.local_id, seq],
            )?;
        }
        Ok(())
    }

    /// Writes the last change, this device's counter and the dataset ID.
    fn finish(mut self) -> Result<(), AppError> {
        self.flush()?;
        let seq = i64::try_from(self.seq).map_err(|_| AppError::internal("seq is too large"))?;
        self.connection.execute(
            "INSERT INTO DeviceSelf (id, device, lastSeq) VALUES (1, ?1, ?2)",
            params![self.local_id, seq],
        )?;
        self.connection.execute(
            "INSERT INTO SyncDataset (id, datasetId) VALUES (1, ?1)",
            [uuid::Uuid::new_v4().to_string()],
        )?;
        self.connection
            .execute("UPDATE SyncState SET currencyPending = 1 WHERE id = 1", [])?;
        Ok(())
    }
}

/// Writes the starting changes of an upgraded database, or fixes the built-in inventory of a new install.
pub(crate) fn write_starting_changes(connection: &Connection) -> Result<(), AppError> {
    if is_new_install(connection)? {
        return set_builtin_values(connection);
    }
    let mut writer = Writer::new(connection)?;
    writer.left_out = orphans(connection)?;
    report_orphans(connection, &writer.left_out)?;
    records(&mut writer, "User")?;
    inventories(&mut writer)?;
    records(&mut writer, "Product")?;
    batches(&mut writer)?;
    records(&mut writer, "Customer")?;
    records(&mut writer, "Provider")?;
    transactions(&mut writer, "Purchase")?;
    transactions(&mut writer, "Sale")?;
    writer.finish()
}

/// The records of an old database that refer to a record that is not there, or to another such record,
/// so no other device could hold them. They stay in this database as they are and get no starting
/// change (FR-061). Each query may rely on the ones before it.
fn orphans(connection: &Connection) -> Result<HashSet<(&'static str, String)>, AppError> {
    let mut found: HashSet<(&'static str, String)> = HashSet::new();
    for table in ["Customer", "Provider", "Product"] {
        let sql = format!(
            "SELECT id FROM \"{table}\" WHERE inventoryId NOT IN (SELECT id FROM Inventory)"
        );
        found.extend(ids(connection, &sql)?.into_iter().map(|id| (table, id)));
    }
    let batches = connection
        .prepare("SELECT b.id, p.id FROM ProductBatch b LEFT JOIN Product p ON p.id = b.productId")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (batch, product) in batches {
        if product.is_none_or(|product| found.contains(&("Product", product))) {
            found.insert(("ProductBatch", batch));
        }
    }
    for (table, contact, column) in [
        ("Sale", "Customer", "customerId"),
        ("Purchase", "Provider", "providerId"),
    ] {
        let sql = format!(
            "SELECT id FROM \"{table}\" t WHERE t.inventoryId NOT IN (SELECT id FROM Inventory)
             OR t.userId NOT IN (SELECT id FROM User)
             OR t.{column} NOT IN (SELECT id FROM \"{contact}\")"
        );
        found.extend(ids(connection, &sql)?.into_iter().map(|id| (table, id)));
        let referred = connection
            .prepare(&format!("SELECT id, {column} FROM \"{table}\""))?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, contact_id) in referred {
            if found.contains(&(contact, contact_id)) {
                found.insert((table, id));
            }
        }
        for id in all_ids(connection, table)? {
            let broken = lines(connection, table, &id)?.into_iter().any(|line| {
                [
                    ("Product", line.product_id),
                    ("ProductBatch", line.batch_id),
                ]
                .into_iter()
                .any(|(kind, record)| {
                    found.contains(&(kind, record.clone()))
                        || current_row(connection, kind, &record).is_ok_and(|row| row.is_none())
                })
            });
            if broken {
                found.insert((table, id));
            }
        }
    }
    Ok(found)
}

/// Reports the rows that are left out, as counts by table: the orphans, and the lines, movements and
/// payments whose own record is not there.
fn report_orphans(
    connection: &Connection,
    orphans: &HashSet<(&'static str, String)>,
) -> Result<(), AppError> {
    let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
    for (table, _) in orphans {
        *counts.entry(table).or_default() += 1;
    }
    for (table, condition) in [
        ("SaleItem", "saleId NOT IN (SELECT id FROM Sale)"),
        (
            "PurchaseItem",
            "purchaseId NOT IN (SELECT id FROM Purchase)",
        ),
        (
            "StockMovement",
            "batchId NOT IN (SELECT id FROM ProductBatch)",
        ),
        (
            "Payment",
            "saleId IS NOT NULL AND saleId NOT IN (SELECT id FROM Sale)
             OR purchaseId IS NOT NULL AND purchaseId NOT IN (SELECT id FROM Purchase)",
        ),
    ] {
        let count: i64 = connection.query_row(
            &format!("SELECT COUNT(*) FROM \"{table}\" WHERE {condition}"),
            [],
            |row| row.get(0),
        )?;
        if count > 0 {
            counts.insert(table, count);
        }
    }
    for (table, count) in counts {
        diagnostics::note_orphans(connection, table, count)?;
        report::log_info("sync", &format!("orphan rows left out: {table} {count}"));
    }
    Ok(())
}

/// Whether the log does not hold this record, so it is this database's alone: a record that the upgrade
/// left out. Every other record of these tables has a change that wrote it. An inventory is never left
/// out.
pub(super) fn left_out(connection: &Connection, table: &str, id: &str) -> Result<bool, AppError> {
    if !matches!(
        table,
        "Customer" | "Provider" | "Product" | "ProductBatch" | "Sale" | "Purchase"
    ) {
        return Ok(false);
    }
    let logged: bool = connection
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM ChangeTouch
             WHERE recordType = ?1 AND recordId = ?2 AND role = 'write')",
        )?
        .query_row([table, id], |row| row.get(0))?;
    Ok(!logged)
}

/// Whether the database holds nothing but the untouched built-in inventory.
fn is_new_install(connection: &Connection) -> Result<bool, AppError> {
    let new = connection.query_row(
        "SELECT NOT EXISTS (SELECT 1 FROM User) AND NOT EXISTS (SELECT 1 FROM Customer)
            AND NOT EXISTS (SELECT 1 FROM Provider) AND NOT EXISTS (SELECT 1 FROM Product)
            AND NOT EXISTS (SELECT 1 FROM ProductBatch) AND NOT EXISTS (SELECT 1 FROM Purchase)
            AND NOT EXISTS (SELECT 1 FROM PurchaseItem) AND NOT EXISTS (SELECT 1 FROM Sale)
            AND NOT EXISTS (SELECT 1 FROM SaleItem) AND NOT EXISTS (SELECT 1 FROM StockMovement)
            AND NOT EXISTS (SELECT 1 FROM Payment)
            AND (SELECT COUNT(*) FROM Inventory) = 1
            AND EXISTS (SELECT 1 FROM Inventory WHERE id = ?1 AND name = ?2 AND createdAt = updatedAt)",
        params![BUILTIN_INVENTORY, BUILTIN_NAME],
        |row| row.get(0),
    )?;
    Ok(new)
}

/// Gives the built-in inventory its fixed values, so two new installs are identical. Mode `apply`
/// because this write belongs to no change.
fn set_builtin_values(connection: &Connection) -> Result<(), AppError> {
    connection.execute("UPDATE SyncState SET mode = 'apply' WHERE id = 1", [])?;
    connection.execute(
        "UPDATE Inventory SET createdAt = ?1, updatedAt = ?1, currency = ?2 WHERE id = ?3",
        params![BUILTIN_DATE, BUILTIN_CURRENCY, BUILTIN_INVENTORY],
    )?;
    connection.execute("UPDATE SyncState SET mode = 'none' WHERE id = 1", [])?;
    Ok(())
}

fn ids(connection: &Connection, sql: &str) -> Result<Vec<String>, AppError> {
    let ids = connection
        .prepare(sql)?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}

fn all_ids(connection: &Connection, table: &str) -> Result<Vec<String>, AppError> {
    ids(
        connection,
        &format!("SELECT id FROM \"{table}\" ORDER BY rowid"),
    )
}

fn row_of(connection: &Connection, table: &str, id: &str) -> Result<Row, AppError> {
    current_row(connection, table, id)?
        .ok_or_else(|| AppError::internal(format!("a {table} row disappeared during the upgrade")))
}

fn fields_of(table: &str, row: &Row) -> Result<BTreeMap<String, Json>, AppError> {
    row.iter()
        .filter(|(column, _)| column.as_str() != "id" && !is_derived(table, column))
        .map(|(column, value)| Ok((column.clone(), to_json(value)?)))
        .collect()
}

fn create(record_type: &str, id: &str, fields: BTreeMap<String, Json>) -> Operation {
    Operation::Create {
        record_type: record_type.to_owned(),
        id: id.to_owned(),
        fields,
    }
}

/// One `create` per row of a table whose records hold no movements or lines.
fn records(writer: &mut Writer<'_>, table: &'static str) -> Result<(), AppError> {
    let connection = writer.connection;
    for id in all_ids(connection, table)? {
        if writer.left_out.contains(&(table, id.clone())) {
            continue;
        }
        let row = row_of(connection, table, &id)?;
        let mut chunk = Chunk::new(connection);
        chunk.touches.add(table, &id, "write")?;
        chunk.ops.push(create(table, &id, fields_of(table, &row)?));
        writer.add(chunk)?;
    }
    Ok(())
}

/// The inventories. Every device already has the built-in one, so it is `set` where it differs, or
/// deleted when the shop had deleted it.
fn inventories(writer: &mut Writer<'_>) -> Result<(), AppError> {
    let connection = writer.connection;
    let mut has_builtin = false;
    for id in all_ids(connection, "Inventory")? {
        let row = row_of(connection, "Inventory", &id)?;
        let mut chunk = Chunk::new(connection);
        if id == BUILTIN_INVENTORY {
            has_builtin = true;
            let fields = changes_from_builtin(&row)?;
            if fields.is_empty() {
                continue;
            }
            chunk.heads = fields
                .keys()
                .map(|field| (id.clone(), field.clone()))
                .collect();
            chunk.touches.add("Inventory", &id, "write")?;
            chunk.ops.push(Operation::Set {
                record_type: "Inventory".to_owned(),
                id,
                fields,
            });
        } else {
            chunk.touches.add("Inventory", &id, "write")?;
            chunk
                .ops
                .push(create("Inventory", &id, fields_of("Inventory", &row)?));
        }
        writer.add(chunk)?;
    }
    if !has_builtin {
        let mut chunk = Chunk::new(connection);
        chunk.touches.add("Inventory", BUILTIN_INVENTORY, "write")?;
        chunk.ops.push(Operation::Delete(Delete {
            record_type: "Inventory".to_owned(),
            id: BUILTIN_INVENTORY.to_owned(),
            movements: Vec::new(),
        }));
        writer.add(chunk)?;
    }
    Ok(())
}

/// The fields of the upgraded `default` inventory that differ from the built-in record.
fn changes_from_builtin(row: &Row) -> Result<BTreeMap<String, FieldChange>, AppError> {
    let builtin = [
        ("name", BUILTIN_NAME),
        ("createdAt", BUILTIN_DATE),
        ("updatedAt", BUILTIN_DATE),
        ("currency", BUILTIN_CURRENCY),
    ];
    let mut changed = BTreeMap::new();
    for (column, value) in fields_of("Inventory", row)? {
        let same = builtin
            .iter()
            .any(|(name, fixed)| *name == column && value.as_str() == Some(*fixed));
        if !same {
            changed.insert(
                column,
                FieldChange {
                    value,
                    replaces: Replaces::Builtin,
                },
            );
        }
    }
    Ok(changed)
}

/// The batches, each with its starting stock and movement history, split so that no change holds more
/// than [`MAX_MOVEMENTS_PER_CHANGE`]. Every part of a split batch repeats the whole starting quantity.
fn batches(writer: &mut Writer<'_>) -> Result<(), AppError> {
    let connection = writer.connection;
    let mut history = connection
        .prepare("SELECT id FROM StockMovement WHERE batchId = ?1 ORDER BY createdAt, rowid")?;
    for id in all_ids(connection, "ProductBatch")? {
        if writer.left_out.contains(&("ProductBatch", id.clone())) {
            continue;
        }
        let row = row_of(connection, "ProductBatch", &id)?;
        let Some(Value::Integer(quantity)) = row.get("quantity") else {
            return Err(AppError::internal("a batch quantity is not a number"));
        };
        let quantity = *quantity;
        connection.execute(
            "INSERT INTO BatchBaseline (batchId, quantity) VALUES (?1, ?2)",
            params![id, quantity],
        )?;
        let movements = history
            .query_map([&id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .iter()
            .map(|movement_id| movement(&row_of(connection, "StockMovement", movement_id)?))
            .collect::<Result<Vec<Movement>, AppError>>()?;

        let mut parts: Vec<&[Movement]> = movements.chunks(MAX_MOVEMENTS_PER_CHANGE).collect();
        if parts.is_empty() {
            parts.push(&[]);
        }
        for (index, part) in parts.into_iter().enumerate() {
            let mut chunk = Chunk::new(connection);
            // A `baseline` adds to its batch, as a movement does; the `create` writes it.
            chunk.touches.add("ProductBatch", &id, "child")?;
            if index == 0 {
                chunk.touches.add("ProductBatch", &id, "write")?;
                chunk.ops.push(create(
                    "ProductBatch",
                    &id,
                    fields_of("ProductBatch", &row)?,
                ));
            }
            chunk.movements = part.len();
            chunk.ops.push(Operation::Baseline(Baseline {
                batch_id: id.clone(),
                quantity,
                movements: part.to_vec(),
            }));
            writer.add(chunk)?;
        }
    }
    Ok(())
}

/// The sales or purchases: the record, its lines, and its payments. Their movements are already in the
/// batches' history, so `items` holds none.
fn transactions(writer: &mut Writer<'_>, record_type: &'static str) -> Result<(), AppError> {
    let connection = writer.connection;
    let column = if record_type == "Sale" {
        "saleId"
    } else {
        "purchaseId"
    };
    let mut paid = connection.prepare(&format!(
        "SELECT id FROM Payment WHERE {column} = ?1 ORDER BY createdAt, rowid"
    ))?;
    for id in all_ids(connection, record_type)? {
        if writer.left_out.contains(&(record_type, id.clone())) {
            continue;
        }
        let row = row_of(connection, record_type, &id)?;
        let mut fields = fields_of(record_type, &row)?;
        let remainder: Option<f64> = connection
            .query_row(
                "SELECT amount FROM PaidRemainder WHERE recordId = ?1",
                [&id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(remainder) = remainder {
            fields.insert(PAID_REMAINDER.to_owned(), to_json(&Value::Real(remainder))?);
        }

        let mut chunk = Chunk::new(connection);
        chunk.touches.add(record_type, &id, "write")?;
        chunk.touches.refer_fields(row.iter());
        let lines = lines(connection, record_type, &id)?;
        for line in &lines {
            chunk.touches.refer("Product", &line.product_id);
            chunk.touches.refer("ProductBatch", &line.batch_id);
        }
        chunk.ops.push(create(record_type, &id, fields));
        chunk.ops.push(Operation::Items(Items {
            record_type: record_type.to_owned(),
            id: id.clone(),
            lines,
            movements: Vec::new(),
            payment: None,
            replaces: Replaces::Writes(Vec::new()),
        }));
        let payments = paid
            .query_map([&id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // A payment adds to its record, as compose lists it.
        if !payments.is_empty() {
            chunk.touches.add(record_type, &id, "child")?;
        }
        for payment_id in payments {
            let payment = payment(&row_of(connection, "Payment", &payment_id)?)?;
            chunk.ops.push(Operation::Payment(payment));
        }
        writer.add(chunk)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use crate::startup::migrate;
    use crate::sync::actor::Actor;
    use crate::sync::transaction::LoggedTransaction;

    const CHANGE_LOG: &str = "20261222000000_change_log";

    /// A database upgraded to the change log, holding one more inventory and `seed`.
    fn upgraded(seed: &str) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        migrate::ensure_bookkeeping(&connection).unwrap();
        for (name, sql) in migrate::MIGRATIONS {
            if *name == CHANGE_LOG {
                connection
                    .execute_batch(&format!(
                        "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES
                            ('other', 'Other', '2026-02-01T00:00:00.000+00:00', '2026-02-01T00:00:00.000+00:00');
                         {seed}"
                    ))
                    .unwrap();
            }
            migrate::apply_migration(&connection, name, sql).unwrap();
        }
        connection
    }

    /// What a `set` of `column` on the built-in inventory replaces after the upgrade.
    fn replaced_by_edit(connection: &Connection, column: &str) -> Json {
        let actor = Actor {
            id: "admin".to_owned(),
            user_name: "admin".to_owned(),
            is_admin: true,
        };
        let logged = LoggedTransaction::begin(connection, &actor).unwrap();
        logged
            .execute(
                &format!("UPDATE Inventory SET \"{column}\" = ?1 WHERE id = 'default'"),
                [if column == "currency" {
                    "USD"
                } else {
                    "2026-03-01T00:00:00.000+00:00"
                }],
            )
            .unwrap();
        logged.commit().unwrap();
        let payload: Vec<u8> = connection
            .query_row(
                "SELECT payload FROM \"Change\" ORDER BY clockMs DESC, counter DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let change = Change::from_stored(&payload).unwrap();
        change.envelope.body["ops"][0]["fields"][column]["replaces"].clone()
    }

    fn start_write(connection: &Connection) -> Json {
        let (device, seq): (String, i64) = connection
            .query_row(
                "SELECT d.deviceId, h.seq FROM FieldHead h JOIN Device d ON d.localId = h.device
                 WHERE h.recordId = 'default' AND h.field = 'updatedAt'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        serde_json::json!([device, seq])
    }

    #[test]
    fn an_unchanged_field_of_the_default_inventory_replaces_the_builtin_one() {
        let connection = upgraded("");
        assert_eq!(replaced_by_edit(&connection, "name"), "builtin");
    }

    #[test]
    fn a_renamed_default_inventory_is_replaced_from_its_starting_change() {
        let connection = upgraded("UPDATE Inventory SET name = 'Shop' WHERE id = 'default';");
        let start = start_write(&connection);
        assert_eq!(replaced_by_edit(&connection, "name"), start);
    }

    #[test]
    fn the_dates_and_currency_of_an_upgraded_default_inventory_replace_its_starting_change() {
        for column in ["updatedAt", "currency"] {
            let connection = upgraded("");
            let start = start_write(&connection);
            assert_eq!(replaced_by_edit(&connection, column), start, "{column}");
        }
    }

    #[test]
    fn the_counter_continues_after_the_starting_changes() {
        let connection = upgraded("");
        replaced_by_edit(&connection, "name");
        let (changes, highest, last): (i64, i64, i64) = connection
            .query_row(
                "SELECT COUNT(*), MAX(seq), (SELECT lastSeq FROM DeviceSelf) FROM \"Change\"",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((changes, highest, last), (2, 2, 2));
    }

    #[test]
    fn a_write_to_a_record_with_no_creating_change_is_an_internal_error() {
        let connection = upgraded("");
        // Written in mode `apply`, so no change ever created it.
        connection
            .execute_batch(&format!(
                "UPDATE SyncState SET mode = 'apply';
                 INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('unlogged', 'U', '{BUILTIN_DATE}', '{BUILTIN_DATE}');
                 UPDATE SyncState SET mode = 'none';"
            ))
            .unwrap();
        let actor = Actor {
            id: "admin".to_owned(),
            user_name: "admin".to_owned(),
            is_admin: true,
        };
        let logged = LoggedTransaction::begin(&connection, &actor).unwrap();
        logged
            .execute("UPDATE Inventory SET name = 'V' WHERE id = 'unlogged'", [])
            .unwrap();
        let error = logged.commit().unwrap_err();
        assert_eq!(error.code, ErrorCode::Internal);
        let name: String = connection
            .query_row(
                "SELECT name FROM Inventory WHERE id = 'unlogged'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(name, "U");
    }

    #[test]
    fn a_new_install_gets_the_fixed_built_in_inventory() {
        let connection = Connection::open_in_memory().unwrap();
        migrate::ensure_bookkeeping(&connection).unwrap();
        migrate::apply_pending(&connection).unwrap();
        let row: (String, String, String) = connection
            .query_row(
                "SELECT createdAt, updatedAt, currency FROM Inventory WHERE id = 'default'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            row,
            (
                BUILTIN_DATE.to_owned(),
                BUILTIN_DATE.to_owned(),
                BUILTIN_CURRENCY.to_owned()
            )
        );
    }
}
