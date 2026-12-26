//! Who may sign in while a conflict about their access is open (spec 011, research R8, FR-048): the
//! safer access applies, and `SignInBlock` lists who cannot sign in. A held delete or two new passwords
//! block the user, so does a held username, and a held demotion takes effect.
//!
//! The shop is never left without an admin who can sign in. All of this follows from the log alone, so
//! every device blocks the same users and keeps the same admin.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection};

use crate::error::AppError;
use crate::sync::conflicts::{hash, ConflictType, Found, Part, Role};
use crate::sync::replay::registers::Write;
use crate::sync::replay::{unique, State};

/// `SignInBlock.reason` (data-model.md), the one that is stored first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Reason {
    DeleteHeld,
    PasswordConflict,
    UsernameHeld,
}

impl Reason {
    fn as_str(self) -> &'static str {
        match self {
            Self::DeleteHeld => "delete_held",
            Self::PasswordConflict => "password_conflict",
            Self::UsernameHeld => "username_held",
        }
    }
}

/// One `SignInBlock` row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Block {
    pub(super) reason: Reason,
    /// The username the user chose, only for [`Reason::UsernameHeld`].
    claimed: Option<String>,
}

impl From<Reason> for Block {
    fn from(reason: Reason) -> Self {
        Self {
            reason,
            claimed: None,
        }
    }
}

/// The username of every user as its own writes leave it, by id. Taken before [`unique::settle`], which
/// gives another one to a user whose claim is held.
pub(super) fn usernames(state: &State) -> HashMap<String, SqlValue> {
    state
        .records
        .iter()
        .filter(|record| record.key.0 == "User")
        .filter_map(|record| {
            let username = record.fields.get("username")?;
            Some((record.key.1.clone(), username.clone()))
        })
        .collect()
}

/// A surviving user.
struct User {
    /// The position in `State::records`, which is the order of creation in agreed order.
    position: usize,
    admin: bool,
    /// A demotion is held: by a role conflict, where there are only two roles, so one side of it is
    /// the lower one, or by the last-admin rule.
    demoted: bool,
    reasons: BTreeSet<Reason>,
}

/// Fills `state.blocks`, lowers the role of the users whose demotion is held, and keeps one admin able
/// to sign in. The conflicts and unique values must be settled; `wanted` comes from [`usernames`] and
/// `changes` maps a position of `deletes` to its change.
pub(super) fn settle(
    state: &mut State,
    wanted: &HashMap<String, SqlValue>,
    changes: &HashMap<usize, Write>,
) {
    let mut users: Vec<User> = state
        .records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.key.0 == "User" && !state.is_removed("User", &record.key.1))
        .map(|(position, record)| user(state, position, &record.key.1, wanted))
        .collect();
    last_admin_holds(state, &mut users, changes);

    keep_an_admin(state, &mut users, wanted);

    for user in users {
        let record = &mut state.records[user.position];
        if user.demoted {
            record
                .fields
                .insert("role".to_owned(), text("assistant".to_owned()));
        }
        if let Some(&reason) = user.reasons.first() {
            let id = &record.key.1;
            let claimed = match wanted.get(id) {
                Some(SqlValue::Text(name)) if reason == Reason::UsernameHeld => Some(name.clone()),
                _ => None,
            };
            state.blocks.insert(id.clone(), Block { reason, claimed });
        }
    }
}

fn text(value: String) -> SqlValue {
    SqlValue::Text(value)
}

fn user(state: &State, position: usize, id: &str, wanted: &HashMap<String, SqlValue>) -> User {
    let fields = &state.records[position].fields;
    let mut reasons = BTreeSet::new();
    let mut demoted = false;
    for conflict in &state.conflicts {
        if state.resolutions.closes(conflict) {
            continue;
        }
        // A delete conflict of another record can name the user too, as a referrer only.
        let about_user = conflict.scope_id == id
            && conflict.parts.iter().any(|part| {
                part.record_type == "User" && part.record_id == id && part.role != Role::Involved
            });
        if !about_user {
            continue;
        }
        match (conflict.conflict_type, conflict.field.as_deref()) {
            (ConflictType::EditDelete | ConflictType::AddDelete, _) => {
                reasons.insert(Reason::DeleteHeld);
            }
            (ConflictType::Field, Some("password")) => {
                reasons.insert(Reason::PasswordConflict);
            }
            (ConflictType::Field, Some("role")) => demoted = true,
            _ => {}
        }
    }
    // What a resolution that lost wanted to take away (FR-048).
    for (user, lost) in &state.resolutions.lost_access {
        match lost {
            _ if user != id => {}
            Some(reason) => {
                reasons.insert(*reason);
            }
            None => demoted = true,
        }
    }
    if fields.get("username") != wanted.get(id) {
        reasons.insert(Reason::UsernameHeld);
    }
    User {
        position,
        admin: fields.get("role") == Some(&text("admin".to_owned())),
        demoted,
        reasons,
    }
}

