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
//! - A version 2 resolution (spec 012, research R3) holds what it saw, so its conflict is listed from
//!   that. Two that make the same decision without seeing each other count once: the later one is
//!   skipped. Every resolution is listed in `Decision`.
//!
//! All of this follows from the log alone, so a device that never had a conflict lists it the same.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::error::AppError;
use crate::sync::conflicts::{
    conflict_id, hash, ConflictType, Found, Listed, Original, Part, Role, NEEDS_REVIEW, RESOLVED,
};
use crate::sync::diagnostics;
use crate::sync::format::{
    v2, Envelope, Mark, Movement, Operation, Replaces, Resolve, Touch, WriteRef,
};
use crate::sync::replay::access::Reason;
use crate::sync::replay::deletes::Deletes;
use crate::sync::replay::permission::{self, Class};
use crate::sync::replay::registers::Write;
use crate::sync::replay::{
    invalid, parent_of, record_table, reuse, scope, Key, State, RECORD_TABLES,
};

/// `Decision.state` (data-model.md).
const APPLIED: &str = "applied";
const SAME: &str = "same";
const HELD: &str = "held";
const NOT_ALLOWED: &str = "not_allowed";

/// A resolution of the log.
#[derive(Debug)]
struct Resolved {
    conflict: String,
    write: Write,
    position: usize,
    /// `Decision.state`, `round`, `decisionKey` and `choice`.
    state: &'static str,
    round: u64,
    key: Option<String>,
    kind: String,
    /// What a version 2 resolution is about, and the sides it saw.
    seen: Option<(v2::About, v2::Sides)>,
    /// The missing units it saw, by batch.
    covers: BTreeMap<String, i64>,
    /// Held, because another decision counts.
    lost: bool,
    /// The conflicts it settles beside its own, each with the choice that counts there for it: the one
    /// it adopts, or those whose disputed decisions a new decision on a dispute replaces.
    settles: Vec<(String, Json)>,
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
    /// Set while the change being replayed is a resolution.
    pub current: Option<Current>,
    /// The state of each conflict that is not open, by ID.
    pub closed: BTreeMap<String, &'static str>,
    /// What [`Resolved::takes`] in the resolution conflicts that are open.
    pub lost_access: Vec<(String, Option<Reason>)>,
    /// The conflict each `resolution` conflict is about, by the ID of the latter.
    originals: BTreeMap<String, String>,
    /// What `adopt` decides, read from all resolutions before any is replayed.
    pub(super) verdicts: Verdicts,
    /// The write of the counting decision, by that of each one that is the same.
    pub(super) aliases: HashMap<Write, Write>,
    /// The conflict of each held write: a held decision's, and every edit on top of one.
    held_writes: HashMap<Write, String>,
    /// The edits made on top of held decisions: the conflict, their write and what they write.
    held_edits: Vec<(String, Write, Key)>,
    /// The writes that were not allowed, and every edit on top of one, with their conflict.
    refused_writes: HashMap<Write, String>,
    /// The edits on top of those, which are sides of the conflict itself.
    refused_edits: Vec<(String, Write, Key)>,
    /// The IDs of the movements and payments of the decisions that have no effect. A device can
    /// have stored them while its decision still counted.
    pub(super) skipped_rows: BTreeSet<String>,
}

/// What [`read_first`] found (spec 012, research R3): which of the earlier decisions a decision on a
/// dispute makes count, and which it leaves held. Empty without a decision on a dispute.
#[derive(Debug, Default, Clone)]
pub(super) struct Verdicts {
    /// The resolutions whose user was not allowed to make them (research R5). They have no effect.
    refused: HashSet<Write>,
    /// The `Decision.state` of each resolution a decision on a dispute decides about.
    state: HashMap<Write, &'static str>,
    /// The first of the decisions that are the same as one decided about, by the write of each other.
    alias: HashMap<Write, Write>,
    /// [`Resolved::settles`].
    settles: HashMap<Write, Vec<(String, Json)>>,
}

/// A resolution as [`read_first`] needs it.
struct Read {
    write: Write,
    position: usize,
    conflict: String,
    choice: Json,
    /// The conflicts a decision on a dispute is about, from the disputed one inwards. Empty for any
    /// other.
    originals: Vec<String>,
    adopts: Option<WriteRef>,
    /// Whether it only confirms what was decided.
    confirms: bool,
}

impl Read {
    /// A decision on a dispute that is neither `adopt` nor `confirm` says what applies by itself:
    /// the disputed decisions stop counting.
    fn replaces_disputed(&self) -> bool {
        !self.originals.is_empty() && self.adopts.is_none() && !self.confirms
    }
}

/// The decisions of `conflict` that count and those held, as far as `verdicts` and what each had seen
/// tell, both in agreed order.
fn split<'r>(
    read: &'r [Read],
    conflict: &str,
    verdicts: &Verdicts,
    seen: &Deletes,
) -> (Vec<&'r Read>, Vec<&'r Read>) {
    let mut counting: Vec<&Read> = Vec::new();
    let mut held = Vec::new();
    for one in read.iter().filter(|one| one.conflict == conflict) {
        let lost = match verdicts.state.get(&one.write) {
            Some(&state) => state == HELD,
            None => counting.iter().any(|earlier| {
                earlier.choice != one.choice
                    && !counting.iter().any(|same| {
                        same.choice == earlier.choice && seen.had_seen(one.position, same.position)
                    })
            }),
        };
        if lost {
            held.push(one);
        } else {
            counting.push(one);
        }
    }
    (counting, held)
}

/// The decisions of `conflict` that are part of a dispute: the held ones, and each one that counts
/// which a held one was made without seeing, and that had not seen it. One of an earlier round, which
/// the disputed ones had seen, is none.
fn disputed<'r>(
    read: &'r [Read],
    conflict: &str,
    verdicts: &Verdicts,
    seen: &Deletes,
) -> Vec<&'r Read> {
    let (counting, held) = split(read, conflict, verdicts, seen);
    let against = |one: &Read| {
        let mut group = counting.iter().filter(|same| same.choice == one.choice);
        held.iter().any(|lost| {
            lost.choice != one.choice
                && !seen.had_seen(one.position, lost.position)
                && !group
                    .clone()
                    .any(|same| seen.had_seen(lost.position, same.position))
        }) && group.next().is_some()
    };
    let mut found: Vec<&Read> = counting
        .iter()
        .copied()
        .filter(|one| against(one))
        .collect();
    found.extend(held.iter().copied());
    found.sort_by_key(|one| one.position);
    found
}

/// The class of the conflict `id` of `state`, `None` when it has none such. A dispute has the class
/// of the conflict it began with.
pub(super) fn class_in(state: &State, id: &str) -> Option<Class> {
    let find = |id: &str| state.conflicts.iter().find(|found| id_of(found) == id);
    let mut found = find(id)?;
    // No chain of disputes is longer than the conflicts are many.
    for _ in 0..state.conflicts.len() {
        if found.conflict_type != ConflictType::Resolution {
            break;
        }
        found = find(state.resolutions.originals.get(&id_of(found))?)?;
    }
    Some(permission::class(
        found.conflict_type.as_str(),
        record_type_of(state, found),
        found.field.as_deref(),
        None,
    ))
}

