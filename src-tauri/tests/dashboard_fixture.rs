#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::path::Path;

use chrono::NaiveDate;
use inventory_management::dashboard::{dates, figures};
use inventory_management::purchases::{self, PurchaseFilter, PurchaseListParams};
use inventory_management::sales::{self, SaleFilter, SaleListParams};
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
    // The fixture may predate the newest migrations. Migrating the copy (never the committed file)
    // brings it to the current level; the golden figures below do not depend on the new tables.
    migrate::apply_pending(&connection).expect("apply pending migrations to the fixture copy");
    assert!(
        migrate::pending(&connection)
            .expect("read pending migrations")
            .is_empty(),
        "fixture copy is at the current migration level"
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

#[test]
fn dashboard_fixture_stock_alerts_match_golden_for_each_inventory() {
    let (_path, db) = common::dashboard_fixture().expect("copy dashboard fixture");
    let connection = db.0.lock().expect("lock dashboard fixture");
    let golden = common::dashboard_golden().expect("read dashboard golden");
    for inventory in golden["inventories"].as_array().expect("inventory array") {
        let id = inventory["id"].as_str().expect("inventory id");
        let expected = inventory["lowStockProducts"]
            .as_array()
            .expect("low stock array");
        let actual = figures::low_stock_products(&connection, id, 15.0)
            .expect("read fixture low stock alerts");
        let actual = actual
            .iter()
            .map(|row| (row.name.as_str(), row.total_quantity))
            .collect::<Vec<_>>();
        let expected = expected
            .iter()
            .map(|row| {
                (
                    row["name"].as_str().expect("product name"),
                    row["totalQuantity"].as_i64().expect("total quantity") as i32,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "inventory {id}");
    }
}

#[test]
fn dashboard_fixture_top_five_lists_match_golden_for_each_inventory() {
    let (_path, db) = common::dashboard_fixture().expect("copy dashboard fixture");
    let connection = db.0.lock().expect("lock dashboard fixture");
    let golden = common::dashboard_golden().expect("read dashboard golden");
    let clock = common::dashboard_clock_with_offset(
        NaiveDate::from_ymd_opt(2026, 1, 1).expect("valid clock date"),
        0,
    );
    for inventory in golden["inventories"].as_array().expect("inventory array") {
        let id = inventory["id"].as_str().expect("inventory id");
        let customers = figures::top_upcoming_paying_customers(&connection, id, &clock)
            .expect("read fixture customers");
        let providers = figures::top_upcoming_paying_providers(&connection, id, &clock)
            .expect("read fixture providers");
        for (actual, key) in [(customers, "topCustomers"), (providers, "topProviders")] {
            let expected = inventory[key].as_array().expect("golden top-five array");
            assert_eq!(actual.len(), expected.len(), "{key} inventory {id}");
            for (actual, expected) in actual.iter().zip(expected) {
                assert_eq!(actual.name, expected["name"].as_str().unwrap());
                assert_eq!(actual.phone.as_deref(), expected["phone"].as_str());
                assert_eq!(actual.amount_due, expected["amountDue"].as_f64().unwrap());
                assert_eq!(
                    actual.pay_due_date,
                    expected["payDueDate"].as_str().unwrap()
                );
            }
        }
    }
}

#[test]
fn dashboard_fixture_financial_cards_match_golden_adjustments() {
    let (_path, db) = common::dashboard_fixture().expect("copy dashboard fixture");
    let connection = db.0.lock().expect("lock dashboard fixture");
    let golden = common::dashboard_golden().expect("read dashboard golden");
    for inventory in golden["inventories"].as_array().expect("inventory array") {
        let id = inventory["id"].as_str().expect("inventory id");
        let total_sales = figures::total_sales_amount(&connection, id).expect("read cash sales");
        let total_purchases =
            figures::total_purchases_amount(&connection, id).expect("read cash purchases");
        let due_from = figures::due_from_customers(&connection, id).expect("read customer due");
        let due_to = figures::due_to_providers(&connection, id).expect("read provider due");
        let discount: f64 = connection
            .query_row(
                "SELECT COALESCE(SUM(discount), 0) FROM Sale WHERE inventoryId = ?1",
                [id],
                |row| row.get(0),
            )
            .expect("sum fixture discounts");
        assert!(
            (total_sales - discount - inventory["totalSales"].as_f64().unwrap()).abs() < 1e-6,
            "sales inventory {id}"
        );
        assert_eq!(
            total_purchases,
            inventory["totalPurchases"].as_f64().unwrap(),
            "purchases inventory {id}"
        );
        assert_eq!(
            due_from,
            inventory["dueFromCustomers"].as_f64().unwrap(),
            "customer due inventory {id}"
        );
        assert_eq!(
            due_to,
            inventory["dueToProviders"].as_f64().unwrap(),
            "provider due inventory {id}"
        );
    }
}

#[test]
fn dashboard_fixture_due_figures_and_top_histories_match_domain_lists() {
    let (_path, db) = common::dashboard_fixture().expect("copy dashboard fixture");
    let connection = db.0.lock().expect("lock dashboard fixture");
    let golden = common::dashboard_golden().expect("read dashboard golden");
    for inventory in golden["inventories"].as_array().expect("inventory array") {
        let inventory_id = inventory["id"].as_str().expect("inventory id");
        let sales = collect_fixture_sales(&connection, inventory_id);
        let purchases = collect_fixture_purchases(&connection, inventory_id);
        let due_from_list = sales
            .iter()
            .map(|row| row.remaining_cost)
            .filter(|amount| *amount >= 0.005)
            .sum::<f64>();
        let due_to_list = purchases
            .iter()
            .map(|row| row.remaining_cost)
            .filter(|amount| *amount >= 0.005)
            .sum::<f64>();
        assert!(
            (due_from_list - figures::due_from_customers(&connection, inventory_id).unwrap()).abs()
                < 1e-6,
            "due from customers inventory {inventory_id}"
        );
        assert!(
            (due_to_list - figures::due_to_providers(&connection, inventory_id).unwrap()).abs()
                < 1e-6,
            "due to providers inventory {inventory_id}"
        );

        for customer in inventory["topCustomers"].as_array().expect("top customers") {
            let name = customer["name"].as_str().expect("customer name");
            let customer_id: String = connection
                .query_row(
                    "SELECT id FROM Customer WHERE inventoryId = ?1 AND firstname || ' ' || lastname = ?2",
                    (inventory_id, name),
                    |row| row.get(0),
                )
                .expect("find top customer id");
            let history = sales::list::get_customer_sales(&connection, inventory_id, &customer_id)
                .expect("read customer history");
            let history_due = history
                .iter()
                .map(|sale| sale.remaining_cost)
                .filter(|amount| *amount >= 0.005)
                .sum::<f64>();
            assert!(
                (history_due - customer["amountDue"].as_f64().unwrap()).abs() < 1e-6,
                "customer history balance for {name} in {inventory_id}"
            );
        }

        for provider in inventory["topProviders"].as_array().expect("top providers") {
            let name = provider["name"].as_str().expect("provider name");
            let provider_id: String = connection
                .query_row(
                    "SELECT id FROM Provider WHERE inventoryId = ?1 AND name = ?2",
                    (inventory_id, name),
                    |row| row.get(0),
                )
                .expect("find top provider id");
            let history =
                purchases::list::get_provider_purchases(&connection, inventory_id, &provider_id)
                    .expect("read provider history");
            let history_due = history
                .iter()
                .map(|purchase| purchase.remaining_cost)
                .filter(|amount| *amount >= 0.005)
                .sum::<f64>();
            assert!(
                (history_due - provider["amountDue"].as_f64().unwrap()).abs() < 1e-6,
                "provider history balance for {name} in {inventory_id}"
            );
        }
    }
}

#[test]
fn dashboard_fixture_monthly_totals_add_up_to_summary_cards() {
    let (_path, db) = common::dashboard_fixture().expect("copy dashboard fixture");
    let connection = db.0.lock().expect("lock dashboard fixture");
    let golden = common::dashboard_golden().expect("read dashboard golden");
    let clock = common::dashboard_clock_with_offset(
        NaiveDate::from_ymd_opt(2026, 1, 1).expect("valid clock date"),
        0,
    );
    for inventory in golden["inventories"].as_array().expect("inventory array") {
        let inventory_id = inventory["id"].as_str().expect("inventory id");
        let monthly = dates::monthly_chart_data(&connection, inventory_id, &clock)
            .expect("read monthly fixture totals");
        let monthly_sales = monthly.iter().map(|month| month.sales).sum::<f64>();
        let monthly_purchases = monthly.iter().map(|month| month.purchases).sum::<f64>();
        let monthly_profit = monthly.iter().map(|month| month.profit).sum::<f64>();
        for (label, monthly, card) in [
            (
                "sales",
                monthly_sales,
                figures::total_sales_amount(&connection, inventory_id).unwrap(),
            ),
            (
                "purchases",
                monthly_purchases,
                figures::total_purchases_amount(&connection, inventory_id).unwrap(),
            ),
            (
                "profit",
                monthly_profit,
                figures::total_profit(&connection, inventory_id).unwrap(),
            ),
        ] {
            assert!(
                (monthly - card).abs() < 1e-6,
                "monthly {label} {monthly} does not match card {card} for inventory {inventory_id}"
            );
        }
    }
}

fn collect_fixture_sales(
    connection: &Connection,
    inventory_id: &str,
) -> Vec<inventory_management::sales::SaleRow> {
    let mut rows = Vec::new();
    for page in 1..=100 {
        let result = sales::list::list_paginated(
            connection,
            inventory_id,
            &SaleListParams {
                page,
                sort: None,
                direction: None,
                filter: SaleFilter::default(),
            },
        )
        .expect("list fixture sales");
        if result.data.is_empty() {
            break;
        }
        rows.extend(result.data);
    }
    rows
}

fn collect_fixture_purchases(
    connection: &Connection,
    inventory_id: &str,
) -> Vec<inventory_management::purchases::PurchaseRow> {
    let mut rows = Vec::new();
    for page in 1..=100 {
        let result = purchases::list::list_paginated(
            connection,
            inventory_id,
            &PurchaseListParams {
                page,
                sort: None,
                direction: None,
                filter: PurchaseFilter::default(),
            },
        )
        .expect("list fixture purchases");
        if result.data.is_empty() {
            break;
        }
        rows.extend(result.data);
    }
    rows
}
