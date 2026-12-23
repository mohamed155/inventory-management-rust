//! The rules that writes which are each valid can break together (spec 011, research R4 and R5):
//!
//! - a count or paid correction is never equal to another, so concurrent ones are a fork (FR-024);
//! - a sale or purchase total stays at least 0, where concurrent writes of its items and discount would
//!   take it below;
//! - an admin remains, and an inventory.
//!
//! A rule is decided at the place of a write in agreed order, so no later write releases what it held:
//! the write that would break it is barred in its register, and a delete that would break it does not
//! apply. The items of an edit, their movements and its correction are one unit (FR-022).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::types::Value as SqlValue;

use crate::sync::compose::{BUILTIN_INVENTORY, COUNT_CORRECTION, PAID_CORRECTION};
use crate::sync::conflicts::{ConflictType, Found, Part, Role};
use crate::sync::replay::deletes::Deletes;
use crate::sync::replay::registers::{Correction, Register, Write};
use crate::sync::replay::{Key, State};

/// The rounding the app allows in money (spec 010).
pub(super) const MONEY_TOLERANCE: f64 = 0.005;

/// The place of every change in agreed order.
pub(super) fn positions(changes: &HashMap<usize, Write>) -> HashMap<Write, usize> {
    changes
        .iter()
        .map(|(&position, &write)| (write, position))
        .collect()
}

pub(super) fn number(value: Option<&SqlValue>) -> f64 {
    match value {
        Some(SqlValue::Integer(number)) => *number as f64,
        Some(SqlValue::Real(number)) => *number,
        _ => 0.0,
    }
}

fn part(key: &Key, (device, seq): Write, role: Role) -> Part {
    Part {
        device,
        seq,
        role,
        record_type: key.0,
        record_id: key.1.clone(),
    }
}

/// Bars the writes that break a rule about one record, and holds what corrections lose. The units and
/// fields must not be settled yet.
pub(super) fn settle_edits(state: &mut State, changes: &HashMap<usize, Write>) {
    counts(state);
    let at = positions(changes);
    let mut paid: BTreeMap<Key, Corrected> = BTreeMap::new();
    for (key, replaced, write, payment) in std::mem::take(&mut state.corrections) {
        add_correction(paid.entry(key).or_default(), replaced, write, payment);
    }
    let keys: BTreeSet<Key> = state
        .units
        .iter()
        .map(|(key, _)| key.clone())
        .chain(paid.keys().cloned())
        .collect();
    for key in keys {
        let corrections = paid.get(&key).map_or(&[][..], Vec::as_slice);
        settle_record(state, &key, corrections, &at);
    }
}

/// The corrections of one register: in agreed order, what each change replaced and recorded. A change
/// is one write, however many corrections it made.
type Corrected = Vec<(Option<Write>, Write, Vec<String>)>;

fn add_correction(corrected: &mut Corrected, replaced: Option<Write>, write: Write, id: String) {
    match corrected.last_mut() {
        Some((_, last, ids)) if *last == write => ids.push(id),
        _ => corrected.push((replaced, write, vec![id])),
    }
}

/// One register per batch of its stock counts: the movements of a count that does not apply are held.
fn counts(state: &mut State) {
    let mut batches: BTreeMap<String, Corrected> = BTreeMap::new();
    for (batch, replaced, write, movement) in std::mem::take(&mut state.counts) {
        add_correction(batches.entry(batch).or_default(), replaced, write, movement);
    }
    for (batch, counted) in batches {
        let mut register = Register::new(Correction(String::new()));
        for (replaced, write, movements) in &counted {
            // No two are equal, so what a write had seen does not matter.
            register.write(*replaced, Correction(movements.join(" ")), *write, |_| {
                false
            });
        }
        let path = register.path();
        for (_, write, movements) in &counted {
            if path.contains(write) {
                continue;
            }
            for movement in movements {
                if let Some(&position) = state.movement_index.get(movement) {
                    state.movements[position].held = true;
                }
            }
        }
        if let Some((_, write)) = register.applied() {
            state.head(&batch, COUNT_CORRECTION, write);
        }
        let key = ("ProductBatch", batch);
        state.fork_conflicts(
            &key,
            COUNT_CORRECTION,
            ConflictType::CountCorrection,
            &register,
        );
    }
}