/// What the last-admin rule held. No later write releases it, so once another admin can sign in it
/// takes effect here: a held delete blocks, a held demotion lowers the role.
fn last_admin_holds(state: &State, users: &mut [User], changes: &HashMap<usize, Write>) {
    let held: Vec<(&str, Write)> = state
        .conflicts
        .iter()
        .filter(|conflict: &&Found| conflict.conflict_type == ConflictType::LastAdmin)
        .filter(|conflict| !state.resolutions.closes(conflict))
        .flat_map(|conflict| &conflict.parts)
        .filter(|part| part.role == Role::Held)
        .map(|part| (part.record_id.as_str(), (part.device, part.seq)))
        .collect();
    if held.is_empty() {
        return;
    }
    let deleting = state.deletes.deleting();
    for user in users {
        let key = &state.records[user.position].key;
        for &(_, write) in held.iter().filter(|(id, _)| *id == key.1) {
            let deletes_it = deleting.get(key).is_some_and(|positions| {
                positions
                    .iter()
                    .any(|position| changes.get(position) == Some(&write))
            });
            if deletes_it {
                user.reasons.insert(Reason::DeleteHeld);
            } else {
                user.demoted = true;
            }
        }
    }
}

/// When no admin could sign in, lifts the block and the held demotion of one: the first created whose
/// username is not held, or else the first created, whose claim to the username then wins.
fn keep_an_admin(state: &mut State, users: &mut [User], wanted: &HashMap<String, SqlValue>) {
    let admins = || users.iter().enumerate().filter(|(_, user)| user.admin);
    if admins().any(|(_, user)| !user.demoted && user.reasons.is_empty()) {
        return;
    }
    let Some(kept) = admins()
        .find(|(_, user)| !user.reasons.contains(&Reason::UsernameHeld))
        .or_else(|| admins().next())
        .map(|(index, _)| index)
    else {
        return;
    };
    if users[kept].reasons.contains(&Reason::UsernameHeld) {
        take_username(state, users, kept, wanted);
    }
    users[kept].demoted = false;
    users[kept].reasons.clear();
}

/// Gives the kept admin its username, and the user holding it a placeholder.
fn take_username(
    state: &mut State,
    users: &mut [User],
    kept: usize,
    wanted: &HashMap<String, SqlValue>,
) {
    let position = users[kept].position;
    let id = state.records[position].key.1.clone();
    let Some(SqlValue::Text(name)) = wanted.get(&id) else {
        return;
    };
    let username =
        |state: &State, position: usize| state.records[position].fields.get("username").cloned();
    let holder = users
        .iter()
        .position(|user| username(state, user.position) == Some(text(name.clone())));
    if let Some(holder) = holder {
        let other = users[holder].position;
        let replacement = unique::placeholder(name, &state.records[other].key.1, |candidate| {
            users
                .iter()
                .any(|user| username(state, user.position) == Some(text(candidate.to_owned())))
        });
        state.records[other]
            .fields
            .insert("username".to_owned(), text(replacement));
        users[holder].reasons.insert(Reason::UsernameHeld);
    }
    state.records[position]
        .fields
        .insert("username".to_owned(), text(name.clone()));
    swap_claims(state, &id, name);
}

/// The kept admin's claim of `name` is now the one that applies, and every claim that applied before
/// is held, as the conflict has to say (FR-042).
fn swap_claims(state: &mut State, kept: &str, name: &str) {
    let fork = hash(&["User", name]);
    for conflict in &mut state.conflicts {
        if conflict.conflict_type != ConflictType::DuplicateUsername || conflict.fork != fork {
            continue;
        }
        let was_held = |part: &Part| part.record_id == kept && part.role == Role::Held;
        if !conflict.parts.iter().any(was_held) {
            continue;
        }
        conflict.parts = std::mem::take(&mut conflict.parts)
            .into_iter()
            .map(|mut part| {
                if part.record_id == kept {
                    part.role = Role::Applied;
                } else if part.role == Role::Applied {
                    part.role = Role::Held;
                }
                part
            })
            .collect();
    }
}

/// Makes `SignInBlock` hold exactly `blocks`, writing only what differs.
pub(super) fn store(
    connection: &Connection,
    blocks: &BTreeMap<String, Block>,
) -> Result<(), AppError> {
    for (user, block) in blocks {
        connection.execute(
            "INSERT INTO SignInBlock (userId, reason, claimed) VALUES (?1, ?2, ?3)
             ON CONFLICT(userId) DO UPDATE SET reason = excluded.reason, claimed = excluded.claimed
             WHERE reason IS NOT excluded.reason OR claimed IS NOT excluded.claimed",
            params![user, block.reason.as_str(), block.claimed],
        )?;
    }
    let stored = connection
        .prepare("SELECT userId FROM SignInBlock")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for user in stored.iter().filter(|user| !blocks.contains_key(*user)) {
        connection.execute("DELETE FROM SignInBlock WHERE userId = ?1", [user])?;
    }
    Ok(())
}
