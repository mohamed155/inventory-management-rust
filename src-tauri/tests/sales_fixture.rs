#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::HashSet;
use std::fs;

use inventory_management::db::Db;
use inventory_management::startup::migrate;
use rusqlite::Connection;

#[test]
fn sales_fixture_opens_and_matches_its_golden_manifest() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("electron-sales.db");
    let temp = common::temp_dir().expect("create fixture temp directory");
    let path = temp.join("electron-sales.db");
    fs::copy(&fixture, &path).expect("copy sales fixture");
    let db = Db::open_existing(&path).expect("fixture opens as a migrated database");
    let connection = Connection::open(&path).expect("fixture copy opens through SQLite");
    migrate::ensure_bookkeeping(&connection).expect("fixture bookkeeping table");
    migrate::apply_pending(&connection).expect("pending migrations apply to the fixture copy");
    common::assert_ledger_consistent(&connection)
        .expect("ledger invariants hold on the upgraded sales fixture");
    let golden_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sales-golden.json");
    let golden: serde_json::Value =
        serde_json::from_slice(&fs::read(golden_path).expect("read sales golden"))
            .expect("sales golden parses");

    let inventories = golden["inventories"].as_array().expect("inventories array");
    assert_eq!(inventories.len(), 2);
    let inventory_ids = inventories
        .iter()
        .map(|inventory| inventory["id"].as_str().expect("inventory id"))
        .collect::<HashSet<_>>();
    assert_eq!(inventory_ids.len(), 2);
    for inventory_id in &inventory_ids {
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM Sale WHERE inventoryId = ?1",
                [inventory_id],
                |row| row.get(0),
            )
            .expect("count inventory sales");
        assert!(count > 0, "inventory {inventory_id} has sales");
    }
    let sale_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM Sale", [], |row| row.get(0))
        .expect("count all sales");
    assert_eq!(sale_count, 35);
    let inventory_a = inventories[0]["id"].as_str().expect("inventory A id");
    let inventory_a_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM Sale WHERE inventoryId = ?1",
            [inventory_a],
            |row| row.get(0),
        )
        .expect("count inventory A sales");
    assert!(inventory_a_count >= 25);
    let inventory_b = inventories[1]["id"].as_str().expect("inventory B id");
    let inventory_b_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM Sale WHERE inventoryId = ?1",
            [inventory_b],
            |row| row.get(0),
        )
        .expect("count inventory B sales");
    assert_eq!(inventory_b_count, 5);

    assert_eq!(
        golden["listCases"].as_array().expect("list cases").len(),
        609
    );
    assert_eq!(
        golden["itemCases"].as_array().expect("item cases").len(),
        35
    );
    assert_eq!(
        golden["customerHistory"]
            .as_array()
            .expect("customer history")
            .len(),
        6
    );
    assert_eq!(
        golden["operations"]
            .as_array()
            .expect("operation snapshots")
            .len(),
        5
    );

    drop(connection);
    drop(db);
    fs::remove_dir_all(temp).expect("remove fixture temp directory");
}
