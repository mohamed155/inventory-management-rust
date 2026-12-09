#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use inventory_management::contacts::{
    build_filter_clause, classify_constraint, normalize_phone, page_offset, ConstraintKind,
    SortDirection,
};
use inventory_management::error::ErrorCode;
use rusqlite::{ffi, Error as SqliteError};

#[test]
fn phone_normalization_trims_and_maps_blank_values_to_none() {
    assert_eq!(normalize_phone(Some(" 0100 ")), Some("0100".to_owned()));
    assert_eq!(normalize_phone(Some("")), None);
    assert_eq!(normalize_phone(Some("   ")), None);
    assert_eq!(normalize_phone(None), None);
}

#[test]
fn page_offset_is_checked_and_one_based() {
    assert_eq!(page_offset(1).expect("page one offset"), 0);
    assert_eq!(page_offset(3).expect("page three offset"), 20);
    assert_eq!(
        page_offset(0).expect_err("zero page is invalid").code,
        ErrorCode::Internal
    );
    assert_eq!(
        page_offset(u32::MAX)
            .expect_err("overflowing page offset is invalid")
            .code,
        ErrorCode::Internal
    );
}

#[test]
fn filter_builder_binds_inventory_and_values_in_order() {
    let filters = [
        ("firstname", Some("A_%'")),
        ("lastname", None),
        ("phone", Some("  ")),
        ("address", Some("Cairo")),
    ];

    let clause = build_filter_clause("inventory-secret", &filters);

    assert!(clause.sql.starts_with("inventoryId = ?1"));
    assert!(clause.sql.contains("firstname LIKE ('%' || ?2 || '%')"));
    assert!(clause.sql.contains("phone LIKE ('%' || ?3 || '%')"));
    assert!(clause.sql.contains("address LIKE ('%' || ?4 || '%')"));
    assert_eq!(clause.sql.matches(" LIKE ('%' || ").count(), 3);
    assert_eq!(clause.sql.matches(" AND ").count(), 3);
    assert!(!clause.sql.contains("ESCAPE"));
    assert!(!clause.sql.contains("inventory-secret"));
    assert!(!clause.sql.contains("A_%'"));
    assert!(!clause.sql.contains("Cairo"));
    assert_eq!(
        clause.params,
        vec![
            "inventory-secret".to_owned(),
            "A_%'".to_owned(),
            "  ".to_owned(),
            "Cairo".to_owned()
        ]
    );
}

#[test]
fn sort_direction_uses_the_closed_lowercase_wire_values() {
    assert_eq!(
        serde_json::to_string(&SortDirection::Asc).expect("serialize asc"),
        "\"asc\""
    );
    assert_eq!(
        serde_json::to_string(&SortDirection::Desc).expect("serialize desc"),
        "\"desc\""
    );
}

#[test]
fn only_unique_and_foreign_key_constraint_codes_are_classified() {
    let unique = SqliteError::SqliteFailure(ffi::Error::new(2067), None);
    let foreign_key = SqliteError::SqliteFailure(ffi::Error::new(787), None);
    let primary_key = SqliteError::SqliteFailure(ffi::Error::new(1555), None);
    let generic_constraint = SqliteError::SqliteFailure(ffi::Error::new(19), None);

    assert_eq!(classify_constraint(&unique), Some(ConstraintKind::Unique));
    assert_eq!(
        classify_constraint(&foreign_key),
        Some(ConstraintKind::ForeignKey)
    );
    assert_eq!(classify_constraint(&primary_key), None);
    assert_eq!(classify_constraint(&generic_constraint), None);
}
