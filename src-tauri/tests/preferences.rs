#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use inventory_management::db::Db;
use inventory_management::handover::preferences::{
    confirm_import, existing_inventory_id, parse_export, take_import, CurrencyCode,
    DateFormatPattern, ImportedPreferences, Language, ParsedExport, PreferencesImport,
    PrimaryColor, PurchaseSaleEditMode,
};
use inventory_management::handover::{self, Loaded, PreferencesImportOutcome};
use serde_json::{json, Value};

fn export_value() -> Value {
    json!({
        "formatVersion": 1,
        "exportedAt": "informational and intentionally unchecked",
        "exportedBy": "2.3.0",
        "lang": "en",
        "settings": {
            "primaryColor": "blue",
            "currency": "USD",
            "dateFormat": "yyyy-MM-dd",
            "expiryWarningDays": 30,
            "lowStockThreshold": 5,
            "purchaseSaleEditMode": "paymentOnly"
        },
        "activeInventoryId": null
    })
}

fn parse_valid(value: Value) -> ImportedPreferences {
    match parse_export(Ok(value.to_string())) {
        ParsedExport::Valid(preferences) => preferences,
        other => panic!("expected valid preferences export, got {other:?}"),
    }
}

fn temp_db() -> (PathBuf, Db) {
    let (path, db) = common::dashboard_fresh_db().expect("create migrated temporary database");
    (path, db)
}

fn data_dir(db_path: &Path) -> &Path {
    db_path.parent().expect("database has parent directory")
}

fn write_export(dir: &Path, value: &Value) {
    fs::write(
        dir.join("preferences-export.json"),
        serde_json::to_vec(value).unwrap(),
    )
    .unwrap();
}

#[test]
fn format_version_must_be_the_integer_one() {
    for export in [
        json!({}),
        json!({"formatVersion": 2}),
        json!({"formatVersion": "1"}),
        json!({"formatVersion": 1.0}),
        json!({"formatVersion": null}),
    ] {
        assert!(matches!(
            parse_export(Ok(export.to_string())),
            ParsedExport::UnsupportedVersion
        ));
    }
    assert!(matches!(
        parse_export(Ok(export_value().to_string())),
        ParsedExport::Valid(_)
    ));
}

#[test]
fn each_string_field_accepts_its_store_union_and_falls_back_independently() {
    for (value, expected) in [("en", Language::En), ("ar", Language::Ar)] {
        let mut export = export_value();
        export["lang"] = json!(value);
        assert_eq!(parse_valid(export).lang, expected);
    }
    for value in [json!(""), json!("EN"), json!("fr"), json!(7)] {
        let mut export = export_value();
        export["lang"] = json!(value);
        assert_eq!(parse_valid(export).lang, Language::Ar);
    }

    for (value, expected) in [
        ("violet", PrimaryColor::Violet),
        ("blue", PrimaryColor::Blue),
        ("green", PrimaryColor::Green),
        ("orange", PrimaryColor::Orange),
        ("red", PrimaryColor::Red),
        ("zinc", PrimaryColor::Zinc),
    ] {
        let mut export = export_value();
        export["settings"]["primaryColor"] = json!(value);
        assert_eq!(parse_valid(export).settings.primary_color, expected);
    }
    let mut export = export_value();
    export["settings"]["primaryColor"] = json!("pink");
    let preferences = parse_valid(export);
    assert_eq!(preferences.settings.primary_color, PrimaryColor::Violet);
    assert_eq!(preferences.settings.currency, CurrencyCode::Usd);

    for (value, expected) in [
        ("EGP", CurrencyCode::Egp),
        ("USD", CurrencyCode::Usd),
        ("EUR", CurrencyCode::Eur),
        ("SAR", CurrencyCode::Sar),
        ("AED", CurrencyCode::Aed),
        ("GBP", CurrencyCode::Gbp),
    ] {
        let mut export = export_value();
        export["settings"]["currency"] = json!(value);
        assert_eq!(parse_valid(export).settings.currency, expected);
    }
    let mut export = export_value();
    export["settings"]["currency"] = json!("CAD");
    assert_eq!(parse_valid(export).settings.currency, CurrencyCode::Egp);

    for (value, expected) in [
        ("dd/MM/yyyy", DateFormatPattern::DayMonthYear),
        ("MM/dd/yyyy", DateFormatPattern::MonthDayYear),
        ("yyyy-MM-dd", DateFormatPattern::YearMonthDay),
    ] {
        let mut export = export_value();
        export["settings"]["dateFormat"] = json!(value);
        assert_eq!(parse_valid(export).settings.date_format, expected);
    }
    let mut export = export_value();
    export["settings"]["dateFormat"] = json!("yyyy/MM/dd");
    assert_eq!(
        parse_valid(export).settings.date_format,
        DateFormatPattern::DayMonthYear
    );

    for (value, expected) in [
        ("paymentOnly", PurchaseSaleEditMode::PaymentOnly),
        ("fullEdit", PurchaseSaleEditMode::FullEdit),
    ] {
        let mut export = export_value();
        export["settings"]["purchaseSaleEditMode"] = json!(value);
        assert_eq!(
            parse_valid(export).settings.purchase_sale_edit_mode,
            expected
        );
    }
    let mut export = export_value();
    export["settings"]["purchaseSaleEditMode"] = json!("partialEdit");
    assert_eq!(
        parse_valid(export).settings.purchase_sale_edit_mode,
        PurchaseSaleEditMode::FullEdit
    );
}

