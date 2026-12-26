//! Which records a save or a received set affects, and the changes their replay needs (spec 011,
//! research R4). Only sales, purchases, batches, products, customers and providers are replayed by
//! themselves:
//!
//! - an affected sale or purchase affects every batch it ever moved;
//! - an affected batch needs the whole history of every sale and purchase that touches it, since any of
//!   their changes can decide whether a movement is held. They are only read;
//! - an affected product, customer or provider needs its own writes. A phone also depends on what others
//!   hold, so the caller replays everything when the result would change one (spec 012, research R7);
//! - a resolution affects the record its conflict is about, since whether it counts depends on every
//!   resolution of that conflict, and every record it writes, since it may stop counting.
//!
//! Anything that another record's result can depend on is not selected, and the whole log is replayed:
//! a write of a user or inventory, a delete other than of a sale or purchase, a deleted record or held
//! delete among what is referred to or contains, a version 1 resolution, and a version 2 one about a
//! user, an inventory, or the delete of a customer or provider. So is a part that would be most of a
//! long log. A change's `child` link to its inventory is only used for that delete check, and never to
//! read the inventory's history.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppError;
use crate::sync::format::{v2, Change, Envelope, Operation, Touch};
use crate::sync::replay::registers::Write;
use crate::sync::replay::{invalid, record_table, Key};

/// A change read from the log.
pub(super) struct Loaded {
    pub write: Write,
    pub envelope: Envelope,
    /// What it writes (see `Envelope::effects`).
    pub operations: Vec<Operation>,
    /// The body of a version 2 resolution.
    pub resolve: Option<v2::Resolve>,
    /// Its place in agreed order: clock, counter and device ID.
    order: (i64, i64, String),
}

/// What a replay of part of the log reads and writes.
pub(super) struct Scope {
    /// The records whose results are written.
    pub affected: HashSet<Key>,
    /// The changes to replay, in agreed order.
    pub changes: Vec<Loaded>,
}

/// A part of at least this many changes, and of more than half the log, is slower to select than the
/// whole log is to replay.
const SMALL: i64 = 500;

/// The changes read so far, and the records whose whole history they hold.
struct Reader<'a> {
    connection: &'a Connection,
    loaded: HashMap<Write, Loaded>,
    histories: HashMap<Key, Vec<Write>>,
    /// The most changes worth reading.
    most: usize,
}

