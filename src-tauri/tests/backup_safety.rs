#![allow(clippy::expect_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use inventory_management::backup::{export, safety};
use inventory_management::db::Db;
use rusqlite::Connection;

/// A live database in its own directory, where its safety copy is published.
fn live_database() -> (PathBuf, Db) {
    let path = common::copy_fixture("electron-latest.db").expect("copy fixture");
    let dir = path.parent().expect("fixture parent").to_path_buf();
    let db = Db::open_existing(&path).expect("open fixture");
    (dir, db)
}

fn safety_file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read directory")
        .map(|entry| entry.expect("directory entry").file_name())
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.starts_with("safety-copy"))
        .collect();
    names.sort();
    names
}

fn publish(db: &Db, dir: &Path) -> safety::SafetyCopyInfo {
    let connection = db.0.lock().expect("lock live");
    safety::create_safety_copy(&connection, dir, "test-version").expect("publish")
}

/// Whether the file has the metadata table, read straight from SQLite.
fn has_metadata_table(path: &Path) -> bool {
    let connection = Connection::open(path).expect("open copy file");
    connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '_safety_copy_info')",
            [],
            |row| row.get(0),
        )
        .expect("check metadata table")
}

/// Drops the metadata table, turning a copy into the layout that predates it.
fn make_legacy_copy(path: &Path) {
    let connection = Connection::open(path).expect("open copy file");
    connection
        .execute_batch("DROP TABLE _safety_copy_info; VACUUM;")
        .expect("drop metadata table");
}

fn counts_in_file(path: &Path) -> std::collections::BTreeMap<String, i64> {
    let connection = Connection::open(path).expect("open copy file");
    export::counts(&connection).expect("count copy file")
}

#[test]
fn a_publication_leaves_exactly_one_file_and_no_parts() {
    let (dir, db) = live_database();
    publish(&db, &dir);
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

#[test]
fn the_metadata_round_trips_through_the_copy_file() {
    let (dir, db) = live_database();
    let info = publish(&db, &dir);

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read copy"),
        Some(info)
    );
    let path = safety::safety_copy_database_path(&dir).expect("copy path");
    assert_eq!(path, dir.join("safety-copy.db"));
    assert!(has_metadata_table(&path));
}

#[test]
fn the_metadata_table_is_not_counted_as_data() {
    let (dir, db) = live_database();
    let info = publish(&db, &dir);

    let path = safety::safety_copy_database_path(&dir).expect("copy path");
    let counts = counts_in_file(&path);
    assert_eq!(counts, info.counts);
    assert!(!counts.contains_key("_safety_copy_info"));
}

#[test]
fn a_new_publication_replaces_the_previous_copy() {
    let (dir, db) = live_database();
    let first = publish(&db, &dir);
    {
        let connection = db.0.lock().expect("lock live");
        connection
            .execute(
                "INSERT INTO Inventory (id, name, updatedAt) VALUES ('extra', 'Extra', '2026-01-01T00:00:00.000Z')",
                [],
            )
            .expect("add inventory row");
    }
    let second = publish(&db, &dir);

    assert_ne!(first.counts, second.counts);
    assert_eq!(
        safety::get_safety_copy(&dir).expect("read copy"),
        Some(second)
    );
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

#[test]
fn deleting_the_copy_removes_every_file_it_left_behind() {
    let (dir, db) = live_database();
    publish(&db, &dir);
    // The committed layout's metadata file, which a deletion must also clear.
    fs::write(dir.join("safety-copy.json"), b"{}").expect("write legacy metadata");

    safety::delete_safety_copy(&dir).expect("delete copy");

    assert!(safety::get_safety_copy(&dir)
        .expect("read after delete")
        .is_none());
    assert!(
        safety_file_names(&dir).is_empty(),
        "{:?}",
        safety_file_names(&dir)
    );
    safety::delete_safety_copy(&dir).expect("deleting twice is harmless");
}

#[test]
fn a_copy_without_metadata_is_not_advertised_or_restorable() {
    let (dir, db) = live_database();
    publish(&db, &dir);
    let path = safety::safety_copy_database_path(&dir).expect("copy path");
    make_legacy_copy(&path);

    assert!(safety::get_safety_copy(&dir).expect("read").is_none());
    assert!(safety::safety_copy_database_path(&dir).is_err());
    assert!(safety::copy_current_database(&dir, &dir.join("copy.db")).is_err());
}

#[test]
fn a_legacy_pair_is_read_and_migrated_on_first_access() {
    let (dir, db) = live_database();
    let info = publish(&db, &dir);
    let path = safety::safety_copy_database_path(&dir).expect("copy path");
    // The layout that predates the metadata table: the data file beside a JSON metadata file.
    make_legacy_copy(&path);
    fs::write(
        dir.join("safety-copy.json"),
        serde_json::to_vec(&info).expect("serialize metadata"),
    )
    .expect("write legacy metadata");

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read legacy"),
        Some(info)
    );
    assert_eq!(
        safety::safety_copy_database_path(&dir).expect("legacy path"),
        path
    );

    let replacement = publish(&db, &dir);
    assert_eq!(
        safety::get_safety_copy(&dir).expect("read replacement"),
        Some(replacement)
    );
    assert!(!dir.join("safety-copy.json").exists());
    assert!(has_metadata_table(&path));
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

#[test]
fn a_corrupt_legacy_metadata_file_is_an_error_while_its_copy_exists() {
    let (dir, db) = live_database();
    publish(&db, &dir);
    let path = safety::safety_copy_database_path(&dir).expect("copy path");
    make_legacy_copy(&path);
    fs::write(dir.join("safety-copy.json"), b"{ not json").expect("write corrupt metadata");

    assert!(safety::get_safety_copy(&dir).is_err());
}

#[test]
fn an_unreadable_legacy_metadata_file_does_not_block_a_new_copy() {
    let (dir, db) = live_database();
    fs::write(dir.join("safety-copy.json"), b"{ not json").expect("write corrupt metadata");

    let info = publish(&db, &dir);

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read new copy"),
        Some(info)
    );
    assert!(!dir.join("safety-copy.json").exists());
}

