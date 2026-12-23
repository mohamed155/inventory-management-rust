//! Paid amounts (spec 011, research R7): the payments in cents, plus the sub-cent part of an old paid
//! amount.

use std::collections::HashMap;

use crate::error::AppError;
use crate::sync::replay::{invalid, State};

/// The paid amounts of a state.
pub(super) struct Paid<'a> {
    cents: HashMap<&'a str, i64>,
    state: &'a State,
}

impl<'a> Paid<'a> {
    pub(super) fn of(state: &'a State) -> Result<Self, AppError> {
        let mut cents: HashMap<&str, i64> = HashMap::new();
        for payment in &state.payments {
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
