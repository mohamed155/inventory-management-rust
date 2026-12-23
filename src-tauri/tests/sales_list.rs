#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use inventory_management::contacts::SortDirection;
use inventory_management::error::ErrorCode;
use inventory_management::products::DayRange;
use inventory_management::sales::list;
use inventory_management::sales::{SaleFilter, SaleListParams, SaleRow, SaleSort, SaleStatus};
use rusqlite::{params_from_iter, Connection};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Golden {
    inventories: Vec<GoldenInventory>,
    list_cases: Vec<GoldenListCase>,
    item_cases: Vec<GoldenItemCase>,
    customer_history: Vec<GoldenCustomerHistory>,
}

#[derive(Debug, Deserialize)]
struct GoldenInventory {
    id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenListCase {
    inventory_id: String,
    params: Value,
    expected_rows: Vec<GoldenListRow>,
    total: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenListRow {
    id: String,
    date: String,
    sold_by: String,
    customer_name: String,
    items_count: i32,
    gross: f64,
    total_cost: f64,
    paid_amount: f64,
    discount: f64,
    remaining_cost: f64,
    status: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenItemCase {
    sale_id: String,
    expected_rows: Vec<GoldenItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenItem {
    id: String,
    sale_id: String,
    product_id: String,
    batch_id: String,
    quantity: i32,
    unit_price: f64,
    name: String,
    description: Option<String>,
    is_expirable: bool,
    inventory_id: String,
    updated_at: String,
    production_date: Option<String>,
    expiration_date: Option<String>,
    created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenCustomerHistory {
    inventory_id: String,
    customer_id: String,
    sales: Vec<GoldenCustomerSale>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenCustomerSale {
    id: String,
    date: String,
    pay_due_date: String,
    total_cost: f64,
    paid_amount: f64,
    remaining_cost: f64,
    status: String,
    items: Vec<GoldenCustomerSaleItem>,
}

#[derive(Debug, Deserialize)]
struct GoldenCustomerSaleItem {
    name: String,
    quantity: i32,
}

fn fixture() -> (std::path::PathBuf, inventory_management::db::Db, Golden) {
    let (path, db) = common::sales_fixture().unwrap();
    let golden = serde_json::from_value(common::sales_golden().unwrap()).unwrap();
    (path, db, golden)
}

fn from_golden(value: &Value) -> SaleListParams {
    serde_json::from_value(value.clone()).unwrap()
}

fn ids(rows: &[SaleRow]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

fn status_name(status: SaleStatus) -> &'static str {
    match status {
        SaleStatus::Paid => "paid",
        SaleStatus::Partial => "partial",
    }
}

fn assert_close(actual: f64, expected: f64, context: &str) {
    assert!(
        (actual - expected).abs() < 0.005,
        "{context}: actual {actual}, expected {expected}"
    );
}

fn plan_details(connection: &Connection, sql: &str, parameters: &[&str]) -> Vec<String> {
    let mut statement = connection.prepare(sql).unwrap();
    statement
        .query_map(params_from_iter(parameters.iter()), |row| {
            row.get::<_, String>(3)
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn params_with(
    filter: SaleFilter,
    sort: Option<SaleSort>,
    direction: Option<SortDirection>,
    page: u32,
) -> SaleListParams {
    SaleListParams {
        page,
        sort,
        direction,
        filter,
    }
}

fn all_rows(connection: &Connection, inventory_id: &str, filter: SaleFilter) -> Vec<SaleRow> {
    let mut result = Vec::new();
    for page in 1..=20 {
        let page_result = list::list_paginated(
            connection,
            inventory_id,
            &params_with(filter.clone(), None, None, page),
        )
        .unwrap();
        let total = page_result.total as usize;
        result.extend(page_result.data);
        if result.len() >= total {
            break;
        }
    }
    result
}

#[test]
fn paginated_sales_replay_every_golden_case_and_computed_row() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    assert_eq!(golden.inventories.len(), 2);
    assert_eq!(golden.list_cases.len(), 609);

    for case in &golden.list_cases {
        let actual =
            list::list_paginated(&connection, &case.inventory_id, &from_golden(&case.params))
                .unwrap();
        assert_eq!(
            ids(&actual.data),
            case.expected_rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            "{}",
            case.params
        );
        assert_eq!(
            actual.total,
            i32::try_from(case.total).unwrap(),
            "{}",
            case.params
        );
        for (row, expected) in actual.data.iter().zip(&case.expected_rows) {
            assert_eq!(row.date, expected.date, "{}", case.params);
            assert_eq!(row.sold_by, expected.sold_by, "{}", case.params);
            assert_eq!(row.customer_name, expected.customer_name, "{}", case.params);
            assert_eq!(row.items_count, expected.items_count, "{}", case.params);
            assert_close(row.gross, expected.gross, "gross");
            assert_close(row.total_cost, expected.total_cost, "totalCost");
            assert_close(row.paid_amount, expected.paid_amount, "paidAmount");
            assert_close(row.discount, expected.discount, "discount");
            assert_close(row.remaining_cost, expected.remaining_cost, "remainingCost");
            assert_eq!(status_name(row.status), expected.status, "{}", case.params);
            let shape = serde_json::to_value(row).unwrap();
            assert!(shape.get("user").is_none());
            assert!(shape.get("customer").is_none());
            assert!(shape.get("_count").is_none());
        }
    }
    let page_one = list::list_paginated(
        &connection,
        &golden.inventories[0].id,
        &params_with(SaleFilter::default(), None, None, 1),
    )
    .unwrap();
    assert_eq!(page_one.data.len(), 10);
    assert_eq!(page_one.total, 30);
}

#[test]
fn computed_sales_sorts_continue_across_pages_with_ties_in_both_directions() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    for property in [
        SaleSort::ItemsCount,
        SaleSort::TotalCost,
        SaleSort::RemainingCost,
    ] {
        for direction in [SortDirection::Asc, SortDirection::Desc] {
            let cases = golden
                .list_cases
                .iter()
                .filter(|case| {
                    let params = from_golden(&case.params);
                    case.inventory_id == golden.inventories[0].id
                        && params.sort == Some(property)
                        && params.direction == Some(direction)
                        && params.filter == SaleFilter::default()
                })
                .collect::<Vec<_>>();
            assert_eq!(cases.len(), 3, "sort {property:?} {direction:?}");
            let mut expected = Vec::new();
            for case in &cases {
                expected.extend(case.expected_rows.iter().map(|row| row.id.clone()));
            }
            let mut actual = Vec::new();
            for page in 1..=u32::try_from(cases.len()).unwrap() {
                let result = list::list_paginated(
                    &connection,
                    &golden.inventories[0].id,
                    &params_with(SaleFilter::default(), Some(property), Some(direction), page),
                )
                .unwrap();
                actual.extend(result.data.into_iter().map(|row| row.id));
            }
            assert_eq!(actual, expected, "sort {property:?} {direction:?}");
        }
    }
}

#[test]
fn sales_filters_apply_zero_values_wildcards_status_and_inventory_scope() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    let inventory_a = &golden.inventories[0].id;
    let inventory_b = &golden.inventories[1].id;

    let dated = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            date: Some(DayRange {
                from: "2026-06-09T21:00:00.000Z".to_owned(),
                to: "2026-06-10T20:59:59.999Z".to_owned(),
            }),
            ..SaleFilter::default()
        },
    );
    assert!(dated.iter().any(|row| row.id == "sales-a-001"));
    assert!(dated.iter().any(|row| row.id == "sales-a-002"));
    assert!(dated.iter().any(|row| row.id == "sales-a-003"));
    assert!(!dated.iter().any(|row| row.id == "sales-a-004"));

    let latin = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            customer_name: Some("FIXTURE".to_owned()),
            ..SaleFilter::default()
        },
    );
    assert!(!latin.is_empty());
    assert!(latin
        .iter()
        .all(|row| row.customer_name.contains("Fixture")));
    let latin_last_name = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            customer_name: Some("BUYER ONE".to_owned()),
            ..SaleFilter::default()
        },
    );
    assert!(!latin_last_name.is_empty());
    assert!(latin_last_name
        .iter()
        .all(|row| row.customer_name == "Fixture Buyer One"));
    let arabic = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            customer_name: Some("سع".to_owned()),
            ..SaleFilter::default()
        },
    );
    assert!(!arabic.is_empty());
    assert!(arabic.iter().all(|row| row.customer_name.contains("سعيد")));
    for wildcard in ["%", "_"] {
        assert_eq!(
            all_rows(
                &connection,
                inventory_a,
                SaleFilter {
                    customer_name: Some(wildcard.to_owned()),
                    ..SaleFilter::default()
                },
            )
            .len(),
            30,
            "LIKE wildcard {wildcard}"
        );
    }

    let no_items = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            items_count: Some(0),
            ..SaleFilter::default()
        },
    );
    assert_eq!(ids(&no_items), ["sales-a-030"]);
    let discounted_total = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            total_cost: Some(9.0),
            ..SaleFilter::default()
        },
    );
    assert!(discounted_total
        .iter()
        .any(|row| row.id == "sales-a-006" && row.total_cost == 9.0));
    assert!(all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            total_cost: Some(0.0),
            ..SaleFilter::default()
        },
    )
    .is_empty());
    assert!(!all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            paid_amount: Some(0.0),
            ..SaleFilter::default()
        },
    )
    .is_empty());
    let remaining_zero = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            remaining_cost: Some(0.0),
            ..SaleFilter::default()
        },
    );
    assert!(remaining_zero.iter().any(|row| row.id == "sales-a-001"));
    assert!(remaining_zero.iter().any(|row| row.id == "sales-a-007"));

    let paid = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            status: Some(SaleStatus::Paid),
            ..SaleFilter::default()
        },
    );
    assert!(!paid.is_empty());
    assert!(paid.iter().all(|row| row.status == SaleStatus::Paid));
    let partial = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            status: Some(SaleStatus::Partial),
            ..SaleFilter::default()
        },
    );
    assert!(!partial.is_empty());
    assert!(partial.iter().all(|row| row.status == SaleStatus::Partial));

    let combined = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            date: Some(DayRange {
                from: "2026-06-09T21:00:00.000Z".to_owned(),
                to: "2026-06-10T20:59:59.999Z".to_owned(),
            }),
            customer_name: Some("Fixture".to_owned()),
            ..SaleFilter::default()
        },
    );
    assert!(combined
        .iter()
        .all(|row| dated.iter().any(|date| date.id == row.id)));
    let second_combined = all_rows(
        &connection,
        inventory_a,
        SaleFilter {
            customer_name: Some("Fixture".to_owned()),
            status: Some(SaleStatus::Paid),
            ..SaleFilter::default()
        },
    );
    assert!(second_combined
        .iter()
        .all(|row| row.status == SaleStatus::Paid));

    let rows_a = all_rows(&connection, inventory_a, SaleFilter::default());
    let rows_b = all_rows(&connection, inventory_b, SaleFilter::default());
    assert_eq!(rows_a.len(), 30);
    assert_eq!(rows_b.len(), 5);
    assert!(rows_a.iter().all(|row| row.id.starts_with("sales-a-")));
    assert!(rows_b.iter().all(|row| row.id.starts_with("sales-b-")));
}

