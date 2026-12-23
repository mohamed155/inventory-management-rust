//! Conflicts (spec 011, research R5): their IDs, the `Conflict` and `ConflictPart` rows the replay
//! finds, and the listing for spec 12.
//!
//! A conflict's ID depends only on the situation: its kind, the record or scope, the field and the fork
//! point. It never depends on the device or on the order changes arrived. `edit_delete` and
//! `add_delete` are two shown types of one kind, so the ID stays when the shown type changes.
//!
//! [`resolve`] records a choice as a change; the replay applies it and says what it closes
//! (`replay/resolutions.rs`).
//!
//! Values are not copied into the conflict tables: a listing reads them from the log, and replaces a
//! password with [`HIDDEN`].

use std::collections::{BTreeMap, BTreeSet, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{AppError, ErrorCode};
use crate::sync::actor::Actor;
use crate::sync::capture::current_row;
use crate::sync::compose::{replaces, to_json, Composed, Touches};
use crate::sync::format::{Change, FieldChange, Operation, Replaces, Resolve, WriteRef};
use crate::sync::replay::record_table;
use crate::sync::transaction::LoggedTransaction;
use crate::time;

/// What a listing shows instead of a password.
pub const HIDDEN: &str = "••••••";

/// The note of a conflict that no longer exists although nobody resolved it.
pub const CLOSED_AUTOMATICALLY: &str = "closed_automatically";

/// `Conflict.state` (data-model.md).
pub(crate) const OPEN: &str = "open";
pub(crate) const RESOLVED: &str = "resolved";
pub(crate) const NEEDS_REVIEW: &str = "needs_review";

/// `Conflict.type` (data-model.md).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictType {
    Field,
    EditDelete,
    Items,
    CountCorrection,
    PaidCorrection,
    DuplicateUsername,
    DuplicatePhone,
    LastAdmin,
    LastInventory,
    PaymentRange,
    AddDelete,
    CombinedRule,
    Shortage,
    Resolution,
}

impl ConflictType {
    /// The stored `Conflict.type`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Field => "field",
            Self::EditDelete => "edit_delete",
            Self::Items => "items",
            Self::CountCorrection => "count_correction",
            Self::PaidCorrection => "paid_correction",
            Self::DuplicateUsername => "duplicate_username",
            Self::DuplicatePhone => "duplicate_phone",
            Self::LastAdmin => "last_admin",
            Self::LastInventory => "last_inventory",
            Self::PaymentRange => "payment_range",
            Self::AddDelete => "add_delete",
            Self::CombinedRule => "combined_rule",
            Self::Shortage => "shortage",
            Self::Resolution => "resolution",
        }
    }

    /// The type as the ID holds it.
    fn kind(self) -> &'static str {
        match self {
            Self::EditDelete | Self::AddDelete => "delete",
            other => other.as_str(),
        }
    }
}

/// SHA-256 of `parts`, each with its length first, so that no two lists hash the same bytes.
pub(crate) fn hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The ID of the conflict of `record` (a record or scope) and `field`. `fork` names the value the
/// sides started from (see `registers`); it is empty for a conflict that is not a fork.
pub fn conflict_id(
    conflict_type: ConflictType,
    record: &str,
    field: Option<&str>,
    fork: &str,
) -> String {
    hash(&[
        conflict_type.kind(),
        record,
        field.unwrap_or_default(),
        fork,
    ])
}

/// `ConflictPart.role`.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Role {
    Applied,
    Held,
    Involved,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Held => "held",
            Self::Involved => "involved",
        }
    }
}

/// A change and record taking part in a conflict. `device` is the local device number.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Part {
    pub device: i64,
    pub seq: i64,
    pub role: Role,
    pub record_type: &'static str,
    pub record_id: String,
}

/// A conflict the replay found.
#[derive(Debug)]
pub(crate) struct Found {
    pub conflict_type: ConflictType,
    pub scope_id: String,
    pub field: Option<String>,
    /// See [`conflict_id`].
    pub fork: String,
    /// The missing units of a shortage.
    pub units: Option<i64>,
    pub parts: BTreeSet<Part>,
}

