#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

// SC-001 parity map: the 20 cases in
// /Volumes/external/inventory-management/tests/unit/prisma-actions/dashboard.test.ts
// map to these real-SQLite Rust assertions:
//  1. total sales returns zero without rows -> empty_inventory_financial_figures_are_zero.
//  2. total sales sums paidAmount (D1 replaces the reference's paidAmount - discount) ->
//     financial_figures_use_paid_cash_batch_cost_and_local_overdue_rules and the fixture
//     sales-minus-discounts comparison in dashboard_fixture.rs.
//  3. total purchases returns zero without rows -> empty_inventory_financial_figures_are_zero.
//  4. total purchases sums paidAmount -> financial_figures_use_paid_cash_batch_cost_and_local_overdue_rules
//     and dashboard_fixture_financial_cards_match_golden_adjustments.
//  5. total profit used sales minus purchase cash (D9 replaces it with per-sale gross profit) ->
//     financial_figures_use_paid_cash_batch_cost_and_local_overdue_rules and
//     sale_cost_uses_purchase_time_and_falls_back_for_missing_or_zero_quantity_costs.
//  6. customer due returns zero without sales -> empty_inventory_financial_figures_are_zero.
//  7. customer due sums outstanding balances -> financial_figures_use_paid_cash_batch_cost_and_local_overdue_rules.
//  8. provider due returns zero without purchases -> empty_inventory_financial_figures_are_zero.
//  9. provider due sums outstanding balances -> financial_figures_use_paid_cash_batch_cost_and_local_overdue_rules.
// 10. overdue includes past-due unpaid sales -> financial_figures_use_paid_cash_batch_cost_and_local_overdue_rules
//     and overdue_card_uses_local_day_across_all_due_date_forms_and_utc_offsets.
// 11. overdue excludes fully paid sales -> financial_figures_use_paid_cash_batch_cost_and_local_overdue_rules
//     (overpayment and epsilon rows are seeded beside the one overdue unpaid row).
// 12. expiry inside the warning window -> expiring_products_follow_local_window_quantity_and_ordering_rules
//     in dashboard_dates.rs (today and the inclusive 90-day boundary are returned).
// 13. expiry beyond the warning window -> expiring_products_follow_local_window_quantity_and_ordering_rules
//     in dashboard_dates.rs (day 91 is excluded at 90 and included in the large window).
// 14. stock at or below threshold -> low_stock_products_obey_threshold_order_and_inventory_rules.
// 15. stock above threshold is excluded -> low_stock_products_obey_threshold_order_and_inventory_rules
//     (16 is excluded at threshold 15).
// 16. top five customers, earliest due first -> top_upcoming_customers_and_providers_group_unpaid_records_and_sort_by_due_instant.
// 17. paid sale excluded from upcoming customers -> same test (a paid January record does not replace
//     the unpaid customer's June 2 earliest due date; the fully-paid noise-only customer is absent).
// 18. customer balance aggregates invoices and uses earliest due -> same test (amount 50, due June 2).
// 19. top five providers, earliest due first -> same test (six providers seeded; first five asserted in order).
// 20. provider balance aggregates purchases -> same test (amount 50 across two unpaid purchases).
// The changed D1 and D9 expectations above are intentional spec decisions (research R8).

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

