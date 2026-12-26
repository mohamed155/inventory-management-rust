//! Batch quantities (spec 011, research R6): the baseline, then every counted movement that is not
//! held, in agreed order. A decrease takes what is there; the rest is short, remembered for its
//! source. An increase from the same source cancels that shortage first. What is still short is one
//! shortage conflict of the batch.
//!
//! An increase that a resolution makes on a batch it covers cancels the batch's other sources too, in
//! the order they ran short (spec 012, research R4).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::error::AppError;
use crate::sync::conflicts::{ConflictType, Found, Part, Role};
use crate::sync::format::Movement;
use crate::sync::replay::registers::Write;
use crate::sync::replay::{invalid, Moved, State};

/// What the movements of a state give.
#[derive(Debug, Default)]
pub(super) struct Stock {
    quantities: HashMap<String, i64>,
    /// The applied amount of each movement that applies only in part, by ID.
    pub partial: BTreeMap<String, i64>,
    /// The missing units that each resolution cancelled, by its change and batch.
    pub covered: HashMap<(Write, String), i64>,
}

/// What made a movement: a sale, a purchase, or else the corrections of its batch.
fn source(movement: &Movement) -> (&'static str, &str) {
    match (&movement.sale_id, &movement.purchase_id) {
        (Some(id), _) => ("Sale", id),
        (_, Some(id)) => ("Purchase", id),
        _ => ("ProductBatch", &movement.batch_id),
    }
}

#[derive(Default)]
struct Batch<'a> {
    quantity: i64,
    /// The units still short of each source.
    short: BTreeMap<(&'static str, &'a str), i64>,
    /// The sources that are short, in the order they ran short.
    order: Vec<(&'static str, &'a str)>,
    /// The movements that ran short, and those that took stock.
    ran_short: Vec<&'a Moved>,
    took: Vec<&'a Moved>,
}

/// Takes what `source` is short off the `left` units of an increase.
fn cancel_short<'a>(
    short: &mut BTreeMap<(&'static str, &'a str), i64>,
    source: (&'static str, &'a str),
    left: &mut i64,
) {
    if let Some(short) = short.get_mut(&source) {
        let cancelled = (*left).min(*short);
        *short -= cancelled;
        *left -= cancelled;
    }
}

/// Fills `state.stock` and adds the shortages. The deletes and units must be settled first, since
/// they say which movements are held.
pub(super) fn settle(state: &mut State) -> Result<(), AppError> {
    let out_of_range = || invalid("a quantity is out of range");
    let mut batches: BTreeMap<&str, Batch<'_>> = state
        .baselines
        .iter()
        .map(|(batch, &quantity)| {
            let batch_state = Batch {
                quantity,
                ..Batch::default()
            };
            (batch.as_str(), batch_state)
        })
        .collect();
    let mut partial = BTreeMap::new();
    let mut covered: HashMap<(Write, String), i64> = HashMap::new();
    for moved in state
        .movements
        .iter()
        .filter(|moved| moved.counted && !moved.held)
    {
        let movement = &moved.movement;
        let batch = batches.entry(movement.batch_id.as_str()).or_default();
        let source = source(movement);
        let applied = if movement.change < 0 {
            let needed = movement.change.checked_neg().ok_or_else(out_of_range)?;
            let taken = needed.min(batch.quantity.max(0));
            if taken < needed {
                if batch.short.get(&source).is_none_or(|&short| short == 0) {
                    batch.order.retain(|other| *other != source);
                    batch.order.push(source);
                }
                let short = batch.short.entry(source).or_default();
                *short = short.checked_add(needed - taken).ok_or_else(out_of_range)?;
                batch.ran_short.push(moved);
            }
            if taken > 0 {
                batch.took.push(moved);
            }
            -taken
        } else {
            let mut left = movement.change;
            cancel_short(&mut batch.short, source, &mut left);
            if moved.covering {
                for &other in &batch.order {
                    cancel_short(&mut batch.short, other, &mut left);
                }
                let units = covered
                    .entry((moved.write, movement.batch_id.clone()))
                    .or_default();
                *units = units
                    .checked_add(movement.change - left)
                    .ok_or_else(out_of_range)?;
            }
            left
        };
        batch.quantity = batch
            .quantity
            .checked_add(applied)
            .ok_or_else(out_of_range)?;
        if applied != movement.change {
            partial.insert(movement.id.clone(), applied);
        }
    }

    let mut shortages = Vec::new();
    for (id, batch) in &batches {
        let units = batch
            .short
            .values()
            .try_fold(0_i64, |sum, &short| sum.checked_add(short))
            .ok_or_else(out_of_range)?;
        if units == 0 || state.is_removed("ProductBatch", id) {
            continue;
        }
        let part = |moved: &Moved, role| {
            let (record_type, record_id) = source(&moved.movement);
            Part {
                device: moved.write.0,
                seq: moved.write.1,
                role,
                record_type,
                record_id: record_id.to_owned(),
            }
        };
        // Those that are still short, and what took stock concurrently with them: earlier in agreed
        // order, and not seen.
        let still_short: Vec<&&Moved> = batch
            .ran_short
            .iter()
            .filter(|moved| batch.short.get(&source(&moved.movement)) > Some(&0))
            .collect();
        let mut parts: BTreeSet<Part> = still_short
            .iter()
            .map(|moved| part(moved, Role::Held))
            .collect();
        for taker in &batch.took {
            if still_short.iter().any(|short| {
                taker.position < short.position
                    && !state.deletes.had_seen(short.position, taker.position)
            }) {
                parts.insert(part(taker, Role::Applied));
            }
        }
        shortages.push(Found {
            conflict_type: ConflictType::Shortage,
            scope_id: (*id).to_owned(),
            field: None,
            fork: String::new(),
            units: Some(units),
            parts,
        });
    }

    state.stock = Stock {
        quantities: batches
            .into_iter()
            .map(|(id, batch)| (id.to_owned(), batch.quantity))
            .collect(),
        partial,
        covered,
    };
    state.conflicts.extend(shortages);
    Ok(())
}

/// The quantity of every batch in `state`.
pub(super) fn quantities(state: &State) -> Result<HashMap<&str, i64>, AppError> {
    Ok(state
        .stock
        .quantities
        .iter()
        .map(|(batch, &quantity)| (batch.as_str(), quantity))
        .collect())
}
