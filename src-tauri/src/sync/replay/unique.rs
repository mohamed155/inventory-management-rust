//! Phones and usernames (spec 011, research R8): one per customer or provider of an inventory, and one
//! per user. Each record claims a value with every write of it that applied. Claims are taken in agreed
//! order, and one is held when another record has an earlier claim of the value that is not held, unless
//!
//! - the later claim had seen the earlier record give the value up (a handover), or
//! - either record gave the value up, or was deleted, without having seen the other's claim: there is
//!   nothing left to settle.
//!
//! A record that gives the value up after seeing both claims frees nothing (FR-044). A held claim leaves
//! the record with its previous value if nobody has claimed that since, or else without a phone, or with
//! a placeholder username. All of this follows from the log alone, so every device decides the same.
//!
//! The held claims of one value are one conflict, with the claims they clash with. It stays when the
//! record gets another value, and goes when every record with a held claim is removed.

use std::collections::{BTreeSet, HashMap, HashSet};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection};

use crate::error::AppError;
use crate::sync::capture::current_row;
use crate::sync::conflicts::{hash, ConflictType, Found, Part, Role};
use crate::sync::replay::registers::{Register, Write};
use crate::sync::replay::write::Wanted;
use crate::sync::replay::{Key, State};

/// The tables with a unique column, which is what these rules are about.
const UNIQUE: [(&str, &str); 3] = [
    ("Customer", "phone"),
    ("Provider", "phone"),
    ("User", "username"),
];

fn column_of(table: &str) -> Option<&'static str> {
    UNIQUE
        .iter()
        .find(|(of, _)| *of == table)
        .map(|(_, column)| *column)
}

/// A value a record has held, and the writes of it.
#[derive(Debug)]
struct Step {
    value: SqlValue,
    writes: Vec<Write>,
}

/// The writes of one record's unique column.
#[derive(Debug)]
struct Path {
    register: Register<SqlValue>,
    /// Every write of the column. A write replacing none of these replaced the created value.
    noted: HashSet<Write>,
    /// The values that have applied in turn, the created one first.
    steps: Vec<Step>,
}

/// The values the unique columns have held since their records were created.
#[derive(Debug, Default)]
pub(super) struct Claims(HashMap<Key, Path>);

impl Claims {
    /// Notes a write of `column`, in agreed order; other columns are ignored. It follows the column's
    /// register, whose applied branch only ever grows.
    pub(super) fn write(
        &mut self,
        (key, column): (&Key, &str),
        created_with: &SqlValue,
        value: &SqlValue,
        write: Write,
        replaced: Option<Write>,
        register: impl Fn(&mut Register<SqlValue>, SqlValue),
    ) {
        if column_of(key.0) != Some(column) {
            return;
        }
        let path = self.0.entry(key.clone()).or_insert_with(|| Path {
            register: Register::new(created_with.clone()),
            noted: HashSet::new(),
            steps: vec![Step {
                value: created_with.clone(),
                writes: Vec::new(),
            }],
        });
        register(&mut path.register, value.clone());
        // A first edit names the creating change, which is not a write of the column.
        let replaced = replaced.filter(|replaced| path.noted.contains(replaced));
        path.noted.insert(write);
        let grew = path
            .register
            .applied()
            .is_some_and(|(_, leaf)| leaf == write);
        if grew {
            path.steps.push(Step {
                value: value.clone(),
                writes: vec![write],
            });
            return;
        }
        // The same value written again on another device, replacing the same write.
        let parent = match replaced {
            None => Some(0),
            // In no step when it is on a held branch, and then so is this write.
            Some(replaced) => path
                .steps
                .iter()
                .position(|step| step.writes.contains(&replaced)),
        };
        if let Some(twin) = parent.and_then(|parent| path.steps.get_mut(parent + 1)) {
            if twin.value == *value {
                twin.writes.push(write);
            }
        }
    }
}