#[test]
fn low_stock_products_obey_threshold_order_and_inventory_rules() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, "stock-a", "A").unwrap();
    common::seed_dashboard_inventory(&connection, "stock-b", "B").unwrap();
    for (id, name, inventory, quantity) in [
        ("p15", "Fifteen", "stock-a", Some(15)),
        ("p16", "Sixteen", "stock-a", Some(16)),
        ("p0", "Zero", "stock-a", None),
        ("p-expired", "Expired stock", "stock-a", Some(2)),
        ("p-other", "Other inventory", "stock-b", Some(0)),
        ("p-tie-z", "Zulu", "stock-a", Some(3)),
        ("p-tie-a", "Alpha", "stock-a", Some(3)),
    ] {
        common::seed_dashboard_product(&connection, id, name, inventory, 1.0).unwrap();
        if let Some(quantity) = quantity {
            common::seed_dashboard_batch(
                &connection,
                &format!("{id}-batch"),
                id,
                if id == "p-expired" {
                    Some((utc("2020-01-01T00:00:00Z"), common::DashboardDateForm::Zulu))
                } else {
                    None
                },
                quantity,
            )
            .unwrap();
        }
    }
    let rows = figures::low_stock_products(&connection, "stock-a", 15.0).unwrap();
    let got = rows
        .iter()
        .map(|row| (row.name.as_str(), row.total_quantity))
        .collect::<Vec<_>>();
    assert_eq!(
        got,
        vec![
            ("Zero", 0),
            ("Expired stock", 2),
            ("Alpha", 3),
            ("Zulu", 3),
            ("Fifteen", 15)
        ]
    );
    assert!(figures::low_stock_products(&connection, "stock-a", 0.0)
        .unwrap()
        .iter()
        .all(|row| row.total_quantity == 0));
    assert_eq!(
        figures::low_stock_products(&connection, "stock-a", 1e12)
            .unwrap()
            .len(),
        6
    );
    assert!(figures::low_stock_products(&connection, "stock-a", 15.0)
        .unwrap()
        .iter()
        .all(|row| row.name != "Other inventory"));
    for threshold in [-1.0, 2.5, f64::NAN] {
        let error = figures::low_stock_products(&connection, "stock-a", threshold).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidDashboardSetting);
        assert_eq!(error.detail.as_deref(), Some("threshold"));
    }
}

#[test]
fn low_stock_total_that_exceeds_i32_is_internal_error() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "A").unwrap();
    common::seed_dashboard_product(
        &connection,
        "overflow-product",
        "Overflow",
        INVENTORY_A,
        1.0,
    )
    .unwrap();
    common::seed_dashboard_batch(
        &connection,
        "overflow-1",
        "overflow-product",
        None,
        i32::MAX,
    )
    .unwrap();
    common::seed_dashboard_batch(&connection, "overflow-2", "overflow-product", None, 1).unwrap();
    let error = figures::low_stock_products(&connection, INVENTORY_A, 1e12).unwrap_err();
    assert_eq!(error.code, ErrorCode::Internal);
}

