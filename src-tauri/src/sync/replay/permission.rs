//! Who may see and decide a conflict (spec 012, data-model.md "Permission class", research R5).
//!
//! The class follows from the conflict's type, record type and field alone, which a device computes
//! itself or checks against the conflict ID, so it can't be forged.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use rusqlite::Connection;

use crate::error::AppError;
use crate::sync::conflicts::{conflict_id, hash, ConflictType};
use crate::sync::format::{v2, Envelope, Operation};
use crate::sync::replay::deletes;
use crate::sync::replay::registers::Write;
use crate::sync::replay::resolutions;
use crate::sync::replay::State;

/// What the replays one replay starts have found, so that each is made once.
#[derive(Debug, Default)]
pub(super) struct Found {
    /// The admins as each set of user changes leaves them.
    admins: RefCell<HashMap<BTreeSet<Write>, Rc<HashSet<String>>>>,
    /// By the device and `seq` of a version 1 resolution, whether it names a conflict of class
    /// [`Class::Text`].
    text_targets: RefCell<HashMap<(String, u64), bool>>,
}

/// Shared by a replay with the replays it starts.
pub(super) type Roles = Rc<Found>;

/// Whether `user` was an admin in everything the change of `envelope` had seen (spec 012, research
/// R5): only the changes that write or delete a user are replayed, among those. A deleted user keeps
/// the last role they had, and one that is not known is no admin.
pub(super) fn role_at(
    connection: &Connection,
    roles: &Roles,
    devices: &HashMap<String, i64>,
    envelope: &Envelope,
    user: &str,
) -> Result<bool, AppError> {
    let ids: HashMap<i64, &str> = devices
        .iter()
        .map(|(id, &local)| (local, id.as_str()))
        .collect();
    let seen: BTreeSet<Write> = connection
        .prepare_cached(
            "SELECT DISTINCT t.device, t.seq FROM ChangeTouch t
             JOIN \"Change\" c ON c.device = t.device AND c.seq = t.seq
             WHERE t.recordType = 'User' AND t.role = 'write' AND c.status = 'ready'",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<Write>>>()?
        .into_iter()
        .filter(|&(device, seq)| {
            let (Some(device), Ok(seq)) = (ids.get(&device), u64::try_from(seq)) else {
                return false;
            };
            deletes::had_seen(envelope, device, seq)
        })
        .collect();
    let known = roles.admins.borrow().get(&seen).cloned();
    let admins = match known {
        Some(admins) => admins,
        None => {
            let admins = Rc::new(State::admins_of(connection, roles, &seen)?);
            roles.admins.borrow_mut().insert(seen, admins.clone());
            admins
        }
    };
    Ok(admins.contains(user))
}

/// Whether the version 1 resolution of `envelope` names a conflict of class [`Class::Text`], as the
/// changes it had seen show it. A version 1 resolution names no type and its `conflictId` is not
/// tied to its operations, so this is what one of a user who is no admin must pass too (spec 012,
/// FR-031, FR-034). A conflict that those changes don't show is none.
pub(super) fn names_text(
    connection: &Connection,
    roles: &Roles,
    devices: &HashMap<String, i64>,
    envelope: &Envelope,
    conflict: &str,
) -> Result<bool, AppError> {
    let change = (envelope.device.clone(), envelope.seq);
    if let Some(&text) = roles.text_targets.borrow().get(&change) {
        return Ok(text);
    }
    let ids: HashMap<i64, &str> = devices
        .iter()
        .map(|(id, &local)| (local, id.as_str()))
        .collect();
    let seen = |(device, seq): Write| {
        let (Some(device), Ok(seq)) = (ids.get(&device), u64::try_from(seq)) else {
            return false;
        };
        deletes::had_seen(envelope, device, seq)
    };
    let before = State::from_log_shared(connection, &seen, roles, false)?;
    let text = resolutions::class_in(&before, conflict) == Some(Class::Text);
    roles.text_targets.borrow_mut().insert(change, text);
    Ok(text)
}

/// The class of a version 2 resolution, from what it is about: for a dispute, the original.
pub(super) fn class_of(about: &v2::About) -> Class {
    let mut about = about;
    while let Some(original) = &about.original {
        about = original;
    }
    class(
        &about.conflict_type,
        &about.record_type,
        about.field.as_deref(),
        None,
    )
}

/// The class of a version 1 resolution, which names no type: everyone decides one that has
/// operations and sets only fields everyone may decide (research R1).
pub(super) fn class_of_operations(operations: &[Operation]) -> Class {
    let text = |operation: &Operation| {
        matches!(operation, Operation::Set { record_type, fields, .. }
            if matches!(record_type.as_str(), "Customer" | "Provider" | "Product")
                && !fields.contains_key("unitPrice"))
    };
    if !operations.is_empty() && operations.iter().all(text) {
        Class::Text
    } else {
        Class::Admin
    }
}

/// Whether the originals a dispute names are those of its conflict ID (format contract, "Replay" 1),
/// so that no `original` can lower the class. The fork of a dispute is made from its original's ID,
/// and that of one that opened again from the one before: at most `reopened` times.
pub(super) fn names_its_original(about: &v2::About, reopened: usize) -> bool {
    let Some(original) = &about.original else {
        return about.conflict_type != ConflictType::Resolution.as_str();
    };
    let Some(of) = original.conflict_id() else {
        return false;
    };
    if about.conflict_type != ConflictType::Resolution.as_str() {
        return false;
    }
    let mut fork = hash(&["resolved", &of]);
    for _ in 0..=reopened {
        if fork == about.fork {
            return names_its_original(original, reopened);
        }
        let id = conflict_id(
            ConflictType::Resolution,
            &about.id,
            about.field.as_deref(),
            &fork,
        );
        fork = hash(&["resolved", &id, &fork]);
    }
    false
}

/// The permission class of a conflict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Class {
    /// Contact and product text: everyone decides.
    Text,
    /// About a user: admins decide, and assistants don't see it.
    User,
    /// Everything else: admins decide, assistants only look.
    Admin,
}

