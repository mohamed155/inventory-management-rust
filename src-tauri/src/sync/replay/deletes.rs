//! Which deletes apply (spec 011, research R4). A delete is held when a change it had not seen writes to,
//! adds to or refers to the record or anything in it; other deletes of the same record do not count. A
//! record that a surviving record refers to survives too, with everything that contains it. The stock
//! movements of a record's deletes count once: those of its earliest applied delete.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::types::Value as SqlValue;

use crate::sync::conflicts::{ConflictType, Found, Part, Role};
use crate::sync::format::{v2, Envelope, Touch, WriteRef};
use crate::sync::replay::registers::Write;
use crate::sync::replay::{parent_of, rules, Key, State};

/// What a change had seen when it was made.
/// Whether the change of `envelope` had seen, and applied, the change `seq` of `device`.
pub(super) fn had_seen(envelope: &Envelope, device: &str, seq: u64) -> bool {
    let highest = if device == envelope.device {
        envelope.seq.saturating_sub(1)
    } else {
        envelope.seen.get(device).copied().unwrap_or(0)
    };
    seq <= highest
        && !envelope
            .unapplied
            .iter()
            .any(|write| write.0 == device && write.1 == seq)
}

#[derive(Debug)]
struct Made {
    device: String,
    seq: u64,
    seen: BTreeMap<String, u64>,
    unapplied: Vec<WriteRef>,
    /// Whether it is a version 2 resolution. One never holds a delete that it had seen (spec 012).
    resolves: bool,
    /// Whether it creates a record, so what it does to another one is an addition.
    creates: bool,
    /// The records it writes itself, not only something in them.
    writes: HashSet<(String, String)>,
}

impl Made {
    /// Whether this change had seen, and applied, `other`.
    fn had_seen(&self, other: &Made) -> bool {
        let highest = if other.device == self.device {
            self.seq - 1
        } else {
            self.seen.get(&other.device).copied().unwrap_or(0)
        };
        other.seq <= highest
            && !self
                .unapplied
                .iter()
                .any(|write| write.0 == other.device && write.1 == other.seq)
    }
}

#[derive(Debug)]
struct Deletion {
    key: Key,
    change: usize,
    write: Write,
    /// The stock movements the delete made.
    movements: Vec<String>,
}

/// The deletes of a log, and what is needed to decide them.
#[derive(Debug, Default)]
pub(super) struct Deletes {
    /// Every replayed change, in agreed order.
    changes: Vec<Made>,
    /// The changes that touch each record, by type and id.
    touched: HashMap<(String, String), Vec<usize>>,
    deletions: Vec<Deletion>,
    /// The decisions that count as one with the one at a position (spec 012, research R3).
    joined: HashMap<usize, Vec<usize>>,
    /// The deletes that a `restore` names, by record and change. They never applied.
    restored: HashSet<(Key, Write)>,
    /// Those deletes, taken out of `deletions` by [`settle`].
    cancelled: Vec<Deletion>,
}

impl Deletes {
    /// Notes a change and what it touches, and returns its position for [`Self::delete`].
    ///
    /// It touches nothing until [`Self::touches`] says so: a change that replay leaves out never does.
    pub(super) fn change(&mut self, envelope: Envelope) -> usize {
        let position = self.changes.len();
        self.changes.push(Made {
            device: envelope.device,
            seq: envelope.seq,
            seen: envelope.seen,
            unapplied: envelope.unapplied,
            resolves: envelope.v == v2::VERSION,
            creates: false,
            writes: HashSet::new(),
        });
        position
    }

    /// Notes what the change at `position` touches.
    pub(super) fn touches(&mut self, position: usize, touches: Vec<Touch>) {
        for touch in touches {
            if touch.2 == "write" {
                if let Some(change) = self.changes.get_mut(position) {
                    change.writes.insert((touch.0.clone(), touch.1.clone()));
                }
            }
            self.touched
                .entry((touch.0, touch.1))
                .or_default()
                .push(position);
        }
    }

    /// Notes that the change at `position` creates a record.
    pub(super) fn creates(&mut self, position: usize) {
        if let Some(change) = self.changes.get_mut(position) {
            change.creates = true;
        }
    }

    pub(super) fn delete(&mut self, key: Key, change: usize, write: Write, movements: Vec<String>) {
        self.deletions.push(Deletion {
            key,
            change,
            write,
            movements,
        });
    }

    /// Notes that the delete of `key` made by the change `write` never applied (spec 012, R8).
    pub(super) fn restore(&mut self, key: Key, write: Write) {
        self.restored.insert((key, write));
    }

