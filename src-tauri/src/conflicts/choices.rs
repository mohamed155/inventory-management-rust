//! Which choices a conflict has, what each can be applied to, and why one isn't available (spec 012
//! FR-020, FR-025, the format contract "Every type and choice"). Read only.

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use crate::error::{AppError, ErrorCode};
use crate::sync::actor::Actor;
use crate::sync::conflicts::{self, Conflict, ConflictPart, ConflictType, NEEDS_REVIEW, OPEN};
use crate::sync::format::{Change, Operation};
use crate::sync::replay::permission;
use crate::time;

use super::{ChoiceOption, ChoiceTarget};

/// How many disputes over disputes are followed (the format's limit).
const MAX_ORIGINALS: usize = 8;

/// As the total rule in replay.
const MONEY_TOLERANCE: f64 = 0.005;

/// The key a choice names a side by: the change that made it.
pub fn side_key(device_id: &str, seq: i64) -> String {
    format!("{device_id}:{seq}")
}

/// The choices of `conflict` for `actor`, empty when the user may not decide it or the app does not
/// know its type. A choice that can't be made now is listed with the reason.
///
/// The `confirm` flag of `cover` says that a part may cancel a sale.
pub fn options(
    connection: &Connection,
    conflict: &Conflict,
    actor: &Actor,
) -> Result<Vec<ChoiceOption>, AppError> {
    let Some(conflict_type) = known(&conflict.conflict_type) else {
        return Ok(Vec::new());
    };
    let originals = originals(connection, conflict)?;
    let innermost = originals.last().unwrap_or(conflict);
    let record_type: String = connection.query_row(
        "SELECT recordType FROM Conflict WHERE id = ?1",
        [&conflict.id],
        |row| row.get(0),
    )?;
    let original = originals
        .last()
        .map(|one| (one.conflict_type.as_str(), one.field.as_deref()));
    let class = permission::class(
        &conflict.conflict_type,
        &record_type,
        conflict.field.as_deref(),
        original,
    );
    if !class.resolvable_by(actor.is_admin) {
        return Ok(Vec::new());
    }
    if conflict.state == NEEDS_REVIEW {
        return Ok(vec![confirm(connection, innermost)?]);
    }
    if conflict.state != OPEN {
        return Ok(Vec::new());
    }
    if conflict_type != ConflictType::Resolution {
        return of_type(connection, conflict, conflict_type);
    }
    // Either decision, or any choice of what was decided about.
    let adopt = choice("adopt", side_targets(conflict, |_| true), None);
    let mut choices = vec![ChoiceOption {
        confirm: crate::sync::resolve::may_remove(connection, conflict)?,
        ..adopt
    }];
    if let Some(innermost) = originals.last() {
        if let Some(kind) = known(&innermost.conflict_type) {
            if kind != ConflictType::Resolution {
                let again = of_type(connection, innermost, kind)?;
                choices.extend(again);
            }
        }
    }
    Ok(choices)
}

/// The conflict that `conflict` is about in the end: itself, or the original of a dispute as far
/// back as it is stored.
pub(crate) fn innermost(
    connection: &Connection,
    conflict: &Conflict,
) -> Result<Conflict, AppError> {
    Ok(originals(connection, conflict)?
        .pop()
        .unwrap_or_else(|| conflict.clone()))
}

fn known(conflict_type: &str) -> Option<ConflictType> {
    use ConflictType as T;
    [
        T::Field,
        T::EditDelete,
        T::Items,
        T::CountCorrection,
        T::PaidCorrection,
        T::DuplicateUsername,
        T::DuplicatePhone,
        T::LastAdmin,
        T::LastInventory,
        T::PaymentRange,
        T::AddDelete,
        T::CombinedRule,
        T::Shortage,
        T::Resolution,
    ]
    .into_iter()
    .find(|one| one.as_str() == conflict_type)
}