/// Reads the resolutions of the log before replay (format contract, "Replay" 1). Each comes with its
/// envelope and what it writes, in agreed order. Disputes are decided from the outermost inwards: the
/// decision that counts in one may say which counts in the conflict it is about.
pub(super) fn read_first<'a>(
    devices: &HashMap<String, i64>,
    mut is_admin: impl FnMut(&Envelope, &str) -> Result<bool, AppError>,
    mut names_text: impl FnMut(&Envelope, &str) -> Result<bool, AppError>,
    changes: impl Iterator<
        Item = (
            &'a Envelope,
            Write,
            &'a [Operation],
            Option<&'a v2::Resolve>,
        ),
    >,
) -> Result<Verdicts, AppError> {
    let mut seen = Deletes::default();
    let mut read = Vec::new();
    let mut refused = HashSet::new();
    let changes: Vec<_> = changes.collect();
    let reopened = changes.len();
    for (envelope, write, operations, resolve) in changes {
        // Before anything it says is used: whether its originals are its conflict's, and whether its
        // user may decide that.
        let class = match (resolve, operations) {
            (Some(resolve), _) => permission::names_its_original(&resolve.about, reopened)
                .then(|| permission::class_of(&resolve.about)),
            (None, [Operation::Resolve(resolve)]) => {
                Some(permission::class_of_operations(&resolve.ops))
            }
            (None, _) => continue,
        };
        let mut admin = || match &envelope.user {
            Some(user) => is_admin(envelope, &user.id),
            None => Ok(false),
        };
        let allowed = match (class, resolve, operations) {
            // A version 1 resolution says what it sets and which conflict it decides apart.
            (Some(Class::Text), None, [Operation::Resolve(resolve)]) => {
                admin()? || names_text(envelope, &resolve.conflict_id)?
            }
            (Some(Class::Text), ..) => true,
            (Some(class), ..) => class.resolvable_by(admin()?),
            (None, ..) => false,
        };
        if !allowed {
            refused.insert(write);
            continue;
        }
        let (conflict, choice, originals, adopts, confirms) = if let Some(resolve) = resolve {
            let Some(conflict) = resolve.about.conflict_id() else {
                continue;
            };
            let key = decision_key(&conflict, resolve)?;
            let mut originals = Vec::new();
            let mut about = &resolve.about;
            while let Some(original) = &about.original {
                about = original;
                originals.extend(original.conflict_id());
            }
            let adopts = resolve.ops.iter().find_map(|op| match op {
                v2::Op::Adopt { write } => Some(write.clone()),
                _ => None,
            });
            let confirms = matches!(resolve.choice, v2::Choice::Confirm { .. });
            (conflict, Json::String(key), originals, adopts, confirms)
        } else if let [Operation::Resolve(resolve)] = operations {
            let choice = choice(&resolve.ops);
            (resolve.conflict_id.clone(), choice, Vec::new(), None, false)
        } else {
            continue;
        };
        read.push(Read {
            write,
            position: seen.change(envelope.clone()),
            conflict,
            choice,
            originals,
            adopts,
            confirms,
        });
    }
    let mut verdicts = Verdicts {
        refused,
        ..Verdicts::default()
    };
    if read.iter().all(|one| one.originals.is_empty()) {
        return Ok(verdicts);
    }
    let mut disputes: Vec<(usize, &str)> = read
        .iter()
        .map(|one| (one.originals.len(), one.conflict.as_str()))
        .collect();
    disputes.sort_unstable_by(|a, b| b.cmp(a));
    disputes.dedup();
    // What new decisions replace: held whatever an earlier `adopt` said of it.
    let mut replaced: HashMap<Write, &'static str> = HashMap::new();
    let mut twins: HashMap<Write, Write> = HashMap::new();
    for (_, conflict) in disputes {
        // The decisions of this conflict, with what one further out said of them.
        let (counting, _) = split(&read, conflict, &verdicts, &seen);
        for decider in counting {
            if decider.replaces_disputed() {
                replace(
                    &read,
                    decider,
                    &seen,
                    &mut verdicts,
                    &mut replaced,
                    &mut twins,
                );
                continue;
            }
            let Some(WriteRef(device, seq)) = &decider.adopts else {
                continue;
            };
            let Some(adopted) = devices.get(device).and_then(|&device| {
                let write = (device, i64::try_from(*seq).ok()?);
                read.iter().find(|one| one.write == write)
            }) else {
                continue;
            };
            let mut first = None;
            let group: Vec<usize> = read
                .iter()
                .filter(|one| one.conflict == adopted.conflict && one.choice == adopted.choice)
                .map(|one| one.position)
                .collect();
            for one in read.iter().filter(|one| one.conflict == adopted.conflict) {
                if one.choice == adopted.choice {
                    let state = match first {
                        None => {
                            first = Some(one.write);
                            verdicts.alias.remove(&one.write);
                            APPLIED
                        }
                        Some(first) => {
                            verdicts.alias.insert(one.write, first);
                            SAME
                        }
                    };
                    verdicts.state.insert(one.write, state);
                } else if !seen.had_seen(one.position, decider.position)
                    && !group.iter().any(|&of| seen.had_seen(of, one.position))
                {
                    // One that the adopted decision had seen is of an earlier round, and one made
                    // after seeing the `adopt` of a later one.
                    verdicts.state.insert(one.write, HELD);
                }
            }
            // The decisions that are the same as the adopting one settle it with it.
            for one in read
                .iter()
                .filter(|one| one.conflict == conflict && one.choice == decider.choice)
            {
                verdicts
                    .settles
                    .entry(one.write)
                    .or_default()
                    .push((adopted.conflict.clone(), adopted.choice.clone()));
            }
        }
    }
    for (write, state) in replaced {
        verdicts.state.insert(write, state);
        match twins.get(&write) {
            Some(&first) => verdicts.alias.insert(write, first),
            None => verdicts.alias.remove(&write),
        };
    }
    Ok(verdicts)
}

/// Holds the disputed decisions that the new decision `decider` replaces, of each conflict it is
/// about, and notes that it settles those. Equal ones are held once: the others are the same.
fn replace(
    read: &[Read],
    decider: &Read,
    seen: &Deletes,
    verdicts: &mut Verdicts,
    replaced: &mut HashMap<Write, &'static str>,
    twins: &mut HashMap<Write, Write>,
) {
    for original in &decider.originals {
        let mut found = disputed(read, original, verdicts, seen);
        // One made after seeing the new decision is of a later round.
        found.retain(|one| !seen.had_seen(one.position, decider.position));
        if found.is_empty() {
            continue;
        }
        let mut firsts: Vec<&Read> = Vec::new();
        for one in found {
            let state = match firsts.iter().find(|first| first.choice == one.choice) {
                Some(first) => {
                    twins.insert(one.write, first.write);
                    verdicts.alias.insert(one.write, first.write);
                    SAME
                }
                None => {
                    firsts.push(one);
                    HELD
                }
            };
            replaced.insert(one.write, state);
            verdicts.state.insert(one.write, state);
        }
        for one in read
            .iter()
            .filter(|one| one.conflict == decider.conflict && one.choice == decider.choice)
        {
            verdicts
                .settles
                .entry(one.write)
                .or_default()
                .push((original.clone(), one.choice.clone()));
        }
    }
}

