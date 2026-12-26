//! The history of spec 012 (research R9, FR-050 to FR-053): the decisions that `Decision` lists and the
//! conflicts that closed by themselves. It only reads.
//!
//! A list entry comes from `Decision` or `ConflictNote`. What `Decision` does not hold (names, sides,
//! values, what changed) is read from the changes themselves, only for the entries returned.
//!
//! **Entry IDs**: a decision is `<deviceId>:<seq>`, a note `note:<rowid>`. Wherever an entry ID is
//! taken, a conflict ID names the decision about it that counts, or else its latest note.
//!
//! **`shown`** of a resolution (contracts/resolution-format.md) is read as: `names`, record ID to the
//! title the record had, and `changes`, each `{recordType, recordId, field, before, after}` with values
//! like [`SideValue`] (`{"kind": "text", "value": …}`). It is never checked against data, so what
//! can't be read counts as left out.

use std::collections::{BTreeMap, BTreeSet};

use chrono::DateTime;
use rusqlite::types::Value as SqlValue;
use rusqlite::types::Value;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::Value as Json;

use crate::error::{AppError, ErrorCode};
use crate::handover::preferences::CurrencyCode;
use crate::sync::actor::Actor;
use crate::sync::conflicts::{ConflictPart, ConflictType, CLOSED_AUTOMATICALLY, NEEDS_REVIEW};
use crate::sync::format::{v2, Change, Envelope, Line, Operation, WriteRef};
use crate::sync::replay::permission;
use crate::time;

use super::choices::side_key;
use super::view::{self, DeviceLabels};
use super::{
    CloseReason, ConflictFilter, DeleteCount, DeviceKind, DeviceLabel, EditLine, Figure,
    FigureChange, HistoryDetails, HistoryItem, HistoryPage, HistorySource, LineValue, Maker, Side,
    SideValue,
};

const MAX_PAGE_SIZE: u32 = 100;
/// How deep a decision about a decision is followed.
const MAX_DEPTH: u8 = 8;
const NOTE_PREFIX: &str = "note:";

#[derive(Clone, Copy, Debug)]
enum Source {
    /// The resolution, by the local number of its device.
    Decision {
        device: i64,
        seq: i64,
    },
    Note {
        rowid: i64,
    },
}

/// What is read of every entry, to filter, order and page them.
#[derive(Debug)]
struct Entry {
    source: Source,
    id: String,
    conflict_id: String,
    at_ms: i64,
    /// Orders entries of the same time, as the agreed order does: counter, device ID and number.
    tie: (i64, String, i64),
    conflict_type: Option<String>,
    field: Option<String>,
    record_type: Option<String>,
    record_id: Option<String>,
    inventory_id: Option<String>,
    used: bool,
    round: i64,
}

impl Entry {
    /// Whether the user may see it (FR-014). One that doesn't say what it is about is for admins.
    fn visible_to(&self, is_admin: bool) -> bool {
        match (&self.conflict_type, &self.record_type) {
            (Some(conflict_type), Some(record_type)) => {
                permission::class(conflict_type, record_type, self.field.as_deref(), None)
                    .visible_to(is_admin)
            }
            _ => is_admin,
        }
    }

    fn order(&self) -> (i64, &(i64, String, i64)) {
        (self.at_ms, &self.tie)
    }
}

fn not_found() -> AppError {
    AppError::new(ErrorCode::NotFound)
}

fn unreadable() -> AppError {
    AppError::internal("a stored resolution cannot be read")
}

/// The entries the user may see, newest first.
fn entries(connection: &Connection, actor: &Actor) -> Result<Vec<Entry>, AppError> {
    let mut found = Vec::new();

    let mut statement = connection.prepare(
        "SELECT x.device, x.seq, d.deviceId, x.conflictId, c.clockMs, c.counter, x.type, x.field,
                x.recordType, x.recordId, x.inventoryId, x.state, x.round
         FROM Decision x
         JOIN \"Change\" c ON c.device = x.device AND c.seq = x.seq
         JOIN Device d ON d.localId = x.device
         WHERE x.state IN ('applied', 'held')",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (device, seq): (i64, i64) = (row.get(0)?, row.get(1)?);
        let device_id: String = row.get(2)?;
        found.push(Entry {
            source: Source::Decision { device, seq },
            id: side_key(&device_id, seq),
            conflict_id: row.get(3)?,
            at_ms: row.get(4)?,
            tie: (row.get(5)?, device_id, seq),
            conflict_type: row.get(6)?,
            field: row.get(7)?,
            record_type: row.get(8)?,
            record_id: row.get(9)?,
            inventory_id: row.get(10)?,
            used: row.get::<_, String>(11)? == "applied",
            round: row.get(12)?,
        });
    }

    let mut statement = connection.prepare(
        "SELECT rowid, conflictId, createdAt, type, field, recordType, recordId, inventoryId
         FROM ConflictNote WHERE note = ?1",
    )?;
    let mut rows = statement.query([CLOSED_AUTOMATICALLY])?;
    while let Some(row) = rows.next()? {
        let rowid: i64 = row.get(0)?;
        let at = time::parse_db(&row.get::<_, SqlValue>(2)?)
            .map_err(|_| AppError::internal("the time of a note cannot be read"))?;
        found.push(Entry {
            source: Source::Note { rowid },
            id: format!("{NOTE_PREFIX}{rowid}"),
            conflict_id: row.get(1)?,
            at_ms: at.timestamp_millis(),
            tie: (0, String::new(), rowid),
            conflict_type: row.get(3)?,
            field: row.get(4)?,
            record_type: row.get(5)?,
            record_id: row.get(6)?,
            inventory_id: row.get(7)?,
            used: true,
            round: 0,
        });
    }

    found.retain(|entry| entry.visible_to(actor.is_admin));
    found.sort_by(|a, b| b.order().cmp(&a.order()));
    Ok(found)
}

/// A change of the log with what the history shows of it.
struct Logged {
    device: i64,
    clock: (i64, i64),
    user_name: Option<String>,
    change: Change,
}

