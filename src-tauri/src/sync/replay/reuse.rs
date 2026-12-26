//! Changes that use an id that is already taken (spec 011, FR-050, FR-051; T082, T087). The app makes
//! a new random id for every record, line, movement and payment, so only a faulty or altered change
//! can: the one later in agreed order is left out as a whole, with a diagnostic, and so is every change
//! that was about what it created. This follows from the log alone, so every device decides the same
//! in any arrival order, and no set fails for it.
//!
//! A record id is taken once a change has created it. A line, movement or payment id is taken only while
//! two records that survive would both hold a row with it, since a deleted record holds none.
//!
//! What a left out change moved or paid is kept in history with nothing applied. The changes left out
//! are marked in `ChangeTouch`, which backups keep: while any is, every replay reads the whole log.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::error::AppError;
use crate::sync::capture::current_row;
use crate::sync::compose::{movement, payment};
use crate::sync::diagnostics;
use crate::sync::format::{Mark, Movement, Operation, PaymentOp};
use crate::sync::replay::registers::Write;
use crate::sync::replay::{record_table, write, Key, Moved, State};

/// The `ChangeTouch.recordType` that marks a change that is left out.
const IGNORED: &str = "Ignored";

#[derive(Debug, Default)]
pub(super) struct Reuse {
    /// Found by an earlier reading of the log to use a taken line, movement or payment id.
    pub(super) left_out: HashSet<Write>,
    /// The changes this reading leaves out.
    ignored: Vec<Write>,
    /// The position of the change that created each record.
    pub(super) created: HashMap<Key, usize>,
    /// The positions of the left out changes that created each record.
    ignored_creates: HashMap<Key, Vec<usize>>,
    /// The position of the first change that gave a sale or purchase a line.
    pub(super) lines: HashMap<(Key, String), usize>,
    /// The change of each of `State::payments`.
    pub(super) payments: Vec<Write>,
    movements: Vec<(Movement, Write, usize)>,
    paid: Vec<(PaymentOp, Write)>,
}

/// Calls `each` with every operation, those of a resolution included.
fn flatten<'a>(operations: &'a [Operation], each: &mut impl FnMut(&'a Operation)) {
    for operation in operations {
        match operation {
            Operation::Resolve(resolve) => flatten(&resolve.ops, each),
            other => each(other),
        }
    }
}

/// The records an operation is about or names.
fn named(operation: &Operation) -> Vec<(&str, &str)> {
    fn links<'a>(found: &mut Vec<(&'a str, &'a str)>, movement: &'a Movement) {
        found.push(("ProductBatch", &movement.batch_id));
        found.extend(movement.sale_id.as_deref().map(|id| ("Sale", id)));
        found.extend(movement.purchase_id.as_deref().map(|id| ("Purchase", id)));
    }
    fn field<'a>(found: &mut Vec<(&'a str, &'a str)>, column: &str, value: &'a Json) {
        let table = match column {
            "customerId" => "Customer",
            "providerId" => "Provider",
            "userId" => "User",
            "inventoryId" => "Inventory",
            "productId" => "Product",
            _ => return,
        };
        found.extend(value.as_str().map(|id| (table, id)));
    }
    let mut found = Vec::new();
    match operation {
        Operation::Create { fields, .. } => {
            for (column, value) in fields {
                field(&mut found, column, value);
            }
        }
        Operation::Set {
            record_type,
            id,
            fields,
        } => {
            found.push((record_type, id));
            for (column, change) in fields {
                field(&mut found, column, &change.value);
            }
        }
        Operation::Items(items) => {
            found.push((&items.record_type, &items.id));
            for line in &items.lines {
                found.push(("Product", &line.product_id));
                found.push(("ProductBatch", &line.batch_id));
            }
            for movement in &items.movements {
                links(&mut found, movement);
            }
        }
        Operation::Movement(movement) => {
            found.push(("ProductBatch", &movement.batch_id));
            found.extend(movement.sale_id.as_deref().map(|id| ("Sale", id)));
            found.extend(movement.purchase_id.as_deref().map(|id| ("Purchase", id)));
        }
        Operation::Payment(payment) => {
            found.extend(payment.sale_id.as_deref().map(|id| ("Sale", id)));
            found.extend(payment.purchase_id.as_deref().map(|id| ("Purchase", id)));
        }
        Operation::Delete(delete) => {
            found.push((&delete.record_type, &delete.id));
            for movement in &delete.movements {
                links(&mut found, movement);
            }
        }
        // Its movements may name a sale or purchase that never was.
        Operation::Baseline(baseline) => found.push(("ProductBatch", &baseline.batch_id)),
        Operation::Resolve(_) => {}
    }
    found
}

/// Whether any change is left out for an id it reused.
pub(super) fn any_ignored(connection: &Connection) -> Result<bool, AppError> {
    Ok(connection
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM ChangeTouch WHERE recordType = ?1)")?
        .query_row([IGNORED], |row| row.get(0))?)
}

