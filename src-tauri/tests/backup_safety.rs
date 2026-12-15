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
    // Files of the layouts that were replaced, which a deletion must also clear.
    fs::write(dir.join("safety-copy.json"), b"{}").expect("write legacy metadata");
    fs::write(dir.join("safety-copy-slot-0.json"), b"x").expect("write slot");
    fs::write(dir.join("safety-copy-0a1b.db"), b"x").expect("write generation");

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

/// The layouts that earlier builds wrote, rebuilt here so the compatibility tests can read and migrate them.
mod prior_layout {
    use std::fs;
    use std::path::Path;

    use inventory_management::backup::{export, safety::SafetyCopyInfo};
    use rusqlite::Connection;

    pub const GEN_1: &str = "safety-copy-0000000000000001.db";
    pub const GEN_2: &str = "safety-copy-0000000000000002.db";

    fn checksum(payload: &[u8]) -> u64 {
        payload
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
            })
    }

    /// Writes the connection's database as a generation file, and returns the metadata its record carries.
    pub fn write_generation(
        dir: &Path,
        name: &str,
        connection: &Connection,
        created_at: &str,
    ) -> SafetyCopyInfo {
        connection
            .execute(
                "VACUUM INTO ?1",
                [dir.join(name).to_string_lossy().as_ref()],
            )
            .expect("write generation");
        SafetyCopyInfo {
            created_at: created_at.to_owned(),
            app_version: "prior-version".to_owned(),
            counts: export::counts(connection).expect("count live data"),
        }
    }

    /// Writes a slot record: a 16-digit checksum, a newline, then the record as JSON.
    pub fn write_slot(
        dir: &Path,
        slot: usize,
        generation: &str,
        sequence: u64,
        info: &SafetyCopyInfo,
    ) {
        let mut record = serde_json::to_value(info).expect("serialize info");
        record["generation"] = generation.into();
        record["sequence"] = sequence.into();
        let payload = serde_json::to_vec(&record).expect("serialize record");
        let mut bytes = format!("{:016x}\n", checksum(&payload)).into_bytes();
        bytes.extend_from_slice(&payload);
        fs::write(dir.join(format!("safety-copy-slot-{slot}.json")), bytes).expect("write slot");
    }

    /// Writes the metadata file of the manifest layout: the metadata with the generation's name.
    pub fn write_manifest(dir: &Path, generation: &str, info: &SafetyCopyInfo) {
        let mut record = serde_json::to_value(info).expect("serialize info");
        record["generation"] = generation.into();
        fs::write(
            dir.join("safety-copy.json"),
            serde_json::to_vec(&record).expect("serialize manifest"),
        )
        .expect("write manifest");
    }
}

fn add_row(connection: &Connection, id: &str) {
    connection
        .execute(
            "INSERT INTO Inventory (id, name, updatedAt) VALUES (?1, 'Extra', '2026-01-01T00:00:00.000Z')",
            [id],
        )
        .expect("add inventory row");
}

/// Two generations of the live data, the older in slot 0 and the newer in slot 1. Returns both records.
fn two_prior_generations(dir: &Path, db: &Db) -> (safety::SafetyCopyInfo, safety::SafetyCopyInfo) {
    let connection = db.0.lock().expect("lock live");
    let older = prior_layout::write_generation(
        dir,
        prior_layout::GEN_1,
        &connection,
        "2026-01-01T00:00:00.000Z",
    );
    prior_layout::write_slot(dir, 0, prior_layout::GEN_1, 1, &older);
    add_row(&connection, "second");
    let newer = prior_layout::write_generation(
        dir,
        prior_layout::GEN_2,
        &connection,
        "2026-01-02T00:00:00.000Z",
    );
    prior_layout::write_slot(dir, 1, prior_layout::GEN_2, 2, &newer);
    (older, newer)
}

#[test]
fn the_newest_valid_generation_is_served_and_migrated() {
    let (dir, db) = live_database();
    let (_older, newer) = two_prior_generations(&dir, &db);

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read"),
        Some(newer.clone())
    );
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
    let path = dir.join("safety-copy.db");
    assert!(has_metadata_table(&path));
    assert_eq!(counts_in_file(&path), newer.counts);
}

#[test]
fn a_torn_newest_slot_falls_back_to_the_previous_generation() {
    let (dir, db) = live_database();
    let (older, _newer) = two_prior_generations(&dir, &db);
    let slot = dir.join("safety-copy-slot-1.json");
    let bytes = fs::read(&slot).expect("read slot");
    fs::write(&slot, &bytes[..bytes.len() / 2]).expect("tear slot");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(older));
}

