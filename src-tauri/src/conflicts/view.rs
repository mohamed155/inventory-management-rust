//! What a user sees of the conflicts (spec 012): the summary, the marks, the list and one conflict's
//! details. Read only. The summary, the marks and the list read stored columns and current names, never
//! a change's payload.

use std::collections::{BTreeMap, HashMap};

use chrono::DateTime;
use rusqlite::Connection;

use crate::error::{AppError, ErrorCode};
use crate::sync::actor::Actor;
use crate::sync::conflicts::{self, ConflictType, NEEDS_REVIEW};
use crate::sync::format::v2;
use crate::sync::replay::permission;
use crate::sync::resolve::{self, Mode};
use crate::time;

use super::effects::{self, Choice, CoverInput};
use super::{
    choices, history, ConflictDetails, ConflictFilter, ConflictListItem, ConflictMark,
    ConflictState, ConflictSummary, DeviceKind, DeviceLabel, Figure, FigureChange, HistoryDetails,
    Maker, RecordFigures, ResolutionPreview, SideValue,
};

/// The order of the list: conflicts that affect stock or money first (data-model.md "Group").
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Group {
    StockAndMoney,
    Other,
}

/// The group of a conflict. `original` is the type and field of the original of a `resolution`
/// conflict, whose group is the original's. For a dispute over a dispute it is the innermost original
/// that is no dispute.
pub fn group(
    conflict_type: &str,
    field: Option<&str>,
    original: Option<(&str, Option<&str>)>,
) -> Group {
    let (conflict_type, field) = match original {
        Some(original) if conflict_type == ConflictType::Resolution.as_str() => original,
        _ => (conflict_type, field),
    };
    let money = [
        ConflictType::Shortage,
        ConflictType::Items,
        ConflictType::CountCorrection,
        ConflictType::PaidCorrection,
        ConflictType::PaymentRange,
        ConflictType::CombinedRule,
    ]
    .iter()
    .any(|one| one.as_str() == conflict_type)
        || (conflict_type == ConflictType::Field.as_str()
            && matches!(field, Some("unitPrice" | "discount")));
    if money {
        Group::StockAndMoney
    } else {
        Group::Other
    }
}

/// How the devices are called: this one, and the others, numbered in the order this database first saw
/// them when there are several.
#[derive(Debug)]
pub struct DeviceLabels(HashMap<i64, DeviceLabel>);

impl DeviceLabels {
    pub fn load(connection: &Connection) -> Result<Self, AppError> {
        let devices = connection
            .prepare(
                "SELECT localId, localId IS (SELECT device FROM DeviceSelf) FROM Device
                 ORDER BY localId",
            )?
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let several = devices.iter().filter(|(_, this)| !this).count() > 1;
        let mut number = 0;
        Ok(Self(
            devices
                .into_iter()
                .map(|(device, this)| {
                    let label = if this {
                        DeviceLabel {
                            kind: DeviceKind::This,
                            number: None,
                        }
                    } else {
                        number += 1;
                        DeviceLabel {
                            kind: DeviceKind::Other,
                            number: several.then_some(number),
                        }
                    };
                    (device, label)
                })
                .collect(),
        ))
    }

    /// The label of a device by its local number.
    pub fn of(&self, device: i64) -> DeviceLabel {
        self.0.get(&device).copied().unwrap_or(DeviceLabel {
            kind: DeviceKind::Other,
            number: None,
        })
    }
}

/// An unresolved conflict that the user may see.
#[derive(Clone, Debug, PartialEq)]
pub struct Visible {
    pub id: String,
    pub conflict_type: String,
    pub field: Option<String>,
    pub state: ConflictState,
    pub units: Option<i32>,
    /// The current name of its record, or of the records it is between. Empty when they are gone.
    pub title: String,
    pub inventory_id: Option<String>,
    /// `None` when the inventory is gone.
    pub inventory_name: Option<String>,
    pub since_ms: i64,
    pub group: Group,
    pub can_resolve: bool,
    /// The record the conflict is about. `None` when it is gone, or the conflict is between records
    /// and its scope is an inventory or a table.
    pub record: Option<(String, String)>,
    /// The changes that take part, the earliest first: device, user and time.
    pub makers: Vec<(i64, Option<String>, i64)>,
}