/// The values that must differ: a table, for customers and providers an inventory, and the value.
type Scope = (&'static str, String, String);

/// One step of a path, by change positions, which are in agreed order.
struct Claim {
    /// `None` for no value, which claims nothing.
    scope: Option<Scope>,
    /// The change that first wrote it.
    at: usize,
    /// The changes that gave it up again, or deleted the record. Empty while it is held on to.
    released: Vec<usize>,
    held: bool,
}

/// Holds the claims that clash and gives their records another value. Deletes must be settled, since a
/// deleted record gives up what it holds. `changes` maps a position of `deletes` to its change.
pub(super) fn settle(state: &mut State, changes: &HashMap<usize, Write>) {
    let (replacements, conflicts) = decide(state, claimed(state, changes), changes);
    for (position, column, value) in replacements {
        state.records[position]
            .fields
            .insert(column.to_owned(), value);
    }
    state.conflicts.extend(conflicts);
}

type Replacement = (usize, &'static str, SqlValue);

/// A record with a unique column, and its claims in turn.
struct Claimed {
    position: usize,
    column: &'static str,
    values: Vec<SqlValue>,
    claims: Vec<Claim>,
}

fn claimed(state: &State, changes: &HashMap<usize, Write>) -> Vec<Claimed> {
    let at: HashMap<Write, usize> = changes
        .iter()
        .map(|(&position, &write)| (write, position))
        .collect();
    let positions = |writes: &[Write]| -> Vec<usize> {
        writes
            .iter()
            .filter_map(|write| at.get(write))
            .copied()
            .collect()
    };
    let deleting = state.deletes.deleting();

    state
        .records
        .iter()
        .enumerate()
        .filter_map(|(position, record)| {
            let key = &record.key;
            let column = column_of(key.0)?;
            // A column never written still holds the created value.
            let unwritten;
            let steps = match state.claims.0.get(key) {
                Some(path) => &path.steps,
                None => {
                    unwritten = [Step {
                        value: record.fields.get(column).cloned().unwrap_or(SqlValue::Null),
                        writes: Vec::new(),
                    }];
                    &unwritten[..]
                }
            };
            let mut claims: Vec<Claim> = steps
                .iter()
                .enumerate()
                .map(|(step, held)| Claim {
                    scope: scope(state, key, &held.value),
                    // The built-in inventory is the only record no change created.
                    at: if step == 0 {
                        state.deletes.first_touching(key)
                    } else {
                        positions(&held.writes).into_iter().min()
                    }
                    .unwrap_or_default(),
                    released: steps
                        .get(step + 1)
                        .map_or_else(Vec::new, |next| positions(&next.writes)),
                    held: false,
                })
                .collect();
            if let Some(last) = claims.last_mut() {
                last.released = deletes_of(state, &deleting, key);
            }
            Some(Claimed {
                position,
                column,
                values: steps.iter().map(|step| step.value.clone()).collect(),
                claims,
            })
        })
        .collect()
}

fn decide(
    state: &State,
    mut claimed: Vec<Claimed>,
    changes: &HashMap<usize, Write>,
) -> (Vec<Replacement>, Vec<Found>) {
    // The claims of each value, as (record, step), then in agreed order.
    let mut by_scope: HashMap<Scope, Vec<(usize, usize)>> = HashMap::new();
    for (record, claimed) in claimed.iter().enumerate() {
        for (step, claim) in claimed.claims.iter().enumerate() {
            if let Some(scope) = &claim.scope {
                by_scope
                    .entry(scope.clone())
                    .or_default()
                    .push((record, step));
            }
        }
    }
    for group in by_scope.values_mut() {
        group.sort_by_key(|&(record, step)| (claimed[record].claims[step].at, record, step));
        for index in 1..group.len() {
            let (record, step) = group[index];
            let held = group[..index].iter().any(|&(other, earlier)| {
                other != record
                    && !claimed[other].claims[earlier].held
                    && clashes(
                        state,
                        &claimed[other].claims[earlier],
                        &claimed[record].claims[step],
                    )
            });
            claimed[record].claims[step].held = held;
        }
    }

    let conflicts = duplicates(state, &claimed, &by_scope, changes);
    (fallbacks(state, &claimed, &by_scope), conflicts)
}

/// One conflict for each value that a surviving record was held for.
fn duplicates(
    state: &State,
    claimed: &[Claimed],
    by_scope: &HashMap<Scope, Vec<(usize, usize)>>,
    changes: &HashMap<usize, Write>,
) -> Vec<Found> {
    let mut found = Vec::new();
    for ((table, inventory, value), group) in by_scope {
        let claim = |&(record, step): &(usize, usize)| &claimed[record].claims[step];
        let key = |&(record, _): &(usize, usize)| &state.records[claimed[record].position].key;
        let part = |one: &(usize, usize), role| {
            let (&(device, seq), key) = (changes.get(&claim(one).at)?, key(one));
            Some(Part {
                device,
                seq,
                role,
                record_type: key.0,
                record_id: key.1.clone(),
            })
        };
        let held: Vec<&(usize, usize)> = group
            .iter()
            .filter(|one| claim(one).held && !state.is_removed(key(one).0, &key(one).1))
            .collect();
        if held.is_empty() {
            continue;
        }
        let winners = group.iter().filter(|winner| {
            !claim(winner).held
                && held
                    .iter()
                    // Only an earlier claim can have held a later one.
                    .any(|one| {
                        one.0 != winner.0
                            && claim(winner).at < claim(one).at
                            && clashes(state, claim(winner), claim(one))
                    })
        });
        let parts: BTreeSet<Part> = held
            .iter()
            .filter_map(|one| part(one, Role::Held))
            .chain(winners.filter_map(|one| part(one, Role::Applied)))
            .collect();
        let (conflict_type, field) = if *table == "User" {
            (ConflictType::DuplicateUsername, "username")
        } else {
            (ConflictType::DuplicatePhone, "phone")
        };
        found.push(Found {
            conflict_type,
            // The value is not stored here: the ID holds only its hash.
            scope_id: if inventory.is_empty() {
                (*table).to_owned()
            } else {
                inventory.clone()
            },
            field: Some(field.to_owned()),
            fork: hash(&[table, value]),
            units: None,
            parts,
        });
    }
    found
}

fn clashes(state: &State, first: &Claim, second: &Claim) -> bool {
    let deletes = &state.deletes;
    // A handover: the second was made knowing the first had gone.
    let handed_over = first
        .released
        .iter()
        .any(|&release| deletes.had_seen(second.at, release));
    // Given up by someone who did not know of the other.
    let never = first
        .released
        .iter()
        .any(|&release| !deletes.had_seen(release, second.at))
        || second
            .released
            .iter()
            .any(|&release| !deletes.had_seen(release, first.at));
    !handed_over && !never
}

fn scope(state: &State, key: &Key, value: &SqlValue) -> Option<Scope> {
    let SqlValue::Text(value) = value else {
        return None;
    };
    let inventory = match state
        .record(key.0, &key.1)
        .and_then(|record| record.fields.get("inventoryId"))
    {
        Some(SqlValue::Text(id)) => id.clone(),
        _ => String::new(),
    };
    Some((key.0, inventory, value.clone()))
}

/// The deletes that apply to the record or to the inventory holding it.
fn deletes_of(state: &State, deleting: &HashMap<&Key, Vec<usize>>, key: &Key) -> Vec<usize> {
    let inventory = match state
        .record(key.0, &key.1)
        .and_then(|record| record.fields.get("inventoryId"))
    {
        Some(SqlValue::Text(id)) => Some(("Inventory", id.clone())),
        _ => None,
    };
    std::iter::once(key)
        .chain(inventory.as_ref())
        .filter(|key| state.deleted.contains(*key))
        .filter_map(|key| deleting.get(key))
        .flatten()
        .copied()
        .collect()
}

/// The values of the records whose current claim is held.
fn fallbacks(
    state: &State,
    claimed: &[Claimed],
    by_scope: &HashMap<Scope, Vec<(usize, usize)>>,
) -> Vec<Replacement> {
    // What the other records that survive hold, and the ones to give another value.
    let mut taken: HashSet<Scope> = HashSet::new();
    let mut held = Vec::new();
    for (record, one) in claimed.iter().enumerate() {
        let key = &state.records[one.position].key;
        if state.is_removed(key.0, &key.1) {
            continue;
        }
        match one.claims.last() {
            Some(claim) if claim.held => held.push((claim.at, record)),
            Some(Claim {
                scope: Some(scope), ..
            }) => {
                taken.insert(scope.clone());
            }
            _ => {}
        }
    }
    held.sort_unstable();

    let mut replacements = Vec::new();
    for (_, record) in held {
        let one = &claimed[record];
        let key = &state.records[one.position].key;
        let Some(Some(wanted)) = one.claims.last().map(|claim| &claim.scope) else {
            continue;
        };
        // The value before, unless somebody has claimed it since.
        let previous = one
            .claims
            .iter()
            .zip(&one.values)
            .rev()
            .find(|(claim, _)| !claim.held)
            .filter(|(claim, _)| match &claim.scope {
                // Having had no phone is always possible again.
                None => true,
                Some(scope) => {
                    !taken.contains(scope)
                        && by_scope.get(scope).is_some_and(|group| {
                            group.iter().all(|&(other, step)| {
                                let later = &claimed[other].claims[step];
                                other == record || later.held || later.at < claim.at
                            })
                        })
                }
            })
            .map(|(claim, value)| (claim.scope.clone(), value.clone()));
        let (scope, value) = match previous {
            Some(previous) => previous,
            None if one.column == "username" => {
                let name = placeholder(&wanted.2, &key.1, |name| {
                    taken.contains(&(wanted.0, wanted.1.clone(), name.to_owned()))
                });
                (
                    Some((wanted.0, wanted.1.clone(), name.clone())),
                    SqlValue::Text(name),
                )
            }
            None => (None, SqlValue::Null),
        };
        taken.extend(scope);
        replacements.push((one.position, one.column, value));
    }
    replacements
}

/// `<username>#<first 8 characters of the id>`, or with the whole id if that is taken.
pub(super) fn placeholder(username: &str, id: &str, taken: impl Fn(&str) -> bool) -> String {
    let short: String = id.chars().take(8).collect();
    let mut name = format!("{username}#{short}");
    if taken(&name) {
        name = format!("{username}#{id}");
    }
    let mut number = 1;
    while taken(&name) {
        number += 1;
        name = format!("{username}#{id}#{number}");
    }
    name
}

/// Empties the unique column of every row that is about to get another value, so that no row is refused
/// for a value another one is about to give up. A username cannot be empty, so it gets one that no
/// form accepts.
pub(super) fn clear(connection: &Connection, wanted: &[Wanted<'_>]) -> Result<(), AppError> {
    for wanted in wanted {
        let (table, id) = (wanted.record.key.0, &wanted.record.key.1);
        let Some(column) = column_of(table) else {
            continue;
        };
        let Some(current) = current_row(connection, table, id)? else {
            continue;
        };
        if current.get(column) == wanted.fields.get(column) {
            continue;
        }
        let empty = (column == "username").then(|| format!("\u{1}{id}"));
        connection.execute(
            &format!("UPDATE \"{table}\" SET \"{column}\" = ?1 WHERE id = ?2"),
            params![empty, id],
        )?;
    }
    Ok(())
}
