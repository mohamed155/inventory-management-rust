#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use rusqlite::Connection;

#[test]
fn contacts_fixture_has_expected_inventory_counts_and_golden_cases_parse() {
    let (path, db) = common::contacts_fixture().expect("contacts fixture copy and Db");
    let golden = common::contacts_golden().expect("contacts golden JSON parses");
    let connection = Connection::open(&path).expect("open copied contacts fixture");

    let count_for = |table: &str, inventory_id: &str| {
        let sql = format!("SELECT count(*) FROM {table} WHERE inventoryId = ?1");
        connection
            .query_row(&sql, [inventory_id], |row| row.get::<_, i64>(0))
            .expect("count contacts in inventory")
    };

    assert!(count_for("Customer", &golden.inventory_a) >= 25);
    assert!(count_for("Provider", &golden.inventory_a) >= 25);
    assert_eq!(count_for("Customer", &golden.inventory_b), 5);
    assert_eq!(count_for("Provider", &golden.inventory_b), 5);
    assert!(!golden.customers.cases.is_empty());
    assert!(!golden.providers.cases.is_empty());

    drop(connection);
    drop(db);
    if let Some(directory) = path.parent() {
        let _ = std::fs::remove_dir_all(directory);
    }
}