/// SQL for the current name of the record of type `c.recordType` with the id `id`, or `NULL` when it
/// is gone. A batch is named by its product, and a sale or purchase by its customer or provider.
fn name_of(id: &str) -> String {
    format!(
        "CASE c.recordType
         WHEN 'User' THEN (SELECT firstname || ' ' || lastname FROM User WHERE User.id = {id})
         WHEN 'Inventory' THEN (SELECT name FROM Inventory WHERE Inventory.id = {id})
         WHEN 'Customer' THEN (SELECT firstname || ' ' || lastname FROM Customer
             WHERE Customer.id = {id})
         WHEN 'Provider' THEN (SELECT name FROM Provider WHERE Provider.id = {id})
         WHEN 'Product' THEN (SELECT name FROM Product WHERE Product.id = {id})
         WHEN 'ProductBatch' THEN (SELECT p.name FROM ProductBatch b
             JOIN Product p ON p.id = b.productId WHERE b.id = {id})
         WHEN 'Sale' THEN (SELECT r.firstname || ' ' || r.lastname FROM Sale s
             JOIN Customer r ON r.id = s.customerId WHERE s.id = {id})
         WHEN 'Purchase' THEN (SELECT r.name FROM Purchase s
             JOIN Provider r ON r.id = s.providerId WHERE s.id = {id})
         END"
    )
}

/// The current name of one record, `None` when it is gone or its type is unknown.
pub(crate) fn current_name(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Option<String>, AppError> {
    Ok(connection
        .prepare_cached(&format!(
            "SELECT {} FROM (SELECT ?1 AS recordType) c",
            name_of("?2")
        ))?
        .query_row([record_type, id], |row| row.get(0))?)
}

/// The unresolved conflicts that `actor` may see, in the order of the list: stock and money first, and
/// in each group the oldest first. One query, however many there are.
pub fn visible(connection: &Connection, actor: &Actor) -> Result<Vec<Visible>, AppError> {
    // Duplicates, the last admin and the last inventory are about no single record: the records of
    // their sides name them.
    let title = format!(
        "COALESCE({},
             (SELECT group_concat(name, ', ' ORDER BY name) FROM (
                  SELECT {} AS name FROM ConflictPart p
                  WHERE p.conflictId = c.id AND p.recordType = c.recordType GROUP BY p.recordId)),
             '')",
        name_of("c.scopeId"),
        name_of("p.recordId"),
    );
    let scope_name = name_of("c.scopeId");
    // A dispute over a dispute has the class and group of the conflict it began with, so `chain`
    // follows `originalId` until the original is no dispute. When it can't, the stored one is left,
    // which is for admins. 8 is the deepest the format allows.
    let mut statement = connection.prepare(&format!(
        "WITH RECURSIVE chain(id, originalId, originalType, originalField, depth) AS (
             SELECT id, originalId, originalType, originalField, 1 FROM Conflict
             WHERE type = 'resolution' AND state IN ('open', 'needs_review')
             UNION ALL
             SELECT chain.id, o.originalId, o.originalType, o.originalField, chain.depth + 1
             FROM chain JOIN Conflict o ON o.id = chain.originalId
             WHERE chain.originalType = 'resolution' AND chain.depth < 8
         ),
         root AS (SELECT id, originalType, originalField FROM chain
                  WHERE originalType <> 'resolution')
         SELECT c.id, c.type, c.field, c.state, c.units, c.recordType,
                COALESCE(root.originalType, c.originalType),
                CASE WHEN root.id IS NULL THEN c.originalField ELSE root.originalField END,
                c.sinceMs, c.inventoryId, i.name, {title},
                (SELECT json_group_array(json_array(clockMs, counter, device, userName))
                 FROM (SELECT DISTINCT ch.clockMs, ch.counter, p.device, ch.userName, p.seq
                       FROM ConflictPart p
                       JOIN \"Change\" ch ON ch.device = p.device AND ch.seq = p.seq
                       WHERE p.conflictId = c.id AND p.role <> 'involved')),
                c.scopeId, {scope_name} IS NOT NULL
         FROM Conflict c
         LEFT JOIN Inventory i ON i.id = c.inventoryId
         LEFT JOIN root ON root.id = c.id
         WHERE c.state IN ('open', 'needs_review')"
    ))?;
    let mut rows = statement.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let conflict_type: String = row.get(1)?;
        let field: Option<String> = row.get(2)?;
        let state: String = row.get(3)?;
        let units: Option<i64> = row.get(4)?;
        let record_type: String = row.get(5)?;
        let original_type: Option<String> = row.get(6)?;
        let original_field: Option<String> = row.get(7)?;
        let original = original_type
            .as_deref()
            .map(|kind| (kind, original_field.as_deref()));
        let class = permission::class(&conflict_type, &record_type, field.as_deref(), original);
        if !class.visible_to(actor.is_admin) {
            continue;
        }
        found.push(Visible {
            id: row.get(0)?,
            group: group(&conflict_type, field.as_deref(), original),
            conflict_type,
            field,
            state: if state == NEEDS_REVIEW {
                ConflictState::NeedsReview
            } else {
                ConflictState::Open
            },
            units: units.and_then(|units| i32::try_from(units).ok()),
            since_ms: row.get(8)?,
            inventory_id: row.get(9)?,
            inventory_name: row.get(10)?,
            title: row.get(11)?,
            can_resolve: class.resolvable_by(actor.is_admin),
            record: if row.get(14)? {
                Some((record_type, row.get(13)?))
            } else {
                None
            },
            makers: makers(&row.get::<_, String>(12)?)?,
        });
    }
    found.sort_by(|a, b| (a.group, a.since_ms, &a.id).cmp(&(b.group, b.since_ms, &b.id)));
    Ok(found)
}

