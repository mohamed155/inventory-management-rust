#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use chrono::{DateTime, Days, NaiveDate, Utc};
use inventory_management::dashboard::{dates, sql, ExpiredBatch, ExpiringBatch};
use inventory_management::error::ErrorCode;
use inventory_management::time;
use rusqlite::Connection;

const INVENTORY_A: &str = "default";
const INVENTORY_B: &str = "dashboard-dates-inventory-b";
const TODAY: (i32, u32, u32) = (2026, 12, 10);

fn utc(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value).unwrap().to_utc()
}

fn date_at_noon(year: i32, month: u32, day: u32) -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_utc()
}

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(TODAY.0, TODAY.1, TODAY.2).unwrap()
}

fn add_product(connection: &Connection, id: &str, name: &str, inventory_id: &str) {
    common::seed_dashboard_product(connection, id, name, inventory_id, 10.0).unwrap();
}

fn add_batch(
    connection: &Connection,
    batch_id: &str,
    product_id: &str,
    expiration: Option<(DateTime<Utc>, common::DashboardDateForm)>,
    quantity: i32,
) {
    common::seed_dashboard_batch(connection, batch_id, product_id, expiration, quantity).unwrap();
}

fn clock(offset_hours: i32) -> inventory_management::dashboard::LocalClock {
    common::dashboard_clock_with_offset(today(), offset_hours * 60 * 60)
}

#[test]
fn expiring_products_follow_local_window_quantity_and_ordering_rules() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "Default").unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_B, "Other").unwrap();

    add_product(&connection, "date-alpha", "Alpha", INVENTORY_A);
    add_batch(
        &connection,
        "batch-z",
        "date-alpha",
        Some((
            date_at_noon(2026, 12, 10),
            common::DashboardDateForm::UtcOffset,
        )),
        5,
    );
    add_batch(
        &connection,
        "batch-a",
        "date-alpha",
        Some((date_at_noon(2026, 12, 10), common::DashboardDateForm::Zulu)),
        3,
    );
    add_product(&connection, "date-beta", "Beta", INVENTORY_A);
    add_batch(
        &connection,
        "batch-beta",
        "date-beta",
        Some((
            date_at_noon(2026, 12, 10),
            common::DashboardDateForm::SqliteText,
        )),
        7,
    );
    add_product(&connection, "date-zulu", "Zulu", INVENTORY_A);
    let day_90 = today().checked_add_days(Days::new(90)).unwrap();
    add_batch(
        &connection,
        "batch-day-90",
        "date-zulu",
        Some((
            day_90.and_hms_opt(12, 0, 0).unwrap().and_utc(),
            common::DashboardDateForm::IntegerMilliseconds,
        )),
        1,
    );
    add_product(&connection, "date-yesterday", "Yesterday", INVENTORY_A);
    add_batch(
        &connection,
        "batch-yesterday",
        "date-yesterday",
        Some((
            date_at_noon(2026, 12, 9),
            common::DashboardDateForm::UtcOffset,
        )),
        2,
    );
    add_product(&connection, "date-zero", "Zero", INVENTORY_A);
    add_batch(
        &connection,
        "batch-zero",
        "date-zero",
        Some((
            date_at_noon(2026, 12, 10),
            common::DashboardDateForm::UtcOffset,
        )),
        0,
    );
    add_product(&connection, "date-no-expiry", "No expiry", INVENTORY_A);
    add_batch(&connection, "batch-no-expiry", "date-no-expiry", None, 4);
    add_product(&connection, "date-day-91", "Day 91", INVENTORY_A);
    let day_91 = today().checked_add_days(Days::new(91)).unwrap();
    add_batch(
        &connection,
        "batch-day-91",
        "date-day-91",
        Some((
            day_91.and_hms_opt(12, 0, 0).unwrap().and_utc(),
            common::DashboardDateForm::UtcOffset,
        )),
        1,
    );
    add_product(
        &connection,
        "date-other-inventory",
        "Other inventory",
        INVENTORY_B,
    );
    add_batch(
        &connection,
        "batch-other-inventory",
        "date-other-inventory",
        Some((
            date_at_noon(2026, 12, 10),
            common::DashboardDateForm::UtcOffset,
        )),
        1,
    );

    let results = dates::expiring_products(&connection, INVENTORY_A, 90.0, &clock(2)).unwrap();
    assert_eq!(
        results,
        vec![
            ExpiringBatch {
                name: "Alpha".to_owned(),
                expiration_date: time::to_bridge(date_at_noon(2026, 12, 10)),
                quantity: 3,
            },
            ExpiringBatch {
                name: "Alpha".to_owned(),
                expiration_date: time::to_bridge(date_at_noon(2026, 12, 10)),
                quantity: 5,
            },
            ExpiringBatch {
                name: "Beta".to_owned(),
                expiration_date: time::to_bridge(date_at_noon(2026, 12, 10)),
                quantity: 7,
            },
            ExpiringBatch {
                name: "Zulu".to_owned(),
                expiration_date: time::to_bridge(day_90.and_hms_opt(12, 0, 0).unwrap().and_utc(),),
                quantity: 1,
            },
        ]
    );

    let today_only = dates::expiring_products(&connection, INVENTORY_A, 0.0, &clock(3)).unwrap();
    assert_eq!(today_only.len(), 3);
    assert!(today_only.iter().all(|batch| batch.name != "Yesterday"));
    let large_window = dates::expiring_products(&connection, INVENTORY_A, 1e12, &clock(2)).unwrap();
    assert!(large_window.iter().any(|batch| batch.name == "Day 91"));
    assert!(large_window.iter().all(|batch| batch.name != "Yesterday"));
}