impl Logged {
    fn read(connection: &Connection, device: i64, seq: i64) -> Result<Option<Self>, AppError> {
        let row = connection
            .prepare_cached(
                "SELECT clockMs, counter, userName, payload FROM \"Change\"
                 WHERE device = ?1 AND seq = ?2",
            )?
            .query_row(params![device, seq], |row| {
                Ok((
                    (row.get(0)?, row.get(1)?),
                    row.get(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                ))
            })
            .optional()?;
        row.map(|(clock, user_name, payload)| {
            Ok(Self {
                device,
                clock,
                user_name,
                change: Change::from_stored(&payload).map_err(|_| unreadable())?,
            })
        })
        .transpose()
    }

    fn named(connection: &Connection, write: &WriteRef) -> Result<Option<Self>, AppError> {
        let device: Option<i64> = connection
            .prepare_cached("SELECT localId FROM Device WHERE deviceId = ?1")?
            .query_row([&write.0], |row| row.get(0))
            .optional()?;
        match (device, i64::try_from(write.1)) {
            (Some(device), Ok(seq)) => Self::read(connection, device, seq),
            _ => Ok(None),
        }
    }

    /// What the change writes. A side that is itself a decision writes what that decision did, also
    /// through the change it kept (`pick`) or adopted, up to the depth the format allows.
    fn effects(&self, connection: &Connection, depth: u8) -> Result<Vec<Operation>, AppError> {
        let mut operations = Vec::new();
        for operation in self.change.effects().map_err(|_| unreadable())? {
            match operation {
                Operation::Resolve(resolve) => operations.extend(resolve.ops),
                other => operations.push(other),
            }
        }
        if self.change.envelope.v == v2::VERSION && depth < MAX_DEPTH {
            for op in self
                .change
                .envelope
                .resolution()
                .map_err(|_| unreadable())?
                .ops
            {
                if let v2::Op::Pick { write, .. } | v2::Op::Adopt { write } = op {
                    if let Some(chosen) = Self::named(connection, &write)? {
                        operations.extend(chosen.effects(connection, depth + 1)?);
                    }
                }
            }
        }
        Ok(operations)
    }

    fn maker(&self, devices: &DeviceLabels) -> Result<Maker, AppError> {
        Ok(Maker {
            device: devices.of(self.device),
            user_name: self.user_name.clone(),
            at: iso(self.clock.0)?,
        })
    }
}

/// What a resolution holds, of either version.
enum Body {
    V1(Vec<Operation>, Vec<WriteRef>),
    V2(Box<v2::Resolve>),
}

impl Body {
    fn of(logged: &Logged) -> Result<Self, AppError> {
        let envelope = &logged.change.envelope;
        if envelope.v == v2::VERSION {
            return Ok(Self::V2(Box::new(
                envelope.resolution().map_err(|_| unreadable())?,
            )));
        }
        let (mut operations, mut settles) = (Vec::new(), Vec::new());
        for operation in envelope.operations().map_err(|_| unreadable())? {
            if let Operation::Resolve(resolve) = operation {
                operations.extend(resolve.ops);
                settles.extend(resolve.settles);
            }
        }
        Ok(Self::V1(operations, settles))
    }
}

/// The titles of records: those `shown` kept, and otherwise the current ones.
struct Names<'a> {
    connection: &'a Connection,
    shown: BTreeMap<String, Json>,
}

impl Names<'_> {
    fn kept(&self, id: &str) -> Option<String> {
        self.shown.get(id).and_then(Json::as_str).map(str::to_owned)
    }

    /// As `shown` kept it, else as the record is now, else as the log last had it. Empty when none
    /// of them names it.
    fn of(&self, record_type: &str, id: &str) -> Result<String, AppError> {
        if let Some(name) = self.kept(id) {
            return Ok(name);
        }
        if let Some(name) = view::current_name(self.connection, record_type, id)? {
            return Ok(name);
        }
        Ok(logged_name(self.connection, record_type, id)?.unwrap_or_default())
    }

    /// The value of `field`, with the record's name in place of its ID. An ID that nothing names
    /// stays, for the screen to say that it is another record.
    fn value(&self, field: &str, value: SideValue) -> Result<SideValue, AppError> {
        let record_type = match field {
            "customerId" => "Customer",
            "providerId" => "Provider",
            "productId" => "Product",
            "inventoryId" => "Inventory",
            "userId" => "User",
            _ => return Ok(value),
        };
        if let SideValue::Text { value: Some(id) } = &value {
            let name = self.of(record_type, id)?;
            if !name.is_empty() {
                return Ok(text(name));
            }
        }
        Ok(value)
    }
}

/// The newest value the log gave a field of a record, also of one that is deleted now.
fn logged_field(
    connection: &Connection,
    record_type: &str,
    id: &str,
    field: &str,
) -> Result<Option<String>, AppError> {
    let mut statement = connection.prepare_cached(
        "SELECT t.device, t.seq FROM ChangeTouch t
         JOIN \"Change\" c ON c.device = t.device AND c.seq = t.seq
         JOIN Device d ON d.localId = t.device
         WHERE t.recordType = ?1 AND t.recordId = ?2 AND t.role = 'write' AND c.status = 'ready'
         ORDER BY c.clockMs DESC, c.counter DESC, d.deviceId DESC, t.seq DESC",
    )?;
    let mut rows = statement.query([record_type, id])?;
    let record = (record_type.to_owned(), id.to_owned());
    while let Some(row) = rows.next()? {
        let Some(logged) = Logged::read(connection, row.get(0)?, row.get(1)?)? else {
            continue;
        };
        let operations = logged.effects(connection, 0)?;
        let found = written(&operations, &record)
            .into_iter()
            .find(|(name, _)| *name == field);
        if let Some((_, value)) = found {
            return Ok(value.as_str().map(str::to_owned));
        }
    }
    Ok(None)
}