/// The makers of a conflict from their JSON rows of time, counter, device and user name.
fn makers(json: &str) -> Result<Vec<(i64, Option<String>, i64)>, AppError> {
    let mut rows: Vec<(i64, i64, i64, Option<String>)> = serde_json::from_str(json)
        .map_err(|_| AppError::internal("the makers of a conflict cannot be read"))?;
    rows.sort();
    Ok(rows
        .into_iter()
        .map(|(at, _, device, user_name)| (device, user_name, at))
        .collect())
}

fn count(number: usize) -> Result<u32, AppError> {
    u32::try_from(number).map_err(|_| AppError::internal("a count is out of range"))
}

/// The counts for the entry, its badge and the popup.
pub fn summary(connection: &Connection, actor: &Actor) -> Result<ConflictSummary, AppError> {
    let found = visible(connection, actor)?;
    // A shop has had a conflict while one is stored, closed by itself (a note) or was decided.
    let (update_needed, had): (u32, bool) = connection.query_row(
        "SELECT (SELECT COUNT(*) FROM \"Change\" WHERE status = 'needs_update'),
                EXISTS (SELECT 1 FROM Conflict) OR EXISTS (SELECT 1 FROM ConflictNote)
                    OR EXISTS (SELECT 1 FROM Decision)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(ConflictSummary {
        unresolved: count(found.len())?,
        resolvable_ids: found
            .into_iter()
            .filter(|conflict| conflict.can_resolve)
            .map(|conflict| conflict.id)
            .collect(),
        update_needed,
        ever_had: had || update_needed > 0,
    })
}

/// Every record of a visible conflict, with the conflicts it is in, those in the order of the list.
pub fn marks(connection: &Connection, actor: &Actor) -> Result<Vec<ConflictMark>, AppError> {
    let found = visible(connection, actor)?;
    let mut statement = connection.prepare(
        "SELECT DISTINCT p.conflictId, p.recordType, p.recordId
         FROM Conflict c JOIN ConflictPart p ON p.conflictId = c.id
         WHERE c.state IN ('open', 'needs_review')",
    )?;
    let mut parts: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        parts
            .entry(row.get(0)?)
            .or_default()
            .push((row.get(1)?, row.get(2)?));
    }
    let mut marks: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for conflict in found {
        // A shortage's batch takes part in no change of its own, so the scope is added.
        let mut records = parts.remove(&conflict.id).unwrap_or_default();
        records.extend(conflict.record);
        records.sort();
        records.dedup();
        for record in records {
            marks.entry(record).or_default().push(conflict.id.clone());
        }
    }
    Ok(marks
        .into_iter()
        .map(|((record_type, record_id), conflict_ids)| ConflictMark {
            record_type,
            record_id,
            conflict_ids,
        })
        .collect())
}