#[test]
fn sales_money_filters_use_cent_tolerance_and_discounted_paid_status() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('sales-cent-tolerance', 'sales-user-a', 'sales-customer-a-001', 'default', ?1, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
        [0.1_f64 + 0.2_f64],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('sales-cent-tolerance-item', 'sales-cent-tolerance', 'sales-product-a', 'sales-batch-a-valid-1', 3, 0.1)",
        [],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('sales-cent-remaining', 'sales-user-a', 'sales-customer-a-001', 'default', 0, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
        [],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('sales-cent-remaining-item', 'sales-cent-remaining', 'sales-product-a', 'sales-batch-a-valid-1', 3, 0.1)",
        [],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('sales-cent-positive-status', 'sales-user-a', 'sales-customer-a-001', 'default', 0, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
        [],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('sales-cent-positive-status-item', 'sales-cent-positive-status', 'sales-product-a', 'sales-batch-a-valid-1', 1, 0.001)",
        [],
    )).unwrap();

    for filter in [
        SaleFilter {
            total_cost: Some(0.3),
            ..SaleFilter::default()
        },
        SaleFilter {
            paid_amount: Some(0.3),
            ..SaleFilter::default()
        },
    ] {
        let result = all_rows(&connection, &golden.inventories[0].id, filter);
        assert!(result.iter().any(|row| row.id == "sales-cent-tolerance"));
    }
    let remaining = all_rows(
        &connection,
        &golden.inventories[0].id,
        SaleFilter {
            remaining_cost: Some(0.3),
            ..SaleFilter::default()
        },
    );
    assert!(remaining.iter().any(|row| row.id == "sales-cent-remaining"));
    let cent_paid = all_rows(
        &connection,
        &golden.inventories[0].id,
        SaleFilter {
            status: Some(SaleStatus::Paid),
            remaining_cost: Some(0.0),
            ..SaleFilter::default()
        },
    );
    assert!(cent_paid.iter().any(|row| row.id == "sales-cent-tolerance"));
    let paid_with_small_positive = all_rows(
        &connection,
        &golden.inventories[0].id,
        SaleFilter {
            status: Some(SaleStatus::Paid),
            ..SaleFilter::default()
        },
    );
    assert!(paid_with_small_positive
        .iter()
        .any(|row| row.id == "sales-cent-positive-status"));

    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Sale SET paidAmount = 9 WHERE id = 'sales-a-006'",
            [],
        )
    })
    .unwrap();
    let updated = all_rows(
        &connection,
        &golden.inventories[0].id,
        SaleFilter {
            status: Some(SaleStatus::Paid),
            ..SaleFilter::default()
        },
    );
    let discounted_fully_paid = updated.iter().find(|row| row.id == "sales-a-006").unwrap();
    assert_eq!(discounted_fully_paid.total_cost, 9.0);
    assert_eq!(discounted_fully_paid.status, SaleStatus::Paid);
}