/// Marks and diagnoses exactly the changes that `state`, a reading of the whole log, leaves out.
pub(super) fn store(connection: &Connection, state: &State) -> Result<(), AppError> {
    connection.execute("DELETE FROM ChangeTouch WHERE recordType = ?1", [IGNORED])?;
    for (device, seq) in &state.reuse.ignored {
        connection.execute(
            "INSERT INTO ChangeTouch (recordType, recordId, device, seq, role)
             VALUES (?1, '', ?2, ?3, 'refer')",
            params![IGNORED, device, seq],
        )?;
    }
    diagnostics::note_ignored(connection, &state.reuse.ignored)
}

impl State {
    /// Whether the change at `position` creates a record that exists, or is about one that only a left
    /// out change made as far as it knew.
    pub(super) fn uses_a_taken_record(&self, operations: &[Operation], position: usize) -> bool {
        let mut own: HashSet<Key> = HashSet::new();
        let mut taken = false;
        flatten(operations, &mut |operation| {
            if let Operation::Create {
                record_type, id, ..
            } = operation
            {
                if let Ok(table) = record_table(record_type) {
                    let key = (table, id.clone());
                    taken |= self.index.contains_key(&key);
                    own.insert(key);
                }
            }
        });
        if self.reuse.ignored_creates.is_empty() {
            return taken;
        }
        let seen = |earlier: usize| self.deletes.had_seen(position, earlier);
        flatten(operations, &mut |operation| {
            for (record_type, id) in named(operation) {
                let Ok(table) = record_table(record_type) else {
                    continue;
                };
                let key = (table, id.to_owned());
                let Some(left_out) = self.reuse.ignored_creates.get(&key) else {
                    continue;
                };
                taken |= !own.contains(&key)
                    && (!self.index.contains_key(&key)
                        || left_out.iter().any(|&at| seen(at))
                            && !self.reuse.created.get(&key).is_some_and(|&at| seen(at)));
            }
        });
        taken
    }

    /// Leaves out the change at `position`, keeping what it moved and paid for [`Self::add_left_out`].
    pub(super) fn leave_out(&mut self, operations: Vec<Operation>, write: Write, position: usize) {
        self.reuse.ignored.push(write);
        let mut movements = Vec::new();
        let mut paid = Vec::new();
        let mut created = Vec::new();
        flatten(&operations, &mut |operation| match operation {
            Operation::Create {
                record_type, id, ..
            } => created.extend(record_table(record_type).map(|table| (table, id.clone()))),
            Operation::Items(items) => {
                movements.extend(items.movements.iter().cloned());
                paid.extend(items.payment.clone());
            }
            Operation::Delete(delete) => movements.extend(delete.movements.iter().cloned()),
            Operation::Payment(payment) => paid.push(payment.clone()),
            Operation::Movement(op) => movements.push(Movement {
                id: op.id.clone(),
                batch_id: op.batch_id.clone(),
                change: op.change,
                kind: op.kind.clone(),
                sale_id: op.sale_id.clone(),
                purchase_id: op.purchase_id.clone(),
                note: op.note.clone(),
                reference: op.reference.clone(),
                created_at: op.created_at.clone(),
                user_id: op.user_id.clone(),
                user_name: op.user_name.clone(),
                before_upgrade: op.before_upgrade,
            }),
            _ => {}
        });
        for key in created {
            self.reuse
                .ignored_creates
                .entry(key)
                .or_default()
                .push(position);
        }
        self.reuse
            .movements
            .extend(movements.into_iter().map(|one| (one, write, position)));
        self.reuse.paid.extend(paid.into_iter().map(|mut one| {
            one.replaces = None;
            (one, write)
        }));
    }

    /// Adds what the left out changes moved and paid, held, where its batch or record is there and no
    /// other row has its id.
    pub(super) fn add_left_out(&mut self) {
        for (movement, write, position) in std::mem::take(&mut self.reuse.movements) {
            if self.movement_index.contains_key(&movement.id)
                || self.record("ProductBatch", &movement.batch_id).is_none()
            {
                continue;
            }
            self.movement_index
                .insert(movement.id.clone(), self.movements.len());
            self.movements.push(Moved {
                movement,
                counted: true,
                held: true,
                write,
                position,
                mark: Mark::default(),
                covering: false,
            });
        }
        for (payment, write) in std::mem::take(&mut self.reuse.paid) {
            let there = match (&payment.sale_id, &payment.purchase_id) {
                (Some(id), None) => self.record("Sale", id).is_some(),
                (None, Some(id)) => self.record("Purchase", id).is_some(),
                _ => false,
            };
            if !there || self.payment_index.contains_key(&payment.id) {
                continue;
            }
            self.payment_index
                .insert(payment.id.clone(), self.payments.len());
            self.held_payments.insert(payment.id.clone());
            self.reuse.payments.push(write);
            self.payments.push(payment);
            self.payment_marks.push(Mark::default());
        }
    }

