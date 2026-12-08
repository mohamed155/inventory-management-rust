use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use rusqlite::types::Value;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DateTimeError {
    #[error("unsupported SQLite date value")]
    UnsupportedValue,
    #[error("invalid date value")]
    InvalidDate,
    #[error("date is outside the supported range")]
    OutOfRange,
}

/// Reads SQLite date values written by Prisma or SQLite's datetime functions.
pub fn parse_db(value: &Value) -> Result<DateTime<Utc>, DateTimeError> {
    match value {
        Value::Integer(milliseconds) => Utc
            .timestamp_millis_opt(*milliseconds)
            .single()
            .ok_or(DateTimeError::OutOfRange),
        Value::Text(text) => parse_db_text(text),
        _ => Err(DateTimeError::UnsupportedValue),
    }
}

fn parse_db_text(text: &str) -> Result<DateTime<Utc>, DateTimeError> {
    if let Ok(value) = DateTime::parse_from_rfc3339(text) {
        return Ok(value.to_utc());
    }

    for format in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"] {
        if let Ok(value) = NaiveDateTime::parse_from_str(text, format) {
            return Ok(Utc.from_utc_datetime(&value));
        }
    }

    Err(DateTimeError::InvalidDate)
}

/// Formats a UTC timestamp in the Prisma SQLite write representation.
pub fn now_db(value: DateTime<Utc>) -> String {
    value.format("%Y-%m-%dT%H:%M:%S%.3f+00:00").to_string()
}

/// Formats a timestamp as JavaScript's `Date.prototype.toISOString()` does.
pub fn to_bridge(value: DateTime<Utc>) -> String {
    value.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// Returns the current time in Prisma's SQLite write representation.
pub fn current_db_time() -> String {
    now_db(Utc::now())
}
