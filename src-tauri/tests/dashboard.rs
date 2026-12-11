#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use inventory_management::dashboard::{commands, dates, figures, sql};
use inventory_management::error::ErrorCode;
use inventory_management::purchases::{self, PurchaseFilter, PurchaseListParams};
use inventory_management::sales::{self, SaleFilter, SaleListParams};
use inventory_management::time;
use rusqlite::{params, Connection};

const INVENTORY_A: &str = "default";

fn utc(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value).unwrap().to_utc()
}

#[test]
fn instant_ms_normalizes_all_supported_stored_date_forms() {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute(
            "CREATE TABLE dashboard_dates (form TEXT, value DATETIME)",
            [],
        )
        .unwrap();
    let instant = utc("2026-06-30T21:30:00.123Z");
    let expected = instant.timestamp_millis();
    for form in [
        common::DashboardDateForm::UtcOffset,
        common::DashboardDateForm::Zulu,
        common::DashboardDateForm::SqliteText,
        common::DashboardDateForm::IntegerMilliseconds,
    ] {
        let label = format!("{form:?}");
        let value = common::dashboard_date_value(instant, form);
        let parsed = time::parse_db(&value).unwrap();
        assert_eq!(parsed.timestamp_millis(), expected, "{label} parsed value");
        connection
            .execute(
                "INSERT INTO dashboard_dates (form, value) VALUES (?1, ?2)",
                params![label, value],
            )
            .unwrap();
    }

    let expression = sql::instant_ms("value");
    let query = format!("SELECT {expression} FROM dashboard_dates ORDER BY rowid");
    let mut statement = connection.prepare(&query).unwrap();
    let values = statement
        .query_map([], |row| row.get::<_, i64>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(values, vec![expected; 4]);
}

#[test]
fn local_date_conversion_uses_fixed_offsets_and_seasonal_rules() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
    let utc_plus_two = common::dashboard_clock_with_offset(today, 2 * 60 * 60);
    let utc_plus_three = common::dashboard_clock_with_offset(today, 3 * 60 * 60);
    let seasonal = common::dashboard_clock_two_season(today);

    assert_eq!(
        dates::local_date(utc("2026-02-28T22:30:00Z"), &utc_plus_two),
        NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()
    );
    assert_eq!(
        dates::local_date(utc("2026-02-28T21:30:00Z"), &utc_plus_three),
        NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()
    );
    assert_eq!(
        dates::local_date(utc("2026-06-30T21:30:00Z"), &seasonal),
        NaiveDate::from_ymd_opt(2026, 7, 1).unwrap()
    );
    assert_eq!(
        dates::local_date(utc("2026-12-31T22:30:00Z"), &seasonal),
        NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
    );
}

#[test]
fn due_today_is_not_overdue_but_yesterday_is_for_every_storage_form() {
    let today = NaiveDate::from_ymd_opt(2026, 6, 10).unwrap();
    let clock = common::dashboard_clock_with_offset(today, 2 * 60 * 60);
    let forms = [
        common::DashboardDateForm::UtcOffset,
        common::DashboardDateForm::Zulu,
        common::DashboardDateForm::SqliteText,
        common::DashboardDateForm::IntegerMilliseconds,
    ];
    for form in forms {
        let due_today_start = time::parse_db(&common::dashboard_date_value(
            utc("2026-06-09T22:00:00Z"),
            form,
        ))
        .unwrap();
        let due_today_end = time::parse_db(&common::dashboard_date_value(
            utc("2026-06-10T21:59:00Z"),
            form,
        ))
        .unwrap();
        let due_yesterday = time::parse_db(&common::dashboard_date_value(
            utc("2026-06-09T21:59:00Z"),
            form,
        ))
        .unwrap();
        assert!(
            !dates::is_overdue(due_today_start, &clock),
            "{form:?}, start of today"
        );
        assert!(
            !dates::is_overdue(due_today_end, &clock),
            "{form:?}, end of today"
        );
        assert!(
            dates::is_overdue(due_yesterday, &clock),
            "{form:?}, yesterday"
        );
    }
}