/// A write that would take a total below 0.
struct Broken {
    write: Write,
    items: bool,
    discount: bool,
    /// The applied writes of the other side that it had not seen.
    others: Vec<Write>,
}

/// The total rule and the paid corrections of one sale or purchase, until neither bars anything more.
/// It ends, because every round bars a write.
fn settle_record(
    state: &mut State,
    key: &Key,
    corrections: &[(Option<Write>, Write, Vec<String>)],
    at: &HashMap<Write, usize>,
) {
    let unit = state.unit_index.get(key).copied();
    let discount = (key.clone(), "discount".to_owned());
    let mut combined = BTreeSet::new();
    // The edits held because their correction lost. They stay in the fork of the corrections.
    let mut lost: HashSet<Write> = HashSet::new();
    loop {
        if let Some(broken) = broken_total(state, key, unit, at) {
            if let (true, Some(unit)) = (broken.items, unit) {
                let register = &mut state.unit_edits[unit].register;
                combined.insert(part(key, register.latest_under(broken.write), Role::Held));
                register.bar(broken.write);
            }
            if broken.discount {
                if let Some(register) = state.registers.get_mut(&discount) {
                    combined.insert(part(key, register.latest_under(broken.write), Role::Held));
                    register.bar(broken.write);
                }
            }
            combined.extend(
                broken
                    .others
                    .into_iter()
                    .map(|write| part(key, write, Role::Applied)),
            );
            continue;
        }

        let edits = unit.map(|unit| &state.unit_edits[unit]);
        let applied: HashSet<Write> = edits
            .map(|unit| unit.register.path().into_iter().collect())
            .unwrap_or_default();
        // The corrections made with an edit of the items that does not apply for another reason.
        let held_with_items: HashSet<&str> = edits
            .into_iter()
            .flat_map(|unit| &unit.edits)
            .filter(|edit| !applied.contains(&edit.write) && !lost.contains(&edit.write))
            .filter_map(|edit| edit.correction.as_deref())
            .collect();
        let mut register = Register::new(Correction(String::new()));
        for (replaced, write, payments) in corrections {
            register.write(*replaced, Correction(payments.join(" ")), *write, |_| false);
            if payments
                .iter()
                .any(|payment| held_with_items.contains(payment.as_str()))
            {
                register.bar(*write);
            }
        }
        let winning = register.path();
        let loser = edits.and_then(|unit| {
            unit.edits
                .iter()
                .find(|edit| {
                    edit.correction.is_some()
                        && applied.contains(&edit.write)
                        && !winning.contains(&edit.write)
                })
                .map(|edit| edit.write)
        });
        if let (Some(loser), Some(unit)) = (loser, unit) {
            lost.insert(loser);
            state.unit_edits[unit].register.bar(loser);
            continue;
        }

        let held: Vec<String> = corrections
            .iter()
            .filter(|(_, write, _)| !winning.contains(write))
            .flat_map(|(_, _, payments)| payments.clone())
            .collect();
        state.held_payments.extend(held);
        if let Some((_, write)) = register.applied() {
            state.head(&key.1, PAID_CORRECTION, write);
        }
        state.fork_conflicts(
            key,
            PAID_CORRECTION,
            ConflictType::PaidCorrection,
            &register,
        );
        break;
    }
    if !combined.is_empty() {
        state.conflicts.push(Found {
            conflict_type: ConflictType::CombinedRule,
            scope_id: key.1.clone(),
            field: None,
            fork: String::new(),
            units: None,
            parts: combined,
        });
    }
}

