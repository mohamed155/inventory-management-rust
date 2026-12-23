//! Parsing and one-time import of preferences exported by the bridge release.

use std::fs;
use std::io;
use std::path::Path;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;
use tauri::State;

use crate::db::Db;
use crate::error::AppError;

use super::{Loaded, PreferencesImportOutcome};

/// The imported language setting.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    En,
    Ar,
}

/// The imported primary color setting.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum PrimaryColor {
    Violet,
    Blue,
    Green,
    Orange,
    Red,
    Zinc,
}

/// The imported currency setting.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
pub enum CurrencyCode {
    #[serde(rename = "EGP")]
    Egp,
    #[serde(rename = "USD")]
    Usd,
    #[serde(rename = "EUR")]
    Eur,
    #[serde(rename = "SAR")]
    Sar,
    #[serde(rename = "AED")]
    Aed,
    #[serde(rename = "GBP")]
    Gbp,
}

impl CurrencyCode {
    /// The code as stored in the database and in the old preferences.
    pub fn code(self) -> &'static str {
        match self {
            Self::Egp => "EGP",
            Self::Usd => "USD",
            Self::Eur => "EUR",
            Self::Sar => "SAR",
            Self::Aed => "AED",
            Self::Gbp => "GBP",
        }
    }

    /// The currency with this exact code.
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "EGP" => Some(Self::Egp),
            "USD" => Some(Self::Usd),
            "EUR" => Some(Self::Eur),
            "SAR" => Some(Self::Sar),
            "AED" => Some(Self::Aed),
            "GBP" => Some(Self::Gbp),
            _ => None,
        }
    }
}

/// The imported date format setting.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
pub enum DateFormatPattern {
    #[serde(rename = "dd/MM/yyyy")]
    DayMonthYear,
    #[serde(rename = "MM/dd/yyyy")]
    MonthDayYear,
    #[serde(rename = "yyyy-MM-dd")]
    YearMonthDay,
}

/// The imported purchase and sale editing mode.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PurchaseSaleEditMode {
    PaymentOnly,
    FullEdit,
}

/// Validated application settings from a preferences export.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportedSettings {
    pub primary_color: PrimaryColor,
    pub currency: CurrencyCode,
    pub date_format: DateFormatPattern,
    pub expiry_warning_days: u32,
    pub low_stock_threshold: u32,
    pub purchase_sale_edit_mode: PurchaseSaleEditMode,
}

/// Preferences that can safely be applied to the current app stores.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportedPreferences {
    pub lang: Language,
    pub settings: ImportedSettings,
    pub active_inventory_id: Option<String>,
}

/// Result returned to the frontend's two-phase import flow.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PreferencesImport {
    None,
    Apply { preferences: ImportedPreferences },
}

/// Parsed representation of the bridge's preferences-export file.
#[derive(Clone, Debug, PartialEq)]
pub enum ParsedExport {
    Missing,
    Unreadable,
    UnsupportedVersion,
    Valid(ImportedPreferences),
}

/// Parses an export's UTF-8 contents, applying defaults independently to invalid fields.
pub fn parse_export(contents: Result<String, io::Error>) -> ParsedExport {
    let contents = match contents {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return ParsedExport::Missing,
        Err(_) => return ParsedExport::Unreadable,
    };
    let Ok(value) = serde_json::from_str::<Value>(&contents) else {
        return ParsedExport::Unreadable;
    };
    let Some(object) = value.as_object() else {
        return ParsedExport::Unreadable;
    };
    if object.get("formatVersion").and_then(Value::as_i64) != Some(1) {
        return ParsedExport::UnsupportedVersion;
    }

    let settings = object.get("settings").and_then(Value::as_object);
    let preferences = ImportedPreferences {
        lang: parse_language(object.get("lang")),
        settings: ImportedSettings {
            primary_color: parse_primary_color(settings.and_then(|map| map.get("primaryColor"))),
            currency: parse_currency(settings.and_then(|map| map.get("currency"))),
            date_format: parse_date_format(settings.and_then(|map| map.get("dateFormat"))),
            expiry_warning_days: parse_whole_nonnegative(
                settings.and_then(|map| map.get("expiryWarningDays")),
                90,
            ),
            low_stock_threshold: parse_whole_nonnegative(
                settings.and_then(|map| map.get("lowStockThreshold")),
                15,
            ),
            purchase_sale_edit_mode: parse_edit_mode(
                settings.and_then(|map| map.get("purchaseSaleEditMode")),
            ),
        },
        active_inventory_id: object
            .get("activeInventoryId")
            .and_then(Value::as_str)
            .map(str::to_owned),
    };
    ParsedExport::Valid(preferences)
}

/// Checks whether an active inventory id still exists in the adopted database.
pub fn existing_inventory_id(connection: &Connection, id: &str) -> bool {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM Inventory WHERE id = ?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )
        .unwrap_or(false)
}