#[test]
fn dashboard_test_helpers_seed_migrated_rows_and_open_fixture_and_golden() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "Default inventory").unwrap();
    common::seed_dashboard_user(&connection, "dashboard-helper-user").unwrap();
    common::seed_dashboard_product(
        &connection,
        "dashboard-helper-product",
        "Helper Product",
        INVENTORY_A,
        7.5,
    )
    .unwrap();
    common::seed_dashboard_batch(
        &connection,
        "dashboard-helper-batch",
        "dashboard-helper-product",
        Some((
            utc("2026-07-01T00:00:00Z"),
            common::DashboardDateForm::SqliteText,
        )),
        4,
    )
    .unwrap();
    common::seed_dashboard_customer(
        &connection,
        "dashboard-helper-customer",
        INVENTORY_A,
        "Helper",
        "Customer",
        None,
    )
    .unwrap();
    common::seed_dashboard_provider(
        &connection,
        "dashboard-helper-provider",
        INVENTORY_A,
        "Helper Provider",
        None,
    )
    .unwrap();
    let purchase_items = [common::DashboardItem {
        id: "dashboard-helper-purchase-item",
        product_id: "dashboard-helper-product",
        batch_id: "dashboard-helper-batch",
        quantity: 2,
        unit_price: 5.0,
    }];
    common::seed_dashboard_purchase(
        &connection,
        "dashboard-helper-purchase",
        "dashboard-helper-user",
        "dashboard-helper-provider",
        INVENTORY_A,
        utc("2026-06-10T12:00:00Z"),
        common::DashboardDateForm::IntegerMilliseconds,
        utc("2026-06-30T00:00:00Z"),
        common::DashboardDateForm::SqliteText,
        4.0,
        1.0,
        &purchase_items,
    )
    .unwrap();
    let sale_items = [common::DashboardItem {
        id: "dashboard-helper-sale-item",
        product_id: "dashboard-helper-product",
        batch_id: "dashboard-helper-batch",
        quantity: 1,
        unit_price: 7.5,
    }];
    common::seed_dashboard_sale(
        &connection,
        "dashboard-helper-sale",
        "dashboard-helper-user",
        "dashboard-helper-customer",
        INVENTORY_A,
        utc("2026-06-10T12:00:00Z"),
        common::DashboardDateForm::Zulu,
        utc("2026-06-30T00:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        2.0,
        0.5,
        &sale_items,
    )
    .unwrap();
    let purchase_date_type: String = connection
        .query_row(
            "SELECT typeof(date) FROM Purchase WHERE id='dashboard-helper-purchase'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(purchase_date_type, "integer");
    let purchase_due_type: String = connection
        .query_row(
            "SELECT typeof(payDueDate) FROM Purchase WHERE id='dashboard-helper-purchase'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(purchase_due_type, "text");
    drop(connection);

    let (_fixture_path, fixture_db) = common::dashboard_fixture().unwrap();
    let fixture_connection = fixture_db.0.lock().unwrap();
    let purchase_count: i64 = fixture_connection
        .query_row("SELECT count(*) FROM Purchase", [], |row| row.get(0))
        .unwrap();
    assert!(purchase_count > 0);
    let golden = common::dashboard_golden().unwrap();
    assert_eq!(golden["inventories"].as_array().unwrap().len(), 2);
}

#[test]
fn validate_setting_accepts_whole_nonnegative_values_and_rejects_invalid_values() {
    for value in [0.0, 1.0, 90.0, 1e12] {
        commands::validate_setting(value, "days").unwrap();
        commands::validate_setting(value, "threshold").unwrap();
    }
    for (value, field) in [
        (-1.0, "days"),
        (2.5, "days"),
        (f64::NAN, "days"),
        (f64::INFINITY, "days"),
        (f64::NEG_INFINITY, "days"),
        (-1.0, "threshold"),
        (2.5, "threshold"),
        (f64::NAN, "threshold"),
        (f64::INFINITY, "threshold"),
        (f64::NEG_INFINITY, "threshold"),
    ] {
        let error = commands::validate_setting(value, field).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidDashboardSetting);
        assert_eq!(error.detail.as_deref(), Some(field));
    }
}

#[test]
fn expiring_and_stock_core_functions_validate_settings_before_their_stub_results() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    let clock = common::dashboard_clock_with_offset(
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        2 * 60 * 60,
    );
    let days_error = dates::expiring_products(&connection, INVENTORY_A, -1.0, &clock).unwrap_err();
    assert_eq!(days_error.code, ErrorCode::InvalidDashboardSetting);
    assert_eq!(days_error.detail.as_deref(), Some("days"));
    let threshold_error = figures::low_stock_products(&connection, INVENTORY_A, 2.5).unwrap_err();
    assert_eq!(threshold_error.code, ErrorCode::InvalidDashboardSetting);
    assert_eq!(threshold_error.detail.as_deref(), Some("threshold"));
}

fn collect_sale_rows(
    connection: &Connection,
    inventory_id: &str,
) -> Vec<inventory_management::sales::SaleRow> {
    let mut rows = Vec::new();
    for page in 1..=20 {
        let params = SaleListParams {
            page,
            sort: None,
            direction: None,
            filter: SaleFilter::default(),
        };
        let result = sales::list::list_paginated(connection, inventory_id, &params).unwrap();
        if result.data.is_empty() {
            break;
        }
        rows.extend(result.data);
    }
    rows
}

fn collect_purchase_rows(
    connection: &Connection,
    inventory_id: &str,
) -> Vec<inventory_management::purchases::PurchaseRow> {
    let mut rows = Vec::new();
    for page in 1..=20 {
        let params = PurchaseListParams {
            page,
            sort: None,
            direction: None,
            filter: PurchaseFilter::default(),
        };
        let result = purchases::list::list_paginated(connection, inventory_id, &params).unwrap();
        if result.data.is_empty() {
            break;
        }
        rows.extend(result.data);
    }
    rows
}