impl Reader<'_> {
    /// Reads the changes that touch `key`, only those writing it when `writes_only`. Returns `false`
    /// when one of them calls for a replay of everything.
    fn history(&mut self, key: &Key, writes_only: bool) -> Result<bool, AppError> {
        if self.histories.contains_key(key) {
            return Ok(true);
        }
        let writes = self
            .connection
            .prepare_cached(
                "SELECT DISTINCT device, seq FROM ChangeTouch
                 WHERE recordType = ?1 AND recordId = ?2 AND (?3 = 0 OR role = 'write')",
            )?
            .query_map(params![key.0, key.1, writes_only], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<Write>>>()?;
        if writes.len() > self.most {
            return Ok(false);
        }
        for &write in &writes {
            if self.loaded.contains_key(&write) {
                continue;
            }
            let row = self
                .connection
                .prepare_cached(
                    "SELECT c.payload, c.clockMs, c.counter, d.deviceId
                     FROM \"Change\" c JOIN Device d ON d.localId = c.device
                     WHERE c.device = ?1 AND c.seq = ?2 AND c.status = 'ready'",
                )?
                .query_row(params![write.0, write.1], |row| {
                    Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        (row.get(1)?, row.get(2)?, row.get(3)?),
                    ))
                })
                .optional()?;
            // One that is waiting or set aside is not replayed.
            let Some((payload, order)) = row else {
                continue;
            };
            let change =
                Change::from_stored(&payload).map_err(|_| invalid("a change cannot be read"))?;
            let unreadable = |_| invalid("a change body cannot be read");
            let operations = change.effects().map_err(unreadable)?;
            let resolve = match change.envelope.v {
                v2::VERSION => Some(change.envelope.resolution().map_err(unreadable)?),
                _ => None,
            };
            let other_delete = operations.iter().any(|operation| {
                matches!(operation, Operation::Delete(delete)
                    if !matches!(delete.record_type.as_str(), "Sale" | "Purchase"))
            });
            if other_delete || resolve.as_ref().is_some_and(needs_everything) {
                return Ok(false);
            }
            self.loaded.insert(
                write,
                Loaded {
                    write,
                    envelope: change.envelope,
                    operations,
                    resolve,
                    order,
                },
            );
        }
        self.histories.insert(key.clone(), writes);
        Ok(self.loaded.len() <= self.most)
    }

    /// What each loaded resolution affects: the record its conflict is about, when it is one, and
    /// every record it writes, since a later change can stop it from counting. `None` for one that
    /// calls for a replay of everything.
    fn resolved_records(&self) -> Result<Option<Vec<Key>>, AppError> {
        let mut found = Vec::new();
        for change in self.loaded.values() {
            let Some(resolve) = &change.resolve else {
                continue;
            };
            let about = &resolve.about;
            // The others have no one record: their resolutions are in the histories of the sides.
            // A dispute is about what the conflict it began with is about.
            if !innermost(about).conflict_type.starts_with("duplicate_") {
                found.push((record_table(&about.record_type)?, about.id.clone()));
            }
            for Touch(record_type, id, role) in &change.envelope.touches {
                if role == "refer" || (role == "child" && record_type == "Inventory") {
                    continue;
                }
                let key = (record_table(record_type)?, id.clone());
                match key.0 {
                    "Sale" | "Purchase" | "ProductBatch" => found.push(key),
                    "Product" | "Customer" | "Provider" if role != "write" => {}
                    "Product" | "Customer" | "Provider" => found.push(key),
                    _ => return Ok(None),
                }
            }
        }
        Ok(Some(found))
    }

    /// The records of `tables` that the changes of `key`'s history touch other than by referring to
    /// them, or in any way when `referred`.
    fn touched(&self, key: &Key, tables: &[&str], referred: bool) -> Result<Vec<Key>, AppError> {
        let mut found = Vec::new();
        for write in self.histories.get(key).into_iter().flatten() {
            let Some(change) = self.loaded.get(write) else {
                continue;
            };
            for touch in &change.envelope.touches {
                if tables.contains(&touch.0.as_str()) && (referred || touch.2 != "refer") {
                    found.push((record_table(&touch.0)?, touch.1.clone()));
                }
            }
        }
        Ok(found)
    }
}

/// The conflict that a dispute, or a dispute about one, began with.
fn innermost(mut about: &v2::About) -> &v2::About {
    while let Some(original) = &about.original {
        about = original;
    }
    about
}

/// Whether the result of this resolution is only found by replaying everything.
fn needs_everything(resolve: &v2::Resolve) -> bool {
    let about = innermost(&resolve.about);
    match about.record_type.as_str() {
        "User" | "Inventory" => true,
        "Customer" | "Provider" => {
            matches!(about.conflict_type.as_str(), "edit_delete" | "add_delete")
        }
        _ => false,
    }
}