#[test]
fn expiring_and_expired_products_treat_all_stored_forms_as_local_calendar_days() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "Default").unwrap();
    let forms = [
        common::DashboardDateForm::UtcOffset,
        common::DashboardDateForm::Zulu,
        common::DashboardDateForm::SqliteText,
        common::DashboardDateForm::IntegerMilliseconds,
    ];
    for (index, form) in forms.into_iter().enumerate() {
        let product_id = format!("form-product-{index}");
        let product_name = format!("Form {index}");
        add_product(&connection, &product_id, &product_name, INVENTORY_A);
        add_batch(
            &connection,
            &format!("today-form-batch-{index}"),
            &product_id,
            Some((date_at_noon(2026, 12, 10), form)),
            1,
        );
        let yesterday_product_id = format!("yesterday-form-product-{index}");
        let yesterday_product_name = format!("Yesterday form {index}");
        add_product(
            &connection,
            &yesterday_product_id,
            &yesterday_product_name,
            INVENTORY_A,
        );
        add_batch(
            &connection,
            &format!("yesterday-form-batch-{index}"),
            &yesterday_product_id,
            Some((date_at_noon(2026, 12, 9), form)),
            1,
        );
    }

    for offset in [2, 3] {
        let local_clock = clock(offset);
        let expiring =
            dates::expiring_products(&connection, INVENTORY_A, 0.0, &local_clock).unwrap();
        assert_eq!(
            expiring.len(),
            4,
            "UTC+{offset}: all four forms expire today"
        );
        assert!(expiring
            .iter()
            .all(|row| !row.name.starts_with("Yesterday")));
        let expired = dates::expired_products(&connection, INVENTORY_A, &local_clock).unwrap();
        assert_eq!(
            expired.len(),
            4,
            "UTC+{offset}: all four forms expired yesterday"
        );
        assert!(expired.iter().all(|row| row.days_since_expiry == 1));
        assert!(expired.iter().all(|row| row.name.starts_with("Yesterday")));
    }
}