#[test]
fn top_upcoming_customers_and_providers_group_unpaid_records_and_sort_by_due_instant() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "A").unwrap();
    common::seed_dashboard_user(&connection, "top-user").unwrap();
    common::seed_dashboard_product(&connection, "top-product", "Item", INVENTORY_A, 1.0).unwrap();
    common::seed_dashboard_batch(&connection, "top-batch", "top-product", None, 0).unwrap();
    let clock = common::dashboard_clock_with_offset(
        NaiveDate::from_ymd_opt(2026, 6, 3).unwrap(),
        2 * 60 * 60,
    );
    for index in 0..6 {
        let id = format!("customer-{index}");
        let first = if index == 0 { "A" } else { "Customer" };
        let last = if index == 1 {
            "Tie"
        } else {
            &format!("{index:02}")
        };
        let phone = format!("555-{index}");
        common::seed_dashboard_customer(
            &connection,
            &id,
            INVENTORY_A,
            first,
            last,
            if index == 0 { None } else { Some(&phone) },
        )
        .unwrap();
        let due = match index {
            0 => utc("2026-06-02T22:00:00Z"),
            1 => utc("2026-06-02T22:00:00Z"),
            _ => utc(&format!("2026-06-0{}T22:00:00Z", index + 2)),
        };
        let date = utc("2026-06-01T12:00:00Z");
        let base_item = [common::DashboardItem {
            id: &format!("customer-item-{index}"),
            product_id: "top-product",
            batch_id: "top-batch",
            quantity: 1,
            unit_price: 50.0,
        }];
        if index == 0 {
            for (suffix, amount, due_value, form) in [
                (
                    "late",
                    30.0,
                    utc("2026-06-05T22:00:00Z"),
                    common::DashboardDateForm::SqliteText,
                ),
                ("early", 20.0, due, common::DashboardDateForm::Zulu),
                (
                    "paid",
                    50.0,
                    utc("2026-06-01T22:00:00Z"),
                    common::DashboardDateForm::UtcOffset,
                ),
            ] {
                let item = [common::DashboardItem {
                    id: &format!("customer-item-{index}-{suffix}"),
                    ..base_item[0]
                }];
                common::seed_dashboard_sale(
                    &connection,
                    &format!("sale-{index}-{suffix}"),
                    "top-user",
                    &id,
                    INVENTORY_A,
                    date,
                    common::DashboardDateForm::UtcOffset,
                    due_value,
                    form,
                    amount,
                    0.0,
                    &item,
                )
                .unwrap();
            }
        } else {
            common::seed_dashboard_sale(
                &connection,
                &format!("sale-{index}"),
                "top-user",
                &id,
                INVENTORY_A,
                date,
                common::DashboardDateForm::UtcOffset,
                due,
                common::DashboardDateForm::IntegerMilliseconds,
                0.0,
                0.0,
                &base_item,
            )
            .unwrap();
        }
    }
    // Remaining below epsilon and floating point noise are treated as paid.
    common::seed_dashboard_customer(
        &connection,
        "noise-customer",
        INVENTORY_A,
        "Noise",
        "Paid",
        None,
    )
    .unwrap();
    for (id, quantity, price, paid) in [("epsilon", 1, 10.0, 9.996), ("noise", 3, 0.7, 2.1)] {
        let item = [common::DashboardItem {
            id,
            product_id: "top-product",
            batch_id: "top-batch",
            quantity,
            unit_price: price,
        }];
        common::seed_dashboard_sale(
            &connection,
            &format!("noise-sale-{id}"),
            "top-user",
            "noise-customer",
            INVENTORY_A,
            utc("2026-06-01T12:00:00Z"),
            common::DashboardDateForm::Zulu,
            utc("2026-06-01T22:00:00Z"),
            common::DashboardDateForm::Zulu,
            paid,
            0.0,
            &item,
        )
        .unwrap();
    }
    for index in 0..6 {
        let id = format!("provider-{index}");
        let phone = format!("777-{index}");
        common::seed_dashboard_provider(
            &connection,
            &id,
            INVENTORY_A,
            &format!("Provider {index}"),
            if index == 0 { None } else { Some(&phone) },
        )
        .unwrap();
        let due = if index == 0 {
            utc("2026-06-02T22:00:00Z")
        } else {
            utc(&format!("2026-06-0{}T22:00:00Z", index + 2))
        };
        let item = [common::DashboardItem {
            id: &format!("provider-item-{index}"),
            product_id: "top-product",
            batch_id: "top-batch",
            quantity: 1,
            unit_price: 50.0,
        }];
        if index == 0 {
            for (suffix, amount, due_value, form) in [
                (
                    "late",
                    30.0,
                    utc("2026-06-05T22:00:00Z"),
                    common::DashboardDateForm::SqliteText,
                ),
                ("early", 20.0, due, common::DashboardDateForm::Zulu),
                (
                    "paid",
                    50.0,
                    utc("2026-06-01T22:00:00Z"),
                    common::DashboardDateForm::UtcOffset,
                ),
            ] {
                let item = [common::DashboardItem {
                    id: &format!("provider-item-{index}-{suffix}"),
                    ..item[0]
                }];
                common::seed_dashboard_purchase(
                    &connection,
                    &format!("purchase-{index}-{suffix}"),
                    "top-user",
                    &id,
                    INVENTORY_A,
                    utc("2026-06-01T12:00:00Z"),
                    common::DashboardDateForm::UtcOffset,
                    due_value,
                    form,
                    amount,
                    0.0,
                    &item,
                )
                .unwrap();
            }
        } else {
            common::seed_dashboard_purchase(
                &connection,
                &format!("purchase-{index}"),
                "top-user",
                &id,
                INVENTORY_A,
                utc("2026-06-01T12:00:00Z"),
                common::DashboardDateForm::UtcOffset,
                due,
                common::DashboardDateForm::IntegerMilliseconds,
                0.0,
                0.0,
                &item,
            )
            .unwrap();
        }
    }
    let customers =
        figures::top_upcoming_paying_customers(&connection, INVENTORY_A, &clock).unwrap();
    assert_eq!(customers.len(), 5);
    assert_eq!(customers[0].name, "A 00");
    assert_eq!(customers[0].phone, None);
    assert_eq!(customers[0].amount_due, 50.0);
    assert_eq!(customers[0].pay_due_date, "2026-06-02T22:00:00.000Z");
    assert!(!customers[0].overdue);
    assert_eq!(
        customers
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        [
            "A 00",
            "Customer Tie",
            "Customer 02",
            "Customer 03",
            "Customer 04"
        ]
    );
    assert!(customers.iter().all(|row| row.name != "Noise Paid"));
    let providers =
        figures::top_upcoming_paying_providers(&connection, INVENTORY_A, &clock).unwrap();
    assert_eq!(providers.len(), 5);
    assert_eq!(providers[0].name, "Provider 0");
    assert_eq!(providers[0].phone, None);
    assert_eq!(providers[0].amount_due, 50.0);
    assert!(!providers[0].overdue);
    assert_eq!(
        providers
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Provider 0",
            "Provider 1",
            "Provider 2",
            "Provider 3",
            "Provider 4"
        ]
    );
}