#[test]
fn invalid_sales_list_page_and_unknown_params_are_rejected() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    let error = list::list_paginated(
        &connection,
        &golden.inventories[0].id,
        &params_with(SaleFilter::default(), None, None, 0),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Internal);

    let unknown = serde_json::json!({ "page": 1, "filter": {}, "unexpected": true });
    assert!(serde_json::from_value::<SaleListParams>(unknown).is_err());
}

#[test]
fn total_cost_sort_uses_the_inventory_index_and_grouped_sales_join() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    let plan = plan_details(
        &connection,
        "EXPLAIN QUERY PLAN SELECT s.id FROM Sale s LEFT JOIN (SELECT saleId, COUNT(*) AS itemsCount, SUM(unitPrice * quantity) AS gross FROM SaleItem WHERE 1=1 GROUP BY saleId) AS a ON a.saleId = s.id WHERE s.inventoryId = ?1 ORDER BY (COALESCE(a.gross, 0) - s.discount) ASC, s.rowid ASC LIMIT 10 OFFSET 0",
        &[&golden.inventories[0].id],
    );
    assert_eq!(
        plan,
        [
            "MATERIALIZE a",
            "SCAN SaleItem USING INDEX SaleItem_saleId_idx",
            "SEARCH s USING INDEX Sale_inventoryId_idx (inventoryId=?)",
            "BLOOM FILTER ON a (saleId=?)",
            "SEARCH a USING AUTOMATIC COVERING INDEX (saleId=?) LEFT-JOIN",
            "USE TEMP B-TREE FOR ORDER BY",
        ]
    );
}

