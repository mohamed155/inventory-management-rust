//! Which records a save or a received set affects, and the changes their replay needs (spec 011,
//! research R4). Only sales, purchases, batches and products are replayed by themselves:
//!
//! - an affected sale or purchase affects every batch it ever moved;
//! - an affected batch needs the whole history of every sale and purchase that touches it, since any of
//!   their changes can decide whether a movement is held. They are only read;
//! - an affected product needs its own writes.
//!
//! Anything that another record's result can depend on is not selected, and the whole log is replayed:
//! a write of a user, inventory, customer or provider, a delete other than of a sale or purchase, a
//! deleted record or held delete among what is referred to or contains, and a resolution. So is a part
//! that would be most of a long log. A change's `child` link to its inventory is only used for that
//! delete check, and never to read the inventory's history.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::AppError;
use crate::sync::format::{Change, Envelope, Operation, Touch};
use crate::sync::replay::registers::Write;
use crate::sync::replay::{invalid, record_table, Key};

/// A change read from the log.
pub(super) struct Loaded {
    pub write: Write,
    pub envelope: Envelope,
    pub operations: Vec<Operation>,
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
            let operations = change
                .operations()
                .map_err(|_| invalid("a change body cannot be read"))?;
            let other_delete = operations.iter().any(|operation| {
                matches!(operation, Operation::Delete(delete)
                    if !matches!(delete.record_type.as_str(), "Sale" | "Purchase"))
            });
            if other_delete {
                return Ok(false);
            }
            self.loaded.insert(
                write,
                Loaded {
                    write,
                    envelope: change.envelope,
                    operations,
                    order,
                },
            );
        }
        self.histories.insert(key.clone(), writes);
        Ok(self.loaded.len() <= self.most)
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

/// The part of the log to replay for changes that touch `touches`, or `None` to replay all of it.
pub(super) fn select<'a>(
    connection: &Connection,
    touches: impl IntoIterator<Item = &'a Touch>,
) -> Result<Option<Scope>, AppError> {
    // A resolution is judged against the whole log. Its text is how one is found; a value that happens
    // to be that text only costs a full replay.
    let whole: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM \"Change\"
             WHERE status = 'ready' AND resolves = 1)",
        [],
        |row| row.get(0),
    )?;
    if whole {
        return Ok(None);
    }

    let mut trades: HashSet<Key> = HashSet::new();
    let mut batches: HashSet<Key> = HashSet::new();
    let mut products: HashSet<Key> = HashSet::new();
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
    for product in &products {
        if !reader.history(product, true)? {
            return Ok(None);
        }
    }

    let affected: HashSet<Key> = trades.into_iter().chain(batches).chain(products).collect();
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