#[test]
fn upcoming_payment_overdue_uses_local_calendar_date_and_inventory_filter() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "A").unwrap();
    common::seed_dashboard_inventory(&connection, "other", "Other").unwrap();
    common::seed_dashboard_user(&connection, "date-user").unwrap();
    common::seed_dashboard_product(&connection, "date-product", "Item", INVENTORY_A, 1.0).unwrap();
    common::seed_dashboard_batch(&connection, "date-batch", "date-product", None, 0).unwrap();
    common::seed_dashboard_customer(
        &connection,
        "date-customer",
        INVENTORY_A,
        "Date",
        "Customer",
        None,
    )
    .unwrap();
    common::seed_dashboard_customer(
        &connection,
        "other-customer",
        "other",
        "Other",
        "Customer",
        None,
    )
    .unwrap();
    for (id, customer, due, form) in [
        (
            "today-a",
            "date-customer",
            utc("2026-06-09T22:00:00Z"),
            common::DashboardDateForm::UtcOffset,
        ),
        (
            "today-b",
            "date-customer",
            utc("2026-06-10T21:59:00Z"),
            common::DashboardDateForm::SqliteText,
        ),
        (
            "yesterday",
            "date-customer",
            utc("2026-06-09T21:59:00Z"),
            common::DashboardDateForm::IntegerMilliseconds,
        ),
        (
            "other",
            "other-customer",
            utc("2026-06-01T00:00:00Z"),
            common::DashboardDateForm::Zulu,
        ),
    ] {
        let item = [common::DashboardItem {
            id: &format!("{id}-item"),
            product_id: "date-product",
            batch_id: "date-batch",
            quantity: 1,
            unit_price: 10.0,
        }];
        common::seed_dashboard_sale(
            &connection,
            id,
            "date-user",
            customer,
            if customer == "other-customer" {
                "other"
            } else {
                INVENTORY_A
            },
            utc("2026-06-01T12:00:00Z"),
            common::DashboardDateForm::Zulu,
            due,
            form,
            0.0,
            0.0,
            &item,
        )
        .unwrap();
    }
    let clock = common::dashboard_clock_with_offset(
        NaiveDate::from_ymd_opt(2026, 6, 10).unwrap(),
        2 * 60 * 60,
    );
    let rows = figures::top_upcoming_paying_customers(&connection, INVENTORY_A, &clock).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].amount_due, 30.0);
    assert!(rows[0].overdue);
}