    /// Only a faulty or altered change uses a batch ID twice, and it may be the one that stays. A
    /// starting stock that its starting movements do not explain is then not trusted to be below zero
    /// (Constitution V). One they do explain is kept, as a batch that was below zero at the upgrade is
    /// (FR-030): which of the two changes is genuine cannot be told from the log (spec 13).
    pub(super) fn floor_reused_stock(&mut self) {
        for (table, id) in self.reuse.ignored_creates.keys() {
            if *table != "ProductBatch" {
                continue;
            }
            let Some(quantity) = self.baselines.get_mut(id) else {
                continue;
            };
            let explained = self
                .movements
                .iter()
                .filter(|moved| !moved.counted && moved.movement.batch_id == *id)
                .fold(0_i64, |sum, moved| {
                    sum.saturating_add(moved.movement.change)
                });
            *quantity = (*quantity).max(explained.min(0));
        }
    }

    /// The records that only left out changes created, whose rows must not be there.
    pub(super) fn dropped(&self) -> Vec<Key> {
        self.reuse
            .ignored_creates
            .keys()
            .filter(|key| !self.index.contains_key(*key))
            .cloned()
            .collect()
    }

    fn survives(&self, payment: &PaymentOp) -> bool {
        match (&payment.sale_id, &payment.purchase_id) {
            (Some(id), _) => !self.is_removed("Sale", id),
            (_, Some(id)) => !self.is_removed("Purchase", id),
            _ => false,
        }
    }

    /// The changes that give a surviving record a line, movement or payment whose id another one has
    /// taken. All lists here are in agreed order, except lines, which are compared by position.
    pub(super) fn reusers(&self) -> HashSet<Write> {
        let mut found = HashSet::new();

        let mut taken = HashSet::new();
        for moved in &self.movements {
            if !self.is_removed("ProductBatch", &moved.movement.batch_id)
                && !taken.insert(&moved.movement.id)
                && !moved.held
            {
                found.insert(moved.write);
            }
        }
        let mut taken = HashSet::new();
        for (payment, write) in self.payments.iter().zip(&self.reuse.payments) {
            if self.survives(payment) && !taken.insert(&payment.id) {
                found.insert(*write);
            }
        }

        let mut owners: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
        for (key, lines) in &self.units {
            if self.is_removed(key.0, &key.1) {
                continue;
            }
            for line in lines {
                let at = self.reuse.lines.get(&(key.clone(), line.id.clone()));
                owners
                    .entry((key.0, &line.id))
                    .or_default()
                    .extend(at.copied());
            }
        }
        let later: HashSet<usize> = owners
            .into_values()
            .flat_map(|mut positions| {
                positions.sort_unstable();
                positions.into_iter().skip(1)
            })
            .collect();
        found.extend(
            self.positions
                .iter()
                .filter(|(_, position)| later.contains(position))
                .map(|(write, _)| *write),
        );
        found
    }

    /// Whether part of the log is not enough: it shows a reuse, or gives an id that a row outside it
    /// holds.
    pub(super) fn meets_reuse(&self, connection: &Connection) -> Result<bool, AppError> {
        if !self.reuse.ignored.is_empty() || !self.reusers().is_empty() {
            return Ok(true);
        }
        for (key, lines) in &self.units {
            if !self.wants(key.0, &key.1) || self.is_removed(key.0, &key.1) {
                continue;
            }
            let (table, column) = if key.0 == "Sale" {
                ("SaleItem", "saleId")
            } else {
                ("PurchaseItem", "purchaseId")
            };
            let mut statement = connection.prepare_cached(&format!(
                "SELECT \"{column}\" FROM \"{table}\" WHERE id = ?1"
            ))?;
            for line in lines {
                let owner: Option<String> = statement
                    .query_row([&line.id], |row| row.get(0))
                    .optional()?;
                if owner.is_some_and(|owner| owner != key.1) {
                    return Ok(true);
                }
            }
        }
        for moved in &self.movements {
            if !self.wants_id(&moved.movement.batch_id) {
                continue;
            }
            if let Some(row) = current_row(connection, "StockMovement", &moved.movement.id)? {
                if !write::same_mark(&row, &moved.mark)
                    || !write::same_movement(connection, movement(&row)?, &moved.movement)?
                {
                    return Ok(true);
                }
            }
        }
        for (wanted, mark) in self.payments.iter().zip(&self.payment_marks) {
            let record = wanted.sale_id.as_deref().or(wanted.purchase_id.as_deref());
            if !record.is_some_and(|id| self.wants_id(id)) {
                continue;
            }
            if let Some(row) = current_row(connection, "Payment", &wanted.id)? {
                let mut logged = wanted.clone();
                logged.replaces = None;
                if !write::same_mark(&row, mark) || payment(&row)? != logged {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