/// A real failure before the commit: the part file cannot be created, so the publication fails and the
/// previous copy is still the one that is served.
#[test]
fn a_failed_publication_keeps_the_previous_copy_usable() {
    let (dir, db) = live_database();
    let first = publish(&db, &dir);
    let blocker = dir.join("safety-copy.db.part");
    fs::create_dir(&blocker).expect("block the part file");

    {
        let connection = db.0.lock().expect("lock live");
        safety::create_safety_copy(&connection, &dir, "test-version")
            .expect_err("the part file cannot be written");
    }

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read after failure"),
        Some(first.clone())
    );
    let path = safety::safety_copy_database_path(&dir).expect("copy path");
    assert_eq!(counts_in_file(&path), first.counts);

    fs::remove_dir(&blocker).expect("unblock");
    let second = publish(&db, &dir);
    assert_eq!(
        safety::get_safety_copy(&dir).expect("read after retry"),
        Some(second)
    );
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

/// Stops at each publication step, as a crash would, and checks the copy that is left behind.
#[cfg(feature = "fault-injection")]
mod interrupted_publication {
    use std::fs;
    use std::sync::Arc;
    use std::time::Duration;

    use inventory_management::backup::auth::AdminCredentials;
    use inventory_management::backup::safety;
    use inventory_management::db::Db;
    use inventory_management::startup::remove_leftover_parts;
    use rusqlite::Connection;

    use super::{counts_in_file, live_database, publish, safety_file_names};

    fn admin() -> AdminCredentials {
        AdminCredentials {
            username: "mona.admin".to_owned(),
            password: "Admin-001!".to_owned(),
        }
    }

    fn inventory_rows(connection: &Connection) -> i64 {
        connection
            .query_row("SELECT count(*) FROM Inventory", [], |row| row.get(0))
            .expect("count inventory")
    }

    /// Changes one row count, so two copies can be told apart by their metadata.
    fn add_inventory(db: &Db) {
        let connection = db.0.lock().expect("lock live");
        connection
            .execute(
                "INSERT INTO Inventory (id, name, updatedAt) VALUES ('extra', 'Extra', '2026-01-01T00:00:00.000Z')",
                [],
            )
            .expect("add inventory row");
    }

