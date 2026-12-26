#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::time::{Duration, Instant};

use bcrypt::verify as bcryptjs_compatible_verify;
use common::sync::{
    assert_converged, assert_invariants, converge, envelope, now_ms, Replica, Shop,
};
use inventory_management::error::ErrorCode;
use inventory_management::startup::migrate;
use inventory_management::sync::format::{Change, Operation};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::sync::transaction::LoggedTransaction;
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
    let operations = Change::from_stored(&payload)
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

// ---- the safer access while a conflict is open (spec 011, T055, FR-048) -----------------------------

/// A user with a real password hash, who can sign in with `secret`.
fn member(replica: &Replica, by: &str, username: &str, role: &str) -> String {
    let mut user = new_user(username, "secret");
    user.role = Some(role.to_owned());
    repo::create(replica, user, Some(by))
        .expect("create a user")
        .id
}

fn change_password(replica: &Replica, by: &str, id: &str, password: &str) {
    let changes = UserUpdate {
        password: Some(password.to_owned()),
        ..UserUpdate::default()
    };
    repo::update(replica, id, changes, by).expect("set a password");
}

/// `Ok(None)` for a wrong username or password, `Err` when the right one is refused.
fn try_sign_in(
    replica: &Replica,
    username: &str,
    password: &str,
) -> Result<Option<String>, ErrorCode> {
    repo::sign_in(replica, username, password)
        .map(|user| user.map(|user| user.id))
        .map_err(|error| error.code)
}

