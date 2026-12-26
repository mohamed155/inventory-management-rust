use rusqlite::{Error as SqliteError, ErrorCode as SqliteErrorCode};
use serde::Serialize;
use specta::Type;

/// Stable error codes returned across the backend boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    PhoneConflict,
    CustomerHasSales,
    ProviderHasPurchases,
    ProviderNotInInventory,
    CustomerNotInInventory,
    SaleNotInInventory,
    PurchaseNotInInventory,
    PurchaseStockSold,
    InsufficientStock,
    ProductNotInInventory,
    BatchInUse,
    UsernameTaken,
    LastAdminDemote,
    LastAdminDelete,
    LastInventory,
    UserHasRecords,
    NotFound,
    NotImplemented,
    NotSupported,
    NotAdmin,
    BackupPasswordTooShort,
    BackupWrongPassword,
    BackupDamaged,
    BackupTooNew,
    BackupWriteFailed,
    RestoreFailed,
    DbBusy,
    Database,
    InvalidDashboardSetting,
    ProductInUse,
    PaidExceedsTotal,
    PaidBelowZero,
    InvalidPaymentAmount,
    IssueNotAcknowledgeable,
    SignInBlocked,
    ChangeTooLarge,
    DatasetMismatch,
    SetTooLarge,
    SetMalformed,
    InvalidRole,
    PriceBelowZero,
    ConflictChanged,
    ConflictClosed,
    ResolutionNotAllowed,
    ChoiceNotAvailable,
    ChoiceIncomplete,
    UsernameHeld,
    Internal,
}

impl ErrorCode {
    /// Whether an unexpected error with this code is sent to the maintainer (spec 007, FR-021, FR-023).
    ///
    /// Exhaustive on purpose: a new code must be classified here. Everything except `Database`,
    /// `Internal` and `DbBusy` is an expected, user-facing outcome (a conflict, a rule, a missing record).
    pub const fn is_reported(self) -> bool {
        match self {
            Self::Database | Self::Internal | Self::DbBusy => true,
            Self::PhoneConflict
            | Self::CustomerHasSales
            | Self::ProviderHasPurchases
            | Self::ProviderNotInInventory
            | Self::CustomerNotInInventory
            | Self::SaleNotInInventory
            | Self::PurchaseNotInInventory
            | Self::PurchaseStockSold
            | Self::InsufficientStock
            | Self::ProductNotInInventory
            | Self::BatchInUse
            | Self::UsernameTaken
            | Self::LastAdminDemote
            | Self::LastAdminDelete
            | Self::LastInventory
            | Self::UserHasRecords
            | Self::NotFound
            | Self::NotImplemented
            | Self::NotSupported
            | Self::NotAdmin
            | Self::BackupPasswordTooShort
            | Self::BackupWrongPassword
            | Self::BackupDamaged
            | Self::BackupTooNew
            | Self::BackupWriteFailed
            | Self::RestoreFailed
            | Self::InvalidDashboardSetting
            | Self::ProductInUse
            | Self::PaidExceedsTotal
            | Self::PaidBelowZero
            | Self::InvalidPaymentAmount
            | Self::IssueNotAcknowledgeable
            | Self::SignInBlocked
            | Self::ChangeTooLarge
            | Self::DatasetMismatch
            | Self::SetTooLarge
            | Self::SetMalformed
            | Self::InvalidRole
            | Self::PriceBelowZero
            | Self::ConflictChanged
            | Self::ConflictClosed
            | Self::ResolutionNotAllowed
            | Self::ChoiceNotAvailable
            | Self::ChoiceIncomplete
            | Self::UsernameHeld => false,
        }
    }
}

/// An error safe to serialize over IPC.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Type)]
pub struct AppError {
    pub code: ErrorCode,
    pub detail: Option<String>,
    #[serde(skip)]
    #[specta(skip)]
    internal_detail: Option<String>,
}

impl AppError {
    pub const fn new(code: ErrorCode) -> Self {
        Self {
            code,
            detail: None,
            internal_detail: None,
        }
    }

    pub fn with_detail(code: ErrorCode, detail: impl Into<String>) -> Self {
        let internal_detail = detail.into();
        let detail = match code {
            ErrorCode::Database | ErrorCode::Internal => None,
            _ => Some(internal_detail.clone()),
        };
        Self {
            code,
            detail,
            internal_detail: Some(internal_detail),
        }
    }

    /// Returns technical detail for internal logging only.
    pub fn internal_detail(&self) -> Option<&str> {
        self.internal_detail.as_deref()
    }

    /// Creates a generic internal error while retaining its private cause.
    pub fn internal(detail: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::Internal,
            detail: None,
            internal_detail: Some(detail.into()),
        }
    }
}

/// Maps a SQLite trigger abort (`RAISE(ABORT, '<CODE>')`) to the error code it stands for.
fn trigger_code(error: &SqliteError) -> Option<ErrorCode> {
    let SqliteError::SqliteFailure(failure, Some(message)) = error else {
        return None;
    };
    if failure.extended_code != rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER {
        return None;
    }
    match message.as_str() {
        "NEGATIVE_STOCK" => Some(ErrorCode::InsufficientStock),
        "BATCH_IN_USE" => Some(ErrorCode::BatchInUse),
        "PRODUCT_IN_USE" => Some(ErrorCode::ProductInUse),
        "IMMUTABLE" => Some(ErrorCode::Internal),
        "UNLOGGED_WRITE" => Some(ErrorCode::Internal),
        _ => None,
    }
}

