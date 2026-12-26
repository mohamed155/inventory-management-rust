//! Paid amounts (spec 011, research R7): the payments in cents that are not held, plus the sub-cent
//! part of an old paid amount. A paid amount above the total or below 0 is a conflict, which holds
//! nothing. One that was already so in its starting changes is left to the "needs attention" list of
//! spec 10 until it has been in range once (FR-046).

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::error::AppError;
use crate::sync::conflicts::{ConflictType, Found, Part, Role};
use crate::sync::format::Line;
use crate::sync::replay::registers::Write;
use crate::sync::replay::rules::{number, MONEY_TOLERANCE};
use crate::sync::replay::{invalid, Key, State};

/// Holds the `removed` entries that have nothing to take back (spec 012, data-model.md "Rules" 3): the
/// payment they name does not count, or an earlier entry in agreed order took it back. They are no paid
/// corrections, as `returned` ones are not either, so no correction rule holds them. All other payments
/// that are held must be known.
pub(super) fn removals(state: &mut State) {
    let mut taken: HashSet<&str> = HashSet::new();
    let mut held = Vec::new();
    for (payment, mark) in state.payments.iter().zip(&state.payment_marks) {
        let Some(removed) = mark.removes.as_deref() else {
            continue;
        };
        if !state.held_payments.contains(&payment.id)
            && (state.held_payments.contains(removed) || !taken.insert(removed))
        {
            held.push(payment.id.clone());
        }
    }
    state.held_payments.extend(held);
}

/// The paid amounts of a state.
pub(super) struct Paid<'a> {
    cents: HashMap<&'a str, i64>,
    state: &'a State,
}

impl<'a> Paid<'a> {
    pub(super) fn of(state: &'a State) -> Result<Self, AppError> {
        let mut cents: HashMap<&str, i64> = HashMap::new();
        let counted = state
            .payments
            .iter()
            .filter(|payment| !state.held_payments.contains(&payment.id));
        for payment in counted {
            let Some(record) = payment
                .sale_id
                .as_deref()
                .or(payment.purchase_id.as_deref())
            else {
                continue;
            };
            let sum = cents.entry(record).or_default();
            *sum = sum
                .checked_add(payment.cents)
                .ok_or_else(|| invalid("a paid amount is out of range"))?;
        }
        Ok(Self { cents, state })
    }

    /// The paid amount of a sale or purchase, computed as the payment triggers compute it.
    pub(super) fn amount(&self, record: &str) -> f64 {
        let cents = self.cents.get(record).copied().unwrap_or_default();
        let remainder = self
            .state
            .remainders
            .get(record)
            .copied()
            .unwrap_or_default();
        cents as f64 / 100.0 + remainder
    }
}

fn gross(lines: &[Line]) -> f64 {
    lines
        .iter()
        .map(|line| line.quantity as f64 * line.unit_price)
        .sum()
}

fn in_range(paid: f64, total: f64) -> bool {
    paid >= -MONEY_TOLERANCE && paid <= total + MONEY_TOLERANCE
}

/// Adds a conflict for every surviving sale and purchase whose paid amount is out of range. The units,
/// deletes and held payments must be settled.
pub(super) fn out_of_range(state: &mut State) -> Result<(), AppError> {
    let paid = Paid::of(state)?;
    let mut payments: HashMap<&Key, Vec<Write>> = HashMap::new();
    for (key, write, id) in &state.payment_writes {
        if !state.held_payments.contains(id) {
            payments.entry(key).or_default().push(*write);
        }
    }

    let mut found = Vec::new();
    for (key, lines) in &state.units {
        if state.is_removed(key.0, &key.1) {
            continue;
        }
        let Some(record) = state.record(key.0, &key.1) else {
            continue;
        };
        let total = gross(lines) - number(record.fields.get("discount"));
        let paid = paid.amount(&key.1);
        // What was out of range before the upgrade is on the "needs attention" list instead.
        let listed = state
            .starting
            .get(key)
            .is_some_and(|money| money.out_at_start && !money.been_in_range);
        if in_range(paid, total) || listed {
            continue;
        }
        let own = payments.get(key).map_or(&[][..], Vec::as_slice);
        let parts: BTreeSet<Part> = own
            .iter()
            .map(|&(device, seq)| Part {
                device,
                seq,
                role: Role::Applied,
                record_type: key.0,
                record_id: key.1.clone(),
            })
            .collect();
        found.push(Found {
            conflict_type: ConflictType::PaymentRange,
            scope_id: key.1.clone(),
            field: None,
            fork: String::new(),
            units: None,
            parts,
        });
    }
    state.conflicts.extend(found);
    Ok(())
}
