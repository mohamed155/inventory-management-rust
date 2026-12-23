#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::time::{Duration, Instant};

use bcrypt::verify as bcryptjs_compatible_verify;
use inventory_management::error::ErrorCode;
use inventory_management::startup::migrate;
use inventory_management::sync::format::{Change, Operation};
use inventory_management::users::password;
use inventory_management::users::repo::{self, NewUser, UserUpdate};
use rusqlite::Connection;

fn migrated_database() -> (std::path::PathBuf, Connection) {
    let directory = common::temp_dir().expect("create temporary directory");
    let database = directory.join("test.db");
    let connection = Connection::open(&database).expect("open temporary database");
    for (_, migration) in inventory_management::startup::migrate::MIGRATIONS {
        connection
            .execute_batch(migration)
            .expect("apply current app migration");
    }
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    (directory, connection)
}

fn new_user(username: &str, password: &str) -> NewUser {
    NewUser {
        firstname: "Test".to_owned(),
        lastname: "User".to_owned(),
        username: username.to_owned(),
        password: password.to_owned(),
        role: None,
    }
}

#[test]
fn fixture_user_passwords_verify_with_their_credentials() {
    let database = common::copy_fixture("electron-latest.db").expect("copy latest fixture");
    let credentials = common::credentials().expect("read credentials");
    let connection = Connection::open(&database).expect("open fixture database");

    for credential in credentials {
        let stored_hash: String = connection
            .query_row(
                "SELECT password FROM User WHERE username = ?1",
                [&credential.username],
                |row| row.get(0),
            )
            .expect("fixture user exists");
        assert!(
            bcryptjs_compatible_verify(&credential.password, &stored_hash)
                .expect("valid bcryptjs fixture hash"),
            "stored password for {} verifies",
            credential.username
        );
    }

    drop(connection);
    if let Some(parent) = database.parent() {
        fs::remove_dir_all(parent).expect("remove fixture copy");
    }
}

#[test]
fn rust_password_hash_matches_bcryptjs_cost_and_truncation() {
    let password_value = "مخزون".repeat(8);
    assert_eq!(password_value.len(), 80);

    let hash = password::hash(&password_value).expect("hash password");
    assert!(hash.starts_with("$2b$10$"));
    assert!(bcryptjs_compatible_verify(&password_value, &hash).expect("verify full password"));
    assert!(bcryptjs_compatible_verify(&password_value[..72], &hash)
        .expect("verify truncated password"));
}