impl From<SqliteError> for AppError {
    fn from(error: SqliteError) -> Self {
        let fallback = match &error {
            SqliteError::SqliteFailure(failure, _)
                if matches!(
                    failure.code,
                    SqliteErrorCode::DatabaseBusy | SqliteErrorCode::DatabaseLocked
                ) =>
            {
                ErrorCode::DbBusy
            }
            _ => ErrorCode::Database,
        };
        let code = trigger_code(&error).unwrap_or(fallback);

        let full_detail = error.to_string();
        let detail = match code {
            ErrorCode::Database | ErrorCode::Internal => None,
            _ => Some(full_detail.clone()),
        };

        Self {
            code,
            detail,
            internal_detail: Some(full_detail),
        }
    }
}

impl From<ErrorCode> for AppError {
    fn from(code: ErrorCode) -> Self {
        Self::new(code)
    }
}

impl From<SqliteErrorCode> for ErrorCode {
    fn from(code: SqliteErrorCode) -> Self {
        match code {
            SqliteErrorCode::DatabaseBusy | SqliteErrorCode::DatabaseLocked => Self::DbBusy,
            _ => Self::Database,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    /// Runs an insert that a `RAISE(ABORT, '<message>')` trigger rejects, and returns the SQLite error.
    fn trigger_error(message: &str) -> SqliteError {
        let connection = Connection::open_in_memory().expect("open in-memory database");
        connection
            .execute_batch(&format!(
                "CREATE TABLE t (x INTEGER);
                 CREATE TRIGGER t_abort BEFORE INSERT ON t
                 BEGIN SELECT RAISE(ABORT, '{message}'); END;"
            ))
            .expect("create trigger");
        connection
            .execute("INSERT INTO t (x) VALUES (1)", [])
            .expect_err("trigger must abort the insert")
    }

    #[test]
    fn trigger_aborts_map_to_their_error_codes() {
        let cases = [
            ("NEGATIVE_STOCK", ErrorCode::InsufficientStock),
            ("BATCH_IN_USE", ErrorCode::BatchInUse),
            ("PRODUCT_IN_USE", ErrorCode::ProductInUse),
            ("IMMUTABLE", ErrorCode::Internal),
        ];
        for (message, expected) in cases {
            let app_error = AppError::from(trigger_error(message));
            assert_eq!(app_error.code, expected, "trigger message {message}");
            assert_eq!(
                app_error.internal_detail(),
                Some(message),
                "trigger message {message} keeps its private cause"
            );
        }
    }

    #[test]
    fn unknown_trigger_message_stays_a_database_error() {
        let app_error = AppError::from(trigger_error("SOMETHING_ELSE"));
        assert_eq!(app_error.code, ErrorCode::Database);
    }

    #[test]
    fn immutable_trigger_abort_is_reported_as_internal() {
        let app_error = AppError::from(trigger_error("IMMUTABLE"));
        assert!(app_error.code.is_reported());
        assert_eq!(app_error.detail, None);
    }

    #[test]
    fn new_payment_and_product_codes_are_not_reported() {
        for code in [
            ErrorCode::ProductInUse,
            ErrorCode::PaidExceedsTotal,
            ErrorCode::PaidBelowZero,
            ErrorCode::InvalidPaymentAmount,
            ErrorCode::IssueNotAcknowledgeable,
        ] {
            assert!(!code.is_reported(), "{code:?} is an expected outcome");
        }
    }

    #[test]
    fn unlogged_write_trigger_abort_is_reported_as_internal() {
        let app_error = AppError::from(trigger_error("UNLOGGED_WRITE"));
        assert_eq!(app_error.code, ErrorCode::Internal);
        assert!(app_error.code.is_reported());
        assert_eq!(app_error.detail, None);
        assert_eq!(app_error.internal_detail(), Some("UNLOGGED_WRITE"));
    }

    #[test]
    fn sign_in_blocked_and_change_too_large_are_not_reported() {
        for code in [ErrorCode::SignInBlocked, ErrorCode::ChangeTooLarge] {
            assert!(!code.is_reported(), "{code:?} is an expected outcome");
        }
    }

    #[test]
    fn conflict_codes_are_expected_outcomes_with_stable_names() {
        for (code, name) in [
            (ErrorCode::ConflictChanged, "CONFLICT_CHANGED"),
            (ErrorCode::ConflictClosed, "CONFLICT_CLOSED"),
            (ErrorCode::ResolutionNotAllowed, "RESOLUTION_NOT_ALLOWED"),
            (ErrorCode::ChoiceNotAvailable, "CHOICE_NOT_AVAILABLE"),
            (ErrorCode::ChoiceIncomplete, "CHOICE_INCOMPLETE"),
            (ErrorCode::UsernameHeld, "USERNAME_HELD"),
        ] {
            assert!(!code.is_reported(), "{code:?} is an expected outcome");
            assert_eq!(serde_json::to_value(code).unwrap(), name);
        }
    }

    #[test]
    fn sync_codes_serialize_as_screaming_snake_case() {
        assert_eq!(
            serde_json::to_value(ErrorCode::SignInBlocked).unwrap(),
            "SIGN_IN_BLOCKED"
        );
        assert_eq!(
            serde_json::to_value(ErrorCode::ChangeTooLarge).unwrap(),
            "CHANGE_TOO_LARGE"
        );
    }
}
