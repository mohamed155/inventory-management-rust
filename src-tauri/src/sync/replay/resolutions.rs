//! Resolutions (spec 011, research R5, FR-045). Their operations are replayed like any other, and here
//! it is decided which conflicts they close.
//!
//! - A conflict with a resolution is `resolved` when a resolution of it had seen every change it holds.
//!   A change none had seen opens it again, under the same ID. One made after seeing them starts a new
//!   dispute, whose ID holds the old one.
//! - A resolution that had not seen an earlier one of the same conflict, and writes something else,
//!   loses: all it wrote is held, in a `resolution` conflict.
//! - A resolved conflict that the log no longer shows stays listed: `needs_review` when it would be
//!   gone without the resolution too.
//!
//! All of this follows from the log alone, so a device that never had a conflict lists it the same.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde_json::Value as Json;

use crate::error::AppError;
use crate::sync::conflicts::{
    conflict_id, hash, ConflictType, Found, Part, Role, NEEDS_REVIEW, RESOLVED,
};
use crate::sync::format::{Operation, Resolve};
use crate::sync::replay::access::Reason;
use crate::sync::replay::registers::Write;
use crate::sync::replay::{record_table, Key, State};

/// A resolution of the log.
#[derive(Debug)]
struct Resolved {
    conflict: String,
    write: Write,
    position: usize,
    /// Held, because an earlier one that it had not seen wrote something else.
    lost: bool,
    /// Its operations without what differs between two devices making the same choice.
    choice: Json,
    /// The first record it writes.
    record: Option<Key>,
    /// The access it takes from users: a reason to block, or `None` for a demotion.
    takes: Vec<(String, Option<Reason>)>,
}

#[derive(Debug, Default)]
pub(super) struct Resolutions {
    /// In agreed order.
    made: Vec<Resolved>,
    /// Whether the change being replayed is a resolution, and then whether it lost.
    pub current: Option<bool>,
    /// The state of each conflict that is not open, by ID.
    pub closed: BTreeMap<String, &'static str>,
    /// What [`Resolved::takes`] in the resolution conflicts that are open.
    pub lost_access: Vec<(String, Option<Reason>)>,
}

impl Resolutions {
    pub(super) fn closes(&self, conflict: &Found) -> bool {
        self.closed.contains_key(&id_of(conflict))
    }
}

fn id_of(found: &Found) -> String {
    conflict_id(
        found.conflict_type,
        &found.scope_id,
        found.field.as_deref(),
        &found.fork,
    )
}

/// The operations of a change to replay: those of a resolution in place of it.
pub(super) fn open(
    state: &mut State,
    mut operations: Vec<Operation>,
    write: Write,
    position: usize,
) -> Vec<Operation> {
    state.resolutions.current = None;
    // A resolution is a change of its own.
    if !matches!(operations.as_slice(), [Operation::Resolve(_)]) {
        return operations;
    }
    let Some(Operation::Resolve(Resolve {
        conflict_id, ops, ..
    })) = operations.pop()
    else {
        return operations;
    };
    let choice = choice(&ops);
    let lost = state.resolutions.made.iter().any(|earlier| {
        !earlier.lost
            && earlier.conflict == conflict_id
            && earlier.choice != choice
            && !state.deletes.had_seen(position, earlier.position)
    });
    state.resolutions.current = Some(lost);
    state.resolutions.made.push(Resolved {
        conflict: conflict_id,
        write,
        position,
        lost,
        choice,
        record: ops.iter().find_map(record_of),
        takes: ops.iter().flat_map(takes).collect(),
    });
    ops
}