#[test]
fn expired_products_list_oldest_first_and_exclude_empty_or_current_batches() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "Default").unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_B, "Other").unwrap();
    add_product(&connection, "expired-alpha", "Alpha", INVENTORY_A);
    add_batch(
        &connection,
        "expired-alpha-z",
        "expired-alpha",
        Some((
            date_at_noon(2026, 12, 1),
            common::DashboardDateForm::UtcOffset,
        )),
        5,
    );
    add_batch(
        &connection,
        "expired-alpha-a",
        "expired-alpha",
        Some((date_at_noon(2026, 12, 1), common::DashboardDateForm::Zulu)),
        3,
    );
    add_product(&connection, "expired-beta", "Beta", INVENTORY_A);
    add_batch(
        &connection,
        "expired-beta-yesterday",
        "expired-beta",
        Some((
            date_at_noon(2026, 12, 9),
            common::DashboardDateForm::SqliteText,
        )),
        2,
    );
    add_product(&connection, "expired-zero", "Zero", INVENTORY_A);
    add_batch(
        &connection,
        "expired-zero-batch",
        "expired-zero",
        Some((
            date_at_noon(2026, 12, 1),
            common::DashboardDateForm::UtcOffset,
        )),
        0,
    );
    add_product(&connection, "expired-today", "Today", INVENTORY_A);
    add_batch(
        &connection,
        "expired-today-batch",
        "expired-today",
        Some((
            date_at_noon(2026, 12, 10),
            common::DashboardDateForm::UtcOffset,
        )),
        1,
    );
    add_product(&connection, "expired-other", "Other", INVENTORY_B);
    add_batch(
        &connection,
        "expired-other-batch",
        "expired-other",
        Some((
            date_at_noon(2026, 12, 1),
            common::DashboardDateForm::UtcOffset,
        )),
        1,
    );

    let results: Vec<ExpiredBatch> =
        dates::expired_products(&connection, INVENTORY_A, &clock(2)).unwrap();
    assert_eq!(
        results
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        ["Alpha", "Alpha", "Beta"]
    );
    assert_eq!(
        results.iter().map(|row| row.quantity).collect::<Vec<_>>(),
        [3, 5, 2]
    );
    assert_eq!(
        results
            .iter()
            .map(|row| row.days_since_expiry)
            .collect::<Vec<_>>(),
        [9, 9, 1]
    );
    assert_eq!(
        results[2].expiration_date,
        time::to_bridge(date_at_noon(2026, 12, 9))
    );
    assert!(
        dates::expired_products(&connection, "no-such-inventory", &clock(2))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn expiring_products_reject_quantities_that_do_not_fit_the_bridge_integer() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed_dashboard_inventory(&connection, INVENTORY_A, "Default").unwrap();
    add_product(
        &connection,
        "date-large-quantity",
        "Large quantity",
        INVENTORY_A,
    );
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt)
             VALUES (?1, ?2, NULL, ?3, ?4, ?3)",
            rusqlite::params![
                "batch-large-quantity",
                "date-large-quantity",
                "2026-12-10T12:00:00.000+00:00",
                i64::from(i32::MAX) + 1,
            ],
        ))
        .unwrap();

    let error = dates::expiring_products(&connection, INVENTORY_A, 0.0, &clock(2)).unwrap_err();
    assert_eq!(error.code, ErrorCode::Internal);
}

#[test]
fn expiring_products_reject_invalid_windows_with_field_detail() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    let clock = clock(2);
    for invalid in [-1.0, 2.5, f64::NAN] {
        let error =
            dates::expiring_products(&connection, INVENTORY_A, invalid, &clock).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidDashboardSetting);
        assert_eq!(error.detail.as_deref(), Some("days"));
    }
}

