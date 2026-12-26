//! The only code that writes stock movements, payment records and data issues (spec 010, research R1).
//!
//! Every write function takes the caller's transaction, so a sale, purchase or batch change and its
//! movements and payments are saved together (FR-001). The database triggers enforce the same rules
//! again as a backstop (data-model.md).

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppError, ErrorCode};
use crate::time;

pub mod check;
pub mod commands;
pub mod issues;
pub mod movements;
pub mod payments;

pub use crate::sync::actor::{acting_user, Actor};

/// What a write does about a refusal that a resolution lets the user settle (spec 012, research R6).
/// Normal commands refuse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OnProblem {
    Refuse,
    Report,
}

/// What [`OnProblem::Report`] wrote anyway, for the user to settle before saving (FR-026).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Problem {
    /// The paid amount is above the new total by `cents`.
    ExtraMoney {
        record_type: &'static str,
        record_id: String,
        cents: i64,
    },
    /// The batch is short of `units`; its quantity stays at 0 or above.
    MissingUnits { batch_id: String, units: i64 },
}

/// Reads a stored `snake_case` enum text (for example `negative_stock`) back into its type.
pub fn parse_stored<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, AppError> {
    serde_json::from_value(serde_json::Value::String(text.to_owned()))
        .map_err(|error| AppError::internal(error.to_string()))
}

/// The date part (`YYYY-MM-DD`) of a stored date, or a dash when there is none.
pub fn short_date(value: Option<&str>) -> String {
    value.map_or_else(|| "—".to_owned(), |date| date.chars().take(10).collect())
}

/// Kind of a stock movement (data-model.md `StockMovement.type`, FR-010).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MovementType {
    StartingQuantity,
    PurchaseReceived,
    PurchaseEdited,
    PurchaseDeleted,
    Sale,
    SaleEdited,
    SaleDeleted,
    StockCorrection,
    OpeningBalance,
}

impl MovementType {
    /// The text stored in `StockMovement.type`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StartingQuantity => "starting_quantity",
            Self::PurchaseReceived => "purchase_received",
            Self::PurchaseEdited => "purchase_edited",
            Self::PurchaseDeleted => "purchase_deleted",
            Self::Sale => "sale",
            Self::SaleEdited => "sale_edited",
            Self::SaleDeleted => "sale_deleted",
            Self::StockCorrection => "stock_correction",
            Self::OpeningBalance => "opening_balance",
        }
    }
}

/// Kind of a payment record (data-model.md `Payment.kind`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PaymentKind {
    Payment,
    Correction,
    BeforeUpgrade,
}

impl PaymentKind {
    /// The text stored in `Payment.kind`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Payment => "payment",
            Self::Correction => "correction",
            Self::BeforeUpgrade => "before_upgrade",
        }
    }
}

/// Kind of a "needs attention" item (data-model.md `DataIssue.kind`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    NegativeStock,
    PaidOutOfRange,
    Rounded,
    Mismatch,
}

impl IssueKind {
    /// The text stored in `DataIssue.kind`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NegativeStock => "negative_stock",
            Self::PaidOutOfRange => "paid_out_of_range",
            Self::Rounded => "rounded",
            Self::Mismatch => "mismatch",
        }
    }
}

/// A stock movement of one batch, as shown in the batch history (contracts/ipc-commands.md).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct BatchMovement {
    pub id: String,
    pub created_at: String,
    #[serde(rename = "type")]
    pub movement_type: MovementType,
    pub change: i32,
    pub resulting_quantity: i32,
    pub user_name: Option<String>,
    pub note: Option<String>,
    pub sale_id: Option<String>,
    pub purchase_id: Option<String>,
    pub reference: Option<String>,
    pub before_upgrade: bool,
    /// Why a resolution made this movement; `None` for normal work.
    pub purpose: Option<movements::Purpose>,
    /// The history entry of the conflict whose resolution made it (spec 012, FR-052).
    pub conflict_entry_id: Option<String>,
}

/// A payment of one sale or purchase, as shown in its payment history (contracts/ipc-commands.md).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PaymentRecord {
    pub id: String,
    pub created_at: String,
    pub amount: f64,
    pub kind: PaymentKind,
    pub user_name: Option<String>,
    /// Why a resolution made this entry; `None` for normal work.
    pub purpose: Option<PaymentPurpose>,
    /// The history entry of the conflict whose resolution made it (spec 012, FR-052).
    pub conflict_entry_id: Option<String>,
    /// Whether a later entry removed this payment (spec 012, FR-043).
    pub removed: bool,
}

/// Why a resolution made a payment entry (data-model.md `Payment.purpose`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PaymentPurpose {
    /// The opposite entry of a removed payment.
    Removed,
    /// Extra money that was returned.
    Returned,
}

/// An item of the "needs attention" list (contracts/ipc-commands.md).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct DataIssue {
    pub id: String,
    pub kind: IssueKind,
    pub batch_id: Option<String>,
    pub sale_id: Option<String>,
    pub purchase_id: Option<String>,
    pub label: String,
    pub detail: Option<String>,
    pub detected_at: String,
    pub resolved_at: Option<String>,
}

/// Refuses the action unless the actor is an admin (`NOT_ADMIN`, research R10).
pub fn require_admin(actor: &Actor) -> Result<(), AppError> {
    if actor.is_admin {
        Ok(())
    } else {
        Err(AppError::new(ErrorCode::NotAdmin))
    }
}

/// Builds the readable reference stored with a movement (data-model.md `StockMovement.reference`):
/// `<YYYY-MM-DD> · <full name> · #<first 8 characters of the id>`.
pub fn reference_text(date: &str, name: &str, id: &str) -> Result<String, AppError> {
    let day = time::parse_db(&rusqlite::types::Value::Text(date.to_owned()))
        .map_err(|error| AppError::internal(error.to_string()))?
        .format("%Y-%m-%d");
    let short_id: String = id.chars().take(8).collect();
    Ok(format!("{day} · {} · #{short_id}", name.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_has_date_name_and_eight_character_id() {
        let reference = reference_text(
            "2026-03-04T10:30:00.000+00:00",
            "  Ahmed Ali ",
            "0123456789abcdef",
        )
        .unwrap();

        assert_eq!(reference, "2026-03-04 · Ahmed Ali · #01234567");
    }

    #[test]
    fn non_admin_is_refused_with_not_admin() {
        let actor = Actor {
            id: "u1".to_owned(),
            user_name: "clerk".to_owned(),
            is_admin: false,
        };

        let error = require_admin(&actor).unwrap_err();

        assert_eq!(error.code, ErrorCode::NotAdmin);
        assert!(require_admin(&Actor {
            is_admin: true,
            ..actor
        })
        .is_ok());
    }

    #[test]
    fn db_text_values_match_the_check_constraints() {
        assert_eq!(MovementType::OpeningBalance.as_str(), "opening_balance");
        assert_eq!(PaymentKind::BeforeUpgrade.as_str(), "before_upgrade");
        assert_eq!(IssueKind::PaidOutOfRange.as_str(), "paid_out_of_range");
    }
}
