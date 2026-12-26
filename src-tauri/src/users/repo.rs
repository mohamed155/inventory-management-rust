use rusqlite::{Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;

use crate::error::{AppError, ErrorCode};
use crate::sync::actor::{acting_user, Actor};
use crate::sync::transaction::LoggedTransaction;
use crate::time;

use super::password;

const SAFE_COLUMNS: &str = "id, firstname, lastname, username, role, createdAt, updatedAt, EXISTS (SELECT 1 FROM SignInBlock WHERE userId = User.id AND reason <> 'username_held'), (SELECT claimed FROM SignInBlock WHERE userId = User.id)";

/// User fields safe to return to the frontend.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SafeUser {
    pub id: String,
    pub firstname: String,
    pub lastname: String,
    pub username: String,
    pub role: String,
    pub created_at: String,
    pub updated_at: String,
    /// Whether an open conflict stops this user from signing in (spec 011, FR-048). An open session of
    /// such a user ends. A held username alone does not count here (spec 012, FR-061).
    pub sign_in_blocked: bool,
    /// The username this user chose, while someone else holds it.
    pub held_username: Option<String>,
}

/// New user fields accepted by the create command.
#[derive(Clone, Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NewUser {
    pub firstname: String,
    pub lastname: String,
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub role: Option<String>,
}

/// User fields accepted by a partial update.
#[derive(Clone, Debug, Default, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UserUpdate {
    pub firstname: Option<String>,
    pub lastname: Option<String>,
    pub username: Option<String>,
    pub role: Option<String>,
    pub password: Option<String>,
}

struct UserRecord {
    id: String,
    firstname: String,
    lastname: String,
    username: String,
    password: Option<String>,
    role: String,
    created_at: String,
    updated_at: String,
    sign_in_blocked: bool,
    held_username: Option<String>,
}

fn read_user(row: &Row<'_>, include_password: bool) -> rusqlite::Result<UserRecord> {
    Ok(UserRecord {
        id: row.get(0)?,
        firstname: row.get(1)?,
        lastname: row.get(2)?,
        username: row.get(3)?,
        password: if include_password {
            Some(row.get(4)?)
        } else {
            None
        },
        role: row.get(if include_password { 5 } else { 4 })?,
        created_at: row.get(if include_password { 6 } else { 5 })?,
        updated_at: row.get(if include_password { 7 } else { 6 })?,
        // `sign_in` reads the password instead and asks about a block only after checking it.
        sign_in_blocked: !include_password && row.get(7)?,
        held_username: if include_password { None } else { row.get(8)? },
    })
}

fn safe_user(record: UserRecord) -> Result<SafeUser, AppError> {
    let created_at = time::parse_db(&rusqlite::types::Value::Text(record.created_at))
        .map(time::to_bridge)
        .map_err(|error| AppError::with_detail(ErrorCode::Database, error.to_string()))?;
    let updated_at = time::parse_db(&rusqlite::types::Value::Text(record.updated_at))
        .map(time::to_bridge)
        .map_err(|error| AppError::with_detail(ErrorCode::Database, error.to_string()))?;
    Ok(SafeUser {
        id: record.id,
        firstname: record.firstname,
        lastname: record.lastname,
        username: record.username,
        role: record.role,
        created_at,
        updated_at,
        sign_in_blocked: record.sign_in_blocked,
        held_username: record.held_username,
    })
}

fn map_username_conflict(error: rusqlite::Error) -> AppError {
    if matches!(
        &error,
        rusqlite::Error::SqliteFailure(failure, Some(message))
            if failure.code == rusqlite::ErrorCode::ConstraintViolation
                && message.contains("User.username")
    ) {
        AppError::new(ErrorCode::UsernameTaken)
    } else {
        AppError::from(error)
    }
}

/// The roles the app has. Old data may hold another, which an update may keep but not newly give.
fn check_role(role: &str) -> Result<(), AppError> {
    match role {
        "admin" | "assistant" => Ok(()),
        _ => Err(AppError::new(ErrorCode::InvalidRole)),
    }
}