fn list_item(one: Visible, devices: &DeviceLabels) -> Result<ConflictListItem, AppError> {
    let makers = one
        .makers
        .into_iter()
        .map(|(device, user_name, at)| {
            Ok(Maker {
                device: devices.of(device),
                user_name,
                at: iso(at)?,
            })
        })
        .collect::<Result<_, AppError>>()?;
    Ok(ConflictListItem {
        id: one.id,
        conflict_type: one.conflict_type,
        field: one.field,
        state: one.state,
        title: one.title,
        inventory_id: one.inventory_id,
        inventory_name: one.inventory_name,
        makers,
        since: iso(one.since_ms)?,
        units: one.units,
        can_resolve: one.can_resolve,
    })
}

/// The unresolved conflicts that `actor` may see and `filter` matches, in the order of the list.
pub fn list(
    connection: &Connection,
    actor: &Actor,
    filter: &ConflictFilter,
) -> Result<Vec<ConflictListItem>, AppError> {
    let devices = DeviceLabels::load(connection)?;
    visible(connection, actor)?
        .into_iter()
        .filter(|one| {
            filter
                .conflict_type
                .as_ref()
                .is_none_or(|kind| *kind == one.conflict_type)
                && filter
                    .inventory_id
                    .as_ref()
                    .is_none_or(|id| Some(id) == one.inventory_id.as_ref())
        })
        .map(|one| list_item(one, &devices))
        .collect()
}

/// Why a conflict that isn't listed can't be read: it is closed, or for this user it isn't there.
fn gone(connection: &Connection, actor: &Actor, id: &str) -> AppError {
    match history::details(connection, actor, id) {
        Ok(_) => AppError::new(ErrorCode::ConflictClosed),
        Err(error) => error,
    }
}

fn find(connection: &Connection, actor: &Actor, id: &str) -> Result<Visible, AppError> {
    visible(connection, actor)?
        .into_iter()
        .find(|one| one.id == id)
        .ok_or_else(|| gone(connection, actor, id))
}

/// What the dialog shows of one conflict. `NOT_FOUND` also when this user may not see it.
pub fn details(
    connection: &Connection,
    actor: &Actor,
    id: &str,
) -> Result<ConflictDetails, AppError> {
    let found = find(connection, actor, id)?;
    let conflict = conflicts::conflict(connection, id)?;
    let current = resolve::current(connection, id)?;
    let devices = DeviceLabels::load(connection)?;
    let about = history::About {
        conflict_type: &current.conflict_type,
        field: current.field.as_deref(),
        record_type: &current.record_type,
        record_id: &current.record_id,
    };
    let sides = history::conflict_sides(connection, &devices, &conflict.parts, &about)?;
    let records = current
        .records
        .into_iter()
        .map(|record| {
            let figures = record
                .fields
                .into_iter()
                .map(|(field, value)| {
                    // A figure has no value only when it is a password.
                    let value = match value {
                        Some(value) => history::named_value(connection, &field, value)?,
                        None => SideValue::Hidden,
                    };
                    Ok(Figure { field, value })
                })
                .collect::<Result<_, AppError>>()?;
            Ok(RecordFigures {
                record_type: record.record_type,
                record_id: record.record_id,
                title: record.title,
                figures,
            })
        })
        .collect::<Result<_, AppError>>()?;
    Ok(ConflictDetails {
        token: resolve::token(connection, actor, id)?,
        currency: history::currency(connection, found.inventory_id.as_deref())?,
        sides,
        records,
        choices: resolve::offered(connection, actor, &conflict)?,
        previous: history::previous(connection, actor, id)?,
        item: list_item(found, &devices)?,
    })
}

/// A part as entered, in the form that is counted.
fn entered_part(part: &CoverInput) -> v2::Cover {
    match part.clone() {
        CoverInput::HandedOver { batch_id, units } => v2::Cover::HandedOver {
            batch_id,
            units: units.into(),
        },
        CoverInput::OtherBatch {
            batch_id,
            other_batch_id,
            units,
        } => v2::Cover::OtherBatch {
            batch_id,
            other_batch_id,
            units: units.into(),
        },
        CoverInput::Reduce {
            sale_id,
            batch_id,
            units,
        } => v2::Cover::Reduce {
            sale_id,
            batch_id,
            units: units.into(),
        },
        CoverInput::Cancel { sale_id } => v2::Cover::Cancel { sale_id },
    }
}