#[test]
fn numeric_settings_accept_zero_and_one_thousand_and_reject_invalid_values_independently() {
    for (field, default) in [("expiryWarningDays", 90_u32), ("lowStockThreshold", 15_u32)] {
        for number in [0_u32, 1000, u32::MAX] {
            let mut export = export_value();
            export["settings"][field] = json!(number);
            let settings = parse_valid(export).settings;
            let actual = if field == "expiryWarningDays" {
                settings.expiry_warning_days
            } else {
                settings.low_stock_threshold
            };
            assert_eq!(actual, number, "{field} accepts {number}");
        }
        for invalid in [
            json!(-3),
            json!(2.5),
            json!("90"),
            Value::Null,
            json!(u64::from(u32::MAX) + 1),
        ] {
            let mut export = export_value();
            export["settings"][field] = invalid.clone();
            let settings = parse_valid(export).settings;
            let actual = if field == "expiryWarningDays" {
                settings.expiry_warning_days
            } else {
                settings.low_stock_threshold
            };
            assert_eq!(actual, default, "{field} rejects {invalid}");
            assert_eq!(settings.currency, CurrencyCode::Usd);
        }
    }
}

#[test]
fn missing_or_non_object_settings_restores_all_setting_defaults() {
    for settings in [None, Some(json!(null)), Some(json!("not an object"))] {
        let mut export = json!({"formatVersion": 1, "lang": "en"});
        if let Some(settings) = settings {
            export["settings"] = settings;
        }
        let imported = parse_valid(export);
        assert_eq!(imported.lang, Language::En);
        assert_eq!(imported.settings.primary_color, PrimaryColor::Violet);
        assert_eq!(imported.settings.currency, CurrencyCode::Egp);
        assert_eq!(
            imported.settings.date_format,
            DateFormatPattern::DayMonthYear
        );
        assert_eq!(imported.settings.expiry_warning_days, 90);
        assert_eq!(imported.settings.low_stock_threshold, 15);
        assert_eq!(
            imported.settings.purchase_sale_edit_mode,
            PurchaseSaleEditMode::FullEdit
        );
    }
}

#[test]
fn active_inventory_is_kept_only_if_it_exists_in_the_migrated_database() {
    let (db_path, db) = temp_db();
    let dir = data_dir(&db_path);
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, "preferences-inventory", "Imported inventory")
        .unwrap();
    assert!(existing_inventory_id(&connection, "preferences-inventory"));
    assert!(!existing_inventory_id(&connection, "missing-inventory"));

    let mut export = export_value();
    export["activeInventoryId"] = json!("preferences-inventory");
    write_export(dir, &export);
    let PreferencesImport::Apply { preferences } = take_import(dir, &connection).unwrap() else {
        panic!("valid preferences should be offered for applying");
    };
    assert_eq!(
        preferences.active_inventory_id.as_deref(),
        Some("preferences-inventory")
    );

    export["activeInventoryId"] = json!("missing-inventory");
    let (db_path2, db2) = temp_db();
    let dir2 = data_dir(&db_path2);
    write_export(dir2, &export);
    let connection2 = db2.0.lock().unwrap();
    let PreferencesImport::Apply { preferences } = take_import(dir2, &connection2).unwrap() else {
        panic!("valid preferences should be offered for applying");
    };
    assert!(preferences.active_inventory_id.is_none());
}