/// Returns exported preferences for the frontend to apply, without recording a valid import.
pub fn take_import(dir: &Path, connection: &Connection) -> Result<PreferencesImport, AppError> {
    match super::load(dir) {
        Loaded::Loaded(state) if state.preferences_import.is_some() => {
            return Ok(PreferencesImport::None);
        }
        Loaded::Unreadable => {
            // Do not reimport or rewrite it; the maintainer is told with a fixed code (FR-021).
            crate::reporting::capture_code("HANDOVER_STATE_UNREADABLE");
            return Ok(PreferencesImport::None);
        }
        Loaded::Empty | Loaded::Loaded(_) => {}
    }

    let parsed = parse_export(fs::read_to_string(dir.join("preferences-export.json")));
    match parsed {
        ParsedExport::Missing => record_outcome(dir, PreferencesImportOutcome::Missing),
        ParsedExport::Unreadable => {
            crate::reporting::capture_code("PREFERENCES_UNREADABLE");
            record_outcome(dir, PreferencesImportOutcome::Unreadable)
        }
        ParsedExport::UnsupportedVersion => {
            record_outcome(dir, PreferencesImportOutcome::UnsupportedVersion)
        }
        ParsedExport::Valid(mut preferences) => {
            if preferences
                .active_inventory_id
                .as_deref()
                .is_some_and(|id| !existing_inventory_id(connection, id))
            {
                preferences.active_inventory_id = None;
            }
            Ok(PreferencesImport::Apply { preferences })
        }
    }
}

/// Confirms that the frontend applied preferences and records the import once.
pub fn confirm_import(dir: &Path) -> Result<(), AppError> {
    super::record_preferences_import(dir, PreferencesImportOutcome::Imported)
        .map_err(|error| AppError::internal(error.to_string()))
}

/// Returns the pending preferences import using the managed database's parent directory.
#[tauri::command]
#[specta::specta]
pub async fn take_preferences_import(db: State<'_, Db>) -> Result<PreferencesImport, AppError> {
    db.run("take_preferences_import", |connection| {
        let dir = database_dir(connection)?;
        take_import(dir, connection)
    })
    .await
}

/// Records that the frontend applied preferences before its first render.
#[tauri::command]
#[specta::specta]
pub async fn confirm_preferences_import(db: State<'_, Db>) -> Result<(), AppError> {
    db.run("confirm_preferences_import", |connection| {
        confirm_import(database_dir(connection)?)
    })
    .await
}

fn database_dir(connection: &Connection) -> Result<&Path, AppError> {
    connection
        .path()
        .map(Path::new)
        .and_then(Path::parent)
        .ok_or_else(|| AppError::internal("database connection has no parent directory"))
}

fn record_outcome(
    dir: &Path,
    outcome: PreferencesImportOutcome,
) -> Result<PreferencesImport, AppError> {
    super::record_preferences_import(dir, outcome)
        .map_err(|error| AppError::internal(error.to_string()))?;
    Ok(PreferencesImport::None)
}

fn parse_language(value: Option<&Value>) -> Language {
    match value.and_then(Value::as_str) {
        Some("en") => Language::En,
        Some("ar") => Language::Ar,
        _ => Language::Ar,
    }
}

fn parse_primary_color(value: Option<&Value>) -> PrimaryColor {
    match value.and_then(Value::as_str) {
        Some("violet") => PrimaryColor::Violet,
        Some("blue") => PrimaryColor::Blue,
        Some("green") => PrimaryColor::Green,
        Some("orange") => PrimaryColor::Orange,
        Some("red") => PrimaryColor::Red,
        Some("zinc") => PrimaryColor::Zinc,
        _ => PrimaryColor::Violet,
    }
}

fn parse_currency(value: Option<&Value>) -> CurrencyCode {
    value
        .and_then(Value::as_str)
        .and_then(CurrencyCode::from_code)
        .unwrap_or(CurrencyCode::Egp)
}

fn parse_date_format(value: Option<&Value>) -> DateFormatPattern {
    match value.and_then(Value::as_str) {
        Some("dd/MM/yyyy") => DateFormatPattern::DayMonthYear,
        Some("MM/dd/yyyy") => DateFormatPattern::MonthDayYear,
        Some("yyyy-MM-dd") => DateFormatPattern::YearMonthDay,
        _ => DateFormatPattern::DayMonthYear,
    }
}

fn parse_edit_mode(value: Option<&Value>) -> PurchaseSaleEditMode {
    match value.and_then(Value::as_str) {
        Some("paymentOnly") => PurchaseSaleEditMode::PaymentOnly,
        Some("fullEdit") => PurchaseSaleEditMode::FullEdit,
        _ => PurchaseSaleEditMode::FullEdit,
    }
}

/// A whole number from 0 up to `u32::MAX`; anything else (negative, fractional, text, too large) is the default.
fn parse_whole_nonnegative(value: Option<&Value>, default: u32) -> u32 {
    value
        .and_then(Value::as_f64)
        .filter(|number| {
            number.is_finite()
                && number.fract() == 0.0
                && (0.0..=f64::from(u32::MAX)).contains(number)
        })
        .map_or(default, |number| number as u32)
}