/// The missing units of a shortage that `choice` does not cover yet.
pub fn uncovered_units(
    connection: &Connection,
    actor: &Actor,
    id: &str,
    choice: &Choice,
) -> Result<i32, AppError> {
    let found = find(connection, actor, id)?;
    if !found.can_resolve {
        return Err(AppError::new(ErrorCode::ResolutionNotAllowed));
    }
    let Choice::Cover { parts, .. } = choice else {
        return Err(AppError::new(ErrorCode::ChoiceNotAvailable));
    };
    let conflict = conflicts::conflict(connection, id)?;
    let current = resolve::current(connection, id)?;
    if current.conflict_type != ConflictType::Shortage.as_str() {
        return Err(AppError::new(ErrorCode::ChoiceNotAvailable));
    }
    let parts: Vec<v2::Cover> = parts.iter().map(entered_part).collect();
    // A dispute holds no units of its own: they are its original's, read as `effects::cover` reads
    // them, with the disputed decisions set aside.
    let (missing, (returned, exact)) =
        resolve::on_data_to_decide(connection, actor, &conflict, || {
            let missing = choices::innermost(connection, &conflict)?
                .units
                .ok_or_else(|| AppError::new(ErrorCode::ChoiceNotAvailable))?;
            let covered = resolve::covered_units(connection, &current.record_id, &parts)?;
            Ok((missing, covered))
        })?;
    let left = missing
        .saturating_sub(returned)
        .saturating_sub(exact)
        .max(0);
    i32::try_from(left).map_err(|_| AppError::internal("a count is out of range"))
}

/// A change with the names of records in place of their IDs. A password has no value to show.
fn shown_change(connection: &Connection, change: FigureChange) -> Result<FigureChange, AppError> {
    let shown = |value: Option<SideValue>| {
        if change.field == "password" {
            return Ok(Some(SideValue::Hidden));
        }
        value
            .map(|value| history::named_value(connection, &change.field, value))
            .transpose()
    };
    Ok(FigureChange {
        before: shown(change.before)?,
        after: shown(change.after)?,
        ..change
    })
}

/// What saving `choice` would do. Changes nothing.
pub fn preview(
    connection: &Connection,
    actor: &Actor,
    id: &str,
    token: &str,
    choice: &Choice,
) -> Result<ResolutionPreview, AppError> {
    let outcome = resolve::run(connection, actor, id, token, Mode::Preview, |context| {
        effects::apply(context, choice)
    })?;
    Ok(ResolutionPreview {
        token: outcome.token,
        // Named after the run: the token and the change hold the IDs.
        changes: outcome
            .changes
            .into_iter()
            .map(|change| shown_change(connection, change))
            .collect::<Result<_, _>>()?,
        deletes: outcome.deletes,
        removed_payments: outcome.removed_payments,
        problems: outcome.problems,
    })
}

/// Saves `choice`, with the token of its preview, and returns its history entry. `actor` is the user
/// as they were before: a decision about the last admin may demote or delete them, and the save has
/// succeeded all the same.
pub fn save(
    connection: &Connection,
    actor: &Actor,
    id: &str,
    token: &str,
    choice: &Choice,
) -> Result<HistoryDetails, AppError> {
    let outcome = resolve::run(connection, actor, id, token, Mode::Save, |context| {
        effects::apply(context, choice)
    })?;
    let entry = outcome
        .entry
        .ok_or_else(|| AppError::internal("a saved decision has no entry"))?;
    history::details(connection, actor, &entry)
}