fn decision_key(conflict: &str, resolve: &v2::Resolve) -> Result<String, AppError> {
    v2::decision_key(conflict, resolve.round, &resolve.choice, &resolve.ops)
        .map_err(|_| invalid("a resolution cannot be read"))
}

/// Makes the change being replayed apply nothing, as a resolution that lost does.
pub(super) fn hold(state: &mut State) {
    state.resolutions.current = Some(Current {
        lost: true,
        marks: None,
        covers: BTreeSet::new(),
    });
}

/// Whether the resolution `resolve` is the same decision as one already replayed, and so skipped.
pub(super) fn is_same(
    state: &State,
    resolve: &v2::Resolve,
    write: Write,
    position: usize,
) -> Result<bool, AppError> {
    let Some(conflict) = resolve.about.conflict_id() else {
        return Ok(false);
    };
    let choice = Json::String(decision_key(&conflict, resolve)?);
    Ok(judge(state, &conflict, &choice, write, position).0 == SAME)
}

/// Whether the resolution of `write` was not allowed.
pub(super) fn is_refused(state: &State, write: Write) -> bool {
    state.resolutions.verdicts.refused.contains(&write)
}

/// Notes what a change that is no resolution writes on top of held writes: it is held with them.
/// `true` when it is on top of one that was not allowed, so that it applies nothing itself: a held
/// write holds what is on it, but one that is not allowed is not replayed at all.
pub(super) fn note_edit(state: &mut State, write: Write, operations: &[Operation]) -> bool {
    let mut unapplied = false;
    if state.resolutions.held_writes.is_empty() && state.resolutions.refused_writes.is_empty() {
        return unapplied;
    }
    for operation in operations {
        let (replaced, record): (Vec<&Replaces>, Option<Key>) = match operation {
            Operation::Set { fields, .. } => (
                fields.values().map(|field| &field.replaces).collect(),
                record_of(operation),
            ),
            Operation::Items(items) => (vec![&items.replaces], record_of(operation)),
            Operation::Movement(op) => (
                op.replaces.iter().collect(),
                Some(("ProductBatch", op.batch_id.clone())),
            ),
            Operation::Payment(op) => (
                op.replaces.iter().collect(),
                op.sale_id
                    .clone()
                    .map(|id| ("Sale", id))
                    .or_else(|| op.purchase_id.clone().map(|id| ("Purchase", id))),
            ),
            _ => continue,
        };
        let Some(record) = record else {
            continue;
        };
        let replaced: Vec<Write> = replaced
            .into_iter()
            .filter_map(|replaces| {
                let Replaces::Write(WriteRef(device, seq)) = replaces else {
                    return None;
                };
                Some((*state.devices.get(device)?, i64::try_from(*seq).ok()?))
            })
            .collect();
        let of = |writes: &HashMap<Write, String>| {
            replaced
                .iter()
                .find_map(|replaced| writes.get(replaced).cloned())
        };
        let resolutions = &mut state.resolutions;
        if let Some(conflict) = of(&resolutions.refused_writes) {
            unapplied = true;
            resolutions.refused_writes.insert(write, conflict.clone());
            resolutions.refused_edits.push((conflict, write, record));
        } else if let Some(conflict) = of(&resolutions.held_writes) {
            resolutions.held_writes.insert(write, conflict.clone());
            resolutions.held_edits.push((conflict, write, record));
        }
    }
    unapplied
}

/// The resolution being replayed.
#[derive(Debug)]
pub(super) struct Current {
    pub lost: bool,
    /// For version 2: what it writes beside each movement and payment, by ID.
    pub marks: Option<HashMap<String, Mark>>,
    /// The batches whose missing units it covers.
    pub covers: BTreeSet<String>,
}

/// A version 2 `pick`.
#[derive(Debug)]
pub(super) struct Pick {
    pub record_type: String,
    pub id: String,
    pub field: String,
    pub write: WriteRef,
}

/// The deletes of one record that a version 2 `restore` cancels.
#[derive(Debug)]
pub(super) struct Restore {
    pub record_type: String,
    pub id: String,
    pub deletes: Vec<WriteRef>,
}