#[test]
fn sale_items_replay_every_golden_case_as_flat_merged_rows() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    assert_eq!(golden.item_cases.len(), 35);
    for case in &golden.item_cases {
        let actual = list::get_sale_items(&connection, &case.sale_id).unwrap();
        assert_eq!(
            actual.len(),
            case.expected_rows.len(),
            "sale {}",
            case.sale_id
        );
        let sale_inventory: String = connection
            .query_row(
                "SELECT inventoryId FROM Sale WHERE id = ?1",
                [&case.sale_id],
                |row| row.get(0),
            )
            .unwrap();
        for (row, expected) in actual.iter().zip(&case.expected_rows) {
            assert_eq!(row.id, expected.id);
            assert_eq!(row.sale_id, expected.sale_id);
            assert_eq!(row.product_id, expected.product_id);
            assert_eq!(row.batch_id, expected.batch_id);
            assert_eq!(row.quantity, expected.quantity);
            assert_close(row.unit_price, expected.unit_price, "item.unitPrice");
            assert_eq!(row.name, expected.name);
            assert_eq!(row.description, expected.description);
            assert_eq!(row.is_expirable, expected.is_expirable);
            assert_eq!(row.inventory_id, expected.inventory_id);
            assert_eq!(row.inventory_id, sale_inventory);
            assert_eq!(row.updated_at, expected.updated_at);
            assert_eq!(row.production_date, expected.production_date);
            assert_eq!(row.expiration_date, expected.expiration_date);
            assert_eq!(row.created_at, expected.created_at);
            let shape = serde_json::to_value(row).unwrap();
            assert!(shape.get("product").is_none());
            assert!(shape.get("batch").is_none());
        }
    }
    assert!(list::get_sale_items(&connection, "unknown-sale")
        .unwrap()
        .is_empty());
}

