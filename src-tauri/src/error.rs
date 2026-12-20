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
            | Self::InvalidDashboardSetting => false,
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

impl From<SqliteError> for AppError {
    fn from(error: SqliteError) -> Self {
        let code = match &error {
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