fn choice(operations: &[Operation]) -> Json {
    fn strip(value: &mut Json) {
        match value {
            Json::Object(map) => {
                map.remove("replaces");
                map.remove("createdAt");
                map.values_mut().for_each(strip);
            }
            Json::Array(all) => all.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(operations).unwrap_or(Json::Null);
    strip(&mut value);
    value
}

fn record_of(operation: &Operation) -> Option<Key> {
    let (record_type, id) = match operation {
        Operation::Set {
            record_type, id, ..
        } => (record_type, id),
        Operation::Items(items) => (&items.record_type, &items.id),
        Operation::Delete(delete) => (&delete.record_type, &delete.id),
        _ => return None,
    };
    Some((record_table(record_type).ok()?, id.clone()))
}

fn takes(operation: &Operation) -> Vec<(String, Option<Reason>)> {
    match operation {
        Operation::Set {
            record_type,
            id,
            fields,
        } if record_type == "User" => {
            let mut takes = Vec::new();
            if fields
                .get("role")
                .is_some_and(|role| role.value == "assistant")
            {
                takes.push((id.clone(), None));
            }
            if fields.contains_key("password") {
                takes.push((id.clone(), Some(Reason::PasswordConflict)));
            }
            takes
        }
        Operation::Delete(delete) if delete.record_type == "User" => {
            vec![(delete.id.clone(), Some(Reason::DeleteHeld))]
        }
        _ => Vec::new(),
    }
}

/// One conflict for the resolutions of each conflict that lost.
fn losers(state: &State) -> Vec<Found> {
    let made = &state.resolutions.made;
    let lost: BTreeSet<&str> = made
        .iter()
        .filter(|one| one.lost)
        .map(|one| one.conflict.as_str())
        .collect();
    lost.into_iter()
        .filter_map(|id| {
            let original = state.conflicts.iter().find(|found| id_of(found) == id);
            let first_part = original.and_then(|found| {
                found
                    .parts
                    .iter()
                    .find(|part| part.role != Role::Involved)
                    .map(|part| (part.record_type, part.record_id.clone()))
            });
            let mut record = None;
            let mut parts = BTreeSet::new();
            for one in made.iter().filter(|one| one.conflict == id) {
                let (record_type, record_id) = one.record.clone().or_else(|| first_part.clone())?;
                record.get_or_insert_with(|| record_id.clone());
                // The first one is what the others lost to.
                let role = if one.lost { Role::Held } else { Role::Applied };
                parts.insert(Part {
                    device: one.write.0,
                    seq: one.write.1,
                    role,
                    record_type,
                    record_id,
                });
            }
            Some(Found {
                conflict_type: ConflictType::Resolution,
                scope_id: original.map(|found| found.scope_id.clone()).or(record)?,
                field: original.and_then(|found| found.field.clone()),
                fork: hash(&["resolved", id]),
                units: None,
                parts,
            })
        })
        .collect()
}

/// Says which conflicts of `state` are resolved. Everything else must have found its conflicts.
pub(super) fn settle(state: &mut State) {
    if state.resolutions.made.is_empty() {
        return;
    }
    let mut pending = losers(state);
    pending.append(&mut state.conflicts);
    let mut closed = BTreeMap::new();
    while let Some(mut found) = pending.pop() {
        let id = id_of(&found);
        let winners: Vec<&Resolved> = state
            .resolutions
            .made
            .iter()
            .filter(|one| !one.lost && one.conflict == id)
            .collect();
        if !winners.is_empty() {
            let position = |part: &Part| state.positions.get(&(part.device, part.seq)).copied();
            let had_seen = |later, earlier| state.deletes.had_seen(later, earlier);
            // A payment conflict holds nothing: there it is about every payment.
            let holds = found.parts.iter().any(|part| part.role == Role::Held);
            let unsettled: BTreeSet<Part> = found
                .parts
                .iter()
                .filter(|part| part.role == Role::Held || (!holds && part.role == Role::Applied))
                .filter(|part| {
                    !position(part)
                        .is_some_and(|part| winners.iter().any(|one| had_seen(one.position, part)))
                })
                .cloned()
                .collect();
            if unsettled.is_empty() {
                closed.insert(id, RESOLVED);
            } else if unsettled.iter().all(|part| {
                position(part)
                    .is_some_and(|part| winners.iter().all(|one| had_seen(part, one.position)))
            }) {
                let parts = found
                    .parts
                    .iter()
                    .filter(|part| part.role != Role::Held || unsettled.contains(part))
                    .cloned()
                    .collect();
                pending.push(Found {
                    conflict_type: found.conflict_type,
                    scope_id: found.scope_id.clone(),
                    field: found.field.clone(),
                    fork: hash(&["resolved", &id, &found.fork]),
                    units: found.units,
                    parts,
                });
                found.parts.retain(|part| !unsettled.contains(part));
                closed.insert(id, RESOLVED);
            }
        }
        state.conflicts.push(found);
    }

    state.resolutions.lost_access = state
        .resolutions
        .made
        .iter()
        .filter(|one| one.lost)
        .filter(|one| {
            let dispute = hash(&["resolved", &one.conflict]);
            state
                .conflicts
                .iter()
                .any(|found| found.fork == dispute && !closed.contains_key(&id_of(found)))
        })
        .flat_map(|one| one.takes.clone())
        .collect();
    state.resolutions.closed = closed;
}

/// Adds the resolved conflicts that the log no longer shows, as their resolution saw them.
pub(super) fn vanished(connection: &Connection, state: &mut State) -> Result<(), AppError> {
    let mut listed: BTreeSet<String> = state.conflicts.iter().map(id_of).collect();
    let mut found = Vec::new();
    for resolution in state.resolutions.made.iter().filter(|one| !one.lost) {
        if !listed.insert(resolution.conflict.clone()) {
            continue;
        }
        // Whether `later` had seen `earlier`, by their places in the whole log.
        let had_seen = |later: Write, earlier: Write| match (
            state.positions.get(&later),
            state.positions.get(&earlier),
        ) {
            (Some(&later), Some(&earlier)) => state.deletes.had_seen(later, earlier),
            _ => false,
        };
        let named = |other: State| {
            other
                .conflicts
                .into_iter()
                .find(|one| id_of(one) == resolution.conflict)
        };
        let before = State::from_log_of(connection, |write| {
            write != resolution.write && had_seen(resolution.write, write)
        })?;
        let Some(conflict) = named(before) else {
            continue;
        };
        let without = State::from_log_of(connection, |write| !had_seen(write, resolution.write))?;
        let status = if named(without).is_some() {
            RESOLVED
        } else {
            NEEDS_REVIEW
        };
        found.push((conflict, status));
    }
    for (conflict, status) in found {
        state.resolutions.closed.insert(id_of(&conflict), status);
        state.conflicts.push(conflict);
    }
    Ok(())
}