#[test]
fn a_newest_generation_with_damaged_data_is_skipped() {
    let (dir, db) = live_database();
    let (older, _newer) = two_prior_generations(&dir, &db);
    fs::write(dir.join(prior_layout::GEN_2), b"not a database").expect("damage generation");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(older));
}

#[test]
fn a_newest_generation_whose_counts_disagree_with_its_record_is_skipped() {
    let (dir, db) = live_database();
    let (older, _newer) = two_prior_generations(&dir, &db);
    fs::copy(dir.join(prior_layout::GEN_1), dir.join(prior_layout::GEN_2))
        .expect("replace newest data with older data");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(older));
}

/// A migration that cannot start (its part file is blocked) must keep the newest generation served, with
/// its data restorable and its files in place. Once the block is gone, the next read migrates it.
#[test]
fn a_failed_migration_keeps_the_newest_generation_served_and_restorable() {
    let (dir, db) = live_database();
    let (_older, newer) = two_prior_generations(&dir, &db);
    let blocker = dir.join("safety-copy.db.part");
    fs::create_dir(&blocker).expect("block the migration");

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read during failed migration"),
        Some(newer.clone())
    );
    assert_eq!(
        safety::safety_copy_database_path(&dir).expect("served path"),
        dir.join(prior_layout::GEN_2)
    );
    assert!(dir.join(prior_layout::GEN_1).is_file());
    assert!(dir.join("safety-copy-slot-0.json").is_file());
    let scratch = dir.join("copy-check.db.part");
    safety::copy_current_database(&dir, &scratch).expect("copy the newest generation");
    assert_eq!(counts_in_file(&scratch), newer.counts);
    fs::remove_file(&scratch).expect("remove scratch copy");

    fs::remove_dir(&blocker).expect("unblock the migration");
    assert_eq!(
        safety::get_safety_copy(&dir).expect("read after the block is gone"),
        Some(newer)
    );
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

#[test]
fn a_legacy_pair_is_migrated_on_first_access() {
    let (dir, db) = live_database();
    let info = {
        let connection = db.0.lock().expect("lock live");
        prior_layout::write_generation(
            &dir,
            "safety-copy.db",
            &connection,
            "2026-01-01T00:00:00.000Z",
        )
    };
    fs::write(
        dir.join("safety-copy.json"),
        serde_json::to_vec(&info).expect("serialize metadata"),
    )
    .expect("write metadata");

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read"),
        Some(info.clone())
    );
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
    assert!(has_metadata_table(&dir.join("safety-copy.db")));
    assert_eq!(counts_in_file(&dir.join("safety-copy.db")), info.counts);
}

#[test]
fn a_manifest_naming_its_generation_is_migrated() {
    let (dir, db) = live_database();
    let info = {
        let connection = db.0.lock().expect("lock live");
        prior_layout::write_generation(
            &dir,
            prior_layout::GEN_1,
            &connection,
            "2026-01-01T00:00:00.000Z",
        )
    };
    prior_layout::write_manifest(&dir, prior_layout::GEN_1, &info);

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(info));
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

/// A corrupt metadata file cannot be read, so its order is unknown. It stays, and the intact generation is served
/// and migrated beside it.
#[test]
fn a_corrupt_metadata_file_does_not_hide_an_intact_generation() {
    let (dir, db) = live_database();
    let (_older, newer) = two_prior_generations(&dir, &db);
    fs::write(dir.join("safety-copy.json"), b"{ not json").expect("write corrupt metadata");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(newer));
    assert_eq!(
        sorted(safety_file_names(&dir)),
        sorted(vec![
            "safety-copy.db".to_owned(),
            "safety-copy.json".to_owned()
        ])
    );
}

#[test]
fn a_publication_over_the_prior_layout_leaves_only_the_new_copy() {
    let (dir, db) = live_database();
    two_prior_generations(&dir, &db);
    let info = publish(&db, &dir);

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(info));
    assert_eq!(safety_file_names(&dir), vec!["safety-copy.db".to_owned()]);
}

#[test]
fn deleting_removes_every_prior_layout_file() {
    let (dir, db) = live_database();
    two_prior_generations(&dir, &db);

    safety::delete_safety_copy(&dir).expect("delete");

    assert!(
        safety_file_names(&dir).is_empty(),
        "{:?}",
        safety_file_names(&dir)
    );
    assert!(safety::get_safety_copy(&dir).expect("read").is_none());
}