#[test]
fn financial_figures_use_paid_cash_batch_cost_and_local_overdue_rules() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "A").unwrap();
    common::seed_dashboard_user(&connection, "financial-user").unwrap();
    common::seed_dashboard_customer(
        &connection,
        "financial-customer",
        INVENTORY_A,
        "Cash",
        "Customer",
        None,
    )
    .unwrap();
    common::seed_dashboard_provider(
        &connection,
        "financial-provider",
        INVENTORY_A,
        "Cash Provider",
        None,
    )
    .unwrap();
    for (id, name, fallback) in [
        ("p-main", "Main", 4.0),
        ("p-weighted", "Weighted", 4.0),
        ("p-future", "Future cost", 9.0),
        ("p-no-purchase", "Fallback", 4.0),
        ("p-zero-cost", "Zero cost", 0.0),
        ("p-due", "Due purchases", 1.0),
    ] {
        common::seed_dashboard_product(&connection, id, name, INVENTORY_A, fallback).unwrap();
    }
    for batch in [
        "b-main",
        "b-weighted",
        "b-future",
        "b-fallback",
        "b-zero",
        "b-due",
    ] {
        let product = match batch {
            "b-main" => "p-main",
            "b-weighted" => "p-weighted",
            "b-future" => "p-future",
            "b-fallback" => "p-no-purchase",
            "b-due" => "p-due",
            _ => "p-zero-cost",
        };
        common::seed_dashboard_batch(&connection, batch, product, None, 0).unwrap();
    }
    let before = utc("2026-03-01T12:00:00Z");
    let sale_date = utc("2026-04-01T12:00:00Z");
    let after = utc("2026-05-01T12:00:00Z");
    for (id, batch, purchase_date, quantity, price) in [
        ("buy-main", "b-main", before, 3, 6.0),
        ("buy-weighted-a", "b-weighted", before, 4, 5.0),
        ("buy-weighted-b", "b-weighted", before, 6, 10.0),
        ("buy-future-before", "b-future", before, 4, 5.0),
        ("buy-future-after", "b-future", after, 6, 10.0),
    ] {
        let item = [common::DashboardItem {
            id: &format!("{id}-item"),
            product_id: match batch {
                "b-main" => "p-main",
                "b-weighted" => "p-weighted",
                _ => "p-future",
            },
            batch_id: batch,
            quantity,
            unit_price: price,
        }];
        common::seed_dashboard_purchase(
            &connection,
            id,
            "financial-user",
            "financial-provider",
            INVENTORY_A,
            purchase_date,
            common::DashboardDateForm::UtcOffset,
            after,
            common::DashboardDateForm::Zulu,
            f64::from(quantity) * price,
            0.0,
            &item,
        )
        .unwrap();
    }
    let sale_due_today = utc("2026-06-09T22:00:00Z");
    let sale_due_yesterday = utc("2026-06-09T21:59:00Z");
    let sales = [
        (
            "sale-main",
            "b-main",
            "p-main",
            3,
            10.0,
            2.0,
            3.0,
            sale_due_yesterday,
        ), // profit 10
        (
            "sale-weighted",
            "b-weighted",
            "p-weighted",
            1,
            20.0,
            0.0,
            0.0,
            sale_due_today,
        ), // weighted cost 8, profit 12
        (
            "sale-future",
            "b-future",
            "p-future",
            1,
            20.0,
            0.0,
            0.0,
            sale_due_today,
        ), // only earlier cost 5, profit 15
        (
            "sale-fallback",
            "b-fallback",
            "p-no-purchase",
            2,
            3.0,
            0.0,
            0.0,
            sale_due_today,
        ), // fallback cost 4, profit -2
        (
            "sale-zero",
            "b-zero",
            "p-zero-cost",
            1,
            5.0,
            0.0,
            0.0,
            sale_due_today,
        ), // zero cost, profit 5
        (
            "sale-no-items",
            "b-main",
            "p-main",
            0,
            0.0,
            7.0,
            0.0,
            sale_due_today,
        ), // profit -discount
        (
            "sale-epsilon",
            "b-main",
            "p-main",
            1,
            10.0,
            0.0,
            9.996,
            sale_due_yesterday,
        ),
        (
            "sale-overpaid",
            "b-main",
            "p-main",
            1,
            10.0,
            0.0,
            20.0,
            sale_due_yesterday,
        ),
    ];
    for (id, batch, product, quantity, price, discount, paid, due) in sales {
        let item_id = format!("{id}-item");
        let items = if quantity == 0 {
            Vec::new()
        } else {
            vec![common::DashboardItem {
                id: &item_id,
                product_id: product,
                batch_id: batch,
                quantity,
                unit_price: price,
            }]
        };
        common::seed_dashboard_sale(
            &connection,
            id,
            "financial-user",
            "financial-customer",
            INVENTORY_A,
            sale_date,
            common::DashboardDateForm::Zulu,
            due,
            common::DashboardDateForm::SqliteText,
            paid,
            discount,
            &items,
        )
        .unwrap();
    }
    let purchases = [
        ("due-purchase", 2, 10.0, 5.0, 0.0, sale_due_yesterday),
        ("epsilon-purchase", 1, 10.0, 9.996, 0.0, sale_due_yesterday),
        ("overpaid-purchase", 1, 10.0, 20.0, 0.0, sale_due_yesterday),
    ];
    for (id, quantity, price, paid, discount, due) in purchases {
        let item = [common::DashboardItem {
            id: &format!("{id}-item"),
            product_id: "p-due",
            batch_id: "b-due",
            quantity,
            unit_price: price,
        }];
        common::seed_dashboard_purchase(
            &connection,
            id,
            "financial-user",
            "financial-provider",
            INVENTORY_A,
            sale_date,
            common::DashboardDateForm::UtcOffset,
            due,
            common::DashboardDateForm::Zulu,
            paid,
            discount,
            &item,
        )
        .unwrap();
    }
    let clock = common::dashboard_clock_with_offset(
        NaiveDate::from_ymd_opt(2026, 6, 10).unwrap(),
        2 * 60 * 60,
    );
    assert!((figures::total_sales_amount(&connection, INVENTORY_A).unwrap() - 32.996).abs() < 1e-9);
    assert!(
        (figures::total_purchases_amount(&connection, INVENTORY_A).unwrap() - 212.996).abs() < 1e-9
    );
    let profit = figures::total_profit(&connection, INVENTORY_A).unwrap();
    assert!((profit - 41.0).abs() < 1e-9, "profit was {profit}");
    assert!((figures::due_from_customers(&connection, INVENTORY_A).unwrap() - 76.0).abs() < 1e-9);
    assert!((figures::due_to_providers(&connection, INVENTORY_A).unwrap() - 15.0).abs() < 1e-9);
    let overdue = figures::all_overdue_payments(&connection, INVENTORY_A, &clock).unwrap();
    assert_eq!(overdue.count, 1);
    assert!((overdue.total_remaining_amount - 25.0).abs() < 1e-9);
}