/// The part of the log to replay for changes that touch `touches`, or `None` to replay all of it.
pub(super) fn select<'a>(
    connection: &Connection,
    touches: impl IntoIterator<Item = &'a Touch>,
) -> Result<Option<Scope>, AppError> {
    // A version 1 resolution is judged against the whole log. A payload is compressed, so the row says
    // whether it may hold one.
    let whole: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM \"Change\"
             WHERE status = 'ready' AND resolves = 1 AND formatVersion <> ?1)",
        [v2::VERSION],
        |row| row.get(0),
    )?;
    if whole {
        return Ok(None);
    }

    let mut trades: HashSet<Key> = HashSet::new();
    let mut batches: HashSet<Key> = HashSet::new();
    let mut products: HashSet<Key> = HashSet::new();
    let mut contacts: HashSet<Key> = HashSet::new();
    for Touch(record_type, id, role) in touches {
        if role == "refer" || (role == "child" && record_type == "Inventory") {
            continue;
        }
        let key = (record_table(record_type)?, id.clone());
        match key.0 {
            "Sale" | "Purchase" => trades.insert(key),
            "ProductBatch" => batches.insert(key),
            // Adding to a product's batch does not change the product.
            "Product" => role == "write" && products.insert(key),
            "Customer" | "Provider" => role == "write" && contacts.insert(key),
            _ => return Ok(None),
        };
    }

    // Ids of changes are given in turn and none is removed, so the highest is their number.
    let changes: i64 =
        connection.query_row("SELECT COALESCE(MAX(id), 0) FROM \"Change\"", [], |row| {
            row.get(0)
        })?;
    let mut reader = Reader {
        connection,
        loaded: HashMap::new(),
        histories: HashMap::new(),
        most: usize::try_from((changes / 2).max(SMALL)).unwrap_or(usize::MAX),
    };
    // Again for what the resolutions that were read are about.
    loop {
        for trade in &trades {
            if !reader.history(trade, false)? {
                return Ok(None);
            }
            batches.extend(reader.touched(trade, &["ProductBatch"], true)?);
        }
        let mut sources = Vec::new();
        for batch in &batches {
            if !reader.history(batch, false)? {
                return Ok(None);
            }
            sources.extend(reader.touched(batch, &["Sale", "Purchase"], false)?);
        }
        for source in &sources {
            if !reader.history(source, false)? {
                return Ok(None);
            }
        }
        for record in products.iter().chain(&contacts) {
            if !reader.history(record, true)? {
                return Ok(None);
            }
        }
        let mut grew = false;
        let Some(resolved) = reader.resolved_records()? else {
            return Ok(None);
        };
        for key in resolved {
            grew |= match key.0 {
                "Sale" | "Purchase" => trades.insert(key),
                "ProductBatch" => batches.insert(key),
                "Product" => products.insert(key),
                "Customer" | "Provider" => contacts.insert(key),
                _ => return Ok(None),
            };
        }
        if !grew {
            break;
        }
    }

    let affected: HashSet<Key> = trades
        .into_iter()
        .chain(batches)
        .chain(products)
        .chain(contacts)
        .collect();
    if depends_on_others(connection, &reader, &affected)? {
        return Ok(None);
    }
    let mut changes: Vec<Loaded> = reader.loaded.into_values().collect();
    changes.sort_by(|a, b| a.order.cmp(&b.order));
    Ok(Some(Scope { affected, changes }))
}

/// Whether the result of an affected record can depend on records that were not selected: it refers to a
/// record that is deleted or whose delete is held, or takes part in a conflict of another record.
fn depends_on_others(
    connection: &Connection,
    reader: &Reader<'_>,
    affected: &HashSet<Key>,
) -> Result<bool, AppError> {
    // With the inventory, which an affected record's changes name as containing it. A change made
    // without having seen its delete is part of that conflict.
    const REFERRED: [&str; 6] = [
        "User",
        "Inventory",
        "Customer",
        "Provider",
        "Product",
        "ProductBatch",
    ];
    let mut targets: HashSet<Key> = HashSet::new();
    for key in affected {
        targets.extend(reader.touched(key, &REFERRED, true)?);
    }
    for (table, id) in &targets {
        let gone: bool = connection
            .prepare_cached(&format!(
                "SELECT NOT EXISTS (SELECT 1 FROM \"{table}\" WHERE id = ?1)"
            ))?
            .query_row([id], |row| row.get(0))?;
        let held: bool = connection
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM Conflict
                         WHERE scopeId = ?1 AND type IN ('edit_delete', 'add_delete'))
                     OR EXISTS (SELECT 1 FROM ConflictPart p JOIN Conflict c ON c.id = p.conflictId
                         WHERE p.recordId = ?1 AND p.role = 'held'
                             AND c.type IN ('last_admin', 'last_inventory'))",
            )?
            .query_row([id], |row| row.get(0))?;
        if gone || held {
            return Ok(true);
        }
    }
    let ids: HashSet<&str> = affected.iter().map(|key| key.1.as_str()).collect();
    let mut scopes = connection.prepare_cached(
        "SELECT c.scopeId FROM ConflictPart p JOIN Conflict c ON c.id = p.conflictId
         WHERE p.recordId = ?1",
    )?;
    for id in &ids {
        let mut rows = scopes.query([id])?;
        while let Some(row) = rows.next()? {
            let scope: String = row.get(0)?;
            if !ids.contains(scope.as_str()) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