/// Rewrites the `created_at` of the copy in place, so a test can place it before or after the prior records.
fn age_single_copy(dir: &Path, created_at: &str) -> safety::SafetyCopyInfo {
    let connection = Connection::open(dir.join("safety-copy.db")).expect("open copy");
    let raw: String = connection
        .query_row(
            "SELECT value FROM _safety_copy_info WHERE key = 'info'",
            [],
            |row| row.get(0),
        )
        .expect("read metadata");
    let mut info: safety::SafetyCopyInfo = serde_json::from_str(&raw).expect("parse metadata");
    info.created_at = created_at.to_owned();
    connection
        .execute(
            "UPDATE _safety_copy_info SET value = ?1 WHERE key = 'info'",
            [serde_json::to_string(&info).expect("serialize metadata")],
        )
        .expect("write metadata");
    info
}

/// The copy file lists nothing, so the newer generation is not proven superseded and not proven older. The
/// later timestamp serves it, and nothing is deleted or overwritten. Both copies stay on disk.
#[test]
fn a_newer_generation_is_served_over_an_older_single_file_and_nothing_is_removed() {
    let (dir, db) = live_database();
    publish(&db, &dir);
    age_single_copy(&dir, "2000-01-01T00:00:00.000Z");
    let (_older, newer) = two_prior_generations(&dir, &db);

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read"),
        Some(newer.clone())
    );
    let served = safety::safety_copy_database_path(&dir).expect("served path");
    assert_eq!(served, dir.join(prior_layout::GEN_2));
    assert_eq!(counts_in_file(&served), newer.counts);
    assert_eq!(sorted(safety_file_names(&dir)), sorted(all_five_files()));

    let scratch = dir.join("copy-check.db.part");
    safety::copy_current_database(&dir, &scratch).expect("copy the served copy");
    assert_eq!(counts_in_file(&scratch), newer.counts);
}

/// The single file is the newest valid copy here, so it is served. The older valid generation and the newer
/// damaged one both stay: a copy that lists nothing proves nothing is superseded.
#[test]
fn an_older_single_file_is_served_and_every_prior_file_stays() {
    let (dir, db) = live_database();
    publish(&db, &dir);
    let single = age_single_copy(&dir, "2026-01-01T12:00:00.000Z");
    two_prior_generations(&dir, &db);
    fs::write(dir.join(prior_layout::GEN_2), b"not a database").expect("damage newer generation");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(single));
    assert_eq!(sorted(safety_file_names(&dir)), sorted(all_five_files()));
}

fn all_five_files() -> Vec<String> {
    vec![
        prior_layout::GEN_1.to_owned(),
        prior_layout::GEN_2.to_owned(),
        "safety-copy-slot-0.json".to_owned(),
        "safety-copy-slot-1.json".to_owned(),
        "safety-copy.db".to_owned(),
    ]
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

/// Equal timestamps do not decide anything. The copy file wins the tie and both copies stay on disk.
#[test]
fn a_generation_with_the_same_created_at_as_the_copy_file_is_kept_beside_it() {
    let (dir, db) = live_database();
    let info = publish(&db, &dir);
    {
        let connection = db.0.lock().expect("lock live");
        let generation = prior_layout::write_generation(
            &dir,
            prior_layout::GEN_1,
            &connection,
            &info.created_at,
        );
        prior_layout::write_slot(&dir, 0, prior_layout::GEN_1, 1, &generation);
    }

    assert_eq!(
        safety::get_safety_copy(&dir).expect("read"),
        Some(info.clone())
    );
    assert_eq!(
        sorted(safety_file_names(&dir)),
        sorted(vec![
            prior_layout::GEN_1.to_owned(),
            "safety-copy-slot-0.json".to_owned(),
            "safety-copy.db".to_owned(),
        ])
    );
    let scratch = dir.join("copy-check.db.part");
    safety::copy_current_database(&dir, &scratch).expect("copy the served copy");
    assert_eq!(counts_in_file(&scratch), info.counts);
}

/// A migration can stop after its commit and before its cleanup. The copy file lists the generations it replaced,
/// so the next read finishes the cleanup. Recreated leftovers stand in for the files a crash would leave.
#[test]
fn a_migration_crash_before_cleanup_is_finished_by_the_next_read() {
    let (dir, db) = live_database();
    let (_older, newer) = two_prior_generations(&dir, &db);
    assert_eq!(
        safety::get_safety_copy(&dir).expect("migrate"),
        Some(newer.clone())
    );
    assert_eq!(
        sorted(safety_file_names(&dir)),
        vec!["safety-copy.db".to_owned()]
    );

    recreate_prior_leftovers(&dir, &db);
    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(newer));
    assert_eq!(
        sorted(safety_file_names(&dir)),
        vec!["safety-copy.db".to_owned()]
    );
}