fn blocks(replica: &Replica) -> Vec<(String, String)> {
    replica
        .prepare("SELECT userId, reason FROM SignInBlock ORDER BY userId")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Later changes get a later clock.
fn tick() {
    std::thread::sleep(Duration::from_millis(3));
}

/// Two databases that hold the same shop and its admin `owner`, who cannot sign in.
fn two_devices() -> (Replica, Replica, Shop) {
    let (a, b) = (Replica::new_install(), Replica::new_install());
    let shop = Shop::open(&a, "owner");
    b.pull(&a);
    tick();
    (a, b, shop)
}

fn blocked(id: &str, reason: &str) -> Vec<(String, String)> {
    vec![(id.to_owned(), reason.to_owned())]
}

#[test]
fn a_user_whose_delete_is_held_cannot_sign_in() {
    let (a, b, shop) = two_devices();
    let user = member(&a, &shop.user, "sara", "assistant");
    b.pull(&a);
    tick();
    repo::delete(&a, &user, &shop.user).expect("delete");
    tick();
    b.sell(
        &Shop {
            user: user.clone(),
            ..shop.clone()
        },
        1,
    );

    converge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(blocks(replica), blocked(&user, "delete_held"));
        assert_eq!(
            try_sign_in(replica, "sara", "secret"),
            Err(ErrorCode::SignInBlocked)
        );
        // A wrong password says nothing about the block.
        assert_eq!(try_sign_in(replica, "sara", "wrong"), Ok(None));
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn two_new_passwords_block_the_user() {
    let (a, b, shop) = two_devices();
    let user = member(&a, &shop.user, "sara", "assistant");
    b.pull(&a);
    tick();
    change_password(&a, &shop.user, &user, "first");
    tick();
    change_password(&b, &shop.user, &user, "second");

    converge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(blocks(replica), blocked(&user, "password_conflict"));
        assert_eq!(
            try_sign_in(replica, "sara", "first"),
            Err(ErrorCode::SignInBlocked)
        );
        assert_eq!(try_sign_in(replica, "sara", "second"), Ok(None));
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn of_two_blocked_admins_the_one_created_first_is_kept() {
    let (a, b, shop) = two_devices();
    let first = member(&a, &shop.user, "first", "admin");
    tick();
    let second = member(&a, &shop.user, "second", "admin");
    // The shop's own user cannot sign in, and must not count as an admin who can.
    a.edit_at(now_ms(), &first, "User", &shop.user, "role", "assistant");
    b.pull(&a);
    tick();
    for (replica, password) in [(&a, "one"), (&b, "two")] {
        change_password(replica, &first, &second, password);
        change_password(replica, &first, &first, password);
        tick();
    }

    converge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(blocks(replica), blocked(&second, "password_conflict"));
        assert_eq!(
            try_sign_in(replica, "first", "one"),
            Ok(Some(first.clone()))
        );
        assert_eq!(
            try_sign_in(replica, "second", "one"),
            Err(ErrorCode::SignInBlocked)
        );
    }
    assert_converged(&[&a, &b]);
}

/// `line`, with its write of `role` changed to `role`. The app cannot write two different roles for one
/// user from the same start, since there are only two.
fn with_role(line: &[u8], role: &str) -> Vec<u8> {
    let mut change = envelope(line);
    change["body"]["ops"][0]["fields"]["role"]["value"] = role.into();
    change.to_string().into_bytes()
}

#[test]
fn a_held_demotion_takes_effect() {
    let (a, b, shop) = two_devices();
    let user = member(&a, &shop.user, "sara", "admin");
    b.pull(&a);
    let base = a.lines();
    tick();
    b.edit_at(now_ms(), &shop.user, "User", &user, "role", "assistant");
    let kept = with_role(&b.own_lines().pop().unwrap(), "admin");
    tick();
    a.edit_at(now_ms(), &shop.user, "User", &user, "role", "assistant");
    let demoted = a.own_lines().pop().unwrap();

    let other = Replica::new_install();
    other.receive_lines(&a, &base);
    let report = other.receive_lines(&a, &[kept, demoted]);

    assert_eq!((report.applied, report.rejected), (2, 0));
    assert_eq!(other.value::<String>("User", &user, "role"), "assistant");
    let types: Vec<String> = other
        .prepare("SELECT type FROM Conflict WHERE scopeId = ?1")
        .unwrap()
        .query_map([&user], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(types, ["field"]);
    // The user may still sign in, as an assistant.
    let signed_in = repo::sign_in(&other, "sara", "secret").unwrap().unwrap();
    assert_eq!(signed_in.role, "assistant");
    assert_invariants(&other);
}

#[test]
fn a_user_whose_username_is_held_cannot_sign_in() {
    let (a, b, shop) = two_devices();
    let first = member(&a, &shop.user, "sara", "assistant");
    tick();
    let second = member(&b, &shop.user, "sara", "assistant");

    converge(&[&a, &b]);

    let held_name = format!("sara#{}", &second[..8]);
    for replica in [&a, &b] {
        assert_eq!(blocks(replica), blocked(&second, "username_held"));
        assert_eq!(
            try_sign_in(replica, "sara", "secret"),
            Ok(Some(first.clone()))
        );
        assert_eq!(
            try_sign_in(replica, &held_name, "secret"),
            Err(ErrorCode::SignInBlocked)
        );
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn an_admin_takes_the_username_when_no_other_admin_could_sign_in() {
    let (a, b, shop) = two_devices();
    let clerk = member(&a, &shop.user, "sam", "assistant");
    tick();
    let admin = member(&b, &shop.user, "sam", "admin");
    b.edit_at(now_ms(), &admin, "User", &shop.user, "role", "assistant");

    converge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(blocks(replica), blocked(&clerk, "username_held"));
        assert_eq!(
            try_sign_in(replica, "sam", "secret"),
            Ok(Some(admin.clone()))
        );
        assert_eq!(
            replica.value::<String>("User", &clerk, "username"),
            format!("sam#{}", &clerk[..8])
        );
    }
    assert_converged(&[&a, &b]);
}

/// Two admins, `first` and `boss`, of whom `first` got two different passwords and is blocked.
fn one_admin_blocked() -> (Replica, Replica, String, String) {
    let (a, b, shop) = two_devices();
    let first = member(&a, &shop.user, "first", "admin");
    tick();
    let boss = member(&a, &shop.user, "boss", "admin");
    a.edit_at(now_ms(), &boss, "User", &shop.user, "role", "assistant");
    b.pull(&a);
    tick();
    change_password(&a, &boss, &first, "one");
    tick();
    change_password(&b, &boss, &first, "two");
    converge(&[&a, &b]);
    assert_eq!(blocks(&a), blocked(&first, "password_conflict"));
    (a, b, first, boss)
}

#[test]
fn deleting_the_only_working_admin_lifts_a_block_at_once() {
    let (a, _b, first, boss) = one_admin_blocked();

    repo::delete(&a, &boss, &first).expect("delete");

    assert_eq!(try_sign_in(&a, "first", "one"), Ok(Some(first)));
    assert_invariants(&a);
}

#[test]
fn demoting_the_only_working_admin_lifts_a_block_at_once() {
    let (a, _b, first, boss) = one_admin_blocked();

    a.edit_at(now_ms(), &first, "User", &boss, "role", "assistant");

    assert_eq!(try_sign_in(&a, "first", "one"), Ok(Some(first)));
    assert_invariants(&a);
}

#[test]
fn a_new_working_admin_restores_the_block_of_the_kept_one() {
    let (a, _b, first, boss) = one_admin_blocked();
    repo::delete(&a, &boss, &first).expect("delete");

    member(&a, &first, "next", "admin");

    assert_eq!(blocks(&a), blocked(&first, "password_conflict"));
    assert_invariants(&a);
}

/// Two admins, `first` and `boss`; each device takes admin rights from one, so the later write is held.
fn last_admin_held(delete: bool) -> (Replica, String, String) {
    let (a, b, shop) = two_devices();
    let first = member(&a, &shop.user, "first", "admin");
    tick();
    let boss = member(&a, &shop.user, "boss", "admin");
    a.edit_at(now_ms(), &boss, "User", &shop.user, "role", "assistant");
    b.pull(&a);
    tick();
    for (replica, user, by) in [(&a, &first, &boss), (&b, &boss, &first)] {
        if delete {
            repo::delete(replica, user, by).expect("delete");
        } else {
            replica.edit_at(now_ms(), by, "User", user, "role", "assistant");
        }
        tick();
    }
    converge(&[&a, &b]);
    // The only admin left keeps its access.
    assert_eq!(blocks(&a), []);
    assert_eq!(a.value::<String>("User", &boss, "role"), "admin");
    (a, first, boss)
}

#[test]
fn a_demotion_the_last_admin_rule_held_takes_effect_once_another_admin_can_sign_in() {
    let (a, _, boss) = last_admin_held(false);

    member(&a, &boss, "next", "admin");

    assert_eq!(a.value::<String>("User", &boss, "role"), "assistant");
    assert_invariants(&a);
}

#[test]
fn a_delete_the_last_admin_rule_held_blocks_once_another_admin_can_sign_in() {
    let (a, _, boss) = last_admin_held(true);

    member(&a, &boss, "next", "admin");

    assert_eq!(blocks(&a), blocked(&boss, "delete_held"));
    assert_eq!(
        try_sign_in(&a, "boss", "secret"),
        Err(ErrorCode::SignInBlocked)
    );
    assert_invariants(&a);
}

// ---- sign-in with a held username (spec 012, T086, FR-060, FR-061) ---------------------------------

/// Two users who both chose `sara`, each on one device, with these passwords. The first keeps it.
fn two_saras(first: &str, second: &str) -> (Replica, Replica, Shop, String, String) {
    let (a, b, shop) = two_devices();
    let keeper = member(&a, &shop.user, "sara", "assistant");
    change_password(&a, &shop.user, &keeper, first);
    tick();
    let held = member(&b, &shop.user, "sara", "assistant");
    change_password(&b, &shop.user, &held, second);
    converge(&[&a, &b]);
    (a, b, shop, keeper, held)
}

fn claims(replica: &Replica) -> Vec<(String, Option<String>)> {
    replica
        .prepare("SELECT userId, claimed FROM SignInBlock ORDER BY userId")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn read(replica: &Replica, id: &str) -> repo::SafeUser {
    repo::get_by_id(replica, id)
        .expect("read")
        .expect("the user")
}

fn try_unlock(replica: &Replica, id: &str, password: &str) -> Result<Option<String>, ErrorCode> {
    repo::unlock_session(replica, id, password)
        .map(|user| user.map(|user| user.id))
        .map_err(|error| error.code)
}

#[test]
fn a_held_username_is_named_only_after_the_users_own_password() {
    let (a, b, _shop, keeper, held) = two_saras("keeper pass", "held pass");

    for replica in [&a, &b] {
        assert_eq!(claims(replica), [(held.clone(), Some("sara".to_owned()))]);
        assert_eq!(
            try_sign_in(replica, "sara", "held pass"),
            Err(ErrorCode::UsernameHeld)
        );
        assert_eq!(try_sign_in(replica, "sara", "wrong"), Ok(None));
        assert_eq!(
            try_sign_in(replica, "sara", "keeper pass"),
            Ok(Some(keeper.clone()))
        );
        assert_eq!(read(replica, &keeper).held_username, None);
    }
    assert_converged(&[&a, &b]);

    rebuild_all(&a).expect("rebuild");
    assert_eq!(claims(&a), [(held, Some("sara".to_owned()))]);
}

#[test]
fn with_the_same_password_the_chosen_name_signs_in_the_user_who_keeps_it() {
    let (a, b, _shop, keeper, _held) = two_saras("same pass", "same pass");

    for replica in [&a, &b] {
        assert_eq!(
            try_sign_in(replica, "sara", "same pass"),
            Ok(Some(keeper.clone()))
        );
    }
}

#[test]
fn every_user_who_claims_the_name_is_told() {
    let (a, b, shop) = two_devices();
    let c = Replica::new_install();
    c.pull(&a);
    tick();
    let users: Vec<String> = [(&a, "first pass"), (&b, "second pass"), (&c, "third pass")]
        .into_iter()
        .map(|(replica, password)| {
            let id = member(replica, &shop.user, "sara", "assistant");
            change_password(replica, &shop.user, &id, password);
            tick();
            id
        })
        .collect();

    converge(&[&a, &b, &c]);

    let mut held = vec![users[1].clone(), users[2].clone()];
    held.sort();
    let held: Vec<_> = held
        .into_iter()
        .map(|id| (id, Some("sara".to_owned())))
        .collect();
    for replica in [&a, &b, &c] {
        assert_eq!(claims(replica), held);
        for password in ["second pass", "third pass"] {
            assert_eq!(
                try_sign_in(replica, "sara", password),
                Err(ErrorCode::UsernameHeld)
            );
        }
        assert_eq!(
            try_sign_in(replica, "sara", "first pass"),
            Ok(Some(users[0].clone()))
        );
        assert_eq!(try_sign_in(replica, "sara", "wrong"), Ok(None));
    }
    assert_converged(&[&a, &b, &c]);
}

#[test]
fn a_signed_in_user_whose_username_is_held_stays_and_can_unlock() {
    let (a, b, _shop, _keeper, held) = two_saras("keeper pass", "held pass");

    for replica in [&a, &b] {
        let user = read(replica, &held);
        assert!(!user.sign_in_blocked);
        assert_eq!(user.held_username.as_deref(), Some("sara"));
        assert!(repo::get_all(replica)
            .expect("list")
            .iter()
            .any(|listed| listed.id == held
                && !listed.sign_in_blocked
                && listed.held_username.as_deref() == Some("sara")));
        assert_eq!(
            try_unlock(replica, &held, "held pass"),
            Ok(Some(held.clone()))
        );
        assert_eq!(try_unlock(replica, &held, "keeper pass"), Ok(None));
        assert_eq!(try_unlock(replica, "nobody", "held pass"), Ok(None));
    }
}

#[test]
fn a_new_username_ends_the_hold() {
    let (a, b, shop, _keeper, held) = two_saras("keeper pass", "held pass");
    let rename = UserUpdate {
        username: Some("sara b".to_owned()),
        ..UserUpdate::default()
    };
    tick();

    repo::update(&a, &held, rename, &shop.user).expect("rename");
    converge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(claims(replica), []);
        assert_eq!(
            try_sign_in(replica, "sara b", "held pass"),
            Ok(Some(held.clone()))
        );
        assert_eq!(try_sign_in(replica, "sara", "held pass"), Ok(None));
        assert_eq!(read(replica, &held).held_username, None);
    }
}

#[test]
fn a_session_ends_for_a_password_conflict_even_with_a_held_username() {
    let (a, b, shop, _keeper, held) = two_saras("keeper pass", "held pass");
    tick();
    change_password(&a, &shop.user, &held, "one");
    tick();
    change_password(&b, &shop.user, &held, "two");

    converge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(blocks(replica), blocked(&held, "password_conflict"));
        assert_eq!(claims(replica), [(held.clone(), None)]);
        let user = read(replica, &held);
        assert!(user.sign_in_blocked);
        assert_eq!(user.held_username, None);
        assert_eq!(try_sign_in(replica, "sara", "one"), Ok(None));
        assert_eq!(
            try_unlock(replica, &held, "one"),
            Err(ErrorCode::SignInBlocked)
        );
        assert_eq!(try_unlock(replica, &held, "wrong"), Ok(None));
    }
}

#[test]
fn a_session_ends_for_a_held_delete() {
    let (a, b, shop) = two_devices();
    let user = member(&a, &shop.user, "sara", "assistant");
    b.pull(&a);
    tick();
    repo::delete(&a, &user, &shop.user).expect("delete");
    tick();
    b.sell(
        &Shop {
            user: user.clone(),
            ..shop.clone()
        },
        1,
    );

    converge(&[&a, &b]);

    for replica in [&a, &b] {
        assert!(read(replica, &user).sign_in_blocked);
        assert_eq!(
            try_unlock(replica, &user, "secret"),
            Err(ErrorCode::SignInBlocked)
        );
    }
}

/// A delete that applies is held on a device whose left out row still names the user (spec 011), and
/// that hold replaces the held username: the user stays signed out (spec 012, FR-061).
#[test]
fn a_user_with_a_held_username_whom_a_left_out_row_keeps_cannot_sign_in() {
    let (a, b, shop, _keeper, held) = two_saras("keeper pass", "held pass");
    // A sale that no change holds, as an upgrade leaves it: only this database knows it.
    a.execute_batch("UPDATE SyncState SET mode = 'apply' WHERE id = 1")
        .unwrap();
    a.execute(
        "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt)
         SELECT 'left-out', ?1, id, inventoryId, 0, 0, createdAt, createdAt, createdAt, createdAt
         FROM Customer WHERE id = ?2",
        [&held, &shop.customer],
    )
    .unwrap();
    a.execute_batch("UPDATE SyncState SET mode = 'none' WHERE id = 1")
        .unwrap();
    tick();
    repo::delete(&b, &held, &shop.user).expect("delete");

    a.pull(&b);

    assert_eq!(blocks(&a), blocked(&held, "delete_held"));
    assert_eq!(claims(&a), [(held.clone(), None)]);
    assert!(read(&a, &held).sign_in_blocked);
    assert_eq!(
        try_unlock(&a, &held, "held pass"),
        Err(ErrorCode::SignInBlocked)
    );
}

#[test]
fn a_held_delete_counts_before_a_held_username() {
    let (a, b, shop, _keeper, held) = two_saras("keeper pass", "held pass");
    tick();
    repo::delete(&a, &held, &shop.user).expect("delete");
    tick();
    b.sell(&shop.as_user(&held), 1);

    converge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(blocks(replica), blocked(&held, "delete_held"));
        assert_eq!(claims(replica), [(held.clone(), None)]);
        assert_eq!(
            try_unlock(replica, &held, "held pass"),
            Err(ErrorCode::SignInBlocked)
        );
    }
    assert_converged(&[&a, &b]);
}

// ---- only the roles the app has (spec 011, T086) ---------------------------------------------------

#[test]
fn a_role_other_than_admin_or_assistant_is_refused_and_nothing_is_saved() {
    let (directory, connection) = migrated_database();
    let mut first = new_user("first", "admin password");
    first.role = Some("user".to_owned());
    assert_eq!(
        repo::create(&connection, first, None)
            .expect_err("an unknown role is refused for the first user")
            .code,
        ErrorCode::InvalidRole
    );

    let admin =
        repo::create(&connection, new_user("owner", "admin password"), None).expect("create admin");
    let changes_before = change_count(&connection);

    let mut other = new_user("clerk", "clerk password");
    other.role = Some("Admin".to_owned());
    assert_eq!(
        repo::create(&connection, other, Some(&admin.id))
            .expect_err("an unknown role is refused")
            .code,
        ErrorCode::InvalidRole
    );
    // Said even for the last admin: the role is wrong before anyone is demoted.
    let update = UserUpdate {
        role: Some("user".to_owned()),
        ..UserUpdate::default()
    };
    assert_eq!(
        repo::update(&connection, &admin.id, update, &admin.id)
            .expect_err("an unknown role is refused on update")
            .code,
        ErrorCode::InvalidRole
    );

    assert_eq!(repo::count(&connection).expect("count"), 1);
    assert_eq!(change_count(&connection), changes_before);
    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn a_role_that_old_data_holds_is_kept_when_the_user_is_saved_again() {
    let (directory, connection) = migrated_database();
    // Old data comes first: only an upgrade's leading changes may hold another role.
    let seed = LoggedTransaction::begin_before_upgrade(&connection).expect("begin");
    seed.execute(
        "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
         VALUES ('old', 'Old', 'Clerk', 'old', 'x', 'user', '2024-01-01T00:00:00.000+00:00', '2024-01-01T00:00:00.000+00:00'),
                ('boss', 'Old', 'Owner', 'boss', 'x', 'admin', '2024-01-01T00:00:00.000+00:00', '2024-01-01T00:00:00.000+00:00')",
        [],
    )
    .expect("old users");
    seed.commit().expect("commit");

    let update = UserUpdate {
        firstname: Some("Renamed".to_owned()),
        role: Some("user".to_owned()),
        ..UserUpdate::default()
    };
    let saved = repo::update(&connection, "old", update, "boss").expect("saved again");
    assert_eq!(
        (saved.firstname.as_str(), saved.role.as_str()),
        ("Renamed", "user")
    );
    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary database");
}

#[test]
fn a_read_user_says_whether_sign_in_is_blocked() {
    let (a, b, shop) = two_devices();
    let user = member(&a, &shop.user, "sara", "assistant");
    b.pull(&a);
    tick();
    let read = |replica: &Replica| {
        repo::get_by_id(replica, &user)
            .expect("read")
            .expect("the user")
            .sign_in_blocked
    };
    assert!(!read(&a));

    change_password(&a, &shop.user, &user, "new on a");
    tick();
    change_password(&b, &shop.user, &user, "new on b");
    a.pull(&b);

    assert!(read(&a));
    assert!(repo::get_all(&a)
        .expect("list")
        .iter()
        .any(|listed| listed.id == user && listed.sign_in_blocked));
}

/// The user form relies on this to warn about a password it never reads (spec 011, T096).
#[test]
fn a_received_password_change_moves_the_users_updated_date() {
    let (a, b, shop) = two_devices();
    let user = member(&a, &shop.user, "sara", "assistant");
    b.pull(&a);
    tick();
    let updated_at = |replica: &Replica| {
        repo::get_by_id(replica, &user)
            .expect("read")
            .expect("the user")
            .updated_at
    };
    let before = updated_at(&b);

    change_password(&a, &shop.user, &user, "new password");
    b.pull(&a);

    assert_ne!(updated_at(&b), before);
    assert_eq!(updated_at(&b), updated_at(&a));
}