#[test]
fn sale_cost_uses_purchase_time_and_falls_back_for_missing_or_zero_quantity_costs() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "A").unwrap();
    common::seed_dashboard_user(&connection, "cost-user").unwrap();
    common::seed_dashboard_customer(
        &connection,
        "cost-customer",
        INVENTORY_A,
        "Cost",
        "Customer",
        None,
    )
    .unwrap();
    common::seed_dashboard_provider(
        &connection,
        "cost-provider",
        INVENTORY_A,
        "Cost Provider",
        None,
    )
    .unwrap();
    for (id, price) in [
        ("cost-exact", 7.0),
        ("cost-zero-sum", 3.0),
        ("cost-loss", 10.0),
    ] {
        common::seed_dashboard_product(&connection, id, id, INVENTORY_A, price).unwrap();
    }
    for (batch, product) in [
        ("exact-batch", "cost-exact"),
        ("zero-batch", "cost-zero-sum"),
        ("loss-batch", "cost-loss"),
    ] {
        common::seed_dashboard_batch(&connection, batch, product, None, 0).unwrap();
    }
    let instant = utc("2026-04-01T12:00:00Z");
    let purchase_item = [common::DashboardItem {
        id: "same-item",
        product_id: "cost-exact",
        batch_id: "exact-batch",
        quantity: 1,
        unit_price: 2.0,
    }];
    common::seed_dashboard_purchase(
        &connection,
        "same-purchase",
        "cost-user",
        "cost-provider",
        INVENTORY_A,
        instant,
        common::DashboardDateForm::SqliteText,
        utc("2026-12-01T00:00:00Z"),
        common::DashboardDateForm::Zulu,
        2.0,
        0.0,
        &purchase_item,
    )
    .unwrap();
    let zero_items = [
        common::DashboardItem {
            id: "zero-item-positive",
            product_id: "cost-zero-sum",
            batch_id: "zero-batch",
            quantity: 1,
            unit_price: 1.0,
        },
        common::DashboardItem {
            id: "zero-item-negative",
            product_id: "cost-zero-sum",
            batch_id: "zero-batch",
            quantity: -1,
            unit_price: 2.0,
        },
    ];
    common::seed_dashboard_purchase(
        &connection,
        "zero-purchase",
        "cost-user",
        "cost-provider",
        INVENTORY_A,
        utc("2026-03-01T00:00:00Z"),
        common::DashboardDateForm::Zulu,
        utc("2026-12-01T00:00:00Z"),
        common::DashboardDateForm::Zulu,
        -1.0,
        0.0,
        &zero_items,
    )
    .unwrap();
    let definitions = [
        ("exact-sale", "cost-exact", "exact-batch", 2, 10.0, 1.0),
        ("zero-sale", "cost-zero-sum", "zero-batch", 2, 10.0, 0.0),
        ("loss-sale", "cost-loss", "loss-batch", 1, 2.0, 0.0),
    ];
    for (id, product, batch, quantity, price, discount) in definitions {
        let item = [common::DashboardItem {
            id: &format!("{id}-item"),
            product_id: product,
            batch_id: batch,
            quantity,
            unit_price: price,
        }];
        common::seed_dashboard_sale(
            &connection,
            id,
            "cost-user",
            "cost-customer",
            INVENTORY_A,
            instant,
            common::DashboardDateForm::Zulu,
            utc("2026-12-01T00:00:00Z"),
            common::DashboardDateForm::Zulu,
            0.0,
            discount,
            &item,
        )
        .unwrap();
    }
    common::seed_dashboard_sale(
        &connection,
        "empty-sale",
        "cost-user",
        "cost-customer",
        INVENTORY_A,
        instant,
        common::DashboardDateForm::Zulu,
        utc("2026-12-01T00:00:00Z"),
        common::DashboardDateForm::Zulu,
        0.0,
        5.0,
        &[],
    )
    .unwrap();
    assert!((figures::total_profit(&connection, INVENTORY_A).unwrap() - 16.0).abs() < 1e-9);
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Purchase SET date = ?1 WHERE id = ?2",
            params![
                common::dashboard_date_value(
                    utc("2026-05-01T12:00:00Z"),
                    common::DashboardDateForm::UtcOffset
                ),
                "same-purchase"
            ],
        )
    })
    .unwrap();
    assert!((figures::total_profit(&connection, INVENTORY_A).unwrap() - 6.0).abs() < 1e-9);
}