impl Class {
    /// Whether a user sees a conflict of this class.
    pub fn visible_to(self, is_admin: bool) -> bool {
        is_admin || self != Self::User
    }

    /// Whether a user may decide a conflict of this class.
    pub fn resolvable_by(self, is_admin: bool) -> bool {
        is_admin || self == Self::Text
    }
}

/// The class of a conflict from the stored `Conflict` columns. `original` is the type and field of the
/// original of a `resolution` conflict, whose class is the original's. For a dispute over a dispute the
/// caller passes the innermost original that is no dispute. If it passes a dispute, because the chain
/// can't be followed, the class is for admins (or users).
///
/// Whatever can't be told fails closed: without a record type, or a `resolution` without its original,
/// the class is [`Class::User`].
pub fn class(
    conflict_type: &str,
    record_type: &str,
    field: Option<&str>,
    original: Option<(&str, Option<&str>)>,
) -> Class {
    let (conflict_type, field) = if conflict_type == ConflictType::Resolution.as_str() {
        match original {
            Some(original) => original,
            None => return Class::User,
        }
    } else {
        (conflict_type, field)
    };
    let is = |one: ConflictType| conflict_type == one.as_str();
    if record_type.is_empty()
        || record_type == "User"
        || is(ConflictType::DuplicateUsername)
        || is(ConflictType::LastAdmin)
    {
        return Class::User;
    }
    let text = is(ConflictType::DuplicatePhone)
        || (is(ConflictType::Field)
            && matches!(record_type, "Customer" | "Provider" | "Product")
            && field.is_some_and(|field| field != "unitPrice"));
    if text {
        Class::Text
    } else {
        Class::Admin
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TYPES: [ConflictType; 14] = [
        ConflictType::Field,
        ConflictType::EditDelete,
        ConflictType::Items,
        ConflictType::CountCorrection,
        ConflictType::PaidCorrection,
        ConflictType::DuplicateUsername,
        ConflictType::DuplicatePhone,
        ConflictType::LastAdmin,
        ConflictType::LastInventory,
        ConflictType::PaymentRange,
        ConflictType::AddDelete,
        ConflictType::CombinedRule,
        ConflictType::Shortage,
        ConflictType::Resolution,
    ];

    const RECORD_TYPES: [&str; 8] = [
        "User",
        "Inventory",
        "Customer",
        "Provider",
        "Product",
        "ProductBatch",
        "Purchase",
        "Sale",
    ];

    /// Every field a conflict can name, and no field.
    const FIELDS: [Option<&str>; 14] = [
        None,
        Some("firstname"),
        Some("lastname"),
        Some("name"),
        Some("phone"),
        Some("address"),
        Some("description"),
        Some("isExpirable"),
        Some("unitPrice"),
        Some("discount"),
        Some("username"),
        Some("password"),
        Some("role"),
        Some("items"),
    ];

    /// The table of research R5, written a second time.
    fn expected(conflict_type: ConflictType, record_type: &str, field: Option<&str>) -> Class {
        let user = record_type == "User"
            || matches!(
                conflict_type,
                ConflictType::DuplicateUsername | ConflictType::LastAdmin
            );
        if user {
            return Class::User;
        }
        let text = match conflict_type {
            ConflictType::DuplicatePhone => true,
            ConflictType::Field => {
                ["Customer", "Provider", "Product"].contains(&record_type)
                    && field.is_some_and(|field| field != "unitPrice")
            }
            _ => false,
        };
        if text {
            Class::Text
        } else {
            Class::Admin
        }
    }

    #[test]
    fn every_type_record_type_and_field_has_its_class() {
        for conflict_type in TYPES {
            if conflict_type == ConflictType::Resolution {
                continue;
            }
            for record_type in RECORD_TYPES {
                for field in FIELDS {
                    assert_eq!(
                        class(conflict_type.as_str(), record_type, field, None),
                        expected(conflict_type, record_type, field),
                        "{conflict_type:?} {record_type} {field:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_resolution_has_the_class_of_its_original() {
        for original in TYPES {
            if original == ConflictType::Resolution {
                continue;
            }
            for record_type in RECORD_TYPES {
                for field in FIELDS {
                    // The field of the resolution conflict itself is not what counts.
                    let found = class(
                        "resolution",
                        record_type,
                        Some("unitPrice"),
                        Some((original.as_str(), field)),
                    );
                    assert_eq!(
                        found,
                        expected(original, record_type, field),
                        "{original:?} {record_type} {field:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_original_that_is_itself_a_dispute_is_never_open_to_everyone() {
        let nested = Some(("resolution", Some("address")));
        assert_eq!(
            class("resolution", "Customer", Some("address"), nested),
            Class::Admin
        );
        assert_eq!(class("resolution", "User", None, nested), Class::User);
    }

    #[test]
    fn what_can_not_be_told_is_hidden_from_assistants() {
        assert_eq!(class("field", "", Some("address"), None), Class::User);
        assert_eq!(class("resolution", "Customer", None, None), Class::User);
    }

    #[test]
    fn a_type_or_record_type_this_app_does_not_know_is_for_admins() {
        assert_eq!(class("newer", "Customer", None, None), Class::Admin);
        assert_eq!(class("field", "Newer", Some("name"), None), Class::Admin);
    }

    #[test]
    fn assistants_see_all_but_users_and_decide_only_text() {
        for (class, visible, resolvable) in [
            (Class::Text, true, true),
            (Class::Admin, true, false),
            (Class::User, false, false),
        ] {
            assert_eq!(class.visible_to(false), visible, "{class:?}");
            assert_eq!(class.resolvable_by(false), resolvable, "{class:?}");
            assert!(class.visible_to(true) && class.resolvable_by(true));
        }
    }
}
