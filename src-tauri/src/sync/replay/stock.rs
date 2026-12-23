//! Batch quantities (spec 011, research R6): the baseline, then every counted movement. A log without
//! conflicts never runs short; shortages come with the merge tasks.

use std::collections::HashMap;

use crate::error::AppError;
use crate::sync::replay::{invalid, State};

/// The quantity of every batch in `state`.
pub(super) fn quantities(state: &State) -> Result<HashMap<&str, i64>, AppError> {
    let mut quantities: HashMap<&str, i64> = state
        .baselines
        .iter()
        .map(|(batch, quantity)| (batch.as_str(), *quantity))
        .collect();
    for moved in state.movements.iter().filter(|moved| moved.counted) {
        let quantity = quantities
            .entry(moved.movement.batch_id.as_str())
            .or_default();
        *quantity = quantity
            .checked_add(moved.movement.change)
            .ok_or_else(|| invalid("a quantity is out of range"))?;
    }
    Ok(quantities)
}