/// [`view::current_name`] of a record that is gone.
pub(crate) fn logged_name(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Option<String>, AppError> {
    let of = |field: &str| logged_field(connection, record_type, id, field);
    // A batch, sale or purchase is named after the record it belongs to.
    let through = |field: &str, other: &str| match of(field)? {
        Some(id) => match view::current_name(connection, other, &id)? {
            Some(name) => Ok(Some(name)),
            None => logged_name(connection, other, &id),
        },
        None => Ok(None),
    };
    match record_type {
        "User" | "Customer" => Ok(of("firstname")?
            .zip(of("lastname")?)
            .map(|(first, last)| format!("{first} {last}"))),
        "Inventory" | "Provider" | "Product" => of("name"),
        "ProductBatch" => through("productId", "Product"),
        "Sale" => through("customerId", "Customer"),
        "Purchase" => through("providerId", "Provider"),
        _ => Ok(None),
    }
}

/// The currency of an inventory, as it is now or was when the inventory was deleted.
pub(crate) fn currency(
    connection: &Connection,
    inventory_id: Option<&str>,
) -> Result<Option<CurrencyCode>, AppError> {
    let Some(id) = inventory_id else {
        return Ok(None);
    };
    let current: Option<Option<String>> = connection
        .prepare_cached("SELECT currency FROM Inventory WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?;
    let code = match current {
        Some(code) => code,
        None => logged_field(connection, "Inventory", id, "currency")?,
    };
    Ok(code.as_deref().and_then(CurrencyCode::from_code))
}

/// The record a side or a conflict is about.
type Record = (String, String);

/// A side of the conflict as the deciding device saw it.
struct Seen {
    write: WriteRef,
    applied: bool,
    record: Option<Record>,
}

fn sides_of(body: &Body, record_type: Option<&str>, record_id: Option<&str>) -> Vec<Seen> {
    let mut sides: Vec<Seen> = Vec::new();
    match body {
        Body::V2(resolve) => {
            let parts = resolve.sides.parts.iter().map(|part| {
                let record = (part.3.clone(), part.4.clone());
                (WriteRef(part.0.clone(), part.1), part.2.as_str(), record)
            });
            return seen_sides(parts, record_type);
        }
        // Version 1 does not say which side applied.
        Body::V1(operations, settles) => {
            let written = operations.iter().find_map(|operation| match operation {
                Operation::Set {
                    record_type, id, ..
                } => Some((record_type.clone(), id.clone())),
                _ => None,
            });
            let record = match (record_type, record_id) {
                (Some(record_type), Some(id)) => Some((record_type.to_owned(), id.to_owned())),
                _ => written,
            };
            sides.extend(settles.iter().map(|write| Seen {
                write: write.clone(),
                applied: false,
                record: record.clone(),
            }));
        }
    }
    sides
}

/// One side for each change of `parts` that takes part, on its record of `record_type` when it has
/// one.
fn seen_sides<'a>(
    parts: impl Iterator<Item = (WriteRef, &'a str, Record)>,
    record_type: Option<&str>,
) -> Vec<Seen> {
    let mut sides: Vec<Seen> = Vec::new();
    for (write, role, record) in parts {
        if role == "involved" {
            continue;
        }
        match sides.iter_mut().find(|side| side.write == write) {
            Some(side) => {
                side.applied |= role == "applied";
                if record_type == Some(record.0.as_str()) {
                    side.record = Some(record);
                }
            }
            None => sides.push(Seen {
                write,
                applied: role == "applied",
                record: Some(record),
            }),
        }
    }
    sides
}

/// What the sides of an unresolved conflict are about. For a dispute, the type and field are those of
/// the original it began with.
pub(crate) struct About<'a> {
    pub conflict_type: &'a str,
    pub field: Option<&'a str>,
    pub record_type: &'a str,
    pub record_id: &'a str,
}

/// The sides of an unresolved conflict, built as those of a decision about it.
pub(crate) fn conflict_sides(
    connection: &Connection,
    devices: &DeviceLabels,
    parts: &[ConflictPart],
    about: &About<'_>,
) -> Result<Vec<Side>, AppError> {
    let parts = parts
        .iter()
        .map(|part| {
            let seq = u64::try_from(part.seq)
                .map_err(|_| AppError::internal("a change seq is negative"))?;
            let record = (part.record_type.clone(), part.record_id.clone());
            let write = WriteRef(part.device_id.clone(), seq);
            Ok((write, part.role.as_str(), record))
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let seen = seen_sides(parts.into_iter(), Some(about.record_type));
    let names = Names {
        connection,
        shown: BTreeMap::new(),
    };
    // A side no longer applies once a later normal edit changed what it wrote (FR-021).
    let writes: Vec<WriteRef> = seen.iter().map(|side| side.write.clone()).collect();
    // Not for a shortage: its screen tells its cause from which sides were deleted and which applied.
    let marks_current = about.conflict_type != ConflictType::Shortage.as_str();
    let mut edited = BTreeSet::new();
    for side in seen.iter().filter(|side| marks_current && side.applied) {
        let Some(record) = &side.record else {
            continue;
        };
        if edited_since(connection, &side.write, record, about, &writes)? {
            let seq = i64::try_from(side.write.1).map_err(|_| unreadable())?;
            edited.insert(side_key(&side.write.0, seq));
        }
    }
    let mut found = sides(connection, devices, seen, about, &names)?;
    for side in &mut found {
        side.applied &= !edited.contains(&side.key);
    }
    Ok(found)
}

/// Whether a change that had seen `write`, and is no side itself, wrote again what `write` gave
/// `record`, or deleted it. Values are not compared: every sale changes a batch's stock, which is no
/// edit of its count.
fn edited_since(
    connection: &Connection,
    write: &WriteRef,
    record: &Record,
    about: &About<'_>,
    sides: &[WriteRef],
) -> Result<bool, AppError> {
    let Some(side) = Logged::named(connection, write)? else {
        return Ok(false);
    };
    let mut wrote = parts_written(&side.effects(connection, 0)?, record);
    // The side may have written more than what is in conflict.
    if let Some(subject) = subject_of(about) {
        wrote.retain(|part| part == subject);
    }
    let later = connection
        .prepare_cached(
            "SELECT d.deviceId, t.seq FROM ChangeTouch t
             JOIN \"Change\" c ON c.device = t.device AND c.seq = t.seq
             JOIN Device d ON d.localId = t.device
             WHERE t.recordType = ?1 AND t.recordId = ?2 AND t.role = 'write' AND c.status = 'ready'
               AND NOT EXISTS (SELECT 1 FROM Decision x
                   WHERE x.device = t.device AND x.seq = t.seq AND x.state <> 'applied')",
        )?
        .query_map([&record.0, &record.1], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (device, seq) in later {
        let other = WriteRef(device, u64::try_from(seq).map_err(|_| unreadable())?);
        if sides.contains(&other) {
            continue;
        }
        let Some(logged) = Logged::named(connection, &other)? else {
            continue;
        };
        if !had_seen(&logged.change.envelope, write) {
            continue;
        }
        let operations = logged.effects(connection, 0)?;
        let deleted = operations.iter().any(|operation| {
            matches!(operation, Operation::Delete(delete)
                if (&delete.record_type, &delete.id) == (&record.0, &record.1))
        });
        if deleted || !parts_written(&operations, record).is_disjoint(&wrote) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The one part, as [`parts_written`] names it, that a conflict is about. `None` when an edit of
/// anything the side wrote changes the side's version.
fn subject_of<'a>(about: &About<'a>) -> Option<&'a str> {
    let is = |one: ConflictType| about.conflict_type == one.as_str();
    if is(ConflictType::Field) {
        about.field
    } else if is(ConflictType::Items)
        || (is(ConflictType::CombinedRule) && matches!(about.record_type, "Sale" | "Purchase"))
    {
        Some("lines")
    } else if is(ConflictType::CountCorrection) {
        Some("count")
    } else if is(ConflictType::PaidCorrection) {
        Some("paid")
    } else if is(ConflictType::DuplicatePhone) {
        Some("phone")
    } else if is(ConflictType::DuplicateUsername) {
        Some("username")
    } else if is(ConflictType::LastAdmin) {
        Some("role")
    } else {
        None
    }
}

/// Whether the device that made `envelope` had applied the change `write` before.
fn had_seen(envelope: &Envelope, write: &WriteRef) -> bool {
    let highest = if write.0 == envelope.device {
        envelope.seq.saturating_sub(1)
    } else {
        envelope.seen.get(&write.0).copied().unwrap_or(0)
    };
    write.1 <= highest && !envelope.unapplied.contains(write)
}

/// What `operations` give `record`: its fields, and `lines` (with the discount), `count` or `paid`.
fn parts_written(operations: &[Operation], record: &Record) -> BTreeSet<String> {
    let money = matches!(record.0.as_str(), "Sale" | "Purchase");
    let named = |field: &String| {
        if money && field == "discount" {
            "lines".to_owned()
        } else {
            field.clone()
        }
    };
    let mut parts: BTreeSet<String> = written(operations, record)
        .into_iter()
        .map(|(field, _)| named(&field.to_owned()))
        .collect();
    for operation in operations {
        let part = match operation {
            Operation::Items(items)
                if (&items.record_type, &items.id) == (&record.0, &record.1) =>
            {
                // A corrected paid amount saved along with the lines is inside them.
                if items
                    .payment
                    .as_ref()
                    .is_some_and(|payment| payment.replaces.is_some())
                {
                    parts.insert("paid".to_owned());
                }
                "lines"
            }
            Operation::Movement(movement)
                if movement.replaces.is_some()
                    && record.0 == "ProductBatch"
                    && movement.batch_id == record.1 =>
            {
                "count"
            }
            Operation::Payment(payment)
                if payment.replaces.is_some()
                    && money
                    && [&payment.sale_id, &payment.purchase_id]
                        .into_iter()
                        .any(|id| id.as_ref() == Some(&record.1)) =>
            {
                "paid"
            }
            _ => continue,
        };
        parts.insert(part.to_owned());
    }
    parts
}

/// The current value of `field` with the name of the record in place of its ID.
pub(crate) fn named_value(
    connection: &Connection,
    field: &str,
    value: SideValue,
) -> Result<SideValue, AppError> {
    Names {
        connection,
        shown: BTreeMap::new(),
    }
    .value(field, value)
}

/// Every value of a field goes through here, so that no password or hash leaves (FR-024).
fn field_value(field: &str, value: &Json) -> SideValue {
    if field == "password" {
        return SideValue::Hidden;
    }
    match value {
        Json::Number(number) => number
            .as_f64()
            .map_or(SideValue::Text { value: None }, |value| SideValue::Number {
                value,
            }),
        Json::String(value) => text(value.clone()),
        Json::Null => SideValue::Text { value: None },
        other => text(other.to_string()),
    }
}

fn text(value: String) -> SideValue {
    SideValue::Text { value: Some(value) }
}

fn number(value: i64) -> SideValue {
    SideValue::Number {
        value: value as f64,
    }
}

fn money(cents: i64) -> SideValue {
    SideValue::Number {
        value: cents as f64 / 100.0,
    }
}

fn line_values(lines: &[(&str, i64, f64)], names: &Names<'_>) -> Result<Vec<LineValue>, AppError> {
    lines
        .iter()
        .map(|(product, quantity, unit_price)| {
            Ok(LineValue {
                product_name: names.of("Product", product)?,
                quantity: i32::try_from(*quantity).map_err(|_| unreadable())?,
                unit_price: *unit_price,
            })
        })
        .collect()
}

/// The fields a change writes on a record.
fn written<'a>(operations: &'a [Operation], record: &Record) -> Vec<(&'a str, &'a Json)> {
    let mut fields = Vec::new();
    for operation in operations {
        match operation {
            Operation::Create {
                record_type,
                id,
                fields: all,
            } if (record_type, id) == (&record.0, &record.1) => {
                fields.extend(all.iter().map(|(name, value)| (name.as_str(), value)));
            }
            Operation::Set {
                record_type,
                id,
                fields: all,
            } if (record_type, id) == (&record.0, &record.1) => {
                fields.extend(
                    all.iter()
                        .map(|(name, change)| (name.as_str(), &change.value)),
                );
            }
            _ => {}
        }
    }
    fields
}

/// What one side gave the record, as far as its conflict type is about it.
fn side_value(
    operations: &[Operation],
    conflict_type: &str,
    field: Option<&str>,
    record: &Record,
    scope_id: Option<&str>,
    names: &Names<'_>,
) -> Result<Option<(Option<String>, SideValue)>, AppError> {
    let is = |one: ConflictType| conflict_type == one.as_str();
    let fields = written(operations, record);
    let named = |name: &str, value: &Json| (Some(name.to_owned()), field_value(name, value));
    let of_field = |name: &str| {
        fields
            .iter()
            .find(|(one, _)| *one == name)
            .map(|(one, value)| named(one, value))
    };
    // A value that the conflict's type says how to read.
    let plain = |value: SideValue| (None, value);
    let paid = || {
        let mut cents = operations.iter().filter_map(|operation| match operation {
            Operation::Payment(payment) => Some(payment.cents),
            Operation::Items(items) => items.payment.as_ref().map(|payment| payment.cents),
            _ => None,
        });
        cents.next().map(|first| money(first + cents.sum::<i64>()))
    };
    let moved = |batch: &str| {
        let mut changes = Vec::new();
        for operation in operations {
            match operation {
                Operation::Movement(one) if one.batch_id == batch => changes.push(one.change),
                Operation::Items(items) => changes.extend(
                    items
                        .movements
                        .iter()
                        .filter(|one| one.batch_id == batch)
                        .map(|one| one.change),
                ),
                _ => {}
            }
        }
        (!changes.is_empty()).then(|| changes.iter().sum::<i64>())
    };
    if is(ConflictType::PaidCorrection) {
        return Ok(paid().map(plain));
    }
    // The sides of a payment range are the changes that paid. One that only changed the items shows
    // them.
    if is(ConflictType::PaymentRange) {
        if let Some(value) = paid() {
            return Ok(Some(plain(value)));
        }
    }
    if is(ConflictType::CountCorrection) {
        return Ok(moved(&record.1).map(number).map(plain));
    }
    if is(ConflictType::Shortage) {
        return Ok(scope_id
            .and_then(moved)
            .map(|change| plain(number(-change))));
    }

    let field = field.or_else(|| is(ConflictType::LastAdmin).then_some("role"));
    if let Some(value) = field.and_then(of_field) {
        return Ok(Some(value));
    }
    let lines = operations.iter().find_map(|operation| match operation {
        Operation::Items(items) if items.id == record.1 => Some(&items.lines),
        _ => None,
    });
    let discount = fields
        .iter()
        .find(|(name, _)| *name == "discount")
        .and_then(|(_, value)| value.as_f64());
    if let Some(lines) = lines {
        let lines: Vec<(&str, i64, f64)> = lines
            .iter()
            .map(|line: &Line| (line.product_id.as_str(), line.quantity, line.unit_price))
            .collect();
        return Ok(Some(plain(SideValue::Lines {
            lines: line_values(&lines, names)?,
            discount,
        })));
    }
    if let Some(discount) = discount {
        let value = SideValue::Number { value: discount };
        return Ok(Some((Some("discount".to_owned()), value)));
    }
    if is(ConflictType::EditDelete) {
        return Ok(fields
            .iter()
            .find(|(name, _)| *name != "updatedAt")
            .map(|(name, value)| named(name, value)));
    }
    Ok(None)
}

/// The lines a side gave the record, as the edit form takes them.
fn edit_lines(
    connection: &Connection,
    operations: &[Operation],
    record: &Record,
) -> Result<Vec<EditLine>, AppError> {
    let lines = operations.iter().find_map(|operation| match operation {
        Operation::Items(items) if items.id == record.1 => Some(&items.lines),
        _ => None,
    });
    lines
        .into_iter()
        .flatten()
        .map(|line| {
            let (production_date, expiration_date) = if record.0 == "Purchase" {
                batch_dates(connection, operations, &line.batch_id)?
            } else {
                (None, None)
            };
            Ok(EditLine {
                product_id: line.product_id.clone(),
                quantity: i32::try_from(line.quantity).map_err(|_| unreadable())?,
                unit_price: line.unit_price,
                production_date,
                expiration_date,
            })
        })
        .collect()
}

/// The production and expiration date of a batch, as the batch has them now; for one that is not
/// there, as the side's change created it.
fn batch_dates(
    connection: &Connection,
    operations: &[Operation],
    batch: &str,
) -> Result<(Option<String>, Option<String>), AppError> {
    let stored = connection
        .query_row(
            "SELECT productionDate, expirationDate FROM ProductBatch WHERE id = ?1",
            [batch],
            |row| Ok([row.get::<_, Value>(0)?, row.get::<_, Value>(1)?]),
        )
        .optional()?;
    let [made, expires] = match stored {
        Some(dates) => dates,
        None => {
            let record = ("ProductBatch".to_owned(), batch.to_owned());
            let fields = written(operations, &record);
            ["productionDate", "expirationDate"].map(|name| {
                fields
                    .iter()
                    .find(|(field, _)| *field == name)
                    .and_then(|(_, value)| value.as_str())
                    .map_or(Value::Null, |text| Value::Text(text.to_owned()))
            })
        }
    };
    let shown = |value: Value| match value {
        Value::Null => Ok(None),
        value => time::parse_db(&value)
            .map(|date| Some(time::to_bridge(date)))
            .map_err(|_| unreadable()),
    };
    Ok((shown(made)?, shown(expires)?))
}

/// Which parts differ between the sides. A password always counts as different.
fn differences(sides: &[Side]) -> Vec<String> {
    let mut differs = Vec::new();
    let Some((first, others)) = sides.split_first() else {
        return differs;
    };
    let lines = |side: &Side| match &side.value {
        Some(SideValue::Lines { lines, discount }) => Some((lines.clone(), *discount)),
        _ => None,
    };
    for other in others {
        let mut found = Vec::new();
        match (lines(first), lines(other)) {
            (Some(a), Some(b)) => {
                if a.0 != b.0 {
                    found.push("lines");
                }
                if a.1 != b.1 {
                    found.push("discount");
                }
            }
            _ => {
                if first.value != other.value || first.value == Some(SideValue::Hidden) {
                    found.push("value");
                }
            }
        }
        if first.deleted != other.deleted {
            found.push("deleted");
        }
        for one in found {
            if !differs.iter().any(|known| known == one) {
                differs.push(one.to_owned());
            }
        }
    }
    differs
}

fn sides(
    connection: &Connection,
    devices: &DeviceLabels,
    all: Vec<Seen>,
    about: &About<'_>,
    names: &Names<'_>,
) -> Result<Vec<Side>, AppError> {
    let mut found = Vec::new();
    for seen in all {
        let Some(logged) = Logged::named(connection, &seen.write)? else {
            continue;
        };
        let operations = logged.effects(connection, 0)?;
        let deleted = seen.record.as_ref().is_some_and(|record| {
            operations.iter().any(|operation| {
                matches!(operation, Operation::Delete(delete)
                    if (&delete.record_type, &delete.id) == (&record.0, &record.1))
            })
        });
        let value = match &seen.record {
            Some(record) => side_value(
                &operations,
                about.conflict_type,
                about.field,
                record,
                Some(about.record_id),
                names,
            )?,
            None => None,
        };
        let (field, value) = value.map_or((None, None), |(field, value)| (field, Some(value)));
        let edit_lines = match (&seen.record, &value) {
            (Some(record), Some(SideValue::Lines { .. })) => {
                Some(edit_lines(connection, &operations, record)?)
            }
            _ => None,
        };
        let seq = i64::try_from(seen.write.1).map_err(|_| unreadable())?;
        found.push((
            (logged.clock, seen.write.0.clone()),
            Side {
                maker: logged.maker(devices)?,
                key: side_key(&seen.write.0, seq),
                applied: seen.applied,
                deleted,
                value,
                field,
                differs: Vec::new(),
                edit_lines,
            },
        ));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut found: Vec<Side> = found.into_iter().map(|(_, side)| side).collect();
    // Compared before the names go in: two records may have one name.
    let differs = differences(&found);
    for side in &mut found {
        side.differs.clone_from(&differs);
        if let (Some(field), Some(value)) = (&side.field, &side.value) {
            side.value = Some(names.value(field, value.clone())?);
        }
    }
    Ok(found)
}

fn figure(field: &str, value: SideValue) -> Figure {
    Figure {
        field: field.to_owned(),
        value,
    }
}

fn side_figure(write: &WriteRef) -> Figure {
    figure("side", text(format!("{}:{}", write.0, write.1)))
}

/// The figure that says which record the next one is about. An ID that nothing names stays, for the
/// screen to say that it is another record.
fn about_figure(
    field: &str,
    record_type: &str,
    id: &str,
    names: &Names<'_>,
) -> Result<Figure, AppError> {
    let name = names.of(record_type, id)?;
    let name = if name.is_empty() { id.to_owned() } else { name };
    Ok(figure(field, text(name)))
}

/// The expiration date of a batch, as it has it now or had it when it was deleted.
fn expiration(connection: &Connection, batch: &str) -> Result<Option<String>, AppError> {
    let stored: Option<Value> = connection
        .prepare_cached("SELECT expirationDate FROM ProductBatch WHERE id = ?1")?
        .query_row([batch], |row| row.get(0))
        .optional()?;
    let stored = match stored {
        Some(value) => value,
        None => logged_field(connection, "ProductBatch", batch, "expirationDate")?
            .map_or(Value::Null, Value::Text),
    };
    Ok(time::parse_db(&stored).ok().map(time::to_bridge))
}

/// A batch is named after its product, so its expiration date, when it has one, goes with it to tell
/// two batches of one product apart.
fn batch_figures(field: &str, id: &str, names: &Names<'_>) -> Result<Vec<Figure>, AppError> {
    let mut figures = vec![about_figure(field, "ProductBatch", id, names)?];
    if let Some(date) = expiration(names.connection, id)? {
        figures.push(figure("expirationDate", text(date)));
    }
    Ok(figures)
}

/// Each part: the sale and the batches it is about, then its units.
fn cover_figures(parts: &[v2::Cover], names: &Names<'_>) -> Result<Vec<Figure>, AppError> {
    let mut figures = Vec::new();
    for part in parts {
        match part {
            v2::Cover::HandedOver { batch_id, units } => {
                figures.extend(batch_figures("batch", batch_id, names)?);
                figures.push(figure("handed_over", number(*units)));
            }
            v2::Cover::OtherBatch {
                batch_id,
                other_batch_id,
                units,
            } => {
                figures.extend(batch_figures("batch", batch_id, names)?);
                figures.extend(batch_figures("from_batch", other_batch_id, names)?);
                figures.push(figure("other_batch", number(*units)));
            }
            v2::Cover::Reduce {
                sale_id,
                batch_id,
                units,
            } => {
                figures.push(about_figure("sale", "Sale", sale_id, names)?);
                figures.extend(batch_figures("batch", batch_id, names)?);
                figures.push(figure("reduce", number(*units)));
            }
            v2::Cover::Cancel { sale_id } => {
                figures.push(about_figure("cancel", "Sale", sale_id, names)?);
            }
        }
    }
    Ok(figures)
}

/// The amounts a resolution removes or returns, which it records as negative payments.
fn payments(resolve: &v2::Resolve, purpose: &str) -> Vec<Figure> {
    resolve
        .ops
        .iter()
        .filter_map(|op| match op {
            v2::Op::Payment(one) if one.purpose.as_deref() == Some(purpose) => {
                Some(figure(purpose, money(-one.cents)))
            }
            _ => None,
        })
        .collect()
}

/// The values of the choice.
fn values(entry: &Entry, body: &Body, names: &Names<'_>) -> Result<Vec<Figure>, AppError> {
    let resolve = match body {
        Body::V2(resolve) => resolve,
        Body::V1(operations, _) => {
            let mut values = Vec::new();
            for operation in operations {
                if let Operation::Set { fields, .. } = operation {
                    for (name, change) in fields.iter().filter(|(name, _)| *name != "updatedAt") {
                        let value = names.value(name, field_value(name, &change.value))?;
                        values.push(figure(name, value));
                    }
                }
            }
            return Ok(values);
        }
    };
    let field = entry.field.as_deref().unwrap_or_default();
    let record_type = entry.record_type.as_deref().unwrap_or_default();
    let named = |record_type: &str, id: &str| names.of(record_type, id).map(text);
    let mut values = Vec::new();
    let mut also = None;
    match &resolve.choice {
        v2::Choice::Value { value, write } => {
            if field == "password" {
                values.push(figure(field, SideValue::Hidden));
            } else if let Some(value) = value {
                let value = names.value(field, field_value(field, value))?;
                values.push(figure(field, value));
            }
            values.extend(write.iter().map(side_figure));
        }
        v2::Choice::Keep {} | v2::Choice::Delete {} => {}
        v2::Choice::KeepSide {
            write,
            also: answers,
        }
        | v2::Choice::Adopt {
            write,
            also: answers,
        } => {
            values.push(side_figure(write));
            also = answers.as_ref();
        }
        v2::Choice::Edit {
            lines,
            discount,
            also: answers,
        } => {
            let lines: Vec<(&str, i64, f64)> = lines
                .iter()
                .map(|line| (line.product_id.as_str(), line.quantity, line.unit_price))
                .collect();
            values.push(figure(
                "lines",
                SideValue::Lines {
                    lines: line_values(&lines, names)?,
                    discount: Some(*discount),
                },
            ));
            also = answers.as_ref();
        }
        v2::Choice::Count { count } => values.push(figure("quantity", number(*count))),
        v2::Choice::Amount { cents } => values.push(figure("paidAmount", money(*cents))),
        v2::Choice::Assign { keeper, others } => {
            values.push(figure("keeper", named(record_type, keeper)?));
            for (id, value) in others {
                values.push(about_figure("record", record_type, id, names)?);
                let value = value.clone();
                values.push(figure("other", SideValue::Text { value }));
            }
        }
        v2::Choice::Promote { admin, user } => {
            values.push(figure("admin", named("User", admin)?));
            values.push(figure("user", named("User", user)?));
        }
        v2::Choice::Swap { inventory } => {
            values.push(figure("inventory", named("Inventory", inventory)?));
        }
        v2::Choice::Move { to } => values.push(figure("to", named(record_type, to)?)),
        v2::Choice::Remove { .. } => {
            values.extend(payments(resolve, "removed"));
        }
        v2::Choice::Returned {} => {
            values.extend(payments(resolve, "returned"));
        }
        v2::Choice::Cover {
            parts,
            also: answers,
        } => {
            values.extend(cover_figures(parts, names)?);
            also = answers.as_ref();
        }
        v2::Choice::Confirm { counts } => {
            for (batch, count) in counts {
                values.extend(batch_figures("batch", batch, names)?);
                values.push(figure("quantity", number(*count)));
            }
        }
    }
    if let Some(also) = also {
        values.extend(cover_figures(&also.cover, names)?);
        values.extend(payments(resolve, "removed"));
        values.extend(payments(resolve, "returned"));
    }
    Ok(values)
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum ShownValue {
    Text {
        value: Option<String>,
    },
    Number {
        value: f64,
    },
    Lines {
        lines: Vec<ShownLine>,
        discount: Option<f64>,
    },
    Hidden,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShownLine {
    product_name: String,
    quantity: i32,
    unit_price: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShownChange {
    record_type: String,
    record_id: String,
    field: String,
    before: Option<ShownValue>,
    after: Option<ShownValue>,
}

impl From<ShownValue> for SideValue {
    fn from(value: ShownValue) -> Self {
        match value {
            ShownValue::Text { value } => Self::Text { value },
            ShownValue::Number { value } => Self::Number { value },
            ShownValue::Lines { lines, discount } => Self::Lines {
                lines: lines
                    .into_iter()
                    .map(|line| LineValue {
                        product_name: line.product_name,
                        quantity: line.quantity,
                        unit_price: line.unit_price,
                    })
                    .collect(),
                discount,
            },
            ShownValue::Hidden => Self::Hidden,
        }
    }
}

/// What changed, and how many entries are left out.
fn changes(shown: &v2::Shown, names: &Names<'_>) -> Result<(Vec<FigureChange>, u32), AppError> {
    let mut changes = Vec::new();
    let mut cut = shown.cut;
    for entry in &shown.changes {
        let Ok(change) = ShownChange::deserialize(entry) else {
            cut = cut.saturating_add(1);
            continue;
        };
        let secret = change.field == "password";
        let value = |value: Option<ShownValue>| {
            if secret {
                return Ok(Some(SideValue::Hidden));
            }
            value
                .map(|value| names.value(&change.field, value.into()))
                .transpose()
        };
        changes.push(FigureChange {
            title: names.of(&change.record_type, &change.record_id)?,
            before: value(change.before)?,
            after: value(change.after)?,
            record_type: change.record_type,
            record_id: change.record_id,
            field: change.field,
        });
    }
    Ok((changes, u32::try_from(cut).unwrap_or(u32::MAX)))
}

/// The title of a decision: its record's name, or the names of the sides when the conflict is between
/// records.
fn title(entry: &Entry, body: &Body, names: &Names<'_>) -> Result<String, AppError> {
    let (Some(record_type), Some(record_id)) = (&entry.record_type, &entry.record_id) else {
        return Ok(String::new());
    };
    let between = [
        ConflictType::DuplicatePhone,
        ConflictType::DuplicateUsername,
        ConflictType::LastAdmin,
        ConflictType::LastInventory,
    ]
    .iter()
    .any(|one| Some(one.as_str()) == entry.conflict_type.as_deref());
    if between {
        let records: BTreeSet<String> = sides_of(body, Some(record_type), None)
            .into_iter()
            .filter_map(|side| side.record)
            .filter(|record| record.0 == *record_type)
            .map(|record| record.1)
            .collect();
        let mut all = Vec::new();
        for id in records {
            all.push(names.of(record_type, &id)?);
        }
        all.retain(|name| !name.is_empty());
        all.sort();
        if !all.is_empty() {
            return Ok(all.join(", "));
        }
    }
    names.of(record_type, record_id)
}

/// A decision read from its change.
struct Read<'a> {
    logged: Logged,
    body: Body,
    names: Names<'a>,
}

fn read(connection: &Connection, device: i64, seq: i64) -> Result<Read<'_>, AppError> {
    let logged = Logged::read(connection, device, seq)?.ok_or_else(not_found)?;
    let body = Body::of(&logged)?;
    let shown = match &body {
        Body::V2(resolve) => resolve.shown.names.clone(),
        Body::V1(..) => BTreeMap::new(),
    };
    Ok(Read {
        logged,
        body,
        names: Names { connection, shown },
    })
}

fn inventory_name(entry: &Entry, names: &Names<'_>) -> Result<Option<String>, AppError> {
    let Some(id) = &entry.inventory_id else {
        return Ok(None);
    };
    Ok(Some(names.of("Inventory", id)?).filter(|name| !name.is_empty()))
}

fn decision_item(
    connection: &Connection,
    devices: &DeviceLabels,
    entry: &Entry,
    read: &Read<'_>,
    seq: (i64, i64),
) -> Result<HistoryItem, AppError> {
    let choice: String = connection
        .prepare_cached("SELECT choice FROM Decision WHERE device = ?1 AND seq = ?2")?
        .query_row(params![seq.0, seq.1], |row| row.get(0))?;
    Ok(HistoryItem {
        id: entry.id.clone(),
        conflict_type: entry.conflict_type.clone(),
        title: title(entry, &read.body, &read.names)?,
        inventory_name: inventory_name(entry, &read.names)?,
        choice: Some(choice),
        user_name: read.logged.user_name.clone(),
        device: devices.of(read.logged.device),
        at: iso(entry.at_ms)?,
        source: HistorySource::Decision,
        used: entry.used,
    })
}

/// The item of a note, and why the conflict closed.
fn note_item(
    connection: &Connection,
    entry: &Entry,
    rowid: i64,
) -> Result<(HistoryItem, Option<CloseReason>), AppError> {
    type Row = (Option<String>, Option<String>, Option<String>);
    let (label, inventory, reason): Row = connection
        .prepare_cached("SELECT label, inventoryName, reason FROM ConflictNote WHERE rowid = ?1")?
        .query_row([rowid], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    let names = Names {
        connection,
        shown: BTreeMap::new(),
    };
    let title = match (label, &entry.record_type, &entry.record_id) {
        (Some(label), ..) => label,
        (None, Some(record_type), Some(id)) => names.of(record_type, id)?,
        _ => String::new(),
    };
    let inventory_name = match inventory {
        Some(name) => Some(name),
        None => inventory_name(entry, &names)?,
    };
    let reason = match reason.as_deref() {
        Some("record_deleted") => Some(CloseReason::RecordDeleted),
        Some("changed_here") => Some(CloseReason::ChangedHere),
        Some("changes_received") => Some(CloseReason::ChangesReceived),
        _ => None,
    };
    Ok((
        HistoryItem {
            id: entry.id.clone(),
            conflict_type: entry.conflict_type.clone(),
            title,
            inventory_name,
            choice: None,
            user_name: None,
            // A note is made and kept by this device alone.
            device: DeviceLabel {
                kind: DeviceKind::This,
                number: None,
            },
            at: iso(entry.at_ms)?,
            source: HistorySource::ClosedByItself,
            used: true,
        },
        reason,
    ))
}

fn item(
    connection: &Connection,
    devices: &DeviceLabels,
    entry: &Entry,
) -> Result<HistoryItem, AppError> {
    match entry.source {
        Source::Decision { device, seq } => decision_item(
            connection,
            devices,
            entry,
            &read(connection, device, seq)?,
            (device, seq),
        ),
        Source::Note { rowid } => Ok(note_item(connection, entry, rowid)?.0),
    }
}

/// Those who made the same decision without seeing this one.
fn also_by(
    connection: &Connection,
    devices: &DeviceLabels,
    device: i64,
    seq: i64,
) -> Result<Vec<Maker>, AppError> {
    let same = connection
        .prepare_cached(
            "SELECT s.device, s.seq FROM Decision a
             JOIN Decision s ON s.conflictId = a.conflictId AND s.round = a.round
                 AND s.decisionKey IS a.decisionKey AND s.state = 'same'
             JOIN \"Change\" c ON c.device = s.device AND c.seq = s.seq
             WHERE a.device = ?1 AND a.seq = ?2 AND a.state = 'applied'
             ORDER BY c.clockMs, c.counter, s.device",
        )?
        .query_map(params![device, seq], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(i64, i64)>>>()?;
    let mut makers = Vec::new();
    for (device, seq) in same {
        if let Some(logged) = Logged::read(connection, device, seq)? {
            makers.push(logged.maker(devices)?);
        }
    }
    Ok(makers)
}

fn full(connection: &Connection, entry: &Entry) -> Result<HistoryDetails, AppError> {
    let devices = DeviceLabels::load(connection)?;
    let (device, seq) = match entry.source {
        Source::Decision { device, seq } => (device, seq),
        Source::Note { rowid } => {
            let (item, reason) = note_item(connection, entry, rowid)?;
            return Ok(HistoryDetails {
                item,
                field: entry.field.clone(),
                currency: currency(connection, entry.inventory_id.as_deref())?,
                sides: Vec::new(),
                values: Vec::new(),
                changes: Vec::new(),
                cut: 0,
                deletes: Vec::new(),
                also_by: Vec::new(),
                reason,
            });
        }
    };
    let read = read(connection, device, seq)?;
    let (changes, cut, deletes) = match &read.body {
        Body::V2(resolve) => {
            let (changes, cut) = changes(&resolve.shown, &read.names)?;
            let deletes = resolve
                .shown
                .deletes
                .iter()
                .map(|one| DeleteCount {
                    record_type: one.record_type.clone(),
                    count: u32::try_from(one.count).unwrap_or(u32::MAX),
                })
                .collect();
            (changes, cut, deletes)
        }
        Body::V1(..) => (Vec::new(), 0, Vec::new()),
    };
    Ok(HistoryDetails {
        item: decision_item(connection, &devices, entry, &read, (device, seq))?,
        field: entry.field.clone(),
        currency: currency(connection, entry.inventory_id.as_deref())?,
        sides: sides(
            connection,
            &devices,
            sides_of(
                &read.body,
                entry.record_type.as_deref(),
                entry.record_id.as_deref(),
            ),
            &About {
                conflict_type: entry.conflict_type.as_deref().unwrap_or_default(),
                field: entry.field.as_deref(),
                record_type: entry.record_type.as_deref().unwrap_or_default(),
                record_id: entry.record_id.as_deref().unwrap_or_default(),
            },
            &read.names,
        )?,
        values: values(entry, &read.body, &read.names)?,
        changes,
        cut,
        deletes,
        also_by: also_by(connection, &devices, device, seq)?,
        reason: None,
    })
}

/// The decision about `conflict_id` that counts, the one of the highest round.
fn counting<'a>(entries: &'a [Entry], conflict_id: &str) -> Option<&'a Entry> {
    entries
        .iter()
        .filter(|entry| {
            matches!(entry.source, Source::Decision { .. })
                && entry.used
                && entry.conflict_id == conflict_id
        })
        .max_by_key(|entry| (entry.round, entry.order()))
}

/// One page of the history, newest first. Pages start at 1.
pub fn list(
    connection: &Connection,
    actor: &Actor,
    page: u32,
    page_size: u32,
    filter: &ConflictFilter,
) -> Result<HistoryPage, AppError> {
    let size = page_size.clamp(1, MAX_PAGE_SIZE);
    let offset = page
        .checked_sub(1)
        .and_then(|before| before.checked_mul(size))
        .ok_or_else(|| AppError::internal("page number cannot be converted to an offset"))?;
    let mut found = entries(connection, actor)?;
    found.retain(|entry| {
        filter
            .conflict_type
            .as_ref()
            .is_none_or(|kind| Some(kind) == entry.conflict_type.as_ref())
            && filter
                .inventory_id
                .as_ref()
                .is_none_or(|id| Some(id) == entry.inventory_id.as_ref())
    });
    let devices = DeviceLabels::load(connection)?;
    let items = found
        .iter()
        .skip(offset as usize)
        .take(size as usize)
        .map(|entry| item(connection, &devices, entry))
        .collect::<Result<_, _>>()?;
    Ok(HistoryPage {
        items,
        total: u32::try_from(found.len())
            .map_err(|_| AppError::internal("a count is out of range"))?,
    })
}

/// One entry, by its ID or by the ID of its conflict. `NOT_FOUND` also when the user may not see it.
pub fn details(
    connection: &Connection,
    actor: &Actor,
    entry_id: &str,
) -> Result<HistoryDetails, AppError> {
    let found = entries(connection, actor)?;
    let entry = found
        .iter()
        .find(|entry| entry.id == entry_id)
        .or_else(|| counting(&found, entry_id))
        // Newest first, so this is the latest note.
        .or_else(|| {
            found.iter().find(|entry| {
                matches!(entry.source, Source::Note { .. }) && entry.conflict_id == entry_id
            })
        })
        .ok_or_else(not_found)?;
    full(connection, entry)
}

/// The decisions about a record, newest first: those whose change touched it (FR-052).
pub fn record(
    connection: &Connection,
    actor: &Actor,
    record_type: &str,
    record_id: &str,
) -> Result<Vec<HistoryItem>, AppError> {
    let touching: BTreeSet<(i64, i64)> = connection
        .prepare(
            "SELECT device, seq FROM ChangeTouch
             WHERE recordType = ?1 AND recordId = ?2 AND role <> 'refer'",
        )?
        .query_map([record_type, record_id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let devices = DeviceLabels::load(connection)?;
    entries(connection, actor)?
        .iter()
        .filter(|entry| {
            matches!(entry.source, Source::Decision { device, seq }
                if touching.contains(&(device, seq)))
        })
        .map(|entry| item(connection, &devices, entry))
        .collect()
}

/// What was decided before, for a conflict that is unresolved again: the decision to check, or the one
/// that applies of two different ones. `None` for every other conflict, and for one the user may not see.
pub fn previous(
    connection: &Connection,
    actor: &Actor,
    conflict_id: &str,
) -> Result<Option<HistoryDetails>, AppError> {
    if !view::visible(connection, actor)?
        .iter()
        .any(|one| one.id == conflict_id)
    {
        return Ok(None);
    }
    let (state, conflict_type, original): (String, String, Option<String>) = connection.query_row(
        "SELECT state, type, originalId FROM Conflict WHERE id = ?1",
        [conflict_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let decided = if state == NEEDS_REVIEW {
        conflict_id.to_owned()
    } else if conflict_type == ConflictType::Resolution.as_str() {
        match original {
            Some(original) => original,
            None => return Ok(None),
        }
    } else {
        return Ok(None);
    };
    let found = entries(connection, actor)?;
    counting(&found, &decided)
        .map(|entry| full(connection, entry))
        .transpose()
}

fn iso(at_ms: i64) -> Result<String, AppError> {
    DateTime::from_timestamp_millis(at_ms)
        .map(time::to_bridge)
        .ok_or_else(|| AppError::internal("a time is out of range"))
}