#[test]
fn empty_inventory_financial_figures_are_zero() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    let clock = common::dashboard_clock_with_offset(
        NaiveDate::from_ymd_opt(2026, 6, 10).unwrap(),
        3 * 60 * 60,
    );
    assert_eq!(
        figures::total_sales_amount(&connection, "empty").unwrap(),
        0.0
    );
    assert_eq!(
        figures::total_purchases_amount(&connection, "empty").unwrap(),
        0.0
    );
    assert_eq!(figures::total_profit(&connection, "empty").unwrap(), 0.0);
    assert_eq!(
        figures::due_from_customers(&connection, "empty").unwrap(),
        0.0
    );
    assert_eq!(
        figures::due_to_providers(&connection, "empty").unwrap(),
        0.0
    );
    assert_eq!(
        figures::all_overdue_payments(&connection, "empty", &clock).unwrap(),
        inventory_management::dashboard::OverduePayments {
            count: 0,
            total_remaining_amount: 0.0
        }
    );
}

#[test]
fn overdue_card_uses_local_day_across_all_due_date_forms_and_utc_offsets() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "A").unwrap();
    common::seed_dashboard_user(&connection, "overdue-user").unwrap();
    common::seed_dashboard_customer(
        &connection,
        "overdue-customer",
        INVENTORY_A,
        "Overdue",
        "Customer",
        None,
    )
    .unwrap();
    common::seed_dashboard_product(&connection, "overdue-product", "Item", INVENTORY_A, 1.0)
        .unwrap();
    common::seed_dashboard_batch(&connection, "overdue-batch", "overdue-product", None, 0).unwrap();
    for offset in [2, 3] {
        let inventory = format!("overdue-{offset}");
        let customer = format!("overdue-customer-{offset}");
        let product = format!("overdue-product-{offset}");
        let batch = format!("overdue-batch-{offset}");
        common::seed_dashboard_inventory(&connection, &inventory, &inventory).unwrap();
        common::seed_dashboard_customer(
            &connection,
            &customer,
            &inventory,
            "Overdue",
            &format!("Customer {offset}"),
            None,
        )
        .unwrap();
        common::seed_dashboard_product(&connection, &product, "Item", &inventory, 1.0).unwrap();
        common::seed_dashboard_batch(&connection, &batch, &product, None, 0).unwrap();
        let (today, yesterday) = if offset == 2 {
            (utc("2026-06-09T22:30:00Z"), utc("2026-06-09T21:30:00Z"))
        } else {
            (utc("2026-06-09T21:30:00Z"), utc("2026-06-09T20:30:00Z"))
        };
        for (group, due) in [("today", today), ("yesterday", yesterday)] {
            for (index, form) in [
                common::DashboardDateForm::UtcOffset,
                common::DashboardDateForm::Zulu,
                common::DashboardDateForm::SqliteText,
                common::DashboardDateForm::IntegerMilliseconds,
            ]
            .into_iter()
            .enumerate()
            {
                let item_id = format!("{offset}-{group}-item-{index}");
                let item = [common::DashboardItem {
                    id: &item_id,
                    product_id: &product,
                    batch_id: &batch,
                    quantity: 1,
                    unit_price: 10.0,
                }];
                common::seed_dashboard_sale(
                    &connection,
                    &format!("{offset}-{group}-{index}"),
                    "overdue-user",
                    &customer,
                    &inventory,
                    utc("2026-06-01T12:00:00Z"),
                    common::DashboardDateForm::Zulu,
                    due,
                    form,
                    0.0,
                    0.0,
                    &item,
                )
                .unwrap();
            }
        }
        let clock = common::dashboard_clock_with_offset(
            NaiveDate::from_ymd_opt(2026, 6, 10).unwrap(),
            offset * 60 * 60,
        );
        let overdue = figures::all_overdue_payments(&connection, &inventory, &clock).unwrap();
        assert_eq!(overdue.count, 4, "UTC+{offset}");
        assert_eq!(overdue.total_remaining_amount, 40.0, "UTC+{offset}");
    }
}