#[test]
fn sale_items_query_uses_the_sale_id_index() {
    let (_path, db, _) = fixture();
    let connection = db.0.lock().unwrap();
    let plan = plan_details(
        &connection,
        "EXPLAIN QUERY PLAN SELECT i.id, i.saleId, i.productId, i.batchId, i.quantity, i.unitPrice, p.name, p.description, p.isExpirable, p.inventoryId, p.updatedAt, b.productionDate, b.expirationDate, b.createdAt FROM SaleItem i JOIN Product p ON p.id = i.productId JOIN ProductBatch b ON b.id = i.batchId WHERE i.saleId = ?1",
        &["sales-a-001"],
    );
    assert_eq!(
        plan,
        [
            "SEARCH i USING INDEX SaleItem_saleId_idx (saleId=?)",
            "SEARCH p USING INDEX sqlite_autoindex_Product_1 (id=?)",
            "SEARCH b USING INDEX sqlite_autoindex_ProductBatch_1 (id=?)",
        ]
    );
}

#[test]
fn customer_sales_replay_every_history_with_discount_aware_values_and_status() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    assert_eq!(golden.customer_history.len(), 6);
    for history in &golden.customer_history {
        let actual =
            list::get_customer_sales(&connection, &history.inventory_id, &history.customer_id)
                .unwrap();
        assert_eq!(
            actual.len(),
            history.sales.len(),
            "customer {}",
            history.customer_id
        );
        assert_eq!(
            actual
                .iter()
                .map(|sale| sale.id.as_str())
                .collect::<Vec<_>>(),
            history
                .sales
                .iter()
                .map(|sale| sale.id.as_str())
                .collect::<Vec<_>>(),
            "customer {}",
            history.customer_id
        );
        for (sale, expected) in actual.iter().zip(&history.sales) {
            assert_eq!(sale.date, expected.date);
            assert_eq!(sale.pay_due_date, expected.pay_due_date);
            assert_close(sale.total_cost, expected.total_cost, "history.totalCost");
            assert_close(sale.paid_amount, expected.paid_amount, "history.paidAmount");
            assert_close(
                sale.remaining_cost,
                expected.remaining_cost,
                "history.remainingCost",
            );
            assert_eq!(status_name(sale.status), expected.status);
            assert_eq!(
                sale.items
                    .iter()
                    .map(|item| (&item.name, item.quantity))
                    .collect::<Vec<_>>(),
                expected
                    .items
                    .iter()
                    .map(|item| (&item.name, item.quantity))
                    .collect::<Vec<_>>()
            );
        }
    }

    let customer_a = &golden.customer_history[0];
    let inventory_b = &golden.inventories[1].id;
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('sales-history-cross-inventory', 'sales-user-a', ?1, ?2, 0, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
        [&customer_a.customer_id, inventory_b],
    )).unwrap();
    assert!(list::get_customer_sales(
        &connection,
        &customer_a.inventory_id,
        &customer_a.customer_id
    )
    .unwrap()
    .iter()
    .all(|sale| sale.id != "sales-history-cross-inventory"));
    let other_inventory =
        list::get_customer_sales(&connection, inventory_b, &customer_a.customer_id).unwrap();
    assert_eq!(
        ids_customer(&other_inventory),
        ["sales-history-cross-inventory"]
    );

    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('sales-history-cent-status', 'sales-user-a', ?1, ?2, 0, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
        [&customer_a.customer_id, &customer_a.inventory_id],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('sales-history-cent-status-item', 'sales-history-cent-status', 'sales-product-a', 'sales-batch-a-valid-1', 1, 0.001)",
        [],
    )).unwrap();
    let history = list::get_customer_sales(
        &connection,
        &customer_a.inventory_id,
        &customer_a.customer_id,
    )
    .unwrap();
    let small_positive = history
        .iter()
        .find(|sale| sale.id == "sales-history-cent-status")
        .unwrap();
    assert_close(
        small_positive.remaining_cost,
        0.001,
        "cent threshold remaining",
    );
    assert_eq!(small_positive.status, SaleStatus::Paid);
}