/// Makes the conflict tables hold what the replay found, writing only what differs. `closed` gives the
/// state of those that are not open. An open conflict that was not found again is removed and leaves a
/// note on this device. With `within`, only the conflicts of those records or scopes are touched.
pub(crate) fn store(
    connection: &Connection,
    found: &[Found],
    closed: &BTreeMap<String, &'static str>,
    within: Option<&HashSet<String>>,
) -> Result<(), AppError> {
    let inside = |scope: &str| within.is_none_or(|within| within.contains(scope));
    let found: BTreeMap<String, &Found> = found
        .iter()
        .filter(|conflict| inside(&conflict.scope_id))
        .map(|conflict| {
            (
                conflict_id(
                    conflict.conflict_type,
                    &conflict.scope_id,
                    conflict.field.as_deref(),
                    &conflict.fork,
                ),
                conflict,
            )
        })
        .collect();

    let stored = connection
        .prepare("SELECT id, state, scopeId FROM Conflict ORDER BY id")?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let gone = stored
        .iter()
        .filter(|(id, _, scope)| inside(scope) && !found.contains_key(id));
    for (id, state, _) in gone {
        connection.execute("DELETE FROM ConflictPart WHERE conflictId = ?1", [id])?;
        connection.execute("DELETE FROM Conflict WHERE id = ?1", [id])?;
        if state == OPEN {
            connection.execute(
                "INSERT INTO ConflictNote (conflictId, note, createdAt) VALUES (?1, ?2, ?3)",
                params![id, CLOSED_AUTOMATICALLY, time::current_db_time()],
            )?;
        }
    }

    for (id, conflict) in &found {
        connection.execute(
            "INSERT INTO Conflict (id, type, scopeId, field, state, units)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET type = excluded.type, state = excluded.state,
                 units = excluded.units
             WHERE type IS NOT excluded.type OR state IS NOT excluded.state
                 OR units IS NOT excluded.units",
            params![
                id,
                conflict.conflict_type.as_str(),
                conflict.scope_id,
                conflict.field,
                closed.get(id).copied().unwrap_or(OPEN),
                conflict.units
            ],
        )?;
        let stored = connection
            .prepare(
                "SELECT device, seq, role, recordType, recordId FROM ConflictPart
                 WHERE conflictId = ?1",
            )?
            .query_map([id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<BTreeSet<_>>>()?;
        let wanted: BTreeSet<_> = conflict
            .parts
            .iter()
            .map(|part| {
                (
                    part.device,
                    part.seq,
                    part.role.as_str().to_owned(),
                    part.record_type.to_owned(),
                    part.record_id.clone(),
                )
            })
            .collect();
        for part in stored.difference(&wanted) {
            connection.execute(
                "DELETE FROM ConflictPart WHERE conflictId = ?1 AND device = ?2 AND seq = ?3
                 AND role = ?4 AND recordType = ?5 AND recordId = ?6",
                params![id, part.0, part.1, part.2, part.3, part.4],
            )?;
        }
        for part in wanted.difference(&stored) {
            connection.execute(
                "INSERT INTO ConflictPart (conflictId, device, seq, role, recordType, recordId)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, part.0, part.1, part.2, part.3, part.4],
            )?;
        }
    }
    Ok(())
}

/// Which conflicts to list. `None` means any.
#[derive(Clone, Debug, Default)]
pub struct ConflictFilter {
    pub state: Option<String>,
    pub scope_id: Option<String>,
}

/// A listed conflict.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub id: String,
    pub conflict_type: String,
    pub scope_id: String,
    pub field: Option<String>,
    pub state: String,
    pub units: Option<i64>,
    pub parts: Vec<ConflictPart>,
}

/// A change and record of a listed conflict, with who made the change.
#[derive(Clone, Debug, PartialEq)]
pub struct ConflictPart {
    pub device_id: String,
    pub seq: i64,
    pub role: String,
    pub record_type: String,
    pub record_id: String,
    pub user_id: Option<String>,
    pub user_name: Option<String>,
    /// What the change wrote: the field's value, or the lines of `items`. `None` for a delete or a
    /// shortage. A password is [`HIDDEN`].
    pub value: Option<Value>,
}

/// The conflicts that pass `filter`, ordered by ID.
pub fn conflicts(
    connection: &Connection,
    filter: &ConflictFilter,
) -> Result<Vec<Conflict>, AppError> {
    let ids = connection
        .prepare(
            "SELECT id FROM Conflict WHERE (?1 IS NULL OR state = ?1) AND (?2 IS NULL OR scopeId = ?2)
             ORDER BY id",
        )?
        .query_map(params![filter.state, filter.scope_id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    ids.iter().map(|id| conflict(connection, id)).collect()
}

/// One conflict, or `NOT_FOUND`.
pub fn conflict(connection: &Connection, id: &str) -> Result<Conflict, AppError> {
    let mut listed = connection
        .query_row(
            "SELECT type, scopeId, field, state, units FROM Conflict WHERE id = ?1",
            [id],
            |row| {
                Ok(Conflict {
                    id: id.to_owned(),
                    conflict_type: row.get(0)?,
                    scope_id: row.get(1)?,
                    field: row.get(2)?,
                    state: row.get(3)?,
                    units: row.get(4)?,
                    parts: Vec::new(),
                })
            },
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;

    let mut statement = connection.prepare(
        "SELECT d.deviceId, p.seq, p.role, p.recordType, p.recordId, c.userId, c.userName, c.payload
         FROM ConflictPart p JOIN Device d ON d.localId = p.device
         JOIN \"Change\" c ON c.device = p.device AND c.seq = p.seq
         WHERE p.conflictId = ?1 ORDER BY p.role, c.clockMs, c.counter, d.deviceId, p.recordId",
    )?;
    let mut rows = statement.query([id])?;
    while let Some(row) = rows.next()? {
        let record_type: String = row.get(3)?;
        let record_id: String = row.get(4)?;
        let payload: Vec<u8> = row.get(7)?;
        let value = written(&payload, &record_type, &record_id, listed.field.as_deref())?;
        listed.parts.push(ConflictPart {
            device_id: row.get(0)?,
            seq: row.get(1)?,
            role: row.get(2)?,
            record_type,
            record_id,
            user_id: row.get(5)?,
            user_name: row.get(6)?,
            value,
        });
    }
    Ok(listed)
}

/// What a change wrote to `field` of a record.
fn written(
    payload: &[u8],
    record_type: &str,
    record_id: &str,
    field: Option<&str>,
) -> Result<Option<Value>, AppError> {
    let Some(field) = field else {
        return Ok(None);
    };
    let unreadable = || AppError::internal("a stored change cannot be read");
    let operations = Change::from_stored(payload)
        .map_err(|_| unreadable())?
        .operations()
        .map_err(|_| unreadable())?;
    let operations = operations
        .into_iter()
        .flat_map(|operation| match operation {
            Operation::Resolve(resolve) => resolve.ops,
            other => vec![other],
        });
    let mut value = None;
    for operation in operations {
        match operation {
            Operation::Create {
                record_type: written_type,
                id,
                fields,
            } if written_type == record_type && id == record_id => {
                if let Some(created) = fields.get(field) {
                    value = Some(created.clone());
                }
            }
            Operation::Set {
                record_type: written_type,
                id,
                fields,
            } if written_type == record_type && id == record_id => {
                if let Some(change) = fields.get(field) {
                    value = Some(change.value.clone());
                }
            }
            Operation::Items(items)
                if field == "items"
                    && items.record_type == record_type
                    && items.id == record_id =>
            {
                value = Some(serde_json::to_value(&items.lines).map_err(|_| unreadable())?);
            }
            _ => {}
        }
    }
    Ok(value.map(|value| {
        if field == "password" {
            Value::String(HIDDEN.to_owned())
        } else {
            value
        }
    }))
}

/// A value chosen for a field of a record.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldChoice {
    pub record_type: String,
    pub id: String,
    pub column: String,
    pub value: Value,
}

/// How to settle a conflict: the fields to write. Without any, what applies now stays. Items, stock
/// counts and paid amounts can only be kept (spec 12 offers the other choices).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolution {
    pub writes: Vec<FieldChoice>,
}

/// Records a choice about an open conflict as a change of `actor`, and applies it (FR-045). It settles
/// what this device holds; `NOT_FOUND` when there is no open conflict `id`.
pub fn resolve(
    connection: &Connection,
    actor: &Actor,
    id: &str,
    resolution: &Resolution,
) -> Result<(), AppError> {
    let logged = LoggedTransaction::begin(connection, actor)?;
    let open = conflict(&logged, id)?;
    if open.state != OPEN {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    let mut writes = resolution.writes.clone();
    writes.extend(kept(&logged, &open, resolution)?);

    let mut records: BTreeMap<(&'static str, &str), BTreeMap<String, FieldChange>> =
        BTreeMap::new();
    for write in &writes {
        let table = record_table(&write.record_type)?;
        let replaced = replaced(&logged, &open, table, &write.id, &write.column)?;
        records.entry((table, &write.id)).or_default().insert(
            write.column.clone(),
            FieldChange {
                value: write.value.clone(),
                replaces: replaced,
            },
        );
    }
    let mut touches = Touches::of_existing(&logged);
    let mut ops = Vec::new();
    for ((table, record), fields) in records {
        touches.add(table, record, "write")?;
        if matches!(table, "Sale" | "Purchase") {
            for (column, change) in &fields {
                let referred = match column.as_str() {
                    "customerId" => "Customer",
                    "providerId" => "Provider",
                    "userId" => "User",
                    _ => continue,
                };
                if let Value::String(other) = &change.value {
                    touches.refer(referred, other);
                }
            }
        }
        ops.push(Operation::Set {
            record_type: table.to_owned(),
            id: record.to_owned(),
            fields,
        });
    }

    let settles: BTreeSet<(&str, i64)> = open
        .parts
        .iter()
        .filter(|part| part.role != Role::Involved.as_str())
        .map(|part| (part.device_id.as_str(), part.seq))
        .collect();
    let settles = settles
        .into_iter()
        .map(|(device, seq)| write_ref(device, seq))
        .collect::<Result<_, _>>()?;
    let touches = touches.finish();
    logged.commit_resolution(Composed {
        ops: vec![Operation::Resolve(Resolve {
            conflict_id: id.to_owned(),
            settles,
            ops,
        })],
        touches,
        heads: Vec::new(),
    })
}

fn write_ref(device: &str, seq: i64) -> Result<WriteRef, AppError> {
    let seq = u64::try_from(seq).map_err(|_| AppError::internal("a change seq is negative"))?;
    Ok(WriteRef(device.to_owned(), seq))
}

/// The write of the value that applies now, when keeping a field means writing it again, so that
/// another device's different choice is seen to differ.
fn kept(
    connection: &Connection,
    open: &Conflict,
    resolution: &Resolution,
) -> Result<Option<FieldChoice>, AppError> {
    let field_like = open.conflict_type == ConflictType::Field.as_str()
        || (open.conflict_type == ConflictType::Resolution.as_str()
            && resolution.writes.is_empty());
    let Some(column) = open.field.as_deref().filter(|_| field_like) else {
        return Ok(None);
    };
    if resolution.writes.iter().any(|write| write.column == column) {
        return Ok(None);
    }
    let Some(part) = open
        .parts
        .iter()
        .find(|part| part.role != Role::Involved.as_str())
    else {
        return Ok(None);
    };
    let table = record_table(&part.record_type)?;
    // Not a column for items and corrections, which are kept without writing anything.
    let Some(value) =
        current_row(connection, table, &part.record_id)?.and_then(|mut row| row.remove(column))
    else {
        return Ok(None);
    };
    Ok(Some(FieldChoice {
        record_type: table.to_owned(),
        id: part.record_id.clone(),
        column: column.to_owned(),
        value: to_json(&value)?,
    }))
}

/// What a resolution's write of a field replaces: the write that applies, and the ones it settles.
fn replaced(
    connection: &Connection,
    open: &Conflict,
    table: &'static str,
    id: &str,
    column: &str,
) -> Result<Replaces, AppError> {
    let mut writes = match replaces(connection, table, id, column)? {
        Replaces::Write(write) => vec![write],
        other => return Ok(other),
    };
    if open.field.as_deref() == Some(column) {
        for part in &open.parts {
            // Only a change that wrote the field has a value.
            if part.record_type == table && part.record_id == id && part.value.is_some() {
                let write = write_ref(&part.device_id, part.seq)?;
                if !writes.contains(&write) {
                    writes.push(write);
                }
            }
        }
    }
    Ok(Replaces::Writes(writes))
}