    /// The changes that made a delete of `key` that is cancelled.
    fn cancelled_of<'a>(&'a self, key: &'a Key) -> impl Iterator<Item = usize> + 'a {
        self.cancelled
            .iter()
            .filter(move |deletion| deletion.key == *key)
            .map(|deletion| deletion.change)
    }

    /// Notes that the decision at `other` counts as one with the one at `position`.
    pub(super) fn join(&mut self, position: usize, other: usize) {
        self.joined.entry(position).or_default().push(other);
    }

    /// Whether the change that deletes at `delete` had seen the one at `other`, itself or through a
    /// decision that counts as one with it.
    fn delete_had_seen(&self, delete: usize, other: usize) -> bool {
        let joined = self.joined.get(&delete).into_iter().flatten();
        std::iter::once(&delete)
            .chain(joined)
            .any(|&one| self.had_seen(one, other))
    }

    /// Whether the change at `position` is a version 2 resolution. Only one that counts has a delete
    /// or an operation here.
    pub(super) fn resolves(&self, position: usize) -> bool {
        self.changes[position].resolves
    }

    /// Whether the change at position `later` had seen, and applied, the one at `earlier`.
    pub(super) fn had_seen(&self, later: usize, earlier: usize) -> bool {
        later == earlier || self.changes[later].had_seen(&self.changes[earlier])
    }

    /// The conflict of a record that survives although it was deleted: the delete is held.
    /// `changes` maps a position to its change. `referrers` are the surviving records that refer to it.
    fn held(&self, key: &Key, referrers: &[Key], changes: &HashMap<usize, Write>) -> Found {
        let touched = (key.0.to_owned(), key.1.clone());
        let deletions: Vec<&Deletion> = self
            .deletions
            .iter()
            .filter(|deletion| deletion.key == *key)
            .collect();
        let cancelled: HashSet<usize> = self.cancelled_of(key).collect();
        let part = |(device, seq): Write, role| Part {
            device,
            seq,
            role,
            record_type: key.0,
            record_id: key.1.clone(),
        };
        let mut parts: BTreeSet<Part> = deletions
            .iter()
            .map(|deletion| part(deletion.write, Role::Held))
            .collect();
        // With nothing unseen, something that survives refers to it: that is an addition.
        let mut conflict_type = ConflictType::AddDelete;
        for &other in self.touched.get(&touched).into_iter().flatten() {
            let own = cancelled.contains(&other)
                || deletions.iter().any(|deletion| deletion.change == other);
            // A later change, made knowing of the delete, is not part of the conflict.
            let concurrent = deletions.iter().any(|deletion| {
                !self.delete_had_seen(deletion.change, other)
                    && !self.had_seen(other, deletion.change)
            });
            if own || !concurrent {
                continue;
            }
            if let Some(&write) = changes.get(&other) {
                parts.insert(part(write, Role::Applied));
            }
            let change = &self.changes[other];
            if change.writes.contains(&touched) || !change.creates {
                conflict_type = ConflictType::EditDelete;
            }
        }
        // What was there to be seen when it was deleted, and keeps it by referring to it.
        for referrer in referrers {
            let Some(created) = self.first_touching(referrer) else {
                continue;
            };
            let existed = deletions
                .iter()
                .any(|deletion| self.had_seen(deletion.change, created));
            if let (true, Some(&(device, seq))) = (existed, changes.get(&created)) {
                parts.insert(Part {
                    device,
                    seq,
                    role: Role::Involved,
                    record_type: referrer.0,
                    record_id: referrer.1.clone(),
                });
            }
        }
        Found {
            conflict_type,
            scope_id: key.1.clone(),
            field: None,
            fork: String::new(),
            units: None,
            parts,
        }
    }

    /// The first change that touched the record, which is the one that created it.
    pub(super) fn first_touching(&self, key: &Key) -> Option<usize> {
        self.touched
            .get(&(key.0.to_owned(), key.1.clone()))
            .and_then(|changes| changes.first())
            .copied()
    }

    /// The changes whose delete of a record no unseen change holds, by record.
    pub(super) fn deleting(&self) -> HashMap<&Key, Vec<usize>> {
        self.unheld()
            .into_iter()
            .map(|(key, deletions)| (key, deletions.iter().map(|each| each.change).collect()))
            .collect()
    }

    /// The deletes that no unseen change holds, by record, in agreed order.
    fn unheld(&self) -> HashMap<&Key, Vec<&Deletion>> {
        let mut by_record: HashMap<&Key, Vec<&Deletion>> = HashMap::new();
        for deletion in &self.deletions {
            by_record.entry(&deletion.key).or_default().push(deletion);
        }
        for (key, deletions) in &mut by_record {
            // A cancelled delete holds no other one.
            let own: HashSet<usize> = deletions
                .iter()
                .map(|deletion| deletion.change)
                .chain(self.cancelled_of(key))
                .collect();
            let touching = self.touched.get(&(key.0.to_owned(), key.1.clone()));
            deletions.retain(|deletion| {
                let delete = &self.changes[deletion.change];
                touching.into_iter().flatten().all(|other| {
                    let touching = &self.changes[*other];
                    own.contains(other)
                        || self.delete_had_seen(deletion.change, *other)
                        || (touching.resolves && touching.had_seen(delete))
                })
            });
        }
        by_record.retain(|_, deletions| !deletions.is_empty());
        by_record
    }
}

