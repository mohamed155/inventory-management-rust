//! The rules that writes which are each valid can break together (spec 011, research R4 and R5):
//!
//! - a count or paid correction is never equal to another, so concurrent ones are a fork (FR-024);
//! - a sale or purchase total stays at least 0, where concurrent writes of its items and discount would
//!   take it below;
//! - an admin remains, and an inventory.
//!
//! A rule is decided at the place of a write in agreed order, so no later write releases what it held:
//! the write that would break it is barred in its register, and a delete that would break it does not
//! apply. A version 2 resolution that writes the same again (spec 012, R8) is judged at its own place:
//! what was held stays held, and what the resolution wrote applies if the rule then allows it. The items of an edit, their movements and its correction are one unit (FR-022).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::types::Value as SqlValue;

use crate::sync::compose::{BUILTIN_INVENTORY, COUNT_CORRECTION, PAID_CORRECTION};
use crate::sync::conflicts::{ConflictType, Found, Part, Role};
use crate::sync::replay::deletes::Deletes;
use crate::sync::replay::registers::{Correction, Register, Step, Value, Write};
use crate::sync::replay::{seen_by, Key, State};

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
    for (key, step, write, payment) in std::mem::take(&mut state.corrections) {
        add_correction(paid.entry(key).or_default(), step, write, payment);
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

/// The corrections of one register: in agreed order, what each change did and recorded. A change is
/// one write, however many corrections it made. A pick records none.
type Corrected = Vec<(Step, Write, Vec<String>)>;

fn add_correction(corrected: &mut Corrected, step: Step, write: Write, id: Option<String>) {
    match corrected.last_mut() {
        Some((_, last, ids)) if *last == write => ids.extend(id),
        _ => corrected.push((step, write, id.into_iter().collect())),
    }
}

/// Applies one entry to the register of corrections.
fn correct(
    register: &mut Register<Correction>,
    state: &State,
    step: Step,
    write: Write,
    ids: &[String],
) {
    let value = || Correction(ids.join(" "));
    match step {
        // No two are equal, so what a write had seen does not matter.
        Step::Write(replaced) => register.write(replaced, value(), write, |_| false),
        Step::Resolution => {
            let seen = seen_by(&state.deletes, &state.positions, write);
            register.resolve(value(), write, seen, false);
        }
        Step::Pick(chosen) => register.pick(chosen, write),
    }
}

/// One register per batch of its stock counts: the movements of a count that does not apply are held.
fn counts(state: &mut State) {
    let mut batches: BTreeMap<String, Corrected> = BTreeMap::new();
    for (batch, step, write, movement) in std::mem::take(&mut state.counts) {
        add_correction(batches.entry(batch).or_default(), step, write, movement);
    }
    for (batch, counted) in batches {
        let mut register = Register::new(Correction(String::new()));
        for (step, write, movements) in &counted {
            correct(&mut register, state, *step, *write, movements);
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
    corrections: &[(Step, Write, Vec<String>)],
    at: &HashMap<Write, usize>,
) {
    let unit = state.unit_index.get(key).copied();
    let discount = (key.clone(), "discount".to_owned());
    let mut combined = BTreeSet::new();
    // The edits held because their correction lost. They stay in the fork of the corrections.
    let mut lost: HashSet<Write> = HashSet::new();
    loop {
        if let Some(broken) = broken_total(state, key, unit, at) {
            let deletes = &state.deletes;
            let decides = |write| at.get(&write).is_some_and(|&place| deletes.resolves(place));
            if let (true, Some(unit)) = (broken.items, unit) {
                let register = &mut state.unit_edits[unit].register;
                let held = hold(register, broken.write, decides);
                combined.insert(part(key, held, Role::Held));
            }
            if broken.discount {
                if let Some(register) = state.registers.get_mut(&discount) {
                    let held = hold(register, broken.write, decides);
                    combined.insert(part(key, held, Role::Held));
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
        for (step, write, payments) in corrections {
            correct(&mut register, state, *step, *write, payments);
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
            let deletes = &state.deletes;
            hold(&mut state.unit_edits[unit].register, loser, |write| {
                at.get(&write).is_some_and(|&place| deletes.resolves(place))
            });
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

/// Holds `broken` and what replaced it, and returns the latest of those writes. What a version 2
/// resolution wrote on top, as `decides` says of its write, goes under the value before, to be judged
/// at its own place (spec 012, R8).
fn hold<V: Value>(
    register: &mut Register<V>,
    broken: Write,
    decides: impl Fn(Write) -> bool,
) -> Write {
    let replaced_by = register
        .path()
        .into_iter()
        .skip_while(|&write| write != broken)
        .skip(1)
        .take_while(|&write| !decides(write))
        .collect::<Vec<_>>();
    let held = replaced_by.last().copied().unwrap_or(broken);
    // The latest first, so that a resolution on top moves down one value at a time.
    for &write in replaced_by.iter().rev().chain([&broken]) {
        register.bar_keeping(write, &decides);
    }
    held
}

/// The first change, in agreed order, that takes the total of the record from 0 or more to below 0
/// while it had not seen an applied write of the other side. One that had seen them all meant it.
///
/// A pick of a side of the items (spec 012, FR-025) must not leave the total below 0 at its own place,
/// whatever its device had seen. A side it switches to is judged there and not where its items were
/// written; the other writes keep being judged where they are.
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
    // Where the items of a side that a later pick switched to were written.
    let mut switched = BTreeSet::new();
    for (write, value) in items.steps() {
        let position = *at.get(&write)?;
        let pick = items.switched_by(write).and_then(|pick| at.get(&pick));
        if pick.is_some_and(|&pick| pick > position) {
            switched.insert(position);
        }
        events.entry(position).or_insert((write, None, None)).1 = Some(gross(&value.lines));
    }
    let picked = match items.latest_pick() {
        Some((pick, held)) => {
            let place = *at.get(&pick)?;
            events.entry(place).or_insert((held, None, None));
            Some((place, held))
        }
        None => None,
    };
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
        // The items alone of a switched side are judged at the place of the pick.
        let later = new_discount.is_none() && switched.contains(&position);
        if !later && before >= -MONEY_TOLERANCE && lines - discount < -MONEY_TOLERANCE {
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
        if let Some((_, held)) = picked.filter(|&(place, _)| place == position) {
            // A pick writes the items: a discount that had not seen it is judged against them.
            wrote_items.push((position, held));
            if lines - discount < -MONEY_TOLERANCE {
                return Some(Broken {
                    write: held,
                    items: true,
                    discount: false,
                    others: wrote_discount
                        .last()
                        .map(|&(_, one)| one)
                        .into_iter()
                        .collect(),
                });
            }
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
    // (position, whether it is a delete, the record), taken in this order.
    let mut events: BTreeSet<(usize, bool, Key)> = BTreeSet::new();
    let mut present: BTreeSet<Key> = BTreeSet::new();
    for record in state.records.iter().filter(|one| one.key.0 == "Inventory") {
        let key = &record.key;
        if key.1 == BUILTIN_INVENTORY {
            present.insert(key.clone());
        } else if let Some(position) = deletes.first_touching(key) {
            events.insert((position, false, key.clone()));
        }
        if state.deleted.contains(key) {
            for position in all_places(deletes, deleting.get(key)) {
                events.insert((position, true, key.clone()));
            }
        }
    }

    // The held records, with where each was first held and the parts that list it.
    let mut held: BTreeMap<Key, (usize, BTreeSet<_>)> = BTreeMap::new();
    let mut kept = BTreeSet::new();
    let mut gone: Vec<usize> = Vec::new();
    let mut parts = BTreeSet::new();
    // It ends: what is added while taking them comes after the one taken, and a log has an end.
    while let Some((position, delete, key)) = events.pop_first() {
        // Of the deletes after the first, only one made knowing that it was held is judged again.
        let after = held.get(&key).map(|held| held.0);
        if delete
            && !deletes.resolves(position)
            && after.is_some_and(|first| !deletes.had_seen(position, first))
        {
            continue;
        }
        if !delete {
            present.insert(key);
        } else if present.len() == 1 && present.contains(&key) {
            // A decision that deletes it again comes later, and is judged there.
            let decision = decision_after(deletes, deleting.get(&key), position);
            let again = decision.is_some();
            if let Some(decision) = decision {
                events.insert((decision, true, key.clone()));
            }
            let (_, listed) = held
                .entry(key.clone())
                .or_insert((position, BTreeSet::new()));
            for &own in deleting.get(&key).into_iter().flatten() {
                if again && deletes.resolves(own) && own > position {
                    continue;
                }
                if let Some(&write) = changes.get(&own) {
                    listed.insert(part(&key, write, Role::Held));
                }
            }
            // The deletes it had not seen: each was fine by itself.
            for &earlier in gone.iter().filter(|&&one| !deletes.had_seen(position, one)) {
                for (other, all) in &deleting {
                    if let (true, Some(&write)) = (all.contains(&earlier), changes.get(&earlier)) {
                        listed.insert(part(other, write, Role::Applied));
                    }
                }
            }
            if !again {
                kept.insert(key);
            }
        } else if present.remove(&key) {
            gone.push(position);
            // Deleted after all, by a delete made later: nothing is held, and the conflict closes.
            if !deletes.resolves(position) && held.remove(&key).is_some() {
                kept.remove(&key);
            }
        }
    }
    for key in &kept {
        state.deleted.remove(key);
    }
    parts.extend(held.into_values().flat_map(|(_, listed)| listed));
    push_rule(state, ConflictType::LastInventory, "Inventory", parts);
    kept
}

/// The places in agreed order where the delete of a record is judged: its first, and that of the
/// first decision that deletes it.
fn places(deletes: &Deletes, all: Option<&Vec<usize>>) -> BTreeSet<usize> {
    let all = || all.into_iter().flatten().copied();
    let ordinary = all().filter(|&one| !deletes.resolves(one)).min();
    let decided = all().filter(|&one| deletes.resolves(one)).min();
    ordinary.into_iter().chain(decided).collect()
}

/// [`places`], with every later ordinary delete: a held one can be deleted again.
fn all_places(deletes: &Deletes, all: Option<&Vec<usize>>) -> BTreeSet<usize> {
    let mut found = places(deletes, all);
    found.extend(
        all.into_iter()
            .flatten()
            .filter(|&&one| !deletes.resolves(one)),
    );
    found
}

/// The place of the first decision that had the delete at `position` before it and deletes the record
/// again.
fn decision_after(deletes: &Deletes, all: Option<&Vec<usize>>, position: usize) -> Option<usize> {
    all.into_iter()
        .flatten()
        .copied()
        .filter(|&one| one > position && deletes.resolves(one) && deletes.had_seen(one, position))
        .min()
}

/// Whether an ordinary delete that had the delete at `position` before it deletes the record again.
fn deleted_again(deletes: &Deletes, all: Option<&Vec<usize>>, position: usize) -> bool {
    all.into_iter()
        .flatten()
        .any(|&one| one > position && !deletes.resolves(one) && deletes.had_seen(one, position))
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
    // The users whose held delete a decision makes again later, and where.
    let mut answered: BTreeMap<Key, usize> = BTreeMap::new();
    // Each round does one of three things that are not undone, and then starts over: it bars a role
    // write that applied, keeps a user in `state.deleted` from being deleted, or moves the delete of
    // one to a later decision. A log has only so many of each, so it ends.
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
                // The delete is judged at that decision, and nothing before it is.
                let by = answered.get(key).copied();
                let mut judged = all_places(deletes, deleting.get(key));
                judged.extend(by);
                for position in judged {
                    if by.is_none_or(|by| position >= by) {
                        events.push((position, key.clone(), Admin::Deleted));
                    }
                }
            }
        }
        // A decision makes its new admin before it demotes or deletes one, in one change.
        events.sort_by_key(|(position, key, event)| {
            let takes = !matches!(event, Admin::Created(_) | Admin::Role(_, "admin"));
            (*position, takes && deletes.resolves(*position), key.clone())
        });

        let mut admins: BTreeSet<Key> = BTreeSet::new();
        let mut lost: Vec<(usize, Key, Write)> = Vec::new();
        // The users whose delete has applied by the place being judged.
        let mut gone: BTreeSet<Key> = BTreeSet::new();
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
                    // A decision that had seen the delete of a user makes no admin of them.
                    if !(deletes.resolves(position) && gone.contains(&key)) {
                        admins.insert(key);
                    }
                    continue;
                }
                Admin::Role(write, _) => Some(write),
                Admin::Deleted => None,
            };
            if admins.len() == 1 && admins.contains(&key) {
                // One that was deleted again by someone who saw this delete is judged there.
                let all = deleting.get(&key);
                if demotes.is_none()
                    && decision_after(deletes, all, position).is_none()
                    && deleted_again(deletes, all, position)
                {
                    continue;
                }
                broken = Some((position, key, demotes));
                break;
            }
            if demotes.is_none() {
                gone.insert(key.clone());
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
                    hold(register, write, |other| {
                        at.get(&other).is_some_and(|&place| deletes.resolves(place))
                    });
                }
                parts.insert(part(&key, write, Role::Held));
                barred.push((key, write));
            }
            None => {
                let decision = decision_after(deletes, deleting.get(&key), position);
                for &own in deleting.get(&key).into_iter().flatten() {
                    if decision.is_some() && deletes.resolves(own) && own > position {
                        continue;
                    }
                    if let Some(&write) = changes.get(&own) {
                        parts.insert(part(&key, write, Role::Held));
                    }
                }
                if let Some(decision) = decision {
                    answered.insert(key, decision);
                } else {
                    state.deleted.remove(&key);
                    kept.insert(key);
                }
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