#[test]
fn unknown_export_fields_are_ignored_and_never_returned() {
    let mut export = export_value();
    export["user"] = json!({"username": "secret", "password": "also secret"});
    export["extraFutureField"] = json!({"anything": true});

    let imported = parse_valid(export);
    let returned = serde_json::to_value(imported).unwrap();
    assert!(returned.get("user").is_none());
    assert!(returned.get("extraFutureField").is_none());
    assert_eq!(returned["lang"], "en");
}

#[test]
fn missing_unreadable_and_non_object_exports_are_distinguished() {
    assert!(matches!(
        parse_export(Err(io::Error::from(io::ErrorKind::NotFound))),
        ParsedExport::Missing
    ));
    assert!(matches!(
        parse_export(Err(io::Error::other("read failed"))),
        ParsedExport::Unreadable
    ));
    for contents in ["not JSON", "null", "[]", "17"] {
        assert!(matches!(
            parse_export(Ok(contents.to_owned())),
            ParsedExport::Unreadable
        ));
    }
}

#[test]
fn two_phase_import_returns_apply_without_recording_until_confirmed() {
    let (db_path, db) = temp_db();
    let dir = data_dir(&db_path);
    let connection = db.0.lock().unwrap();
    write_export(dir, &export_value());

    let PreferencesImport::Apply { preferences } = take_import(dir, &connection).unwrap() else {
        panic!("valid preferences should be returned for the frontend to apply");
    };
    assert_eq!(preferences.lang, Language::En);
    assert!(matches!(handover::load(dir), Loaded::Empty));

    let PreferencesImport::Apply { .. } = take_import(dir, &connection).unwrap() else {
        panic!("unconfirmed preferences should be offered again");
    };
    assert!(matches!(handover::load(dir), Loaded::Empty));

    confirm_import(dir).unwrap();
    let Loaded::Loaded(state) = handover::load(dir) else {
        panic!("confirmed import should record handover state");
    };
    assert_eq!(
        state.preferences_import.unwrap().outcome,
        PreferencesImportOutcome::Imported
    );
    assert_eq!(
        take_import(dir, &connection).unwrap(),
        PreferencesImport::None
    );
}

#[test]
fn missing_unreadable_and_unsupported_exports_are_recorded_once_and_return_none() {
    for (input, expected) in [
        ("missing", PreferencesImportOutcome::Missing),
        ("unreadable", PreferencesImportOutcome::Unreadable),
        ("unsupported", PreferencesImportOutcome::UnsupportedVersion),
    ] {
        let (db_path, db) = temp_db();
        let dir = data_dir(&db_path);
        if input == "unreadable" {
            fs::write(dir.join("preferences-export.json"), "not JSON").unwrap();
        } else if input == "unsupported" {
            write_export(dir, &json!({"formatVersion": 2, "lang": "en"}));
        }
        let connection = db.0.lock().unwrap();

        assert_eq!(
            take_import(dir, &connection).unwrap(),
            PreferencesImport::None
        );
        let Loaded::Loaded(state) = handover::load(dir) else {
            panic!("the terminal import attempt should be recorded");
        };
        assert_eq!(state.preferences_import.unwrap().outcome, expected);
        assert_eq!(
            take_import(dir, &connection).unwrap(),
            PreferencesImport::None
        );
    }
}

#[test]
fn unreadable_handover_state_returns_none_and_is_left_unchanged() {
    let (db_path, db) = temp_db();
    let dir = data_dir(&db_path);
    let state_path = dir.join("handover-state.json");
    let invalid = b"not JSON";
    fs::write(&state_path, invalid).unwrap();
    write_export(dir, &export_value());
    let connection = db.0.lock().unwrap();

    assert_eq!(
        take_import(dir, &connection).unwrap(),
        PreferencesImport::None
    );
    assert_eq!(fs::read(state_path).unwrap(), invalid);
    assert!(matches!(handover::load(dir), Loaded::Unreadable));
}

#[test]
fn preferences_are_not_reimported_after_confirmation_even_when_export_changes() {
    let (db_path, db) = temp_db();
    let dir = data_dir(&db_path);
    let connection = db.0.lock().unwrap();
    write_export(dir, &export_value());
    assert!(matches!(
        take_import(dir, &connection).unwrap(),
        PreferencesImport::Apply { .. }
    ));
    confirm_import(dir).unwrap();

    let mut changed = export_value();
    changed["lang"] = json!("ar");
    write_export(dir, &changed);
    assert_eq!(
        take_import(dir, &connection).unwrap(),
        PreferencesImport::None
    );
}
