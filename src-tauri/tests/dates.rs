#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use chrono::{DateTime, Utc};
use inventory_management::time::{now_db, parse_db, to_bridge};
use rusqlite::types::Value;

fn expected() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-08T10:15:30.123+00:00")
        .expect("valid expected date")
        .to_utc()
}

#[test]
fn parses_supported_stored_date_formats_as_utc() {
    for value in [
        Value::Text("2026-12-08T10:15:30.123+00:00".to_owned()),
        Value::Text("2026-12-08T10:15:30.123Z".to_owned()),
    ] {
        assert_eq!(parse_db(&value).expect("supported format"), expected());
    }

    for value in [
        Value::Text("2026-12-08T10:15:30+00:00".to_owned()),
        Value::Text("2026-12-08T10:15:30Z".to_owned()),
    ] {
        assert_eq!(
            parse_db(&value).expect("supported format").timestamp(),
            expected().timestamp()
        );
    }
}

#[test]
fn parses_sqlite_datetime_text_as_utc() {
    let value = Value::Text("2026-05-28 10:00:00".to_owned());
    assert_eq!(
        parse_db(&value).expect("sqlite datetime"),
        DateTime::parse_from_rfc3339("2026-05-28T10:00:00Z")
            .expect("valid expected date")
            .to_utc()
    );
}

#[test]
fn parses_integer_milliseconds_since_epoch() {
    let value = Value::Integer(expected().timestamp_millis());
    assert_eq!(parse_db(&value).expect("integer milliseconds"), expected());
}

#[test]
fn writes_prisma_utc_datetime_format() {
    assert_eq!(now_db(expected()), "2026-12-08T10:15:30.123+00:00");
}

#[test]
fn bridges_datetime_in_javascript_iso_format() {
    assert_eq!(to_bridge(expected()), "2026-12-08T10:15:30.123Z");
}