/// The first change, in agreed order, that takes the total of the record from 0 or more to below 0
/// while it had not seen an applied write of the other side. One that had seen them all meant it.
fn broken_total(
    state: &State,
    key: &Key,
    unit: Option<usize>,
    at: &HashMap<Write, usize>,
) -> Option<Broken> {
    let items = &state.unit_edits[unit?].register;
    let record = state.record(key.0, &key.1)?;
    let discounts = state.registers.get(&(key.clone(), "discount".to_owned()));
    // The place in agreed order of every write that applies, with what it wrote.
    let mut events: BTreeMap<usize, (Write, Option<f64>, Option<f64>)> = BTreeMap::new();
    let gross = |lines: &[crate::sync::format::Line]| -> f64 {
        lines
            .iter()
            .map(|line| line.quantity as f64 * line.unit_price)
            .sum()
    };
    for (write, value) in items.steps() {
        let position = *at.get(&write)?;
        events.entry(position).or_insert((write, None, None)).1 = Some(gross(&value.lines));
    }
    for (write, value) in discounts.map(Register::steps).unwrap_or_default() {
        let position = *at.get(&write)?;
        events.entry(position).or_insert((write, None, None)).2 = Some(number(Some(value)));
    }

    let mut lines = gross(&items.created().lines);
    let mut discount = number(match discounts {
        Some(register) => Some(register.created()),
        None => record.fields.get("discount"),
    });
    let mut wrote_items = Vec::new();
    let mut wrote_discount = Vec::new();
    for (position, (write, new_lines, new_discount)) in events {
        let before = lines - discount;
        lines = new_lines.unwrap_or(lines);
        discount = new_discount.unwrap_or(discount);
        if before >= -MONEY_TOLERANCE && lines - discount < -MONEY_TOLERANCE {
            let other = match (new_lines, new_discount) {
                (Some(_), None) => &wrote_discount[..],
                (None, Some(_)) => &wrote_items[..],
                _ => &[],
            };
            let others: Vec<Write> = other
                .iter()
                .filter(|(earlier, _)| !state.deletes.had_seen(position, *earlier))
                .map(|&(_, write)| write)
                .collect();
            if !others.is_empty() {
                return Some(Broken {
                    write,
                    items: new_lines.is_some(),
                    discount: new_discount.is_some(),
                    others,
                });
            }
        }
        if new_lines.is_some() {
            wrote_items.push((position, write));
        }
        if new_discount.is_some() {
            wrote_discount.push((position, write));
        }
    }
    None
}

/// Keeps one inventory: the delete that would take the last one does not apply. `state.deleted` must
/// hold the deletes that apply. Returns the records it kept.
pub(super) fn keep_last_inventory(
    state: &mut State,
    deletes: &Deletes,
    changes: &HashMap<usize, Write>,
) -> BTreeSet<Key> {
    let deleting = deletes.deleting();
    // (position, whether it is a delete, the record).
    let mut events: Vec<(usize, bool, Key)> = Vec::new();
    let mut present: BTreeSet<Key> = BTreeSet::new();
    for record in state.records.iter().filter(|one| one.key.0 == "Inventory") {
        let key = &record.key;
        if key.1 == BUILTIN_INVENTORY {
            present.insert(key.clone());
        } else if let Some(position) = deletes.first_touching(key) {
            events.push((position, false, key.clone()));
        }
        if state.deleted.contains(key) {
            if let Some(&position) = deleting.get(key).and_then(|all| all.iter().min()) {
                events.push((position, true, key.clone()));
            }
        }
    }
    events.sort();

    let mut kept = BTreeSet::new();
    let mut gone: Vec<usize> = Vec::new();
    let mut parts = BTreeSet::new();
    for (position, delete, key) in events {
        if !delete {
            present.insert(key);
        } else if present.len() == 1 && present.contains(&key) {
            state.deleted.remove(&key);
            for &own in deleting.get(&key).into_iter().flatten() {
                if let Some(&write) = changes.get(&own) {
                    parts.insert(part(&key, write, Role::Held));
                }
            }
            // The deletes it had not seen: each was fine by itself.
            for &earlier in gone.iter().filter(|&&one| !deletes.had_seen(position, one)) {
                for (other, all) in &deleting {
                    if let (true, Some(&write)) = (all.contains(&earlier), changes.get(&earlier)) {
                        parts.insert(part(other, write, Role::Applied));
                    }
                }
            }
            kept.insert(key);
        } else if present.remove(&key) {
            gone.push(position);
        }
    }
    push_rule(state, ConflictType::LastInventory, "Inventory", parts);
    kept
}