/// Inserts a user and returns only the public fields. `user_id` is the acting user; it is `None` only
/// while no user exists, and the change then names the user it creates (spec 011, research R9).
pub fn create(
    connection: &Connection,
    user: NewUser,
    user_id: Option<&str>,
) -> Result<SafeUser, AppError> {
    user.role.as_deref().map(check_role).transpose()?;
    let id = Uuid::new_v4().to_string();
    let actor = match user_id {
        Some(user_id) => acting_user(connection, user_id)?,
        None => Actor {
            id: id.clone(),
            user_name: user.username.clone(),
            is_admin: matches!(user.role.as_deref(), None | Some("admin")),
        },
    };
    let hashed_password = password::hash(&user.password)?;

    let transaction = LoggedTransaction::begin(connection, &actor)?;
    if user_id.is_none() && count(&transaction)? != 0 {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    let created = create_in(&transaction, &id, &user, &hashed_password)?;
    transaction.commit()?;
    Ok(created)
}

/// The inner part of [`create`], in the caller's change (spec 012, research R6).
/// `hashed_password` is the bcrypt hash; `user.password` is not read.
pub fn create_in(
    transaction: &Transaction<'_>,
    id: &str,
    user: &NewUser,
    hashed_password: &str,
) -> Result<SafeUser, AppError> {
    user.role.as_deref().map(check_role).transpose()?;
    let created_at = time::current_db_time();
    let updated_at = created_at.clone();
    let result = match &user.role {
        Some(role) => transaction.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![id, user.firstname, user.lastname, user.username, hashed_password, role, created_at, updated_at],
        ),
        None => transaction.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![id, user.firstname, user.lastname, user.username, hashed_password, created_at, updated_at],
        ),
    };
    result.map_err(map_username_conflict)?;
    let created = get_by_id(transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::Internal))?;
    Ok(created)
}

const SIGN_IN_COLUMNS: &str =
    "id, firstname, lastname, username, password, role, createdAt, updatedAt";

/// Verifies one bcrypt hash for both known and unknown usernames. `SIGN_IN_BLOCKED` when the password is
/// right and the user is blocked. `USERNAME_HELD` when it is the password of a user who chose this name
/// while someone else holds it (spec 012, FR-060).
pub fn sign_in(
    connection: &Connection,
    username: &str,
    plaintext_password: &str,
) -> Result<Option<SafeUser>, AppError> {
    let query = format!("SELECT {SIGN_IN_COLUMNS} FROM User WHERE username = ?1");
    let record = connection
        .query_row(&query, [username], |row| read_user(row, true))
        .optional()?;
    if let Some(user) = verified(record, plaintext_password)? {
        // Asked only after the password, so a wrong one says nothing about the account.
        if is_blocked(connection, &user.id)? {
            return Err(AppError::new(ErrorCode::SignInBlocked));
        }
        return safe_user(user).map(Some);
    }
    if claims_with_password(connection, username, plaintext_password)? {
        return Err(AppError::new(ErrorCode::UsernameHeld));
    }
    Ok(None)
}

/// Checks the password of a user who is already signed in, by id: the stored username may have changed
/// since. A held username does not stop it (spec 012, FR-061); `None` for a wrong password.
pub fn unlock_session(
    connection: &Connection,
    user_id: &str,
    plaintext_password: &str,
) -> Result<Option<SafeUser>, AppError> {
    let query = format!("SELECT {SIGN_IN_COLUMNS} FROM User WHERE id = ?1");
    let record = connection
        .query_row(&query, [user_id], |row| read_user(row, true))
        .optional()?;
    if verified(record, plaintext_password)?.is_none() {
        return Ok(None);
    }
    let user = get_by_id(connection, user_id)?;
    if user.as_ref().is_some_and(|user| user.sign_in_blocked) {
        return Err(AppError::new(ErrorCode::SignInBlocked));
    }
    Ok(user)
}