#[test]
fn dashboard_summary_queries_use_required_inventory_and_item_indexes() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    let sale_query = format!(
        "EXPLAIN QUERY PLAN SELECT {} FROM Sale s LEFT JOIN (SELECT saleId, SUM(quantity * unitPrice) AS gross FROM SaleItem GROUP BY saleId) a ON a.saleId=s.id WHERE s.inventoryId=?1",
        sql::sale_gross_profit_expression()
    );
    let purchase_query =
        "EXPLAIN QUERY PLAN SELECT SUM(paidAmount) FROM Purchase WHERE inventoryId=?1";
    let sale_plan = explain_details(&connection, &sale_query);
    let purchase_plan = explain_details(&connection, purchase_query);
    assert_plan_uses(&sale_plan, "Sale_inventoryId_idx");
    assert_plan_uses(&sale_plan, "SaleItem_saleId_idx");
    assert_plan_uses(&sale_plan, "PurchaseItem_batchId_idx");
    assert_plan_uses(&purchase_plan, "Purchase_inventoryId_idx");

    let purchase_gross_query = "EXPLAIN QUERY PLAN SELECT SUM(a.totalCost) FROM Purchase p LEFT JOIN (SELECT purchaseId, SUM(quantity * unitPrice) AS totalCost FROM PurchaseItem GROUP BY purchaseId) a ON a.purchaseId=p.id WHERE p.inventoryId=?1";
    let purchase_gross_plan = explain_details(&connection, purchase_gross_query);
    assert_plan_uses(&purchase_gross_plan, "Purchase_inventoryId_idx");
    assert_plan_uses(&purchase_gross_plan, "PurchaseItem_purchaseId_idx");
}

fn explain_details(connection: &Connection, query: &str) -> Vec<String> {
    connection
        .prepare(query)
        .unwrap()
        .query_map([INVENTORY_A], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn assert_plan_uses(plan: &[String], index: &str) {
    assert!(
        plan.iter().any(|detail| detail.contains(index)),
        "expected query plan to use {index}; plan: {plan:#?}"
    );
}