fn ids_customer(rows: &[inventory_management::sales::CustomerSale]) -> Vec<&str> {
    rows.iter().map(|sale| sale.id.as_str()).collect()
}

#[test]
fn customer_history_query_uses_observed_inventory_and_date_plan() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    let history = &golden.customer_history[0];
    let plan = plan_details(
        &connection,
        "EXPLAIN QUERY PLAN SELECT s.id FROM Sale s LEFT JOIN (SELECT saleId, COUNT(*) AS itemsCount, SUM(unitPrice * quantity) AS gross FROM SaleItem WHERE 1=1 GROUP BY saleId) AS a ON a.saleId = s.id WHERE s.customerId = ?1 AND s.inventoryId = ?2 ORDER BY s.date DESC",
        &[&history.customer_id, &history.inventory_id],
    );
    assert_eq!(
        plan,
        [
            "MATERIALIZE a",
            "SCAN SaleItem USING INDEX SaleItem_saleId_idx",
            "SEARCH s USING INDEX Sale_inventoryId_idx (inventoryId=?)",
            "BLOOM FILTER ON a (saleId=?)",
            "SEARCH a USING AUTOMATIC COVERING INDEX (saleId=?) LEFT-JOIN",
            "USE TEMP B-TREE FOR ORDER BY",
        ]
    );
}