/// The originals of a dispute, the nearest first; the last one is no dispute when the chain can be
/// followed. Empty for any other conflict.
fn originals(connection: &Connection, conflict: &Conflict) -> Result<Vec<Conflict>, AppError> {
    let mut found: Vec<Conflict> = Vec::new();
    let mut id = conflict.id.clone();
    while found.len() < MAX_ORIGINALS {
        let original: Option<String> = connection
            .query_row(
                "SELECT originalId FROM Conflict o WHERE id = ?1
                     AND EXISTS (SELECT 1 FROM Conflict WHERE id = o.originalId)",
                [&id],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        let Some(original) = original else {
            break;
        };
        found.push(conflicts::conflict(connection, &original)?);
        id = original;
    }
    Ok(found)
}

/// The choices of an open conflict that is no dispute (the format contract's table).
fn of_type(
    connection: &Connection,
    conflict: &Conflict,
    conflict_type: ConflictType,
) -> Result<Vec<ChoiceOption>, AppError> {
    let record = conflict.scope_id.as_str();
    let record_type: String = connection.query_row(
        "SELECT recordType FROM Conflict WHERE id = ?1",
        [&conflict.id],
        |row| row.get(0),
    )?;
    let record_type = record_type.as_str();
    let sides = || side_targets(conflict, |part| part.record_id == record);
    // A normal edit, filled with one of the sides.
    let edit = || {
        let reason = missing(connection, record_type, record)?;
        Ok::<_, AppError>(choice("edit", sides(), reason))
    };
    let keep = || choice("keep", Vec::new(), None);
    let keep_side = || {
        let sides = sides();
        let reason = none_of(&sides);
        choice("keep_side", sides, reason)
    };
    Ok(match conflict_type {
        ConflictType::Field => {
            let reason = missing(connection, record_type, record)?;
            vec![choice("value", sides(), reason)]
        }
        ConflictType::EditDelete => {
            let reason = delete_refusal(connection, record_type, record)?;
            vec![keep(), confirmed(choice("delete", Vec::new(), reason))]
        }
        ConflictType::Items => vec![
            keepable(connection, conflict, record_type, record, keep_side())?,
            edit()?,
        ],
        ConflictType::CountCorrection => {
            vec![
                keep_side(),
                entered(connection, "count", record_type, record)?,
            ]
        }
        ConflictType::PaidCorrection => {
            vec![
                keep_side(),
                entered(connection, "amount", record_type, record)?,
            ]
        }
        ConflictType::CombinedRule => vec![keep(), edit()?],
        ConflictType::DuplicatePhone | ConflictType::DuplicateUsername => {
            let records = side_records(connection, conflict, record_type)?;
            let reason = none_of(&records);
            vec![choice("assign", records, reason)]
        }
        ConflictType::LastAdmin => vec![keep(), promote(connection, conflict)?],
        ConflictType::LastInventory => {
            let gone = deleted_sides(connection, conflict)?
                .iter()
                .map(|id| {
                    let title = logged_name(connection, id)?;
                    Ok(target("Inventory", id, title, None))
                })
                .collect::<Result<Vec<_>, AppError>>()?;
            let kept = held_records(conflict);
            let others: i64 =
                connection.query_row("SELECT COUNT(*) FROM Inventory", [], |row| row.get(0))?;
            let delete_reason = (others <= 1).then_some(ErrorCode::LastInventory);
            let swap_reason = none_of(&gone);
            vec![
                keep(),
                confirmed(choice("swap", gone, swap_reason)),
                confirmed(choice(
                    "delete",
                    existing(connection, "Inventory", &kept)?,
                    delete_reason,
                )),
            ]
        }
        ConflictType::PaymentRange => payment_range(connection, record_type, record)?,
        ConflictType::AddDelete => {
            let mut choices = vec![keep()];
            if matches!(record_type, "Customer" | "Provider") {
                let others = others(connection, record_type, record)?;
                // A move that moves nothing is refused: that is a plain delete.
                let referred = delete_refusal(connection, record_type, record)?.is_some();
                let reason = none_of(&others)
                    .or_else(|| (!referred).then_some(ErrorCode::ChoiceNotAvailable));
                choices.push(confirmed(choice("move", others, reason)));
            }
            if record_type == "Inventory" {
                let reason = delete_refusal(connection, record_type, record)?;
                choices.push(confirmed(choice("delete", Vec::new(), reason)));
            }
            choices
        }
        ConflictType::Shortage => vec![cover(connection, conflict)?],
        // `options` handles a dispute, whose originals are never disputes here.
        ConflictType::Resolution => Vec::new(),
    })
}

fn choice(kind: &str, options: Vec<ChoiceTarget>, reason: Option<ErrorCode>) -> ChoiceOption {
    ChoiceOption {
        kind: kind.to_owned(),
        available: reason.is_none(),
        reason,
        options,
        confirm: false,
    }
}

/// `choice`, which cancels, deletes or removes a payment (FR-028).
fn confirmed(choice: ChoiceOption) -> ChoiceOption {
    ChoiceOption {
        confirm: true,
        ..choice
    }
}

fn none_of(targets: &[ChoiceTarget]) -> Option<ErrorCode> {
    targets.is_empty().then_some(ErrorCode::ChoiceNotAvailable)
}

fn target(record_type: &str, id: &str, title: String, amount: Option<f64>) -> ChoiceTarget {
    ChoiceTarget {
        record_type: record_type.to_owned(),
        id: id.to_owned(),
        title,
        amount,
        date: None,
        total: None,
        production_date: None,
        expiration_date: None,
        reason: None,
    }
}

/// `keep_side` of an items conflict with the sides that can't be kept marked: the total rule refuses
/// a side whose lines come to less than the discount (FR-025). The choice stays while one side can be.
fn keepable(
    connection: &Connection,
    conflict: &Conflict,
    record_type: &str,
    id: &str,
    mut choice: ChoiceOption,
) -> Result<ChoiceOption, AppError> {
    let query = match record_type {
        "Sale" => "SELECT COALESCE(discount, 0) FROM Sale WHERE id = ?1",
        "Purchase" => "SELECT COALESCE(discount, 0) FROM Purchase WHERE id = ?1",
        _ => return Ok(choice),
    };
    let Some(discount) = connection
        .query_row(query, [id], |row| row.get::<_, f64>(0))
        .optional()?
    else {
        return Ok(choice);
    };
    for target in &mut choice.options {
        let part = conflict
            .parts
            .iter()
            .find(|part| part.record_id == id && side_key(&part.device_id, part.seq) == target.id);
        let Some(part) = part else {
            continue;
        };
        let below = operations(connection, part)?.iter().any(|operation| {
            matches!(operation, Operation::Items(items) if items.id == id
                && items.lines.iter()
                    .map(|line| line.quantity as f64 * line.unit_price)
                    .sum::<f64>()
                    - discount
                    < -MONEY_TOLERANCE)
        });
        target.reason = below.then_some(ErrorCode::ChoiceNotAvailable);
    }
    if choice.available && choice.options.iter().all(|one| one.reason.is_some()) {
        choice.available = false;
        choice.reason = Some(ErrorCode::ChoiceNotAvailable);
    }
    Ok(choice)
}

/// A stored date as the dialog gets it; `None` for none and for one that cannot be read.
fn shown_date(value: SqlValue) -> Option<String> {
    time::parse_db(&value).ok().map(time::to_bridge)
}

/// A sale that can give up `units`, with its date and total.
pub(crate) fn sale_target(
    connection: &Connection,
    id: &str,
    units: i64,
) -> Result<ChoiceTarget, AppError> {
    let title = name(connection, "Sale", id)?.unwrap_or_default();
    let date = connection
        .query_row("SELECT date FROM Sale WHERE id = ?1", [id], |row| {
            row.get::<_, SqlValue>(0)
        })
        .optional()?;
    Ok(ChoiceTarget {
        date: date.and_then(shown_date),
        total: money(connection, "Sale", id)?.map(|(_, total)| total as f64 / 100.0),
        ..target("Sale", id, title, Some(units as f64))
    })
}

/// The batch `target` with its production and expiration dates.
fn dated(connection: &Connection, target: ChoiceTarget) -> Result<ChoiceTarget, AppError> {
    let dates = connection
        .query_row(
            "SELECT productionDate, expirationDate FROM ProductBatch WHERE id = ?1",
            [&target.id],
            |row| Ok((row.get::<_, SqlValue>(0)?, row.get::<_, SqlValue>(1)?)),
        )
        .optional()?;
    let Some((production, expiration)) = dates else {
        return Ok(target);
    };
    Ok(ChoiceTarget {
        production_date: shown_date(production),
        expiration_date: shown_date(expiration),
        ..target
    })
}

/// The other batches of the product of `batch` that have stock, with their stock.
pub(crate) fn other_batches(
    connection: &Connection,
    batch: &str,
) -> Result<Vec<ChoiceTarget>, AppError> {
    let found = connection
        .prepare(
            "SELECT o.id, p.name, o.quantity FROM ProductBatch b
             JOIN ProductBatch o ON o.productId = b.productId AND o.id <> b.id
             JOIN Product p ON p.id = o.productId
             WHERE b.id = ?1 AND o.quantity > 0 ORDER BY o.createdAt, o.id",
        )?
        .query_map([batch], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    found
        .into_iter()
        .map(|(id, title, quantity)| {
            let one = target("ProductBatch", &id, title, Some(quantity as f64));
            dated(connection, one)
        })
        .collect()
}

/// The sides that take part and pass `wanted`, one for each change, titled by their user.
fn side_targets(conflict: &Conflict, wanted: impl Fn(&ConflictPart) -> bool) -> Vec<ChoiceTarget> {
    let mut found: Vec<ChoiceTarget> = Vec::new();
    for part in conflict
        .parts
        .iter()
        .filter(|part| part.role != "involved" && wanted(part))
    {
        let key = side_key(&part.device_id, part.seq);
        if !found.iter().any(|one| one.id == key) {
            let user = part.user_name.clone().unwrap_or_default();
            found.push(target("Side", &key, user, None));
        }
    }
    found
}

/// The current name of a record, or `None` when it is gone.
fn name(connection: &Connection, record_type: &str, id: &str) -> Result<Option<String>, AppError> {
    let query = match record_type {
        "User" => "SELECT firstname || ' ' || lastname FROM User WHERE id = ?1",
        "Inventory" => "SELECT name FROM Inventory WHERE id = ?1",
        "Customer" => "SELECT firstname || ' ' || lastname FROM Customer WHERE id = ?1",
        "Provider" => "SELECT name FROM Provider WHERE id = ?1",
        "Product" => "SELECT name FROM Product WHERE id = ?1",
        "ProductBatch" => {
            "SELECT p.name FROM ProductBatch b JOIN Product p ON p.id = b.productId WHERE b.id = ?1"
        }
        "Sale" => {
            "SELECT c.firstname || ' ' || c.lastname FROM Sale s
             JOIN Customer c ON c.id = s.customerId WHERE s.id = ?1"
        }
        "Purchase" => {
            "SELECT r.name FROM Purchase s JOIN Provider r ON r.id = s.providerId WHERE s.id = ?1"
        }
        _ => return Ok(None),
    };
    Ok(connection
        .query_row(query, [id], |row| row.get(0))
        .optional()?)
}

fn missing(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Option<ErrorCode>, AppError> {
    Ok(name(connection, record_type, id)?
        .is_none()
        .then_some(ErrorCode::NotFound))
}

/// The records of `ids` that exist.
fn existing(
    connection: &Connection,
    record_type: &str,
    ids: &[String],
) -> Result<Vec<ChoiceTarget>, AppError> {
    let mut found = Vec::new();
    for id in ids {
        if let Some(title) = name(connection, record_type, id)? {
            found.push(target(record_type, id, title, None));
        }
    }
    Ok(found)
}

fn distinct<'a>(ids: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut ids: Vec<String> = ids.cloned().collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The records of the sides of a duplicate.
fn side_records(
    connection: &Connection,
    conflict: &Conflict,
    record_type: &str,
) -> Result<Vec<ChoiceTarget>, AppError> {
    let ids = distinct(
        conflict
            .parts
            .iter()
            .filter(|part| part.role != "involved" && part.record_type == record_type)
            .map(|part| &part.record_id),
    );
    existing(connection, record_type, &ids)
}

fn held_records(conflict: &Conflict) -> Vec<String> {
    distinct(
        conflict
            .parts
            .iter()
            .filter(|part| part.role == "held")
            .map(|part| &part.record_id),
    )
}

/// The inventories that the other sides deleted.
fn deleted_sides(connection: &Connection, conflict: &Conflict) -> Result<Vec<String>, AppError> {
    let mut gone = Vec::new();
    for id in distinct(
        conflict
            .parts
            .iter()
            .filter(|part| part.role != "involved" && part.record_type == "Inventory")
            .map(|part| &part.record_id),
    ) {
        if name(connection, "Inventory", &id)?.is_none() {
            gone.push(id);
        }
    }
    Ok(gone)
}

/// The last name the log gave an inventory, which is gone. Empty for one that no change named, as the
/// built-in one that was never renamed.
fn logged_name(connection: &Connection, id: &str) -> Result<String, AppError> {
    let mut statement = connection.prepare(
        "SELECT c.payload FROM \"Change\" c WHERE c.status = 'ready' AND (c.device, c.seq) IN
             (SELECT device, seq FROM ChangeTouch WHERE recordType = 'Inventory' AND recordId = ?1)
         ORDER BY c.clockMs, c.counter",
    )?;
    let mut rows = statement.query([id])?;
    let unreadable = |_| AppError::internal("a stored change cannot be read");
    let mut name = String::new();
    while let Some(row) = rows.next()? {
        let payload: Vec<u8> = row.get(0)?;
        let change = Change::from_stored(&payload).map_err(unreadable)?;
        for operation in change.envelope.effects().map_err(unreadable)? {
            let written = match operation {
                Operation::Create {
                    record_type,
                    id: written,
                    mut fields,
                } if record_type == "Inventory" && written == id => fields.remove("name"),
                Operation::Set {
                    record_type,
                    id: written,
                    mut fields,
                } if record_type == "Inventory" && written == id => {
                    fields.remove("name").map(|field| field.value)
                }
                _ => None,
            };
            if let Some(Value::String(written)) = written {
                name = written;
            }
        }
    }
    Ok(name)
}

/// Why normal work would refuse to delete the record now.
fn delete_refusal(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Option<ErrorCode>, AppError> {
    if let Some(reason) = missing(connection, record_type, id)? {
        return Ok(Some(reason));
    }
    let (query, code) = match record_type {
        "Customer" => (
            "SELECT EXISTS (SELECT 1 FROM Sale WHERE customerId = ?1)",
            ErrorCode::CustomerHasSales,
        ),
        "Provider" => (
            "SELECT EXISTS (SELECT 1 FROM Purchase WHERE providerId = ?1)",
            ErrorCode::ProviderHasPurchases,
        ),
        "Product" => (
            "SELECT EXISTS (SELECT 1 FROM ProductBatch WHERE productId = ?1)",
            ErrorCode::ProductInUse,
        ),
        "ProductBatch" => (
            "SELECT EXISTS (SELECT 1 FROM PurchaseItem WHERE batchId = ?1)
                 OR EXISTS (SELECT 1 FROM SaleItem WHERE batchId = ?1)",
            ErrorCode::BatchInUse,
        ),
        "Purchase" => (
            "SELECT EXISTS (SELECT 1 FROM PurchaseItem i JOIN ProductBatch b ON b.id = i.batchId
                 WHERE i.purchaseId = ?1 GROUP BY i.batchId HAVING b.quantity < SUM(i.quantity))",
            ErrorCode::PurchaseStockSold,
        ),
        "User" => {
            let last: bool = connection.query_row(
                "SELECT role = 'admin' AND (SELECT COUNT(*) FROM User WHERE role = 'admin') <= 1
                 FROM User WHERE id = ?1",
                [id],
                |row| row.get(0),
            )?;
            if last {
                return Ok(Some(ErrorCode::LastAdminDelete));
            }
            return user_records(connection, id);
        }
        "Inventory" => (
            "SELECT (SELECT COUNT(*) FROM Inventory) <= 1 AND ?1 IS NOT NULL",
            ErrorCode::LastInventory,
        ),
        _ => return Ok(None),
    };
    let refused: bool = connection.query_row(query, [id], |row| row.get(0))?;
    Ok(refused.then_some(code))
}

/// A number the user enters, with what applies now.
fn entered(
    connection: &Connection,
    kind: &str,
    record_type: &str,
    id: &str,
) -> Result<ChoiceOption, AppError> {
    let targets = match record_type {
        "ProductBatch" => figure(
            connection,
            record_type,
            id,
            "SELECT quantity FROM ProductBatch WHERE id = ?1",
        )?,
        "Sale" => figure(
            connection,
            record_type,
            id,
            "SELECT paidAmount FROM Sale WHERE id = ?1",
        )?,
        "Purchase" => figure(
            connection,
            record_type,
            id,
            "SELECT paidAmount FROM Purchase WHERE id = ?1",
        )?,
        _ => Vec::new(),
    };
    let reason = targets.is_empty().then_some(ErrorCode::NotFound);
    Ok(choice(kind, targets, reason))
}

/// The record with the number `query` reads for it, or nothing when it is gone.
fn figure(
    connection: &Connection,
    record_type: &str,
    id: &str,
    query: &str,
) -> Result<Vec<ChoiceTarget>, AppError> {
    let amount: Option<f64> = connection
        .query_row(query, [id], |row| row.get(0))
        .optional()?;
    let Some(amount) = amount else {
        return Ok(Vec::new());
    };
    let title = name(connection, record_type, id)?.unwrap_or_default();
    Ok(vec![target(record_type, id, title, Some(amount))])
}

/// The users who may become admin, and the admins whose held change then applies.
fn promote(connection: &Connection, conflict: &Conflict) -> Result<ChoiceOption, AppError> {
    let held = held_records(conflict);
    // Whether the held change deletes, which is confirmed, and whether that is refused. A demotion is
    // neither.
    let mut deleting = false;
    let mut reason = None;
    for part in conflict.parts.iter().filter(|part| part.role == "held") {
        if deletes_record(connection, part)? {
            deleting = true;
            // The new admin comes first, so only the user's records can refuse the delete.
            reason = reason.or(user_records(connection, &part.record_id)?);
        }
    }
    let admins = existing(connection, "User", &held)?;
    let candidates: Vec<String> = connection
        // There must stay an admin who can sign in (data-model.md "Rules" 7). A held username signs
        // in under the name it claimed.
        .prepare(
            "SELECT id FROM User WHERE role <> 'admin'
                 AND NOT EXISTS (SELECT 1 FROM SignInBlock
                     WHERE userId = User.id AND reason <> 'username_held')
             ORDER BY firstname, lastname, id",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|id| !held.contains(id))
        .collect();
    let mut targets = existing(connection, "User", &candidates)?;
    let reason = reason
        .or_else(|| none_of(&targets))
        .or_else(|| none_of(&admins));
    targets.extend(admins.into_iter().map(|admin| ChoiceTarget {
        record_type: "HeldUser".to_owned(),
        ..admin
    }));
    Ok(ChoiceOption {
        confirm: deleting,
        ..choice("promote", targets, reason)
    })
}

/// `USER_HAS_RECORDS` for a user that sales or purchases name.
fn user_records(connection: &Connection, id: &str) -> Result<Option<ErrorCode>, AppError> {
    let has_records: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM Sale WHERE userId = ?1)
             OR EXISTS (SELECT 1 FROM Purchase WHERE userId = ?1)",
        [id],
        |row| row.get(0),
    )?;
    Ok(has_records.then_some(ErrorCode::UserHasRecords))
}

/// What the change of a side does.
fn operations(connection: &Connection, part: &ConflictPart) -> Result<Vec<Operation>, AppError> {
    let payload: Vec<u8> = connection.query_row(
        "SELECT c.payload FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE d.deviceId = ?1 AND c.seq = ?2",
        rusqlite::params![part.device_id, part.seq],
        |row| row.get(0),
    )?;
    let unreadable = |_| AppError::internal("a stored change cannot be read");
    Change::from_stored(&payload)
        .map_err(unreadable)?
        .envelope
        .effects()
        .map_err(unreadable)
}

/// Whether the change of a side deletes its record.
fn deletes_record(connection: &Connection, part: &ConflictPart) -> Result<bool, AppError> {
    Ok(operations(connection, part)?.iter().any(|operation| {
        matches!(operation, Operation::Delete(delete)
            if delete.record_type == part.record_type && delete.id == part.record_id)
    }))
}

/// The other customers or providers of the same inventory.
fn others(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Vec<ChoiceTarget>, AppError> {
    let query = if record_type == "Customer" {
        "SELECT id FROM Customer WHERE id <> ?1
         AND inventoryId = (SELECT inventoryId FROM Customer WHERE id = ?1)
         ORDER BY firstname, lastname, id"
    } else {
        "SELECT id FROM Provider WHERE id <> ?1
         AND inventoryId = (SELECT inventoryId FROM Provider WHERE id = ?1)
         ORDER BY name, id"
    };
    let ids: Vec<String> = connection
        .prepare(query)?
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    existing(connection, record_type, &ids)
}

/// The paid amount and total of a sale or purchase, in cents.
fn money(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Option<(i64, i64)>, AppError> {
    let query = match record_type {
        "Sale" => {
            "SELECT CAST(ROUND(s.paidAmount * 100) AS INTEGER),
                CAST(ROUND((COALESCE((SELECT SUM(quantity * unitPrice) FROM SaleItem
                    WHERE saleId = s.id), 0) - COALESCE(s.discount, 0)) * 100) AS INTEGER)
             FROM Sale s WHERE s.id = ?1"
        }
        "Purchase" => {
            "SELECT CAST(ROUND(s.paidAmount * 100) AS INTEGER),
                CAST(ROUND((COALESCE((SELECT SUM(quantity * unitPrice) FROM PurchaseItem
                    WHERE purchaseId = s.id), 0) - COALESCE(s.discount, 0)) * 100) AS INTEGER)
             FROM Purchase s WHERE s.id = ?1"
        }
        _ => return Ok(None),
    };
    Ok(connection
        .query_row(query, [id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?)
}

/// Remove, record as returned or correct the record, by whether the paid amount is above the total or
/// below 0.
fn payment_range(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Vec<ChoiceOption>, AppError> {
    let Some((paid, total)) = money(connection, record_type, id)? else {
        return Ok(vec![choice("edit", Vec::new(), Some(ErrorCode::NotFound))]);
    };
    let below = paid < 0;
    let column = if record_type == "Sale" {
        "saleId"
    } else {
        "purchaseId"
    };
    // The entries that pushed the amount out of range and can still be removed, as `remove_payment`
    // allows: below 0 the negative ones, above the total the positive ones.
    let mut statement = connection.prepare(&format!(
        "SELECT p.id, p.amountCents, p.userName, p.createdAt FROM Payment p
         WHERE p.{column} = ?1 AND p.purpose IS NOT 'removed'
             AND CASE WHEN ?2 THEN p.amountCents < 0 ELSE p.amountCents > 0 END
             AND NOT EXISTS (SELECT 1 FROM AppliedAmount a WHERE a.recordId = p.id AND a.held = 1)
             AND NOT EXISTS (SELECT 1 FROM Payment r
                 LEFT JOIN AppliedAmount a ON a.recordId = r.id
                 WHERE r.{column} = ?1 AND r.removesId = p.id AND COALESCE(a.held, 0) = 0)
         ORDER BY p.createdAt, p.rowid"
    ))?;
    let payments = statement
        .query_map(rusqlite::params![id, below], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, SqlValue>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(|(payment, cents, user, made)| {
            let amount = Some(cents as f64 / 100.0);
            ChoiceTarget {
                date: shown_date(made),
                ..target("Payment", &payment, user.unwrap_or_default(), amount)
            }
        })
        .collect::<Vec<_>>();
    let reason = none_of(&payments);
    let remove = confirmed(choice("remove", payments, reason));
    let title = name(connection, record_type, id)?.unwrap_or_default();
    if below {
        let now = target(record_type, id, title, Some(paid as f64 / 100.0));
        return Ok(vec![remove, choice("amount", vec![now], None)]);
    }
    let extra = paid - total;
    let over = (extra > 0).then(|| target(record_type, id, title, Some(extra as f64 / 100.0)));
    let over: Vec<ChoiceTarget> = over.into_iter().collect();
    let reason = none_of(&over);
    Ok(vec![
        remove,
        choice("returned", over, reason),
        choice("edit", Vec::new(), None),
    ])
}

/// The sales of a shortage that still hold units of the batch, and the other batches of the product
/// that have stock. Handing the goods over needs neither.
fn cover(connection: &Connection, conflict: &Conflict) -> Result<ChoiceOption, AppError> {
    let batch = conflict.scope_id.as_str();
    let mut targets = Vec::new();
    let sales = distinct(
        conflict
            .parts
            .iter()
            .filter(|part| part.role != "involved" && part.record_type == "Sale")
            .map(|part| &part.record_id),
    );
    for sale in &sales {
        let units: Option<i64> = connection.query_row(
            "SELECT SUM(quantity) FROM SaleItem WHERE saleId = ?1 AND batchId = ?2",
            [sale.as_str(), batch],
            |row| row.get(0),
        )?;
        if let Some(units) = units {
            targets.push(sale_target(connection, sale, units)?);
        }
    }
    let cancels = !targets.is_empty();
    targets.extend(other_batches(connection, batch)?);
    Ok(ChoiceOption {
        confirm: cancels,
        ..choice("cover", targets, None)
    })
}

/// Checking a decision again. For a shortage the admin can enter the real count of each batch the
/// decision touched (FR-047a), the conflict's own batch first.
fn confirm(connection: &Connection, innermost: &Conflict) -> Result<ChoiceOption, AppError> {
    let mut targets = Vec::new();
    if innermost.conflict_type == ConflictType::Shortage.as_str() {
        let mut batches = vec![innermost.scope_id.clone()];
        // What a decision records is linked to the conflict it was made on: this one, one of its
        // originals, or a dispute over any of those. The rows of a decision that doesn't count are
        // kept with nothing applied.
        let mut moved = connection.prepare(
            "WITH RECURSIVE decided(id, depth) AS (
                 SELECT ?1, 0
                 UNION
                 SELECT c.id, decided.depth + 1 FROM decided
                 JOIN Conflict c ON c.originalId = decided.id WHERE decided.depth < ?2
             )
             SELECT DISTINCT m.batchId FROM StockMovement m
             WHERE m.conflictId IN (SELECT id FROM decided)
                 AND NOT EXISTS (SELECT 1 FROM AppliedAmount a
                     WHERE a.recordId = m.id AND a.held = 1)
             ORDER BY m.batchId",
        )?;
        for batch in moved.query_map(
            rusqlite::params![innermost.id, MAX_ORIGINALS as i64],
            |row| row.get::<_, String>(0),
        )? {
            let batch = batch?;
            if !batches.contains(&batch) {
                batches.push(batch);
            }
        }
        for batch in &batches {
            for one in figure(
                connection,
                "ProductBatch",
                batch,
                "SELECT quantity FROM ProductBatch WHERE id = ?1",
            )? {
                targets.push(dated(connection, one)?);
            }
        }
    }
    Ok(choice("confirm", targets, None))
}