fn iso(at_ms: i64) -> Result<String, AppError> {
    DateTime::from_timestamp_millis(at_ms)
        .map(time::to_bridge)
        .ok_or_else(|| AppError::internal("a time is out of range"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use rusqlite::params;

    use super::*;
    use crate::startup::migrate::{apply_pending, ensure_bookkeeping};

    /// A migrated database with a customer pair, a sale and a user. Rows are written as a migration
    /// writes them, because what is read here does not depend on the log.
    fn database() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        ensure_bookkeeping(&connection).unwrap();
        apply_pending(&connection).unwrap();
        connection
            .pragma_update(None, "foreign_keys", "OFF")
            .unwrap();
        connection
            .execute_batch(
                "UPDATE SyncState SET mode = 'apply';
                 INSERT INTO Customer (id, firstname, lastname, inventoryId, createdAt, updatedAt)
                 VALUES ('ann', 'Ann', 'Lee', 'default', 'now', 'now'),
                        ('bob', 'Bob', 'Ray', 'default', 'now', 'now');
                 INSERT INTO Provider (id, name, inventoryId, createdAt, updatedAt)
                 VALUES ('mill', 'Mill', 'default', 'now', 'now');
                 INSERT INTO Product (id, name, unitPrice, inventoryId, createdAt, updatedAt, isExpirable)
                 VALUES ('rice', 'Rice', 1, 'default', 'now', 'now', 0);
                 INSERT INTO ProductBatch (id, productId, quantity, createdAt)
                 VALUES ('batch', 'rice', 0, 'now');
                 INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate,
                                   discount, createdAt, updatedAt)
                 VALUES ('sale', 'sara', 'bob', 'default', 0, 'now', 'now', 0, 'now', 'now');
                 INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, date, payDueDate,
                                       createdAt, updatedAt, discount)
                 VALUES ('purchase', 'sara', 'mill', 'default', 0, 'now', 'now', 'now', 'now', 0);
                 INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
                 VALUES ('sara', 'Sara', 'Adel', 'sara', 'x', 'admin', 'now', 'now');",
            )
            .unwrap();
        connection
    }

    struct Row<'a> {
        id: &'a str,
        conflict_type: &'a str,
        record_type: &'a str,
        scope: &'a str,
        field: Option<&'a str>,
        since: i64,
        state: &'a str,
    }

    impl Default for Row<'_> {
        fn default() -> Self {
            Self {
                id: "c",
                conflict_type: "field",
                record_type: "Customer",
                scope: "ann",
                field: Some("address"),
                since: 1,
                state: "open",
            }
        }
    }

    fn insert(connection: &Connection, row: Row<'_>) {
        connection
            .execute(
                "INSERT INTO Conflict (id, type, scopeId, field, state, recordType, inventoryId, sinceMs)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'default', ?7)",
                params![
                    row.id,
                    row.conflict_type,
                    row.scope,
                    row.field,
                    row.state,
                    row.record_type,
                    row.since
                ],
            )
            .unwrap();
    }

    fn part(connection: &Connection, conflict: &str, record_type: &str, record: &str, seq: i64) {
        connection
            .execute(
                "INSERT INTO ConflictPart (conflictId, device, seq, role, recordType, recordId)
                 VALUES (?1, 1, ?2, 'held', ?3, ?4)",
                params![conflict, seq, record_type, record],
            )
            .unwrap();
    }

    fn actor(is_admin: bool) -> Actor {
        Actor {
            id: "someone".to_owned(),
            user_name: "someone".to_owned(),
            is_admin,
        }
    }

    fn seen_by(connection: &Connection, is_admin: bool) -> Vec<(String, bool)> {
        visible(connection, &actor(is_admin))
            .unwrap()
            .into_iter()
            .map(|one| (one.id, one.can_resolve))
            .collect()
    }

    fn titles(connection: &Connection) -> Vec<(String, String)> {
        let mut titles: Vec<(String, String)> = visible(connection, &actor(true))
            .unwrap()
            .into_iter()
            .map(|one| (one.id, one.title))
            .collect();
        titles.sort();
        titles
    }

    fn owned<const N: usize>(pairs: [(&str, &str); N]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn an_assistant_sees_no_user_conflict_and_resolves_only_text() {
        let connection = database();
        insert(
            &connection,
            Row {
                id: "text",
                ..Row::default()
            },
        );
        insert(
            &connection,
            Row {
                id: "items",
                conflict_type: "items",
                record_type: "Sale",
                scope: "sale",
                field: Some("items"),
                state: "needs_review",
                ..Row::default()
            },
        );
        insert(
            &connection,
            Row {
                id: "user",
                record_type: "User",
                scope: "sara",
                field: Some("password"),
                ..Row::default()
            },
        );
        insert(
            &connection,
            Row {
                id: "done",
                state: "resolved",
                ..Row::default()
            },
        );

        let owned = |all: &[(&str, bool)]| -> Vec<(String, bool)> {
            all.iter()
                .map(|(id, can)| ((*id).to_owned(), *can))
                .collect()
        };
        assert_eq!(
            seen_by(&connection, true),
            owned(&[("items", true), ("text", true), ("user", true)])
        );
        assert_eq!(
            seen_by(&connection, false),
            owned(&[("items", false), ("text", true)])
        );
        let states: Vec<ConflictState> = visible(&connection, &actor(false))
            .unwrap()
            .into_iter()
            .map(|one| one.state)
            .collect();
        assert_eq!(states, [ConflictState::NeedsReview, ConflictState::Open]);
    }

    #[test]
    fn stock_and_money_come_first_and_then_the_oldest() {
        let connection = database();
        insert(
            &connection,
            Row {
                id: "old-text",
                since: 1,
                ..Row::default()
            },
        );
        insert(
            &connection,
            Row {
                id: "new-text",
                since: 9,
                ..Row::default()
            },
        );
        insert(
            &connection,
            Row {
                id: "new-shortage",
                conflict_type: "shortage",
                record_type: "ProductBatch",
                scope: "batch",
                field: None,
                since: 8,
                ..Row::default()
            },
        );
        insert(
            &connection,
            Row {
                id: "old-price",
                record_type: "Product",
                scope: "rice",
                field: Some("unitPrice"),
                since: 5,
                ..Row::default()
            },
        );
        connection
            .execute(
                "INSERT INTO Conflict (id, type, scopeId, field, state, recordType, sinceMs,
                                       originalType, originalField)
                 VALUES ('again', 'resolution', 'sale', 'items', 'open', 'Sale', 7, 'items', 'items')",
                [],
            )
            .unwrap();

        let order: Vec<String> = seen_by(&connection, true)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            order,
            ["old-price", "again", "new-shortage", "old-text", "new-text"]
        );
    }

    #[test]
    fn the_group_of_every_type() {
        for conflict_type in [
            "shortage",
            "items",
            "count_correction",
            "paid_correction",
            "payment_range",
            "combined_rule",
        ] {
            assert_eq!(group(conflict_type, None, None), Group::StockAndMoney);
            let original = Some((conflict_type, None));
            assert_eq!(group("resolution", None, original), Group::StockAndMoney);
        }
        for field in ["unitPrice", "discount"] {
            assert_eq!(group("field", Some(field), None), Group::StockAndMoney);
        }
        for conflict_type in [
            "field",
            "edit_delete",
            "add_delete",
            "duplicate_username",
            "duplicate_phone",
            "last_admin",
            "last_inventory",
            "a_newer_type",
        ] {
            assert_eq!(group(conflict_type, Some("name"), None), Group::Other);
        }
    }

    /// A dispute over a dispute has the class and group of the conflict it began with.
    #[test]
    fn a_dispute_over_a_dispute_follows_the_chain_to_its_original() {
        let connection = database();
        let dispute = |id: &str, record_type: &str, state: &str, of: [&str; 3]| {
            connection
                .execute(
                    "INSERT INTO Conflict (id, type, scopeId, field, state, recordType, sinceMs,
                                           originalId, originalType, originalField)
                     VALUES (?1, 'resolution', 'ann', ?5, ?2, ?3, ?6, ?4, ?7, ?5)",
                    params![id, state, record_type, of[0], of[2], id.len() as i64, of[1]],
                )
                .unwrap();
        };
        // Three deep over an address, two deep over a shortage, and one whose chain is broken.
        dispute("a1", "Customer", "resolved", ["gone", "field", "address"]);
        dispute(
            "a22",
            "Customer",
            "resolved",
            ["a1", "resolution", "address"],
        );
        dispute("a333", "Customer", "open", ["a22", "resolution", "address"]);
        dispute(
            "s4444",
            "ProductBatch",
            "resolved",
            ["gone", "shortage", ""],
        );
        dispute(
            "s55555",
            "ProductBatch",
            "open",
            ["s4444", "resolution", ""],
        );
        dispute(
            "x666666",
            "Customer",
            "open",
            ["gone", "resolution", "address"],
        );

        assert_eq!(
            seen_by(&connection, false),
            [
                ("s55555".to_owned(), false),
                ("a333".to_owned(), true),
                ("x666666".to_owned(), false)
            ]
        );
        let groups: Vec<Group> = visible(&connection, &actor(true))
            .unwrap()
            .into_iter()
            .map(|one| one.group)
            .collect();
        assert_eq!(groups, [Group::StockAndMoney, Group::Other, Group::Other]);
    }

    #[test]
    fn a_title_is_the_current_name() {
        let connection = database();
        for (id, record_type, scope) in [
            ("batch", "ProductBatch", "batch"),
            ("customer", "Customer", "ann"),
            ("inventory", "Inventory", "default"),
            ("product", "Product", "rice"),
            ("provider", "Provider", "mill"),
            ("purchase", "Purchase", "purchase"),
            ("sale", "Sale", "sale"),
            ("user", "User", "sara"),
            ("vanished", "Customer", "nobody"),
        ] {
            insert(
                &connection,
                Row {
                    id,
                    record_type,
                    scope,
                    ..Row::default()
                },
            );
        }
        connection
            .execute_batch("UPDATE Customer SET firstname = 'Anne' WHERE id = 'ann'")
            .unwrap();
        let shop: String = connection
            .query_row(
                "SELECT name FROM Inventory WHERE id = 'default'",
                [],
                |row| row.get(0),
            )
            .unwrap();

        assert_eq!(
            titles(&connection),
            owned([
                ("batch", "Rice"),
                ("customer", "Anne Lee"),
                ("inventory", &shop),
                ("product", "Rice"),
                ("provider", "Mill"),
                ("purchase", "Mill"),
                ("sale", "Bob Ray"),
                ("user", "Sara Adel"),
                ("vanished", ""),
            ])
        );
    }

    /// Duplicates and the last admin are about a scope, not one record: the records of their sides name
    /// them, each once.
    #[test]
    fn a_conflict_between_records_is_titled_with_their_names() {
        let connection = database();
        insert(
            &connection,
            Row {
                id: "phone",
                conflict_type: "duplicate_phone",
                scope: "default",
                field: Some("phone"),
                ..Row::default()
            },
        );
        for (record, seq) in [("bob", 1), ("ann", 2), ("bob", 3)] {
            part(&connection, "phone", "Customer", record, seq);
        }
        insert(
            &connection,
            Row {
                id: "admin",
                conflict_type: "last_admin",
                record_type: "User",
                scope: "User",
                field: None,
                ..Row::default()
            },
        );
        part(&connection, "admin", "User", "sara", 1);

        assert_eq!(
            titles(&connection),
            owned([("admin", "Sara Adel"), ("phone", "Ann Lee, Bob Ray")])
        );
    }

    #[test]
    fn the_inventory_is_named_while_it_exists() {
        let connection = database();
        insert(&connection, Row::default());
        let found = visible(&connection, &actor(true)).unwrap().remove(0);
        assert_eq!(found.inventory_id.as_deref(), Some("default"));
        assert!(found.inventory_name.is_some());

        connection.execute_batch("DELETE FROM Inventory").unwrap();
        let found = visible(&connection, &actor(true)).unwrap().remove(0);
        assert_eq!(found.inventory_name, None);
    }

    #[test]
    fn devices_are_this_one_and_the_others_numbered_when_several() {
        let connection = database();
        connection
            .execute_batch(
                "INSERT INTO Device (localId, deviceId) VALUES (1, 'b'), (2, 'a');
                 INSERT INTO DeviceSelf (id, device, lastSeq) VALUES (1, 2, 0);",
            )
            .unwrap();
        let this = DeviceLabel {
            kind: DeviceKind::This,
            number: None,
        };
        let other = |number| DeviceLabel {
            kind: DeviceKind::Other,
            number,
        };

        let labels = DeviceLabels::load(&connection).unwrap();
        assert_eq!((labels.of(1), labels.of(2)), (other(None), this));

        connection
            .execute_batch("INSERT INTO Device (localId, deviceId) VALUES (3, 'c')")
            .unwrap();
        let labels = DeviceLabels::load(&connection).unwrap();
        assert_eq!(
            (labels.of(1), labels.of(2), labels.of(3)),
            (other(Some(1)), this, other(Some(2)))
        );
    }
}