/// What changes who is an admin.
enum Admin<'a> {
    /// A user created, and whether as an admin.
    Created(bool),
    /// A write of the role.
    Role(Write, &'a str),
    Deleted,
}

/// Keeps one admin: the demotion or delete that would take the last one does not apply. Returns the
/// records whose delete it kept from applying. `state.deleted` must hold the deletes that apply.
pub(super) fn keep_last_admin(
    state: &mut State,
    deletes: &Deletes,
    changes: &HashMap<usize, Write>,
) -> BTreeSet<Key> {
    let at = positions(changes);
    let deleting = deletes.deleting();
    let mut kept = BTreeSet::new();
    let mut barred: Vec<(Key, Write)> = Vec::new();
    let mut parts = BTreeSet::new();
    // Each round bars a write or keeps a delete from applying, and then starts over.
    loop {
        let mut events: Vec<(usize, Key, Admin<'_>)> = Vec::new();
        for record in state.records.iter().filter(|one| one.key.0 == "User") {
            let key = &record.key;
            let register = state.registers.get(&(key.clone(), "role".to_owned()));
            let created = match register {
                Some(register) => Some(register.created()),
                None => record.fields.get("role"),
            };
            if let Some(position) = deletes.first_touching(key) {
                let admin = created.and_then(text) == Some("admin");
                events.push((position, key.clone(), Admin::Created(admin)));
            }
            for (write, value) in register.map(Register::steps).unwrap_or_default() {
                if let (Some(&position), Some(role)) = (at.get(&write), text(value)) {
                    events.push((position, key.clone(), Admin::Role(write, role)));
                }
            }
            if state.deleted.contains(key) {
                if let Some(&position) = deleting.get(key).and_then(|all| all.iter().min()) {
                    events.push((position, key.clone(), Admin::Deleted));
                }
            }
        }
        events.sort_by_key(|(position, key, _)| (*position, key.clone()));

        let mut admins: BTreeSet<Key> = BTreeSet::new();
        let mut lost: Vec<(usize, Key, Write)> = Vec::new();
        let mut broken = None;
        for (position, key, event) in events {
            let demotes = match event {
                Admin::Created(admin) => {
                    if admin {
                        admins.insert(key);
                    }
                    continue;
                }
                Admin::Role(_, "admin") => {
                    admins.insert(key);
                    continue;
                }
                Admin::Role(write, _) => Some(write),
                Admin::Deleted => None,
            };
            if admins.len() == 1 && admins.contains(&key) {
                broken = Some((position, key, demotes));
                break;
            }
            if admins.remove(&key) {
                let write = demotes.or_else(|| changes.get(&position).copied());
                if let Some(write) = write {
                    lost.push((position, key, write));
                }
            }
        }
        let Some((position, key, demotion)) = broken else {
            break;
        };
        for (earlier, other, write) in lost {
            if !deletes.had_seen(position, earlier) {
                parts.insert(part(&other, write, Role::Applied));
            }
        }
        match demotion {
            Some(write) => {
                if let Some(register) = state.registers.get_mut(&(key.clone(), "role".to_owned())) {
                    register.bar(write);
                }
                parts.insert(part(&key, write, Role::Held));
                barred.push((key, write));
            }
            None => {
                state.deleted.remove(&key);
                for own in deleting.get(&key).into_iter().flatten() {
                    if let Some(&write) = changes.get(own) {
                        parts.insert(part(&key, write, Role::Held));
                    }
                }
                kept.insert(key);
            }
        }
    }
    for (key, _) in barred {
        state.apply_register(&key, "role");
    }
    push_rule(state, ConflictType::LastAdmin, "User", parts);
    kept
}

fn text(value: &SqlValue) -> Option<&str> {
    match value {
        SqlValue::Text(text) => Some(text),
        _ => None,
    }
}

/// The one conflict of a rule about the whole shop.
fn push_rule(state: &mut State, conflict_type: ConflictType, scope: &str, parts: BTreeSet<Part>) {
    if parts.is_empty() {
        return;
    }
    state.conflicts.push(Found {
        conflict_type,
        scope_id: scope.to_owned(),
        field: None,
        fork: String::new(),
        units: None,
        parts,
    });
}