// SC-005: the list row, the customer history entry and the sale's own items agree on
// total, remaining and status for every sale in the fixture.
#[test]
fn list_history_and_items_agree_on_money_and_status_for_every_sale() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    let mut checked = 0;
    for inventory in &golden.inventories {
        let rows = all_rows(&connection, &inventory.id, SaleFilter::default());
        for row in &rows {
            let items = list::get_sale_items(&connection, &row.id).unwrap();
            let gross: f64 = items
                .iter()
                .map(|item| item.unit_price * f64::from(item.quantity))
                .sum();
            let total = gross - row.discount;
            let remaining = gross - row.discount - row.paid_amount;
            let context = format!("sale {}", row.id);
            assert_close(row.gross, gross, &format!("{context} gross"));
            assert_close(row.total_cost, total, &format!("{context} total"));
            assert_close(
                row.remaining_cost,
                remaining,
                &format!("{context} remaining"),
            );
            let expected_status = if remaining < 0.005 { "paid" } else { "partial" };
            assert_eq!(status_name(row.status), expected_status, "{context} status");

            let history =
                list::get_customer_sales(&connection, &inventory.id, &row.customer_id).unwrap();
            let entry = history
                .iter()
                .find(|sale| sale.id == row.id)
                .unwrap_or_else(|| panic!("{context} missing from customer history"));
            assert_close(
                entry.total_cost,
                row.total_cost,
                &format!("{context} history total"),
            );
            assert_close(
                entry.remaining_cost,
                row.remaining_cost,
                &format!("{context} history remaining"),
            );
            assert_eq!(
                status_name(entry.status),
                status_name(row.status),
                "{context} history status"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 35);
}

#[test]
fn float_noise_is_reported_as_nothing_remaining() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    // 3 x 0.7 is stored just under 2.1 and 3 x 0.1 just over 0.3.
    for (sale_id, unit_price, paid) in [
        ("sales-noise-under", 0.7_f64, 2.1_f64),
        ("sales-noise-over", 0.1_f64, 0.3_f64),
    ] {
        common::seed(&connection, |connection| connection.execute(
            "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES (?1, 'sales-user-a', 'sales-customer-a-001', 'default', ?2, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
            rusqlite::params![sale_id, paid],
        )).unwrap();
        common::seed(&connection, |connection| connection.execute(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES (?1 || '-item', ?1, 'sales-product-a', 'sales-batch-a-valid-1', 3, ?2)",
            rusqlite::params![sale_id, unit_price],
        )).unwrap();
    }

    let rows = all_rows(
        &connection,
        &golden.inventories[0].id,
        SaleFilter::default(),
    );
    let history = list::get_customer_sales(
        &connection,
        &golden.inventories[0].id,
        "sales-customer-a-001",
    )
    .unwrap();
    for sale_id in ["sales-noise-under", "sales-noise-over"] {
        let row = rows.iter().find(|row| row.id == sale_id).unwrap();
        assert_eq!(row.remaining_cost, 0.0, "{sale_id} in the list");
        assert_eq!(row.status, SaleStatus::Paid);
        let entry = history.iter().find(|sale| sale.id == sale_id).unwrap();
        assert_eq!(entry.remaining_cost, 0.0, "{sale_id} in the history");
    }
}

fn query_plan(connection: &Connection, sql: &str) -> Vec<String> {
    connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("plan")
        .query_map([], |row| row.get::<_, String>(3))
        .expect("plan rows")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("plan values")
}

#[test]
fn has_issue_is_true_only_for_a_sale_with_an_open_issue() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, saleId, detectedAt) VALUES ('issue-open', 'default', 'rounded', 'sales-a-001', '2026-01-01T00:00:00.000Z')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, saleId, detectedAt, resolvedAt) VALUES ('issue-closed', 'default', 'rounded', 'sales-a-002', '2026-01-01T00:00:00.000Z', '2026-01-02T00:00:00.000Z')",
            [],
        )
        .unwrap();

    let rows = all_rows(&connection, "default", SaleFilter::default());
    let with_issue: Vec<&str> = rows
        .iter()
        .filter(|row| row.has_issue)
        .map(|row| row.id.as_str())
        .collect();
    let mut expected: Vec<String> = connection
        .prepare("SELECT DISTINCT saleId FROM DataIssue WHERE resolvedAt IS NULL AND saleId IS NOT NULL ORDER BY saleId")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    expected.retain(|id| rows.iter().any(|row| row.id == *id));
    assert!(with_issue.contains(&"sales-a-001"), "the open issue shows");
    assert!(
        !with_issue.contains(&"sales-a-002"),
        "the closed issue does not"
    );
    assert_eq!(
        with_issue,
        expected.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn has_issue_uses_the_data_issue_index_and_never_scans_the_table() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let plan = query_plan(
        &connection,
        &format!(
            "SELECT {} FROM Sale s",
            inventory_management::ledger::issues::has_open_issue_sql("s.id")
        ),
    );
    assert!(
        plan.iter()
            .any(|line| line.contains("DataIssue_open_kind_record_key")),
        "the index is used: {plan:?}"
    );
    assert!(
        !plan
            .iter()
            .any(|line| line.contains("SCAN d") || line.contains("SCAN DataIssue")),
        "no full scan: {plan:?}"
    );
}