#[test]
fn dashboard_sale_and_purchase_money_expressions_match_list_rows_including_float_noise() {
    let (_sales_path, sales_db) = common::sales_fixture().unwrap();
    let sales_connection = sales_db.0.lock().unwrap();
    let noise_date = utc("2026-06-10T12:00:00Z");
    common::seed_dashboard_sale(
        &sales_connection,
        "dashboard-noise-sale",
        "sales-user-a",
        "sales-customer-a-001",
        INVENTORY_A,
        noise_date,
        common::DashboardDateForm::UtcOffset,
        utc("2026-06-30T00:00:00Z"),
        common::DashboardDateForm::Zulu,
        2.1,
        0.0,
        &[common::DashboardItem {
            id: "dashboard-noise-sale-item",
            product_id: "sales-product-a",
            batch_id: "sales-batch-a-valid-1",
            quantity: 3,
            unit_price: 0.7,
        }],
    )
    .unwrap();
    let sale_rows = collect_sale_rows(&sales_connection, INVENTORY_A);
    let sale_expected = sale_rows
        .iter()
        .map(|row| {
            (
                row.id.as_str(),
                (row.gross, row.total_cost, row.remaining_cost),
            )
        })
        .collect::<HashMap<_, _>>();
    let sale_sql = format!(
        "SELECT s.id, {}, {}, {} FROM Sale s LEFT JOIN (SELECT saleId, SUM(quantity * unitPrice) AS gross FROM SaleItem GROUP BY saleId) a ON a.saleId=s.id WHERE s.inventoryId=?1",
        sql::SALE_GROSS,
        sql::SALE_TOTAL,
        sql::SALE_REMAINING
    );
    let dashboard_sales = sales_connection
        .prepare(&sale_sql)
        .unwrap()
        .query_map([INVENTORY_A], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, f64>(1)?,
                row.get::<_, f64>(2)?,
                row.get::<_, f64>(3)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(dashboard_sales.len(), sale_expected.len());
    for (id, gross, total, remaining) in dashboard_sales {
        let (expected_gross, expected_total, expected_remaining) = sale_expected[&id.as_str()];
        assert!((gross - expected_gross).abs() < 1e-9, "{id} gross");
        assert!((total - expected_total).abs() < 1e-9, "{id} total");
        assert!(
            (remaining - expected_remaining).abs() < 1e-9,
            "{id} remaining"
        );
    }
    let noise_sale = sale_expected["dashboard-noise-sale"];
    assert_eq!(noise_sale.2, 0.0);

    let (_purchases_path, purchases_db) = common::purchases_fixture().unwrap();
    let purchases_connection = purchases_db.0.lock().unwrap();
    common::seed_dashboard_purchase(
        &purchases_connection,
        "dashboard-noise-purchase",
        "purchases-user-a",
        "purchases-provider-a-001",
        INVENTORY_A,
        noise_date,
        common::DashboardDateForm::SqliteText,
        utc("2026-06-30T00:00:00Z"),
        common::DashboardDateForm::Zulu,
        2.1,
        0.0,
        &[common::DashboardItem {
            id: "dashboard-noise-purchase-item",
            product_id: "purchases-product-main",
            batch_id: "purchases-batch-main-null",
            quantity: 3,
            unit_price: 0.7,
        }],
    )
    .unwrap();
    let purchase_rows = collect_purchase_rows(&purchases_connection, INVENTORY_A);
    let purchase_expected = purchase_rows
        .iter()
        .map(|row| {
            (
                row.id.as_str(),
                (
                    row.total_cost,
                    row.total_cost - row.discount,
                    row.remaining_cost,
                ),
            )
        })
        .collect::<HashMap<_, _>>();
    let purchase_sql = format!(
        "SELECT p.id, {}, {}, {} FROM Purchase p LEFT JOIN (SELECT purchaseId, SUM(quantity * unitPrice) AS totalCost FROM PurchaseItem GROUP BY purchaseId) a ON a.purchaseId=p.id WHERE p.inventoryId=?1",
        sql::PURCHASE_GROSS,
        sql::PURCHASE_TOTAL,
        sql::PURCHASE_REMAINING
    );
    let dashboard_purchases = purchases_connection
        .prepare(&purchase_sql)
        .unwrap()
        .query_map([INVENTORY_A], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, f64>(1)?,
                row.get::<_, f64>(2)?,
                row.get::<_, f64>(3)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(dashboard_purchases.len(), purchase_expected.len());
    for (id, gross, total, remaining) in dashboard_purchases {
        let (expected_gross, expected_total, expected_remaining) = purchase_expected[&id.as_str()];
        assert!((gross - expected_gross).abs() < 1e-9, "{id} gross");
        assert!((total - expected_total).abs() < 1e-9, "{id} total");
        assert!(
            (remaining - expected_remaining).abs() < 1e-9,
            "{id} remaining"
        );
    }
    assert_eq!(purchase_expected["dashboard-noise-purchase"].2, 0.0);
}