/// Fills `state.deleted` with the records whose delete applies, and holds the movements of every delete
/// that does not count. The fields must be settled first, since they name what a record refers to.
pub(super) fn settle(state: &mut State, changes: &HashMap<usize, Write>) {
    let mut deletes = std::mem::take(&mut state.deletes);
    if !deletes.restored.is_empty() {
        let restored = &deletes.restored;
        let (cancelled, deletions) = std::mem::take(&mut deletes.deletions)
            .into_iter()
            .partition(|one| restored.contains(&(one.key.clone(), one.write)));
        deletes.cancelled = cancelled;
        deletes.deletions = deletions;
    }
    let unheld = deletes.unheld();
    state.deleted = unheld.keys().map(|&key| key.clone()).collect();
    keep_referred(state);
    // The last inventory and admin, whose deletes then do not apply. What a kept inventory holds comes
    // back and may refer to more.
    let mut kept = rules::keep_last_inventory(state, &deletes, changes);
    keep_referred(state);
    kept.extend(rules::keep_last_admin(state, &deletes, changes));

    let deleted_keys: BTreeSet<&Key> = deletes
        .deletions
        .iter()
        .map(|deletion| &deletion.key)
        .collect();
    for key in deleted_keys {
        // A delete a rule holds has its own conflict.
        if !state.is_removed(key.0, &key.1) && !kept.contains(key) {
            let referrers: Vec<Key> = state
                .records
                .iter()
                .filter(|record| !state.is_removed(record.key.0, &record.key.1))
                .filter(|record| references(state, &record.key).contains(key))
                .map(|record| record.key.clone())
                .collect();
            let found = deletes.held(key, &referrers, changes);
            state.conflicts.push(found);
        }
    }

    let counted: HashSet<&str> = unheld
        .iter()
        .filter(|(key, _)| state.deleted.contains(**key))
        .filter_map(|(_, deletions)| deletions.first())
        .flat_map(|deletion| deletion.movements.iter().map(String::as_str))
        .collect();
    for movement in deletes
        .deletions
        .iter()
        .chain(&deletes.cancelled)
        .flat_map(|deletion| &deletion.movements)
    {
        if !counted.contains(movement.as_str()) {
            if let Some(&position) = state.movement_index.get(movement) {
                state.movements[position].held = true;
            }
        }
    }
    drop(unheld);
    state.deletes = deletes;
}

/// The records that `key`'s record refers to, other than the ones containing it.
fn references(state: &State, key: &Key) -> Vec<Key> {
    if !matches!(key.0, "Sale" | "Purchase") {
        return Vec::new();
    }
    let mut found = Vec::new();
    if let Some(record) = state.record(key.0, &key.1) {
        for (column, table) in [
            ("customerId", "Customer"),
            ("providerId", "Provider"),
            ("userId", "User"),
        ] {
            if let Some(SqlValue::Text(id)) = record.fields.get(column) {
                found.push((table, id.clone()));
            }
        }
    }
    if let Some(&position) = state.unit_index.get(key) {
        for line in &state.units[position].1 {
            found.push(("Product", line.product_id.clone()));
            found.push(("ProductBatch", line.batch_id.clone()));
        }
    }
    found
}

/// Holds the deletes of everything a surviving record refers to, until nothing changes: what comes back
/// refers to records of its own. It ends because records only come back.
fn keep_referred(state: &mut State) {
    loop {
        let needed: Vec<Key> = state
            .records
            .iter()
            .filter(|record| !state.is_removed(record.key.0, &record.key.1))
            .flat_map(|record| references(state, &record.key))
            .filter(|target| state.is_removed(target.0, &target.1))
            .collect();
        if needed.is_empty() {
            return;
        }
        for target in needed {
            restore(state, target);
        }
    }
}

/// Holds the deletes of a record and of everything that contains it.
fn restore(state: &mut State, mut key: Key) {
    loop {
        state.deleted.remove(&key);
        let Some((parent, column)) = parent_of(key.0) else {
            return;
        };
        match state
            .record(key.0, &key.1)
            .and_then(|record| record.fields.get(column))
        {
            Some(SqlValue::Text(id)) => key = (parent, id.clone()),
            _ => return,
        }
    }
}
