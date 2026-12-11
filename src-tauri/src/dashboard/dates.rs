use chrono::{DateTime, FixedOffset, NaiveDate, Utc};

use crate::error::{AppError, ErrorCode};

use super::LocalClock;

/// Converts a UTC instant to a fixed-offset value.
pub fn utc_to_local(instant: DateTime<Utc>, _clock: &LocalClock) -> DateTime<FixedOffset> {
    instant.fixed_offset()
}

/// Converts a UTC instant to its local calendar date.
pub fn local_date(instant: DateTime<Utc>, clock: &LocalClock) -> NaiveDate {
    utc_to_local(instant, clock).date_naive()
}

/// Reports whether a due instant falls before the injected local calendar day.
pub fn is_overdue(_due: &str, _today: NaiveDate, _clock: &LocalClock) -> Result<bool, AppError> {
    Err(AppError::new(ErrorCode::NotImplemented))
}