fn seed_monthly_records(connection: &Connection) {
    common::seed_dashboard_inventory(connection, INVENTORY_A, "Default").unwrap();
    common::seed_dashboard_user(connection, "monthly-user").unwrap();
    common::seed_dashboard_customer(
        connection,
        "monthly-customer",
        INVENTORY_A,
        "Monthly",
        "Customer",
        None,
    )
    .unwrap();
    common::seed_dashboard_provider(
        connection,
        "monthly-provider",
        INVENTORY_A,
        "Monthly Provider",
        None,
    )
    .unwrap();

    for (product_id, batch_id, name, unit_price) in [
        ("monthly-product-jan", "monthly-batch-jan", "January", 9.0),
        ("monthly-product-mar", "monthly-batch-mar", "March", 1.0),
        ("monthly-product-apr", "monthly-batch-apr", "April", 6.0),
        ("monthly-product-jul", "monthly-batch-jul", "July", 5.0),
    ] {
        common::seed_dashboard_product(connection, product_id, name, INVENTORY_A, unit_price)
            .unwrap();
        common::seed_dashboard_batch(connection, batch_id, product_id, None, 100).unwrap();
    }

    let dec_item = [common::DashboardItem {
        id: "monthly-item-dec-cost",
        product_id: "monthly-product-jan",
        batch_id: "monthly-batch-jan",
        quantity: 2,
        unit_price: 5.0,
    }];
    common::seed_dashboard_purchase(
        connection,
        "monthly-purchase-dec-cost",
        "monthly-user",
        "monthly-provider",
        INVENTORY_A,
        utc("2025-12-01T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        utc("2025-12-02T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        0.0,
        0.0,
        &dec_item,
    )
    .unwrap();
    let feb_item = [common::DashboardItem {
        id: "monthly-item-feb-cost",
        product_id: "monthly-product-mar",
        batch_id: "monthly-batch-mar",
        quantity: 4,
        unit_price: 6.0,
    }];
    common::seed_dashboard_purchase(
        connection,
        "monthly-purchase-feb-cost",
        "monthly-user",
        "monthly-provider",
        INVENTORY_A,
        utc("2026-02-01T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        utc("2026-02-02T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        0.0,
        0.0,
        &feb_item,
    )
    .unwrap();
    let apr_item = [common::DashboardItem {
        id: "monthly-item-apr-only",
        product_id: "monthly-product-apr",
        batch_id: "monthly-batch-apr",
        quantity: 3,
        unit_price: 6.0,
    }];
    common::seed_dashboard_purchase(
        connection,
        "monthly-purchase-apr-only",
        "monthly-user",
        "monthly-provider",
        INVENTORY_A,
        utc("2026-04-05T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        utc("2026-04-06T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        17.0,
        0.0,
        &apr_item,
    )
    .unwrap();
    let may_item = [common::DashboardItem {
        id: "monthly-item-may-cost",
        product_id: "monthly-product-jul",
        batch_id: "monthly-batch-jul",
        quantity: 1,
        unit_price: 5.0,
    }];
    common::seed_dashboard_purchase(
        connection,
        "monthly-purchase-may-cost",
        "monthly-user",
        "monthly-provider",
        INVENTORY_A,
        utc("2026-05-01T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        utc("2026-05-02T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        0.0,
        0.0,
        &may_item,
    )
    .unwrap();

    let january_item = [common::DashboardItem {
        id: "monthly-item-jan-sale",
        product_id: "monthly-product-jan",
        batch_id: "monthly-batch-jan",
        quantity: 1,
        unit_price: 11.0,
    }];
    common::seed_dashboard_sale(
        connection,
        "monthly-sale-jan",
        "monthly-user",
        "monthly-customer",
        INVENTORY_A,
        utc("2025-12-31T22:30:00Z"),
        common::DashboardDateForm::UtcOffset,
        utc("2026-01-10T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        4.0,
        0.0,
        &january_item,
    )
    .unwrap();

    let march_forms = [
        common::DashboardDateForm::UtcOffset,
        common::DashboardDateForm::Zulu,
        common::DashboardDateForm::SqliteText,
        common::DashboardDateForm::IntegerMilliseconds,
    ];
    for (index, form) in march_forms.into_iter().enumerate() {
        let item = [common::DashboardItem {
            id: [
                "monthly-item-mar-1",
                "monthly-item-mar-2",
                "monthly-item-mar-3",
                "monthly-item-mar-4",
            ][index],
            product_id: "monthly-product-mar",
            batch_id: "monthly-batch-mar",
            quantity: 1,
            unit_price: 15.0,
        }];
        common::seed_dashboard_sale(
            connection,
            [
                "monthly-sale-mar-1",
                "monthly-sale-mar-2",
                "monthly-sale-mar-3",
                "monthly-sale-mar-4",
            ][index],
            "monthly-user",
            "monthly-customer",
            INVENTORY_A,
            utc("2026-02-28T22:30:00Z"),
            form,
            utc("2026-03-10T12:00:00Z"),
            common::DashboardDateForm::UtcOffset,
            (index + 1) as f64,
            0.0,
            &item,
        )
        .unwrap();
    }

    let july_item = [common::DashboardItem {
        id: "monthly-item-jul-sale",
        product_id: "monthly-product-jul",
        batch_id: "monthly-batch-jul",
        quantity: 1,
        unit_price: 20.0,
    }];
    common::seed_dashboard_sale(
        connection,
        "monthly-sale-jul",
        "monthly-user",
        "monthly-customer",
        INVENTORY_A,
        utc("2026-06-30T21:30:00Z"),
        common::DashboardDateForm::UtcOffset,
        utc("2026-07-10T12:00:00Z"),
        common::DashboardDateForm::UtcOffset,
        15.0,
        0.0,
        &july_item,
    )
    .unwrap();
}

#[test]
fn monthly_chart_data_groups_local_months_cash_and_profit() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    seed_monthly_records(&connection);
    let seasonal_clock = common::dashboard_clock_two_season(today());

    let points = dates::monthly_chart_data(&connection, INVENTORY_A, &seasonal_clock).unwrap();
    assert_eq!(
        points
            .iter()
            .map(|point| point.month.as_str())
            .collect::<Vec<_>>(),
        ["2025-12", "2026-01", "2026-02", "2026-03", "2026-04", "2026-05", "2026-07"]
    );
    assert_eq!(points[1].sales, 4.0);
    assert_eq!(points[1].profit, 6.0);
    assert_eq!(points[2].sales, 0.0);
    assert_eq!(points[2].purchases, 0.0);
    assert_eq!(points[3].sales, 10.0);
    assert_eq!(points[3].purchases, 0.0);
    assert_eq!(points[3].profit, 36.0);
    assert_eq!(points[4].sales, 0.0);
    assert_eq!(points[4].purchases, 17.0);
    assert_eq!(points[4].profit, 0.0);
    assert_eq!(points[6].sales, 15.0);
    assert_eq!(points[6].profit, 15.0);

    let (_empty_path, empty_db) = common::dashboard_fresh_db().unwrap();
    let empty_connection = empty_db.0.lock().unwrap();
    let empty =
        dates::monthly_chart_data(&empty_connection, "no-such-inventory", &seasonal_clock).unwrap();
    assert!(empty.is_empty());
}

#[test]
fn monthly_chart_data_replays_fixture_cash_totals_and_month_keys_with_utc_clock() {
    let (_path, db) = common::dashboard_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::dashboard_golden().unwrap();
    let utc_clock = common::dashboard_clock_with_offset(today(), 0);
    for inventory in golden["inventories"].as_array().unwrap() {
        let inventory_id = inventory["id"].as_str().unwrap();
        let points = dates::monthly_chart_data(&connection, inventory_id, &utc_clock).unwrap();
        let expected_months = inventory["monthly"].as_array().unwrap();
        assert_eq!(points.len(), expected_months.len(), "{inventory_id}");
        for (point, expected) in points.iter().zip(expected_months) {
            assert_eq!(
                point.month,
                expected["month"].as_str().unwrap(),
                "{inventory_id}"
            );
            assert_eq!(
                point.sales - expected["salesDiscount"].as_f64().unwrap(),
                expected["sales"].as_f64().unwrap(),
                "{inventory_id} {} sales, applying D1",
                point.month
            );
            assert_eq!(
                point.purchases,
                expected["purchases"].as_f64().unwrap(),
                "{inventory_id} {} purchases",
                point.month
            );
        }
    }
}

#[test]
fn monthly_profit_query_uses_the_purchase_item_batch_index() {
    let (_path, db) = common::dashboard_fresh_db().unwrap();
    let connection = db.0.lock().unwrap();
    let query = format!(
        "EXPLAIN QUERY PLAN
         SELECT s.date, s.paidAmount, {}
         FROM Sale s
         LEFT JOIN (SELECT saleId, SUM(quantity * unitPrice) AS gross FROM SaleItem GROUP BY saleId) a
           ON a.saleId = s.id
         WHERE s.inventoryId = ?1",
        sql::sale_gross_profit_expression()
    );
    let mut statement = connection.prepare(&query).unwrap();
    let details = statement
        .query_map([INVENTORY_A], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(
        details
            .iter()
            .any(|detail| detail.contains("PurchaseItem_batchId_idx")),
        "monthly sale-cost lookup should use PurchaseItem(batchId): {details:?}"
    );
}