    #[test]
    fn a_stop_at_each_publication_step_leaves_one_complete_copy() {
        for step in 1..=3u8 {
            let (dir, db) = live_database();
            let first = publish(&db, &dir);
            add_inventory(&db);
            {
                let connection = db.0.lock().expect("lock live");
                safety::create_safety_copy_stopped_after(&connection, &dir, "test-version", step)
                    .expect_err("the publication stops");
            }
            // Start-up removes the unfinished part, as it does after a real stop.
            remove_leftover_parts(&dir).expect("remove parts");

            // Step 3 is the rename, the commit point, so the new copy is the latest. Steps 1 and 2 leave the
            // previous copy in place.
            let expected = if step == 3 {
                first.counts["Inventory"] + 1
            } else {
                first.counts["Inventory"]
            };
            let info = safety::get_safety_copy(&dir)
                .expect("read safety copy")
                .expect("a usable copy is still advertised");
            let copy_path = safety::safety_copy_database_path(&dir).expect("copy file");
            assert_eq!(
                info.counts,
                counts_in_file(&copy_path),
                "step {step}: metadata and file come from different copies"
            );
            assert_eq!(info.counts["Inventory"], expected, "step {step}");
            assert_eq!(
                safety_file_names(&dir),
                vec!["safety-copy.db".to_owned()],
                "step {step}: unfinished files were left behind"
            );

            safety::restore_safety_copy(&db, &dir, &admin()).expect("the advertised copy restores");
            assert_eq!(
                inventory_rows(&db.0.lock().expect("lock restored")),
                info.counts["Inventory"],
                "step {step}: restored rows differ from the advertised copy"
            );
        }
    }

    #[test]
    fn a_successful_publication_after_interruptions_leaves_one_file() {
        let (dir, db) = live_database();
        {
            let connection = db.0.lock().expect("lock live");
            for step in 1..=3u8 {
                safety::create_safety_copy_stopped_after(&connection, &dir, "test-version", step)
                    .expect_err("the publication stops");
            }
        }
        remove_leftover_parts(&dir).expect("remove parts");
        let latest = publish(&db, &dir);

        assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(latest));
        assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
    }

    /// The copy and a publication share one lock. The publication must wait while a copy sits between
    /// reading the copy's metadata and copying the file, so the copy is the copy it checked.
    #[test]
    fn a_copy_taken_while_a_publication_waits_is_the_copy_it_checked() {
        let (dir, db) = live_database();
        let db = Arc::new(db);
        let first = publish(&db, &dir);
        add_inventory(&db);
        let scratch = dir.join("copy-check.db.part");
        let mut publisher = None;
        let copied = safety::copy_current_database_with_hook(&dir, &scratch, || {
            let (db, dir) = (db.clone(), dir.clone());
            publisher = Some(std::thread::spawn(move || {
                let connection = db.0.lock().expect("lock live");
                safety::create_safety_copy(&connection, &dir, "test-version").expect("publish");
            }));
            // Long enough for an unlocked publication to finish.
            std::thread::sleep(Duration::from_secs(1));
        });
        copied.expect("the copy succeeds");
        assert_eq!(counts_in_file(&scratch), first.counts);
        publisher
            .expect("the publication started")
            .join()
            .expect("publisher finished");
        fs::remove_file(&scratch).expect("remove scratch copy");
        assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
    }
}

/// The committed layout: the plain data file beside its metadata file.
fn write_committed_pair(dir: &Path, db: &Db) -> safety::SafetyCopyInfo {
    let info = publish(db, dir);
    let path = dir.join("safety-copy.db");
    make_legacy_copy(&path);
    fs::write(
        dir.join("safety-copy.json"),
        serde_json::to_vec(&info).expect("serialize metadata"),
    )
    .expect("write metadata file");
    info
}

/// Regression for T130: a slot file from an unreleased layout is not read, not served and not removed. The
/// generation it names is a complete copy with matching counts, so an older reader would serve it.
#[test]
fn a_slot_file_from_an_unreleased_layout_is_neither_read_nor_served() {
    let (dir, db) = live_database();
    let generation = "safety-copy-0000000000000001.db";
    let counts = {
        let connection = db.0.lock().expect("lock live");
        connection
            .execute(
                "VACUUM INTO ?1",
                [dir.join(generation).to_string_lossy().as_ref()],
            )
            .expect("write generation");
        export::counts(&connection).expect("count live data")
    };
    let payload = serde_json::json!({
        "createdAt": "2026-01-01T00:00:00.000Z",
        "appVersion": "t",
        "counts": counts,
        "generation": generation,
        "sequence": 1,
    })
    .to_string();
    let checksum = payload
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    fs::write(
        dir.join("safety-copy-slot-0.json"),
        format!("{checksum:016x}\n{payload}"),
    )
    .expect("write slot");

    assert!(safety::get_safety_copy(&dir).expect("read").is_none());
    assert!(safety::safety_copy_database_path(&dir).is_err());
    assert!(safety::copy_current_database(&dir, &dir.join("copy.db")).is_err());
    assert_eq!(
        safety_file_names(&dir),
        vec![
            "safety-copy-0000000000000001.db".to_owned(),
            "safety-copy-slot-0.json".to_owned(),
        ]
    );
}