/// The user, if the password is theirs. An unknown user costs one hash check too.
fn verified(
    record: Option<UserRecord>,
    plaintext_password: &str,
) -> Result<Option<UserRecord>, AppError> {
    let stored_hash = match &record {
        Some(user) => user
            .password
            .as_deref()
            .ok_or_else(|| AppError::new(ErrorCode::Internal))?,
        None => password::dummy_hash()?,
    };
    let verified = password::verify(plaintext_password, stored_hash)?;
    Ok(record.filter(|_| verified))
}

/// Whether the password is that of a user whose claim to `username` is held.
fn claims_with_password(
    connection: &Connection,
    username: &str,
    plaintext_password: &str,
) -> Result<bool, AppError> {
    let hashes = connection
        .prepare(
            "SELECT User.password FROM SignInBlock JOIN User ON User.id = SignInBlock.userId
             WHERE SignInBlock.claimed = ?1",
        )?
        .query_map([username], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for hash in hashes {
        if password::verify(plaintext_password, &hash)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a conflict about the user's access is open (spec 011, FR-048).
fn is_blocked(connection: &Connection, user_id: &str) -> Result<bool, AppError> {
    Ok(connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM SignInBlock WHERE userId = ?1)",
        [user_id],
        |row| row.get(0),
    )?)
}

/// Returns the number of registered users.
pub fn count(connection: &Connection) -> Result<i64, AppError> {
    Ok(connection.query_row("SELECT count(*) FROM User", [], |row| row.get(0))?)
}

/// Looks up a user by id without reading the password column.
pub fn get_by_id(connection: &Connection, id: &str) -> Result<Option<SafeUser>, AppError> {
    let query = format!("SELECT {SAFE_COLUMNS} FROM User WHERE id = ?1");
    connection
        .query_row(&query, [id], |row| read_user(row, false))
        .optional()?
        .map(safe_user)
        .transpose()
}

/// Looks up a user by exact username without reading the password column.
pub fn get_by_username(
    connection: &Connection,
    username: &str,
) -> Result<Option<SafeUser>, AppError> {
    let query = format!("SELECT {SAFE_COLUMNS} FROM User WHERE username = ?1");
    connection
        .query_row(&query, [username], |row| read_user(row, false))
        .optional()?
        .map(safe_user)
        .transpose()
}

/// Lists users without selecting their stored password hashes.
pub fn get_all(connection: &Connection) -> Result<Vec<SafeUser>, AppError> {
    let query = format!("SELECT {SAFE_COLUMNS} FROM User");
    let mut statement = connection.prepare(&query)?;
    let records = statement
        .query_map([], |row| read_user(row, false))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    records.into_iter().map(safe_user).collect()
}

fn user_role(transaction: &Transaction<'_>, id: &str) -> Result<Option<String>, AppError> {
    Ok(transaction
        .query_row("SELECT role FROM User WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .optional()?)
}

fn is_username_conflict(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(failure, Some(message))
            if failure.code == rusqlite::ErrorCode::ConstraintViolation
                && message.contains("User.username")
    )
}

/// Applies a partial update and its last-admin check atomically.
pub fn update(
    connection: &Connection,
    id: &str,
    changes: UserUpdate,
    user_id: &str,
) -> Result<SafeUser, AppError> {
    let actor = acting_user(connection, user_id)?;
    let hashed_password = changes
        .password
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(password::hash)
        .transpose()?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let updated = update_in(&transaction, id, changes, hashed_password)?;
    transaction.commit()?;
    Ok(updated)
}

/// The inner part of [`update`], in the caller's change (spec 012, research R6).
/// A new password comes as `hashed_password`; `changes.password` is not read.
pub fn update_in(
    transaction: &Transaction<'_>,
    id: &str,
    changes: UserUpdate,
    hashed_password: Option<String>,
) -> Result<SafeUser, AppError> {
    let Some(current_role) = user_role(transaction, id)? else {
        return Err(AppError::new(ErrorCode::NotFound));
    };

    if let Some(role) = changes.role.as_deref().filter(|role| *role != current_role) {
        check_role(role)?;
    }

    if changes.role.as_deref().is_some_and(|role| role != "admin") && current_role == "admin" {
        let admin_count: i64 = transaction.query_row(
            "SELECT count(*) FROM User WHERE role = 'admin'",
            [],
            |row| row.get(0),
        )?;
        if admin_count <= 1 {
            return Err(AppError::new(ErrorCode::LastAdminDemote));
        }
    }

    let mut assignments = Vec::new();
    let mut values = Vec::new();
    if let Some(firstname) = changes.firstname {
        assignments.push(format!("firstname = ?{}", values.len() + 1));
        values.push(rusqlite::types::Value::Text(firstname));
    }
    if let Some(lastname) = changes.lastname {
        assignments.push(format!("lastname = ?{}", values.len() + 1));
        values.push(rusqlite::types::Value::Text(lastname));
    }
    if let Some(username) = changes.username {
        assignments.push(format!("username = ?{}", values.len() + 1));
        values.push(rusqlite::types::Value::Text(username));
    }
    if let Some(role) = changes.role {
        assignments.push(format!("role = ?{}", values.len() + 1));
        values.push(rusqlite::types::Value::Text(role));
    }
    if let Some(password) = hashed_password {
        assignments.push(format!("password = ?{}", values.len() + 1));
        values.push(rusqlite::types::Value::Text(password));
    }
    assignments.push(format!("updatedAt = ?{}", values.len() + 1));
    values.push(rusqlite::types::Value::Text(time::current_db_time()));
    values.push(rusqlite::types::Value::Text(id.to_owned()));
    let sql = format!(
        "UPDATE User SET {} WHERE id = ?{}",
        assignments.join(", "),
        values.len()
    );
    if let Err(error) = transaction.execute(&sql, rusqlite::params_from_iter(values)) {
        if is_username_conflict(&error) {
            return Err(AppError::new(ErrorCode::UsernameTaken));
        }
        return Err(AppError::from(error));
    }
    let updated = get_by_id(transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    Ok(updated)
}

/// Deletes a user after atomically checking the last-admin constraint.
pub fn delete(connection: &Connection, id: &str, user_id: &str) -> Result<SafeUser, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let user = delete_in(&transaction, id)?;
    transaction.commit()?;
    Ok(user)
}

/// The inner part of [`delete`], in the caller's change (spec 012, research R6).
pub fn delete_in(transaction: &Transaction<'_>, id: &str) -> Result<SafeUser, AppError> {
    let Some(current_role) = user_role(transaction, id)? else {
        return Err(AppError::new(ErrorCode::NotFound));
    };
    if current_role == "admin" {
        let admin_count: i64 = transaction.query_row(
            "SELECT count(*) FROM User WHERE role = 'admin'",
            [],
            |row| row.get(0),
        )?;
        if admin_count <= 1 {
            return Err(AppError::new(ErrorCode::LastAdminDelete));
        }
    }

    let user = get_by_id(transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    match transaction.execute("DELETE FROM User WHERE id = ?1", [id]) {
        Ok(0) => return Err(AppError::new(ErrorCode::NotFound)),
        Ok(_) => {}
        Err(error) => {
            let is_record_reference = matches!(
                &error,
                rusqlite::Error::SqliteFailure(failure, _)
                    if failure.code == rusqlite::ErrorCode::ConstraintViolation
            ) && error.to_string() == "FOREIGN KEY constraint failed";
            if is_record_reference {
                return Err(AppError::new(ErrorCode::UserHasRecords));
            }
            return Err(AppError::from(error));
        }
    }
    Ok(user)
}
