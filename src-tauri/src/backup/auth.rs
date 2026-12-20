use rusqlite::Connection;
use serde::Deserialize;
use specta::Type;

use crate::error::{AppError, ErrorCode};
use crate::users::password;

#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminCredentials {
    pub username: String,
    pub password: String,
}

/// Verifies the supplied credentials and requires the `admin` role.
pub fn check_admin(
    connection: &Connection,
    credentials: Option<&AdminCredentials>,
) -> Result<(), AppError> {
    let users: i64 = connection.query_row("SELECT count(*) FROM User", [], |row| row.get(0))?;
    if users == 0 && credentials.is_none() {
        return Ok(());
    }
    let Some(credentials) = credentials else {
        return Err(AppError::new(ErrorCode::NotAdmin));
    };
    let record = connection
        .query_row(
            "SELECT password, role FROM User WHERE username = ?1",
            [&credentials.username],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((hash, role)) = record else {
        return Err(AppError::new(ErrorCode::NotAdmin));
    };
    let verified = password::verify(&credentials.password, &hash)
        .map_err(|_| AppError::new(ErrorCode::NotAdmin))?;
    if verified && role == "admin" {
        Ok(())
    } else {
        Err(AppError::new(ErrorCode::NotAdmin))
    }
}

use rusqlite::OptionalExtension;