#[test]
fn create_user_hashes_password_and_returns_a_safe_v4_user_with_admin_default() {
    let (directory, connection) = migrated_database();
    let user = repo::create(&connection, new_user("created-user", "correct horse"), None)
        .expect("create user");

    assert_eq!(user.username, "created-user");
    assert_eq!(user.role, "admin");
    assert_eq!(
        uuid::Uuid::parse_str(&user.id)
            .expect("UUID")
            .get_version_num(),
        4
    );
    assert_eq!(user.id, user.id.to_ascii_lowercase());
    let serialized = serde_json::to_value(&user).expect("serialize safe user");
    assert!(serialized.get("password").is_none());
    assert_eq!(
        repo::get_by_username(&connection, "created-user").expect("lookup"),
        Some(user.clone())
    );

    let stored_hash: String = connection
        .query_row(
            "SELECT password FROM User WHERE username = ?1",
            ["created-user"],
            |row| row.get(0),
        )
        .expect("stored hash");
    assert!(bcryptjs_compatible_verify("correct horse", &stored_hash).expect("valid hash"));

    let (created_at, updated_at): (String, String) = connection
        .query_row(
            "SELECT createdAt, updatedAt FROM User WHERE username = ?1",
            ["created-user"],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("stored dates");
    for value in [created_at, updated_at] {
        assert_eq!(value.len(), 29);
        assert!(value.contains('T'));
        assert!(value.ends_with("+00:00"));
    }

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn duplicate_username_returns_username_taken() {
    let (directory, connection) = migrated_database();
    let first = repo::create(
        &connection,
        new_user("duplicate-user", "first password"),
        None,
    )
    .expect("create first user");

    let error = repo::create(
        &connection,
        new_user("duplicate-user", "second password"),
        Some(&first.id),
    )
    .expect_err("duplicate username is rejected");
    assert_eq!(error.code, ErrorCode::UsernameTaken);

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn sign_in_returns_safe_user_or_none_and_count_and_id_lookups_match_rows() {
    let (directory, connection) = migrated_database();
    assert_eq!(repo::count(&connection).expect("initial count"), 0);
    let created = repo::create(
        &connection,
        new_user("login-user", "correct password"),
        None,
    )
    .expect("create user");
    assert_eq!(repo::count(&connection).expect("count after create"), 1);

    assert_eq!(
        repo::get_by_id(&connection, &created.id).expect("known id"),
        Some(created.clone())
    );
    assert_eq!(
        repo::get_by_id(&connection, "missing-id").expect("unknown id"),
        None
    );
    assert_eq!(
        repo::sign_in(&connection, "login-user", "correct password").expect("sign in"),
        Some(created.clone())
    );
    assert_eq!(
        repo::sign_in(&connection, "login-user", "wrong password").expect("wrong password"),
        None
    );
    assert_eq!(
        repo::sign_in(&connection, "unknown-user", "wrong password").expect("unknown username"),
        None
    );
    assert!(serde_json::to_value(created)
        .expect("serialize signed-in user")
        .get("password")
        .is_none());

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
#[ignore = "timing comparison takes roughly one minute on a typical CI runner"]
fn sign_in_timing() {
    let database = common::copy_fixture("electron-latest.db").expect("copy latest fixture");
    let credentials = common::credentials().expect("read credentials");
    let known_username = &credentials[0].username;
    let connection = Connection::open(&database).expect("open fixture database");
    let attempts = 50;
    let mut unknown_elapsed = Duration::ZERO;
    let mut wrong_password_elapsed = Duration::ZERO;

    for _ in 0..attempts {
        let start = Instant::now();
        assert!(repo::sign_in(&connection, "unknown-user", "wrong password")
            .expect("unknown username is not a backend error")
            .is_none());
        unknown_elapsed += start.elapsed();

        let start = Instant::now();
        assert!(repo::sign_in(&connection, known_username, "wrong password")
            .expect("wrong password is not a backend error")
            .is_none());
        wrong_password_elapsed += start.elapsed();
    }

    let unknown_mean = unknown_elapsed / attempts as u32;
    let wrong_password_mean = wrong_password_elapsed / attempts as u32;
    let largest_mean = unknown_mean.max(wrong_password_mean);
    let difference = unknown_mean.abs_diff(wrong_password_mean);
    assert!(
        difference.as_secs_f64() / largest_mean.as_secs_f64() < 0.10,
        "unknown username mean {unknown_mean:?} and wrong password mean {wrong_password_mean:?} differ by more than 10%"
    );

    drop(connection);
    if let Some(parent) = database.parent() {
        fs::remove_dir_all(parent).expect("remove fixture copy");
    }
}

#[test]
fn update_changes_only_given_fields_and_refreshes_updated_at() {
    let (directory, connection) = migrated_database();
    let created = repo::create(
        &connection,
        new_user("partial-user", "unchanged password"),
        None,
    )
    .expect("create user");
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE User SET updatedAt = '2020-01-01T00:00:00.000+00:00' WHERE id = ?1",
            [&created.id],
        )
    })
    .expect("set known old timestamp");

    let updated = repo::update(
        &connection,
        &created.id,
        UserUpdate {
            firstname: Some("Changed".to_owned()),
            ..UserUpdate::default()
        },
        &created.id,
    )
    .expect("partial update");
    assert_eq!(updated.firstname, "Changed");
    assert_eq!(updated.lastname, created.lastname);
    assert_eq!(updated.username, created.username);
    let raw_updated_at: String = connection
        .query_row(
            "SELECT updatedAt FROM User WHERE id = ?1",
            [&created.id],
            |row| row.get(0),
        )
        .expect("read updated timestamp");
    assert_ne!(raw_updated_at, "2020-01-01T00:00:00.000+00:00");

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn update_keeps_missing_or_empty_password_and_hashes_a_new_password() {
    let (directory, connection) = migrated_database();
    let created = repo::create(&connection, new_user("password-user", "old password"), None)
        .expect("create user");
    let read_hash = || {
        connection
            .query_row(
                "SELECT password FROM User WHERE id = ?1",
                [&created.id],
                |row| row.get::<_, String>(0),
            )
            .expect("read password hash")
    };
    let original_hash = read_hash();

    repo::update(&connection, &created.id, UserUpdate::default(), &created.id)
        .expect("update without password");
    assert_eq!(read_hash(), original_hash);
    repo::update(
        &connection,
        &created.id,
        UserUpdate {
            password: Some(String::new()),
            ..UserUpdate::default()
        },
        &created.id,
    )
    .expect("update with empty password");
    assert_eq!(read_hash(), original_hash);
    repo::update(
        &connection,
        &created.id,
        UserUpdate {
            password: Some("new password".to_owned()),
            ..UserUpdate::default()
        },
        &created.id,
    )
    .expect("update with new password");
    let new_hash = read_hash();
    assert_ne!(new_hash, original_hash);
    assert!(bcryptjs_compatible_verify("new password", &new_hash).expect("new hash verifies"));
    assert!(!bcryptjs_compatible_verify("old password", &new_hash).expect("new hash is valid"));

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn update_maps_duplicate_and_missing_user_errors_and_preserves_last_admin() {
    let (directory, connection) = migrated_database();
    let only_admin = repo::create(&connection, new_user("only-admin", "admin password"), None)
        .expect("create only admin");
    let mut duplicate_user = new_user("other-user", "other password");
    duplicate_user.role = Some("assistant".to_owned());
    let duplicate_target =
        repo::create(&connection, duplicate_user, Some(&only_admin.id)).expect("create assistant");

    let duplicate_error = repo::update(
        &connection,
        &duplicate_target.id,
        UserUpdate {
            username: Some(only_admin.username.clone()),
            ..UserUpdate::default()
        },
        &only_admin.id,
    )
    .expect_err("duplicate username is rejected");
    assert_eq!(duplicate_error.code, ErrorCode::UsernameTaken);
    assert_eq!(
        repo::update(
            &connection,
            "missing-user",
            UserUpdate::default(),
            &only_admin.id
        )
        .expect_err("missing id is rejected")
        .code,
        ErrorCode::NotFound
    );

    let demotion_error = repo::update(
        &connection,
        &only_admin.id,
        UserUpdate {
            role: Some("assistant".to_owned()),
            ..UserUpdate::default()
        },
        &only_admin.id,
    )
    .expect_err("last admin cannot be demoted");
    assert_eq!(demotion_error.code, ErrorCode::LastAdminDemote);
    assert_eq!(
        repo::get_by_id(&connection, &only_admin.id)
            .expect("read unchanged admin")
            .expect("admin remains")
            .role,
        "admin"
    );

    let second_admin = repo::create(
        &connection,
        new_user("second-admin", "second password"),
        Some(&only_admin.id),
    )
    .expect("create second admin");
    let demoted = repo::update(
        &connection,
        &only_admin.id,
        UserUpdate {
            role: Some("assistant".to_owned()),
            ..UserUpdate::default()
        },
        &only_admin.id,
    )
    .expect("demote one of two admins");
    assert_eq!(demoted.role, "assistant");
    assert_eq!(
        repo::get_by_id(&connection, &second_admin.id)
            .expect("read remaining admin")
            .expect("second admin remains")
            .role,
        "admin"
    );

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn delete_prevents_removing_the_only_admin() {
    let (directory, connection) = migrated_database();
    let admin = repo::create(&connection, new_user("last-admin", "admin password"), None)
        .expect("create last admin");

    assert_eq!(
        repo::delete(&connection, &admin.id, &admin.id)
            .expect_err("last admin cannot be deleted")
            .code,
        ErrorCode::LastAdminDelete
    );
    assert_eq!(
        repo::get_by_id(&connection, &admin.id).expect("read admin"),
        Some(admin)
    );

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn delete_rejects_fixture_assistant_with_records_without_changing_any_rows() {
    let database = common::copy_fixture("electron-latest.db").expect("copy latest fixture");
    let credentials = common::credentials().expect("read credentials");
    let assistant = credentials
        .iter()
        .find(|credential| credential.role == "assistant")
        .expect("assistant credential exists");
    let connection = Connection::open(&database).expect("open fixture database");
    migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
    migrate::apply_pending(&connection).expect("apply migrations");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    let admin_id: String = connection
        .query_row(
            "SELECT id FROM User WHERE role = 'admin' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("fixture admin exists");
    let assistant = repo::get_by_username(&connection, &assistant.username)
        .expect("look up assistant")
        .expect("assistant exists");
    let before = common::table_counts(&database).expect("initial table counts");

    let delete_error = repo::delete(&connection, &assistant.id, &admin_id)
        .expect_err("user with purchase and sale records cannot be deleted");
    assert_eq!(
        delete_error.code,
        ErrorCode::UserHasRecords,
        "{delete_error:?}"
    );
    assert_eq!(
        common::table_counts(&database).expect("counts after failed delete"),
        before
    );
    assert_eq!(
        repo::get_by_id(&connection, &assistant.id).expect("assistant remains"),
        Some(assistant)
    );

    drop(connection);
    if let Some(parent) = database.parent() {
        fs::remove_dir_all(parent).expect("remove fixture copy");
    }
}

#[test]
fn delete_returns_safe_user_and_missing_id_is_not_found_and_list_is_safe() {
    let (directory, connection) = migrated_database();
    let mut deletable_user = new_user("to-delete", "temporary password");
    deletable_user.role = Some("assistant".to_owned());
    let user = repo::create(&connection, deletable_user, None).expect("create assistant");
    let serialized_users = serde_json::to_value(repo::get_all(&connection).expect("list users"))
        .expect("serialize users");
    assert!(serialized_users
        .as_array()
        .expect("users array")
        .iter()
        .all(|user| user.get("password").is_none()));

    assert_eq!(
        repo::delete(&connection, "missing-user", &user.id)
            .expect_err("missing id is rejected")
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        repo::delete(&connection, &user.id, &user.id).expect("delete user"),
        user
    );
    assert_eq!(
        repo::get_by_id(&connection, &user.id).expect("read deleted user"),
        None
    );

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

fn change_count(connection: &Connection) -> i64 {
    connection
        .query_row("SELECT count(*) FROM \"Change\"", [], |row| row.get(0))
        .expect("count changes")
}

/// The acting user's id and name, and the operations, of the newest change.
fn last_change(connection: &Connection) -> (String, String, Vec<Operation>) {
    let (id, name, payload): (String, String, Vec<u8>) = connection
        .query_row(
            "SELECT userId, userName, payload FROM \"Change\" ORDER BY id DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("read the newest change");
    let operations = Change::parse(&payload)
        .expect("parse the change")
        .operations()
        .expect("read the change body");
    (id, name, operations)
}

#[test]
fn every_successful_write_logs_one_change_by_the_acting_user_and_a_failed_one_logs_none() {
    let (directory, connection) = migrated_database();

    let owner = repo::create(&connection, new_user("owner", "owner password"), None)
        .expect("create the first user");
    assert_eq!(change_count(&connection), 1);
    let (user_id, user_name, operations) = last_change(&connection);
    assert_eq!((user_id, user_name), (owner.id.clone(), "owner".to_owned()));
    assert!(matches!(
        operations.as_slice(),
        [Operation::Create { record_type, id, .. }] if record_type == "User" && *id == owner.id
    ));

    let mut clerk = new_user("clerk", "clerk password");
    clerk.role = Some("assistant".to_owned());
    let clerk = repo::create(&connection, clerk, Some(&owner.id)).expect("create a second user");
    assert_eq!(change_count(&connection), 2);
    assert_eq!(last_change(&connection).0, owner.id);

    repo::update(
        &connection,
        &clerk.id,
        UserUpdate {
            firstname: Some("Changed".to_owned()),
            ..UserUpdate::default()
        },
        &owner.id,
    )
    .expect("update");
    assert_eq!(change_count(&connection), 3);
    repo::delete(&connection, &clerk.id, &owner.id).expect("delete");
    assert_eq!(change_count(&connection), 4);
    assert!(matches!(
        last_change(&connection).2.as_slice(),
        [Operation::Delete(_)]
    ));

    let failures = [
        repo::create(&connection, new_user("nobody", "password"), None).map(drop),
        repo::create(&connection, new_user("nobody", "password"), Some("missing")).map(drop),
        repo::create(&connection, new_user("owner", "password"), Some(&owner.id)).map(drop),
        repo::update(&connection, &owner.id, UserUpdate::default(), "missing").map(drop),
        repo::update(&connection, "missing", UserUpdate::default(), &owner.id).map(drop),
        repo::delete(&connection, &owner.id, "missing").map(drop),
        repo::delete(&connection, &owner.id, &owner.id).map(drop),
    ];
    let codes = failures.map(|result| result.expect_err("the write is refused").code);
    assert_eq!(
        codes,
        [
            ErrorCode::NotFound,
            ErrorCode::NotFound,
            ErrorCode::UsernameTaken,
            ErrorCode::NotFound,
            ErrorCode::NotFound,
            ErrorCode::NotFound,
            ErrorCode::LastAdminDelete,
        ]
    );
    assert_eq!(change_count(&connection), 4);
    assert_eq!(repo::count(&connection).expect("count"), 1);

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}
