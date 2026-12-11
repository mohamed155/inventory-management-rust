#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::path::Path;

use inventory_management::{db::Db, startup::migrate};
use rusqlite::Connection;
use serde_json::Value;

#[test]
fn dashboard_fixture_opens_as_current_and_matches_golden_manifest() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let source = fixtures.join("electron-dashboard.db");
    assert!(source.exists(), "dashboard database fixture exists");
    let temp = common::temp_dir().expect("create fixture temp directory");
    let path = temp.join("electron-dashboard.db");
    fs::copy(&source, &path).expect("copy dashboard fixture");

    let connection = Connection::open(&path).expect("fixture copy opens through SQLite");
    assert!(
        migrate::pending(&connection)
            .expect("read pending migrations")
            .is_empty(),
        "fixture is already at the current migration level"
    );
    drop(connection);
    let db = Db::open_existing(&path).expect("fixture opens as a migrated database");
    drop(db);

    let golden: Value = serde_json::from_slice(
        &fs::read(fixtures.join("dashboard-golden.json")).expect("read dashboard golden"),
    )
    .expect("dashboard golden parses");
    let inventories = golden["inventories"].as_array().expect("inventories array");
    assert_eq!(inventories.len(), 2);
    for (index, inventory) in inventories.iter().enumerate() {
        assert!(inventory["totalPurchases"].is_number());
        assert!(inventory["totalSales"].is_number());
        assert!(inventory["totalSalesDiscount"].is_number());
        assert!(inventory["dueFromCustomers"].is_number());
        assert!(inventory["dueToProviders"].is_number());
        assert_eq!(
            inventory["lowStockProducts"].as_array().unwrap().len(),
            if index == 0 { 5 } else { 2 }
        );
        assert_eq!(inventory["topCustomers"].as_array().unwrap().len(), 5);
        assert_eq!(inventory["topProviders"].as_array().unwrap().len(), 5);
        assert_eq!(
            inventory["monthly"].as_array().unwrap().len(),
            if index == 0 { 9 } else { 12 }
        );
    }

    fs::remove_dir_all(temp).expect("remove fixture temp directory");
}
