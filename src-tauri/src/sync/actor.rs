//! The user who makes a change (spec 011, research R9). `ledger` re-exports these items, so its callers keep their paths.

use rusqlite::{Connection, OptionalExtension};

use crate::error::{AppError, ErrorCode};

/// The user who makes a change (research R10). Names are copied into the records at write time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Actor {
    pub id: String,
    pub user_name: String,
    pub is_admin: bool,
}

/// Loads the user named by `user_id`. An unknown user is `NOT_FOUND`.
pub fn acting_user(connection: &Connection, user_id: &str) -> Result<Actor, AppError> {
    let (user_name, role): (String, String) = connection
        .query_row(
            "SELECT username, role FROM User WHERE id = ?1",
            [user_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    Ok(Actor {
        id: user_id.to_owned(),
        user_name,
        is_admin: role == "admin",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_user_is_not_found() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE User (id TEXT PRIMARY KEY, username TEXT NOT NULL, role TEXT NOT NULL)")
            .unwrap();
        connection
            .execute(
                "INSERT INTO User (id, username, role) VALUES ('a1', 'owner', 'admin'), ('c1', 'clerk', 'user')",
                [],
            )
            .unwrap();

        let admin = acting_user(&connection, "a1").unwrap();
        let clerk = acting_user(&connection, "c1").unwrap();
        let missing = acting_user(&connection, "nobody").unwrap_err();

        assert_eq!(
            admin,
            Actor {
                id: "a1".to_owned(),
                user_name: "owner".to_owned(),
                is_admin: true
            }
        );
        assert!(!clerk.is_admin);
        assert_eq!(missing.code, ErrorCode::NotFound);
    }
}