/// What a change does once it is opened.
pub(super) struct Opened {
    pub operations: Vec<Operation>,
    pub picks: Vec<Pick>,
    pub restores: Vec<Restore>,
    /// Whether it counts for the delete rules.
    pub touches: bool,
    /// The decisions that it counts as one with.
    pub joined: Vec<Write>,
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

/// The operations of a change to replay: those of a resolution in place of it. `resolve` is the body
/// of a version 2 change, whose `operations` are what it writes (see `Envelope::effects`).
pub(super) fn open(
    state: &mut State,
    mut operations: Vec<Operation>,
    resolve: Option<v2::Resolve>,
    write: Write,
    position: usize,
) -> Result<Opened, AppError> {
    state.resolutions.current = None;
    if let Some(resolve) = resolve {
        return open_v2(state, operations, resolve, write, position);
    }
    let plain = |operations| {
        Ok(Opened {
            operations,
            picks: Vec::new(),
            restores: Vec::new(),
            touches: true,
            joined: Vec::new(),
        })
    };
    // A resolution is a change of its own.
    if !matches!(operations.as_slice(), [Operation::Resolve(_)]) {
        return plain(operations);
    }
    let Some(Operation::Resolve(Resolve {
        conflict_id, ops, ..
    })) = operations.pop()
    else {
        return plain(operations);
    };
    let choice = choice(&ops);
    let refused = is_refused(state, write);
    let (decided, first) = if refused {
        (NOT_ALLOWED, None)
    } else {
        judge(state, &conflict_id, &choice, write, position)
    };
    let lost = decided == HELD || refused;
    if refused {
        let writes = &mut state.resolutions.refused_writes;
        writes.insert(write, conflict_id.clone());
    } else {
        note_decision(state, &conflict_id, write, lost, first);
    }
    state.resolutions.current = Some(Current {
        lost,
        marks: None,
        covers: BTreeSet::new(),
    });
    state.resolutions.made.push(Resolved {
        conflict: conflict_id,
        write,
        position,
        state: decided,
        round: 1,
        key: None,
        kind: "legacy".to_owned(),
        seen: None,
        covers: BTreeMap::new(),
        lost,
        settles: Vec::new(),
        choice,
        record: ops.iter().find_map(record_of),
        takes: ops.iter().flat_map(takes).collect(),
    });
    if refused {
        let rows = ops.iter().flat_map(row_ids);
        state.resolutions.skipped_rows.extend(rows);
    }
    plain(if refused { Vec::new() } else { ops })
}

/// The IDs of the movements and payments that a version 1 operation writes.
fn row_ids(operation: &Operation) -> Vec<String> {
    let movements = |all: &[Movement]| all.iter().map(|one| one.id.clone()).collect::<Vec<_>>();
    match operation {
        Operation::Movement(one) => vec![one.id.clone()],
        Operation::Payment(one) => vec![one.id.clone()],
        Operation::Items(items) => {
            let mut ids = movements(&items.movements);
            ids.extend(items.payment.iter().map(|one| one.id.clone()));
            ids
        }
        Operation::Delete(delete) => movements(&delete.movements),
        _ => Vec::new(),
    }
}

fn open_v2(
    state: &mut State,
    operations: Vec<Operation>,
    resolve: v2::Resolve,
    write: Write,
    position: usize,
) -> Result<Opened, AppError> {
    let mut nothing = Opened {
        operations: Vec::new(),
        picks: Vec::new(),
        restores: Vec::new(),
        touches: false,
        joined: Vec::new(),
    };
    // The validator accepts only known conflict types.
    let Some(conflict) = resolve.about.conflict_id() else {
        return Ok(nothing);
    };
    let key = decision_key(&conflict, &resolve)?;
    let kind = serde_json::to_value(&resolve.choice)
        .ok()
        .and_then(|choice| choice.get("kind")?.as_str().map(str::to_owned))
        .ok_or_else(|| invalid("a resolution has no choice"))?;
    let choice = Json::String(key.clone());
    let refused = is_refused(state, write);
    let (decided, first) = if refused {
        (NOT_ALLOWED, None)
    } else {
        judge(state, &conflict, &choice, write, position)
    };
    let lost = decided == HELD || refused;
    if refused {
        let writes = &mut state.resolutions.refused_writes;
        writes.insert(write, conflict.clone());
    } else {
        note_decision(state, &conflict, write, lost, first);
    }
    let settles = state.resolutions.verdicts.settles.get(&write).cloned();
    let settles = settles.unwrap_or_default();
    let joined = join(state, position, first, &settles);
    let lost = lost || state.resolutions.held_writes.contains_key(&write);
    let joined = if lost { Vec::new() } else { joined };
    state.resolutions.current = Some(Current {
        lost,
        marks: Some(marks(&conflict, &resolve.ops)),
        covers: resolve.covers.keys().cloned().collect(),
    });
    let record = operations.iter().find_map(record_of);
    let takes = operations.iter().flat_map(takes).collect();
    state.resolutions.made.push(Resolved {
        conflict,
        write,
        position,
        state: decided,
        round: resolve.round,
        key: Some(key),
        kind,
        seen: Some((resolve.about, resolve.sides)),
        covers: resolve.covers,
        lost,
        settles,
        choice,
        record,
        takes,
    });
    // Another change made the same decision: its operations stand for these. One that was not
    // allowed is skipped too.
    if decided == SAME || refused {
        let rows = marks("", &resolve.ops).into_keys();
        state.resolutions.skipped_rows.extend(rows);
        nothing.joined = joined;
        return Ok(nothing);
    }
    // What `adopt` decides was read before the replay.
    let mut picks = Vec::new();
    let mut restores = Vec::new();
    for op in resolve.ops {
        match op {
            v2::Op::Pick {
                record_type,
                id,
                field,
                write,
            } => picks.push(Pick {
                record_type,
                id,
                field,
                write,
            }),
            v2::Op::Restore {
                record_type,
                id,
                deletes,
            } if !lost => restores.push(Restore {
                record_type,
                id,
                deletes,
            }),
            _ => {}
        }
    }
    Ok(Opened {
        operations,
        picks,
        restores,
        touches: decided == APPLIED,
        joined,
    })
}

/// The `Decision.state` of the resolution of `conflict` at `position`, and the write of the one it is
/// the same as. One that had not seen an earlier one that counts is the same decision, or loses to
/// it, unless an `adopt` says otherwise.
fn judge(
    state: &State,
    conflict: &str,
    choice: &Json,
    write: Write,
    position: usize,
) -> (&'static str, Option<Write>) {
    let verdicts = &state.resolutions.verdicts;
    if let Some(&decided) = verdicts.state.get(&write) {
        return (decided, verdicts.alias.get(&write).copied());
    }
    let counting = || {
        let made = state.resolutions.made.iter();
        made.filter(|one| !one.lost && one.conflict == conflict)
    };
    let mut first = None;
    for earlier in counting() {
        if earlier.choice == *choice {
            if !state.deletes.had_seen(position, earlier.position) {
                first.get_or_insert(earlier.write);
            }
        // Seeing any of those that made a decision is seeing it.
        } else if !counting().any(|one| {
            one.choice == earlier.choice && state.deletes.had_seen(position, one.position)
        }) {
            return (HELD, None);
        }
    }
    (if first.is_some() { SAME } else { APPLIED }, first)
}

/// Notes for the delete rules that the resolution at `position` counts as one with the decision it is
/// the same as, and with those it adopts: what it had seen, they had seen. Returns their writes.
fn join(
    state: &mut State,
    position: usize,
    first: Option<Write>,
    settles: &[(String, Json)],
) -> Vec<Write> {
    let adopted = state.resolutions.made.iter().filter(|one| {
        !one.lost
            && (first == Some(one.write)
                || settles
                    .iter()
                    .any(|(of, choice)| one.conflict == *of && one.choice == *choice))
    });
    let mut joined = Vec::new();
    for one in adopted {
        state.deletes.join(one.position, position);
        joined.push(one.write);
    }
    joined
}

/// Keeps what later changes need to know of a decision.
fn note_decision(
    state: &mut State,
    conflict: &str,
    write: Write,
    lost: bool,
    first: Option<Write>,
) {
    if lost {
        let held = &mut state.resolutions.held_writes;
        held.insert(write, conflict.to_owned());
    }
    if let Some(first) = first {
        state.resolutions.aliases.insert(write, first);
        // The same as a held one is held: so are the edits on top of it.
        if let Some(of) = state.resolutions.held_writes.get(&first).cloned() {
            state.resolutions.held_writes.insert(write, of);
        }
    }
}

fn marks(conflict: &str, ops: &[v2::Op]) -> HashMap<String, Mark> {
    let mark = |purpose: &Option<String>, removes: Option<&String>| Mark {
        conflict_id: Some(conflict.to_owned()),
        purpose: purpose.clone(),
        removes: removes.cloned(),
    };
    let movement = |entry: &v2::MovementEntry| (entry.id.clone(), mark(&entry.purpose, None));
    let payment = |entry: &v2::PaymentEntry| {
        (
            entry.id.clone(),
            mark(&entry.purpose, entry.removes.as_ref()),
        )
    };
    let mut marks = HashMap::new();
    for op in ops {
        match op {
            v2::Op::Items {
                movements,
                payment: paid,
                ..
            } => {
                marks.extend(movements.iter().map(movement));
                marks.extend(paid.iter().map(payment));
            }
            v2::Op::Delete { movements, .. } => marks.extend(movements.iter().map(movement)),
            v2::Op::Movement(entry) => marks.extend([movement(entry)]),
            v2::Op::Payment(entry) => marks.extend([payment(entry)]),
            _ => {}
        }
    }
    marks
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

/// One conflict for the resolutions of each conflict that lost, with the ID of that conflict.
fn losers(state: &State) -> Vec<(Found, String)> {
    let made = &state.resolutions.made;
    let lost: BTreeSet<&str> = made
        .iter()
        .filter(|one| one.lost && one.state != NOT_ALLOWED)
        .map(|one| one.conflict.as_str())
        .collect();
    // Each database numbers the devices in its own way, so parts are put in order by the devices' IDs.
    let devices: HashMap<i64, &str> = state
        .devices
        .iter()
        .map(|(id, &local)| (local, id.as_str()))
        .collect();
    let deleting = if lost.is_empty() {
        HashMap::new()
    } else {
        state.deletes.deleting()
    };
    lost.into_iter()
        .filter_map(|id| {
            let original = state.conflicts.iter().find(|found| id_of(found) == id);
            let first_part = original.and_then(|found| {
                found
                    .parts
                    .iter()
                    .filter(|part| part.role != Role::Involved)
                    .min_by_key(|part| (devices.get(&part.device), part.seq, &part.record_id))
                    .map(|part| (part.record_type, part.record_id.clone()))
            });
            let mut record = None;
            let mut parts = BTreeSet::new();
            // A decision that writes no record, of a conflict that is gone: the first it saw.
            let seen_part = made
                .iter()
                .filter(|one| one.conflict == id)
                .find_map(|one| one.seen.as_ref())
                .and_then(|(_, sides)| {
                    let side = sides
                        .parts
                        .iter()
                        .filter(|side| side.2 != Role::Involved.as_str())
                        .min_by_key(|side| (&side.0, side.1, &side.4))?;
                    Some((record_table(&side.3).ok()?, side.4.clone()))
                });
            for one in made
                .iter()
                .filter(|one| one.conflict == id && one.state != NOT_ALLOWED)
            {
                let (record_type, record_id) = one
                    .record
                    .clone()
                    .or_else(|| first_part.clone())
                    .or_else(|| seen_part.clone())?;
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
            // What was written on top of a held decision, unless one that counts had seen it.
            for (_, write, (record_type, record_id)) in state
                .resolutions
                .held_edits
                .iter()
                .filter(|edit| edit.0 == id)
            {
                let Some(&edit) = state.positions.get(write) else {
                    continue;
                };
                let answered = made.iter().any(|one| {
                    !one.lost && counts_for(one, id) && state.deletes.had_seen(one.position, edit)
                });
                if !answered {
                    parts.insert(Part {
                        device: write.0,
                        seq: write.1,
                        role: Role::Held,
                        record_type,
                        record_id: record_id.clone(),
                    });
                }
            }
            // The original's scope and field as the decisions name them, which is the same whether or
            // not replay still finds it. A version 1 resolution names none.
            let about = made
                .iter()
                .filter(|one| one.conflict == id)
                .find_map(|one| one.seen.as_ref())
                .map(|(about, _)| about);
            let found = Found {
                conflict_type: ConflictType::Resolution,
                scope_id: about
                    .map(|about| about.id.clone())
                    .or_else(|| original.map(|found| found.scope_id.clone()))
                    .or(record)?,
                field: match about {
                    Some(about) => about.field.clone(),
                    None => original.and_then(|found| found.field.clone()),
                },
                fork: hash(&["resolved", id]),
                units: None,
                parts,
            };
            (!deleted(state, &deleting, &found)).then(|| (found, id.to_owned()))
        })
        .collect()
}

/// Whether every held record of a dispute was deleted, itself or with what contains it, by a user
/// who had every held decision (spec 011 FR-044). A delete that a decision makes is a side of the
/// dispute, or settles another one, and closes none (FR-046).
fn deleted(state: &State, deleting: &HashMap<&Key, Vec<usize>>, found: &Found) -> bool {
    let held = || found.parts.iter().filter(|part| part.role == Role::Held);
    let Some(places) = held()
        .map(|part| state.positions.get(&(part.device, part.seq)).copied())
        .collect::<Option<Vec<usize>>>()
        .filter(|places| !places.is_empty())
    else {
        return false;
    };
    let had_all = |delete: usize| {
        !state.deletes.resolves(delete)
            && places
                .iter()
                .all(|&place| state.deletes.had_seen(delete, place))
    };
    held().all(|part| {
        let mut key: Key = (part.record_type, part.record_id.clone());
        loop {
            let by_all = deleting
                .get(&key)
                .is_some_and(|all| all.iter().any(|&one| had_all(one)));
            if by_all && state.deleted.contains(&key) {
                return true;
            }
            let Some((parent, column)) = parent_of(key.0) else {
                return false;
            };
            match state
                .record(key.0, &key.1)
                .and_then(|record| record.fields.get(column))
            {
                Some(SqlValue::Text(id)) => key = (parent, id.clone()),
                _ => return false,
            }
        }
    })
}

/// Whether the decision `one` settles the conflict `id`: its own, or the one it adopted for.
fn counts_for(one: &Resolved, id: &str) -> bool {
    one.conflict == id || one.settles.iter().any(|(of, _)| of == id)
}

/// Whether the last decision that counts for the shortage `conflict` cancelled fewer units than it saw
/// missing: the shortage was smaller, or never was (spec 012, research R4).
fn covered_less(state: &State, conflict: &str) -> bool {
    let counting = state
        .resolutions
        .made
        .iter()
        .rfind(|one| one.state == APPLIED && decides(one, conflict));
    counting.is_some_and(|one| {
        is_shortage(one)
            && one.covers.iter().any(|(batch, &seen)| {
                let units = state.stock.covered.get(&(one.write, batch.clone()));
                units.copied().unwrap_or_default() < seen
            })
    })
}

/// Whether what `one` wrote is the decision of `conflict`: its own, or for a new decision on a
/// dispute those of the originals it replaced, not the dispute. One that adopts leaves it to the
/// decision it adopted.
fn decides(one: &Resolved, conflict: &str) -> bool {
    let replaces = one.settles.iter().any(|(_, choice)| *choice == one.choice);
    if replaces {
        one.settles.iter().any(|(of, _)| of == conflict)
    } else {
        one.conflict == conflict
    }
}

/// What `one` decides for the conflict `id`: one that adopts decides there what it adopted.
fn decided<'r>(one: &'r Resolved, id: &str) -> &'r Json {
    let adopted = one.settles.iter().find(|(of, _)| of == id);
    adopted.map_or(&one.choice, |(_, choice)| choice)
}

fn is_shortage(resolution: &Resolved) -> bool {
    let shortage = ConflictType::Shortage.as_str();
    resolution.seen.as_ref().is_some_and(|(about, _)| {
        let mut about = about;
        while let Some(original) = &about.original {
            about = original;
        }
        about.conflict_type == shortage
    })
}

/// Says which conflicts of `state` are resolved. Everything else must have found its conflicts.
pub(super) fn settle(state: &mut State) {
    if state.resolutions.made.is_empty() {
        return;
    }
    let mut originals = BTreeMap::new();
    let mut pending: Vec<Found> = losers(state)
        .into_iter()
        .map(|(found, original)| {
            originals.insert(id_of(&found), original);
            found
        })
        .collect();
    pending.append(&mut state.conflicts);
    let mut closed = BTreeMap::new();
    while let Some(mut found) = pending.pop() {
        let id = id_of(&found);
        for (_, write, (record_type, record_id)) in state
            .resolutions
            .refused_edits
            .iter()
            .filter(|edit| edit.0 == id)
        {
            found.parts.insert(Part {
                device: write.0,
                seq: write.1,
                role: Role::Held,
                record_type,
                record_id: record_id.clone(),
            });
        }
        let winners: Vec<&Resolved> = state
            .resolutions
            .made
            .iter()
            .filter(|one| !one.lost && counts_for(one, &id))
            .collect();
        if !winners.is_empty() {
            let position = |part: &Part| state.positions.get(&(part.device, part.seq)).copied();
            let had_seen = |later, earlier| state.deletes.had_seen(later, earlier);
            // A version 2 decision that a rule holds (one admin, one inventory, a total of at least 0,
            // one record per phone or username) has not settled that, and neither has one that decides
            // the same: the rule asks again (spec 011 FR-044). For a phone or username, that is a claim
            // the decision had not seen taking the value from the keeper it wrote it to.
            // Version 1 stays as it is.
            let rule = matches!(
                found.conflict_type,
                ConflictType::LastAdmin
                    | ConflictType::LastInventory
                    | ConflictType::CombinedRule
                    | ConflictType::DuplicatePhone
                    | ConflictType::DuplicateUsername
            );
            let settles = |one: &Resolved, part: usize| {
                let same_as_held = rule
                    && winners.iter().any(|held| {
                        held.seen.is_some()
                            && held.position == part
                            && decided(held, &id) == decided(one, &id)
                    });
                !same_as_held && had_seen(one.position, part)
            };
            // A payment conflict holds nothing: there it is about every payment.
            let holds = found.parts.iter().any(|part| part.role == Role::Held);
            let unsettled: BTreeSet<Part> = found
                .parts
                .iter()
                .filter(|part| part.role == Role::Held || (!holds && part.role == Role::Applied))
                .filter(|part| {
                    !position(part).is_some_and(|part| winners.iter().any(|one| settles(one, part)))
                })
                .cloned()
                .collect();
            // The same decision made twice, and the one that adopts it, count as one: a change that
            // had seen any of them had seen it.
            let mut groups: Vec<(&Json, Vec<usize>)> = Vec::new();
            for one in &winners {
                let choice = decided(one, &id);
                match groups.iter_mut().find(|group| group.0 == choice) {
                    Some(group) => group.1.push(one.position),
                    None => groups.push((choice, vec![one.position])),
                }
            }
            if unsettled.is_empty() {
                let status = if covered_less(state, &id) {
                    NEEDS_REVIEW
                } else {
                    RESOLVED
                };
                closed.insert(id, status);
            } else if unsettled.iter().all(|part| {
                position(part).is_some_and(|part| {
                    groups
                        .iter()
                        .all(|group| group.1.iter().any(|&one| had_seen(part, one)))
                })
            }) {
                // A decision's own claim of a phone or username that is held again has its keeper
                // in `unsettled`, so the records it gave another value are not asked about again.
                let taken_back = matches!(
                    found.conflict_type,
                    ConflictType::DuplicatePhone | ConflictType::DuplicateUsername
                ) && unsettled.iter().any(|part| {
                    winners
                        .iter()
                        .any(|one| position(part) == Some(one.position))
                });
                let parts = found
                    .parts
                    .iter()
                    .filter(|part| match part.role {
                        Role::Held => unsettled.contains(part),
                        _ => {
                            !taken_back
                                || !position(part).is_some_and(|part| {
                                    winners.iter().any(|one| had_seen(one.position, part))
                                })
                        }
                    })
                    .cloned()
                    .collect();
                let again = Found {
                    conflict_type: found.conflict_type,
                    scope_id: found.scope_id.clone(),
                    field: found.field.clone(),
                    fork: hash(&["resolved", &id, &found.fork]),
                    units: found.units,
                    parts,
                };
                if let Some(original) = originals.get(&id).cloned() {
                    originals.insert(id_of(&again), original);
                }
                pending.push(again);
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
        .filter(|one| one.lost && one.state != NOT_ALLOWED)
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
    state.resolutions.originals = originals;
}

/// Adds the resolved conflicts that the log no longer shows, as their resolution saw them. `false`
/// when a part of the log was read and that is not enough to tell: the whole log must be.
pub(super) fn vanished(connection: &Connection, state: &mut State) -> Result<bool, AppError> {
    let mut listed: BTreeSet<String> = state.conflicts.iter().map(id_of).collect();
    let mut found = Vec::new();
    let made = &state.resolutions.made;
    // A conflict whose decisions are all replaced is listed as the one that replaced them saw it.
    let replaced = |conflict: &str| {
        made.iter()
            .any(|one| !one.lost && one.settles.iter().any(|(of, _)| of == conflict))
    };
    for resolution in made
        .iter()
        .filter(|one| one.state != NOT_ALLOWED && (!one.lost || replaced(&one.conflict)))
    {
        if !listed.insert(resolution.conflict.clone()) {
            continue;
        }
        // Part of the log is complete only for the affected records.
        let outside = resolution
            .seen
            .as_ref()
            .is_some_and(|(about, _)| !state.wants_id(&about.id));
        if outside {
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
        let named = |mut other: State| {
            let original = other.resolutions.originals.remove(&resolution.conflict);
            other
                .conflicts
                .into_iter()
                .find(|one| id_of(one) == resolution.conflict)
                .map(|one| (one, original))
        };
        let (conflict, original) = match &resolution.seen {
            // It holds what it saw, so the log needn't be read as it was then.
            Some((about, sides)) => {
                let Some(conflict) = seen_conflict(state, about, sides) else {
                    continue;
                };
                let original = about.original.as_ref();
                (
                    conflict,
                    original.and_then(|original| original.conflict_id()),
                )
            }
            None => {
                let before = State::from_log_of(connection, |write| {
                    write != resolution.write && had_seen(resolution.write, write)
                })?;
                match named(before) {
                    Some(before) => before,
                    None => continue,
                }
            }
        };
        // A version 2 shortage is judged by the units it covered, without another replay. Another
        // version 2 one only needs one for changes that neither saw it nor were seen by it.
        // The last one that counts: an old confirmation says nothing about a later decision.
        let confirmed = made
            .iter()
            .rfind(|one| !one.lost && counts_for(one, &resolution.conflict))
            .is_some_and(|one| one.kind == "confirm");
        let holds = match &resolution.seen {
            Some(_) if is_shortage(resolution) => !covered_less(state, &resolution.conflict),
            // Someone looked at it again and let it stand (FR-047).
            _ if confirmed => true,
            Some((about, sides)) => {
                match still_exists(connection, state, resolution, about, sides)? {
                    Some(holds) => holds,
                    None => return Ok(false),
                }
            }
            None => {
                let without =
                    State::from_log_of(connection, |write| !had_seen(write, resolution.write))?;
                named(without).is_some()
            }
        };
        let status = if holds { RESOLVED } else { NEEDS_REVIEW };
        found.push((conflict, original, status));
    }
    for (conflict, original, status) in found {
        if let Some(original) = original {
            state
                .resolutions
                .originals
                .insert(id_of(&conflict), original);
        }
        state.resolutions.closed.insert(id_of(&conflict), status);
        state.conflicts.push(conflict);
    }
    Ok(true)
}

/// Whether the conflict of a version 2 resolution exists without it (spec 012, research R7). It does,
/// unless changes that could matter were made without seeing it, nor seen by it. Only then is the log
/// replayed without it, and the answer is kept in `ReviewCheck` until those changes differ. `None`
/// when the part of the log that was read is not enough.
fn still_exists(
    connection: &Connection,
    state: &State,
    resolution: &Resolved,
    about: &v2::About,
    sides: &v2::Sides,
) -> Result<Option<bool>, AppError> {
    let mut inner = about;
    while let Some(original) = &inner.original {
        inner = original;
    }
    let mut records: BTreeSet<(String, String)> = sides
        .parts
        .iter()
        .map(|side| (side.3.clone(), side.4.clone()))
        .collect();
    records.insert((inner.record_type.clone(), inner.id.clone()));
    widen(connection, inner, &mut records)?;

    // Other decisions of this conflict would settle it where this one is left out.
    let own: HashSet<Write> = state
        .resolutions
        .made
        .iter()
        .filter(|one| one.conflict == resolution.conflict)
        .map(|one| one.write)
        .collect();
    let mut statement = connection.prepare_cached(
        "SELECT DISTINCT t.device, t.seq FROM ChangeTouch t
         JOIN \"Change\" c ON c.device = t.device AND c.seq = t.seq
         WHERE t.recordType = ?1 AND t.recordId = ?2 AND c.status = 'ready'",
    )?;
    let mut concurrent: BTreeSet<Write> = BTreeSet::new();
    let decided = resolution.position;
    for (record_type, id) in &records {
        let mut rows = statement.query(params![record_type, id])?;
        while let Some(row) = rows.next()? {
            let write: Write = (row.get(0)?, row.get(1)?);
            if own.contains(&write) {
                continue;
            }
            let Some(&position) = state.positions.get(&write) else {
                // Left out of the whole log, or not read.
                if state.affected.is_some() {
                    return Ok(None);
                }
                continue;
            };
            if !state.deletes.had_seen(decided, position)
                && !state.deletes.had_seen(position, decided)
            {
                concurrent.insert(write);
            }
        }
    }
    if concurrent.is_empty() {
        return Ok(Some(true));
    }

    let named: Vec<String> = concurrent
        .iter()
        .map(|(device, seq)| format!("{device}:{seq}"))
        .collect();
    let basis = hash(&named.iter().map(String::as_str).collect::<Vec<_>>());
    let (device, seq) = resolution.write;
    let kept: Option<bool> = connection
        .prepare_cached(
            "SELECT stillExists FROM ReviewCheck WHERE device = ?1 AND seq = ?2 AND basis = ?3",
        )?
        .query_row(params![device, seq, basis], |row| row.get(0))
        .optional()?;
    if kept.is_some() {
        return Ok(kept);
    }

    let keep = |write: Write| {
        !own.contains(&write)
            && state
                .positions
                .get(&write)
                .is_none_or(|&position| !state.deletes.had_seen(position, decided))
    };
    let touches: Vec<Touch> = records
        .iter()
        .map(|(record_type, id)| Touch(record_type.clone(), id.clone(), "write".to_owned()))
        .collect();
    let limited = if reuse::any_ignored(connection)? {
        None
    } else {
        scope::select(connection, &touches)?
    };
    let without = match limited {
        Some(mut limited) => {
            // Whether a change that was not read here had seen the resolution is not known.
            let unknown = limited
                .changes
                .iter()
                .any(|change| !state.positions.contains_key(&change.write));
            if unknown {
                return Ok(None);
            }
            limited.changes.retain(|change| keep(change.write));
            State::from_scope(connection, limited)?
        }
        None => State::from_log_of(connection, keep)?,
    };
    let exists = without
        .conflicts
        .iter()
        .any(|found| id_of(found) == resolution.conflict);
    connection.execute(
        "INSERT OR REPLACE INTO ReviewCheck (device, seq, basis, stillExists)
         VALUES (?1, ?2, ?3, ?4)",
        params![device, seq, basis, exists],
    )?;
    Ok(Some(exists))
}

/// The records besides the sides' whose changes can decide whether a conflict of this type exists.
fn widen(
    connection: &Connection,
    about: &v2::About,
    records: &mut BTreeSet<(String, String)>,
) -> Result<(), AppError> {
    let (sql, id) = match about.conflict_type.as_str() {
        // Every change to a user.
        "last_admin" => (
            "SELECT DISTINCT recordType, recordId FROM ChangeTouch
             WHERE recordType = 'User' AND ?1 IS NOT NULL",
            &about.id,
        ),
        // Every change that creates or deletes an inventory; an edit of one is a write too.
        "last_inventory" => (
            "SELECT DISTINCT recordType, recordId FROM ChangeTouch
             WHERE recordType = 'Inventory' AND role = 'write' AND ?1 IS NOT NULL",
            &about.id,
        ),
        // Every change to a sale or purchase that refers to the record.
        "edit_delete" | "add_delete" => (
            "SELECT DISTINCT t.recordType, t.recordId FROM ChangeTouch r
             JOIN ChangeTouch t ON t.device = r.device AND t.seq = r.seq
             WHERE r.recordId = ?1 AND r.role = 'refer' AND t.recordType IN ('Sale', 'Purchase')",
            &about.id,
        ),
        _ => return Ok(()),
    };
    let found = connection
        .prepare_cached(sql)?
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    records.extend(found);
    Ok(())
}

/// What the lists need about each conflict of `state`, by ID. Call it once `state` holds them all, the
/// vanished ones included.
pub(super) fn listed(
    connection: &Connection,
    state: &State,
) -> Result<BTreeMap<String, Listed>, AppError> {
    let by_id: BTreeMap<String, &Found> = state
        .conflicts
        .iter()
        .map(|found| (id_of(found), found))
        .collect();
    let mut listed = BTreeMap::new();
    for (id, found) in &by_id {
        let original = state.resolutions.originals.get(id);
        let shown = original.and_then(|original| by_id.get(original).copied());
        // A dispute is about the record of its original.
        let about = shown
            .filter(|original| original.scope_id == found.scope_id)
            .unwrap_or(found);
        let record_type = record_type_of(state, about);
        listed.insert(
            id.clone(),
            Listed {
                inventory_id: inventory_of(connection, state, about, record_type)?,
                record_type: record_type.to_owned(),
                original: original.map(|original| Original {
                    id: original.clone(),
                    conflict_type: shown.map(|found| found.conflict_type.as_str()),
                    field: shown.and_then(|found| found.field.clone()),
                }),
            },
        );
    }
    Ok(listed)
}

/// The type of the record in the scope of a conflict. A duplicate and a rule about the whole shop have
/// another scope, so there it is the type of what is held.
fn record_type_of(state: &State, found: &Found) -> &'static str {
    let held = || {
        found
            .parts
            .iter()
            .filter(|part| part.role != Role::Involved)
            .min_by_key(|part| (part.role != Role::Held, part.record_type))
            .map(|part| part.record_type)
    };
    let of_scope = || {
        RECORD_TABLES
            .into_iter()
            .find(|table| state.record(table, &found.scope_id).is_some())
    };
    match found.conflict_type {
        ConflictType::Shortage | ConflictType::CountCorrection => Some("ProductBatch"),
        ConflictType::LastAdmin | ConflictType::DuplicateUsername => Some("User"),
        ConflictType::LastInventory => Some("Inventory"),
        ConflictType::DuplicatePhone => held(),
        _ => of_scope().or_else(held),
    }
    .unwrap_or_default()
}

/// The inventory of the record a conflict is about, deleted or not.
fn inventory_of(
    connection: &Connection,
    state: &State,
    found: &Found,
    record_type: &str,
) -> Result<Option<String>, AppError> {
    let Ok(table) = record_table(record_type) else {
        return Ok(None);
    };
    Ok(match (found.conflict_type, table) {
        (_, "User") => None,
        (ConflictType::DuplicatePhone, _) => Some(found.scope_id.clone()),
        // The inventory that was kept.
        (ConflictType::LastInventory, _) => found
            .parts
            .iter()
            .find(|part| part.role == Role::Held)
            .map(|part| part.record_id.clone()),
        (_, "Inventory") => Some(found.scope_id.clone()),
        (_, "ProductBatch") => {
            match column_of(connection, state, table, &found.scope_id, "productId")? {
                Some(product) => column_of(connection, state, "Product", &product, "inventoryId")?,
                None => None,
            }
        }
        _ => column_of(connection, state, table, &found.scope_id, "inventoryId")?,
    })
}

/// A text column of a record: from the log when the record was read, else from its row, which a
/// replay of part of the log leaves as it is.
fn column_of(
    connection: &Connection,
    state: &State,
    table: &'static str,
    id: &str,
    column: &str,
) -> Result<Option<String>, AppError> {
    if let Some(SqlValue::Text(value)) = state
        .record(table, id)
        .and_then(|record| record.fields.get(column))
    {
        return Ok(Some(value.clone()));
    }
    Ok(connection
        .prepare_cached(&format!(
            "SELECT \"{column}\" FROM \"{table}\" WHERE id = ?1"
        ))?
        .query_row([id], |row| row.get::<_, Option<String>>(0))
        .optional()?
        .flatten())
}

/// The conflict as a version 2 resolution saw it.
fn seen_conflict(state: &State, about: &v2::About, sides: &v2::Sides) -> Option<Found> {
    let parts = sides.parts.iter().filter_map(|side| {
        let role = [Role::Applied, Role::Held, Role::Involved]
            .into_iter()
            .find(|role| role.as_str() == side.2)?;
        Some(Part {
            device: *state.devices.get(&side.0)?,
            seq: i64::try_from(side.1).ok()?,
            role,
            record_type: record_table(&side.3).ok()?,
            record_id: side.4.clone(),
        })
    });
    Some(Found {
        conflict_type: ConflictType::parse(&about.conflict_type)?,
        scope_id: about.id.clone(),
        field: about.field.clone(),
        fork: about.fork.clone(),
        units: sides.units,
        parts: parts.collect(),
    })
}

/// What a `Decision` row says about the conflict: that of its original for a `resolution` one. A
/// version 1 resolution names none, so there it is what the log shows, if anything.
#[derive(Default)]
struct About {
    conflict_type: Option<String>,
    field: Option<String>,
    record_type: Option<String>,
    record_id: Option<String>,
    inventory_id: Option<String>,
}

fn about_of(
    connection: &Connection,
    state: &State,
    by_id: &BTreeMap<String, &Found>,
    listed: &BTreeMap<String, Listed>,
    resolution: &Resolved,
) -> Result<About, AppError> {
    if let Some((about, sides)) = &resolution.seen {
        let mut inner = about;
        while let Some(original) = &inner.original {
            inner = original;
        }
        let inventory_id = match seen_conflict(state, about, sides) {
            Some(seen) => {
                let found = Found {
                    conflict_type: ConflictType::parse(&inner.conflict_type)
                        .unwrap_or(seen.conflict_type),
                    scope_id: inner.id.clone(),
                    ..seen
                };
                inventory_of(connection, state, &found, &inner.record_type)?
            }
            None => None,
        };
        return Ok(About {
            conflict_type: Some(inner.conflict_type.clone()),
            field: inner.field.clone(),
            record_type: Some(inner.record_type.clone()),
            record_id: Some(inner.id.clone()),
            inventory_id,
        });
    }
    let mut id = &resolution.conflict;
    while let Some(original) = listed.get(id).and_then(|one| one.original.as_ref()) {
        if !by_id.contains_key(&original.id) {
            break;
        }
        id = &original.id;
    }
    Ok(match (by_id.get(id), listed.get(id)) {
        (Some(found), Some(listed)) => About {
            conflict_type: Some(found.conflict_type.as_str().to_owned()),
            field: found.field.clone(),
            record_type: Some(listed.record_type.clone()),
            record_id: Some(found.scope_id.clone()),
            inventory_id: listed.inventory_id.clone(),
        },
        _ => About::default(),
    })
}

/// Makes `Decision` hold one row per resolution of the log, writing only what differs. A state of
/// part of the log writes the rows of the resolutions about affected records, and removes none.
pub(super) fn store_decisions(
    connection: &Connection,
    state: &State,
    listed: &BTreeMap<String, Listed>,
) -> Result<(), AppError> {
    let by_id: BTreeMap<String, &Found> = state
        .conflicts
        .iter()
        .map(|found| (id_of(found), found))
        .collect();
    let mut made = BTreeSet::new();
    let mut statement = connection.prepare(
        "INSERT INTO Decision (device, seq, conflictId, round, decisionKey, type, field, recordType,
             recordId, inventoryId, choice, state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(device, seq) DO UPDATE SET conflictId = excluded.conflictId,
             round = excluded.round, decisionKey = excluded.decisionKey, type = excluded.type,
             field = excluded.field, recordType = excluded.recordType,
             recordId = excluded.recordId, inventoryId = excluded.inventoryId,
             choice = excluded.choice, state = excluded.state
         WHERE conflictId IS NOT excluded.conflictId OR round IS NOT excluded.round
             OR decisionKey IS NOT excluded.decisionKey OR type IS NOT excluded.type
             OR field IS NOT excluded.field OR recordType IS NOT excluded.recordType
             OR recordId IS NOT excluded.recordId OR inventoryId IS NOT excluded.inventoryId
             OR choice IS NOT excluded.choice OR state IS NOT excluded.state",
    )?;
    let outside = |one: &Resolved| {
        state.affected.is_some()
            && one
                .seen
                .as_ref()
                .is_none_or(|(about, _)| !state.wants_id(&about.id))
    };
    for one in state.resolutions.made.iter().filter(|one| !outside(one)) {
        made.insert(one.write);
        let about = about_of(connection, state, &by_id, listed, one)?;
        let round = i64::try_from(one.round).map_err(|_| invalid("a round is out of range"))?;
        if one.state == NOT_ALLOWED {
            diagnostics::note_not_allowed(connection, one.write)?;
        }
        statement.execute(params![
            one.write.0,
            one.write.1,
            one.conflict,
            round,
            one.key,
            about.conflict_type,
            about.field,
            about.record_type,
            about.record_id,
            about.inventory_id,
            one.kind,
            one.state,
        ])?;
    }
    if state.affected.is_some() {
        return Ok(());
    }
    let stored = connection
        .prepare("SELECT device, seq FROM Decision")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<Write>>>()?;
    for (device, seq) in stored.iter().filter(|write| !made.contains(write)) {
        connection.execute(
            "DELETE FROM Decision WHERE device = ?1 AND seq = ?2",
            params![device, seq],
        )?;
    }
    Ok(())
}