/// The same leftovers, beside a copy file that lists nothing, are kept: the copy cannot prove they are older.
#[test]
fn leftovers_beside_a_copy_file_without_a_list_are_kept() {
    let (dir, db) = live_database();
    let (_older, newer) = two_prior_generations(&dir, &db);
    safety::get_safety_copy(&dir).expect("migrate");
    remove_supersedes_row(&dir.join("safety-copy.db"));

    recreate_prior_leftovers(&dir, &db);
    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(newer));
    assert_eq!(sorted(safety_file_names(&dir)), sorted(all_five_files()));
}

/// A metadata file from the first layout that sits beside a copy file describes data the copy file replaced.
/// It is removed, and the copy file's own metadata is what is served.
#[test]
fn a_legacy_metadata_file_beside_a_copy_file_is_removed() {
    let (dir, db) = live_database();
    let info = publish(&db, &dir);
    fs::write(
        dir.join("safety-copy.json"),
        serde_json::to_vec(&info).expect("serialize metadata"),
    )
    .expect("write legacy metadata");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(info));
    assert_eq!(
        sorted(safety_file_names(&dir)),
        vec!["safety-copy.db".to_owned()]
    );
}

/// Writes the two generations back, as a crash before cleanup would have left them, with timestamps that are
/// earlier than the copy file's.
fn recreate_prior_leftovers(dir: &Path, db: &Db) {
    let connection = db.0.lock().expect("lock live");
    let first = prior_layout::write_generation(
        dir,
        prior_layout::GEN_1,
        &connection,
        "2026-01-01T00:00:00.000Z",
    );
    prior_layout::write_slot(dir, 0, prior_layout::GEN_1, 1, &first);
    let second = prior_layout::write_generation(
        dir,
        prior_layout::GEN_2,
        &connection,
        "2026-01-02T00:00:00.000Z",
    );
    prior_layout::write_slot(dir, 1, prior_layout::GEN_2, 2, &second);
}

fn remove_supersedes_row(copy: &Path) {
    let connection = Connection::open(copy).expect("open copy");
    connection
        .execute("DELETE FROM _safety_copy_info WHERE key = 'supersedes'", [])
        .expect("remove the list");
}

/// Regression: the system clock can be rolled back, so a copy file may carry an earlier timestamp than the
/// generations it replaced. The list the copy file wrote decides: they are removed, and the copy file is served.
/// Before the list existed, the later timestamps overwrote the copy file with older data.
#[cfg(feature = "fault-injection")]
#[test]
fn a_clock_rolled_back_copy_file_supersedes_generations_stamped_later() {
    let (dir, db) = live_database();
    {
        let connection = db.0.lock().expect("lock live");
        let first = prior_layout::write_generation(
            &dir,
            prior_layout::GEN_1,
            &connection,
            "2030-01-01T00:00:00.000Z",
        );
        prior_layout::write_slot(&dir, 0, prior_layout::GEN_1, 1, &first);
        let second = prior_layout::write_generation(
            &dir,
            prior_layout::GEN_2,
            &connection,
            "2030-01-02T00:00:00.000Z",
        );
        prior_layout::write_slot(&dir, 1, prior_layout::GEN_2, 2, &second);
    }
    let live = stop_after_commit(&dir, &db);

    let served = safety::get_safety_copy(&dir)
        .expect("read")
        .expect("a copy is served");
    assert_eq!(served.counts, live);
    assert_eq!(
        sorted(safety_file_names(&dir)),
        vec!["safety-copy.db".to_owned()]
    );
    assert_eq!(counts_in_file(&dir.join("safety-copy.db")), live);
}

/// The stop-after-commit-before-cleanup case of publication: the copy file lists the generations it replaced, and
/// the next read removes them.
#[cfg(feature = "fault-injection")]
#[test]
fn a_publication_stopped_after_its_commit_lists_and_removes_the_generations_it_replaced() {
    let (dir, db) = live_database();
    two_prior_generations(&dir, &db);
    let live = stop_after_commit(&dir, &db);

    let served = safety::get_safety_copy(&dir)
        .expect("read")
        .expect("a copy is served");
    assert_eq!(served.counts, live);
    assert_eq!(
        sorted(safety_file_names(&dir)),
        vec!["safety-copy.db".to_owned()]
    );
}