/// A copy file with its metadata table, and an extra row from an earlier build, still reads and copies.
#[test]
fn a_single_copy_with_an_extra_supersedes_row_still_reads_and_copies() {
    let (dir, db) = live_database();
    let info = publish(&db, &dir);
    let path = dir.join("safety-copy.db");
    Connection::open(&path)
        .expect("open copy")
        .execute(
            "INSERT INTO _safety_copy_info (key, value) VALUES ('supersedes', '[]')",
            [],
        )
        .expect("add the extra row");

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read"),
        Some(info.clone())
    );
    let scratch = dir.join("copy-check.db.part");
    safety::copy_current_database(&dir, &scratch).expect("copy");
    assert_eq!(counts_in_file(&scratch), info.counts);
}

/// The committed pair is served until its migration succeeds. Here the part file is blocked, so the pair stays
/// where it is, and the next access after the block is removed migrates it.
#[test]
fn a_failed_migration_keeps_the_committed_pair_served() {
    let (dir, db) = live_database();
    let info = write_committed_pair(&dir, &db);
    let blocker = dir.join("safety-copy.db.part");
    fs::create_dir(&blocker).expect("block the migration");

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read"),
        Some(info.clone())
    );
    assert!(dir.join("safety-copy.json").is_file());
    let scratch = dir.join("copy-check.db.part");
    safety::copy_current_database(&dir, &scratch).expect("copy the pair");
    assert_eq!(counts_in_file(&scratch), info.counts);
    fs::remove_file(&scratch).expect("remove scratch copy");

    fs::remove_dir(&blocker).expect("unblock");
    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(info));
    assert!(has_metadata_table(&dir.join("safety-copy.db")));
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

/// The metadata file describes counts the data does not have, so the pair is served as its metadata says,
/// and it is not migrated, because the migration would not verify.
#[test]
fn a_committed_pair_whose_counts_disagree_is_not_migrated() {
    let (dir, db) = live_database();
    let mut info = write_committed_pair(&dir, &db);
    info.counts.insert("Inventory".to_owned(), 999);
    fs::write(
        dir.join("safety-copy.json"),
        serde_json::to_vec(&info).expect("serialize metadata"),
    )
    .expect("rewrite metadata");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(info));
    assert!(!has_metadata_table(&dir.join("safety-copy.db")));
    assert!(dir.join("safety-copy.json").is_file());
}

/// A metadata file beside a copy file that already has its metadata describes replaced data. It is removed.
#[test]
fn a_stale_metadata_file_beside_a_copy_file_is_removed_on_access() {
    let (dir, db) = live_database();
    let info = publish(&db, &dir);
    fs::write(
        dir.join("safety-copy.json"),
        serde_json::to_vec(&info).expect("serialize metadata"),
    )
    .expect("write stale metadata");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(info));
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

/// A removal that fails for a moment (for example while another program holds a file) is retried. The
/// directory is read-only for about 180 ms, so the first attempts fail.
#[cfg(all(unix, feature = "fault-injection"))]
#[test]
fn a_removal_that_fails_briefly_is_retried_until_it_succeeds() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let (dir, db) = live_database();
    let info = publish(&db, &dir);
    fs::write(
        dir.join("safety-copy.json"),
        serde_json::to_vec(&info).expect("serialize metadata"),
    )
    .expect("write stale metadata");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("lock directory");
    let unlock = {
        let dir = dir.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(180));
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("unlock directory");
        })
    };

    safety::get_safety_copy(&dir).expect("read");
    unlock.join().expect("unlock thread");

    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

/// Stops the deletion after each step, as a crash would. The copy must never be served afterwards, and no data
/// file may remain once the deletion has passed the copy file.
#[cfg(feature = "fault-injection")]
#[test]
fn a_delete_stopped_at_any_step_never_leaves_a_servable_copy() {
    for step in 1..=3u8 {
        let (dir, db) = live_database();
        let info = write_committed_pair(&dir, &db);
        assert!(safety::get_safety_copy(&dir).expect("read").is_some());
        let _ = info;

        let stopped = safety::delete_safety_copy_stopped_after(&dir, step);
        assert!(stopped.is_err(), "step {step}: the stop is reported");
        let left = safety_file_names(&dir);
        assert!(
            !left.contains(&"safety-copy.db".to_owned()),
            "step {step}: the data file must go first: {left:?}"
        );
        assert!(
            safety::get_safety_copy(&dir).expect("read").is_none(),
            "step {step}"
        );
        if step == 3 {
            assert!(left.is_empty(), "{left:?}");
        }
    }
}
