use std::sync::OnceLock;

use crate::error::AppError;

const BCRYPT_COST: u32 = 10;

/// Cost-10 dummy hash used to keep unknown-user sign-ins on the bcrypt path.
pub static DUMMY_HASH: OnceLock<Result<String, String>> = OnceLock::new();

/// Hashes a password with bcryptjs-compatible 72-byte truncation.
pub fn hash(password: &str) -> Result<String, AppError> {
    bcrypt::hash(password, BCRYPT_COST)
        .map_err(|error| AppError::internal(format!("failed to hash password: {error}")))
}

/// Verifies one password against a bcrypt hash.
pub fn verify(password: &str, encoded_hash: &str) -> Result<bool, AppError> {
    bcrypt::verify(password, encoded_hash)
        .map_err(|error| AppError::internal(format!("failed to verify password hash: {error}")))
}

/// Returns the process-wide dummy hash for missing-user sign-ins.
pub fn dummy_hash() -> Result<&'static str, AppError> {
    let result = DUMMY_HASH.get_or_init(|| {
        bcrypt::hash("inventory-management-dummy-password", BCRYPT_COST)
            .map_err(|error| format!("failed to initialize dummy password hash: {error}"))
    });
    match result {
        Ok(hash) => Ok(hash),
        Err(detail) => Err(AppError::internal(detail.clone())),
    }
}
