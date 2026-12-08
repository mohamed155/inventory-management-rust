#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::path::Path;

#[test]
fn common_helpers_work_with_the_latest_fixture() {
    let first_temp = common::temp_dir().expect("first temporary directory");
    let second_temp = common::temp_dir().expect("second temporary directory");
    assert_ne!(first_temp, second_temp);

    let fixture = common::copy_fixture("electron-latest.db").expect("fixture copy");
    let initial_digest = common::sha256(&fixture).expect("fixture digest");
    assert_eq!(initial_digest.len(), 64);

    let dump = common::dump(&fixture).expect("database dump");
    assert!(dump.contains("CREATE TABLE"));
    assert!(dump.contains("TABLE User"));

    let counts = common::table_counts(&fixture).expect("table counts");
    assert!(counts.get("User").is_some_and(|count| *count >= 3));
    assert_eq!(
        common::sha256(&fixture).expect("digest after reads"),
        initial_digest
    );

    let credentials = common::credentials().expect("credentials fixture");
    assert_eq!(credentials.len(), 3);
    assert!(credentials.iter().any(|user| !user.password.is_empty()));

    let _ = std::fs::remove_dir_all(first_temp);
    let _ = std::fs::remove_dir_all(second_temp);
    if let Some(parent) = fixture.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[test]
fn dump_and_counts_do_not_create_missing_database_files() {
    let directory = common::temp_dir().expect("temporary directory");
    let missing = directory.join("missing.db");

    assert!(common::dump(Path::new(&missing)).is_err());
    assert!(!missing.exists());
    assert!(common::table_counts(Path::new(&missing)).is_err());
    assert!(!missing.exists());

    let _ = std::fs::remove_dir_all(directory);
}