/// The copy file written by a migration lists only the generations at or below the one it copied. The newer
/// generation is damaged, so it is kept, and nothing newer than the copied generation is removed.
#[test]
fn a_migration_lists_only_the_generations_at_or_below_the_one_it_copied() {
    let (dir, db) = live_database();
    let (older, _newer) = two_prior_generations(&dir, &db);
    fs::write(dir.join(prior_layout::GEN_2), b"not a database").expect("damage newer generation");

    assert_eq!(safety::get_safety_copy(&dir).expect("read"), Some(older));
    let copy = Connection::open(dir.join("safety-copy.db")).expect("open copy");
    let raw: String = copy
        .query_row(
            "SELECT value FROM _safety_copy_info WHERE key = 'supersedes'",
            [],
            |row| row.get(0),
        )
        .expect("read the list");
    assert!(raw.contains(prior_layout::GEN_1), "{raw}");
    assert!(!raw.contains(prior_layout::GEN_2), "{raw}");
    assert_eq!(
        sorted(safety_file_names(&dir)),
        sorted(vec![
            prior_layout::GEN_2.to_owned(),
            "safety-copy-slot-1.json".to_owned(),
            "safety-copy.db".to_owned(),
        ])
    );
}

/// Publishes with a stop after the commit, as a crash before cleanup would. The stop is reported as an error, so
/// the outcome is read back from the copy. Returns the live counts the copy must hold.
#[cfg(feature = "fault-injection")]
fn stop_after_commit(dir: &Path, db: &Db) -> std::collections::BTreeMap<String, i64> {
    let connection = db.0.lock().expect("lock live");
    let live = export::counts(&connection).expect("count live data");
    let stopped = safety::create_safety_copy_stopped_after(&connection, dir, "test-version", 3);
    assert!(
        stopped.is_err(),
        "the stop after step 3 is reported as an error"
    );
    assert!(dir.join("safety-copy.db").is_file(), "the commit happened");
    live
}

/// Serving must not depend on cleanup having succeeded. The copy file lists both generations, and their files
/// cannot be removed here, so the listed generations stay on disk. The copy file must still be the one served.
/// Its counts include a row the generations do not have, so the two copies can be told apart.
#[cfg(all(unix, feature = "fault-injection"))]
#[test]
fn a_listed_generation_is_not_served_even_when_it_cannot_be_removed() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, db) = live_database();
    {
        let connection = db.0.lock().expect("lock live");
        let first = prior_layout::write_generation(
            &dir,
            prior_layout::GEN_1,
            &connection,
            "2030-01-01T00:00:00.000Z",
        );
        prior_layout::write_slot(&dir, 0, prior_layout::GEN_1, 1, &first);
        add_row(&connection, "second");
        let second = prior_layout::write_generation(
            &dir,
            prior_layout::GEN_2,
            &connection,
            "2030-01-02T00:00:00.000Z",
        );
        prior_layout::write_slot(&dir, 1, prior_layout::GEN_2, 2, &second);
        add_row(&connection, "third");
    }
    let live = stop_after_commit(&dir, &db);

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("lock directory");
    let served = safety::get_safety_copy(&dir);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("unlock directory");

    let served = served.expect("read").expect("a copy is served");
    assert_eq!(served.counts, live);
    assert_eq!(counts_in_file(&dir.join("safety-copy.db")), live);
}

/// A deletion that stops at any step must not leave a data file behind whose record is gone. A copy that
/// was published over the generations leaves them listed, so the deletion has to remove them, not only the
/// copy file.
#[cfg(feature = "fault-injection")]
#[test]
fn a_delete_stopped_at_any_step_leaves_no_orphan_data_file() {
    for step in 1..=3u8 {
        let (dir, db) = live_database();
        two_prior_generations(&dir, &db);
        stop_after_commit(&dir, &db);

        let stopped = safety::delete_safety_copy_stopped_after(&dir, step);
        assert!(stopped.is_err(), "step {step}: the stop is reported");
        let left = sorted(safety_file_names(&dir));
        match step {
            1 | 2 => assert_eq!(left, vec!["safety-copy.db".to_owned()], "step {step}"),
            _ => assert!(left.is_empty(), "step {step}: {left:?}"),
        }
    }
}

/// A removal that fails for a moment (for example while another program holds a file) must not leave the
/// superseded copies on disk. Here the directory is read-only for about 180 ms, so the first attempts fail.
#[cfg(all(unix, feature = "fault-injection"))]
#[test]
fn a_removal_that_fails_briefly_is_retried_until_it_succeeds() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let (dir, db) = live_database();
    two_prior_generations(&dir, &db);
    stop_after_commit(&dir, &db);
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

    assert_eq!(
        sorted(safety_file_names(&dir)),
        vec!["safety-copy.db".to_owned()]
    );
}
