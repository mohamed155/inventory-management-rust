#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::HashMap;

use inventory_management::contacts::SortDirection;
use inventory_management::error::ErrorCode;
use inventory_management::purchases::list;
use inventory_management::purchases::{
    PurchaseFilter, PurchaseListParams, PurchaseRow, PurchaseSort, PurchaseStatus,
};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Golden {
    inventories: Vec<GoldenInventory>,
    list_cases: Vec<GoldenListCase>,
    item_cases: Vec<GoldenItemCase>,
    provider_history: Vec<GoldenProviderHistory>,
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
    provider_name: String,
    purchased_by: String,
    items_count: i32,
    total_cost: f64,
    paid_amount: f64,
    discount: f64,
    remaining_cost: f64,
    status: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenItemCase {
    purchase_id: String,
    expected_rows: Vec<GoldenItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenItem {
    id: String,
    purchase_id: String,
    product_id: String,
    batch_id: String,
    quantity: i32,
    unit_price: f64,
    name: String,
    description: Option<String>,
    is_expirable: bool,
    updated_at: String,
    production_date: Option<String>,
    expiration_date: Option<String>,
    created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenProviderHistory {
    inventory_id: String,
    provider_id: String,
    purchases: Vec<GoldenHistoryPurchase>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenHistoryPurchase {
    id: String,
    date: String,
    pay_due_date: String,
    total_cost: f64,
    paid_amount: f64,
    history_remaining_cost: f64,
    list_remaining_cost: f64,
    items: Vec<GoldenHistoryItem>,
}

#[derive(Debug, Deserialize)]
struct GoldenHistoryItem {
    name: String,
    quantity: i32,
}

fn fixture() -> (std::path::PathBuf, inventory_management::db::Db, Golden) {
    let (path, db) = common::purchases_fixture().unwrap();
    let golden_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/purchases-golden.json");
    let golden = serde_json::from_slice(&std::fs::read(golden_path).unwrap()).unwrap();
    (path, db, golden)
}

fn from_golden(value: &Value) -> PurchaseListParams {
    serde_json::from_value(value.clone()).unwrap()
}

fn ids(rows: &[PurchaseRow]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

fn status_name(status: PurchaseStatus) -> &'static str {
    match status {
        PurchaseStatus::Paid => "paid",
        PurchaseStatus::Partial => "partial",
    }
}

fn assert_close(actual: f64, expected: f64, context: &str) {
    assert!(
        (actual - expected).abs() < 0.005,
        "{context}: actual {actual}, expected {expected}"
    );
}

fn plan_details(connection: &Connection, sql: &str, inventory_id: &str) -> Vec<String> {
    let mut statement = connection.prepare(sql).unwrap();
    statement
        .query_map([inventory_id], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn params_with(
    filter: PurchaseFilter,
    sort: Option<PurchaseSort>,
    direction: Option<SortDirection>,
    page: u32,
) -> PurchaseListParams {
    PurchaseListParams {
        page,
        sort,
        direction,
        filter,
    }
}

fn all_ids(connection: &Connection, inventory_id: &str, filter: PurchaseFilter) -> Vec<String> {
    let mut result = Vec::new();
    for page in 1..=8 {
        let page_result = list::list_paginated(
            connection,
            inventory_id,
            &params_with(filter.clone(), None, None, page),
        )
        .unwrap();
        result.extend(page_result.data.into_iter().map(|row| row.id));
        if result.len() >= page_result.total as usize {
            break;
        }
    }
    result
}

#[test]
fn paginated_purchase_list_replays_every_golden_case_and_computed_row() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    assert_eq!(golden.inventories.len(), 2);
    assert_eq!(golden.list_cases.len(), 294);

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
            assert_eq!(row.provider_name, expected.provider_name, "{}", case.params);
            assert_eq!(row.purchased_by, expected.purchased_by, "{}", case.params);
            assert_eq!(row.items_count, expected.items_count, "{}", case.params);
            assert_close(row.total_cost, expected.total_cost, "totalCost");
            assert_close(row.paid_amount, expected.paid_amount, "paidAmount");
            assert_close(row.discount, expected.discount, "discount");
            assert_close(row.remaining_cost, expected.remaining_cost, "remainingCost");
            assert_eq!(status_name(row.status), expected.status, "{}", case.params);
            let shape = serde_json::to_value(row).unwrap();
            assert!(shape.get("user").is_none());
            assert!(shape.get("provider").is_none());
            assert!(shape.get("_count").is_none());
        }
    }
}

#[test]
fn purchase_list_net_total_matches_every_golden_purchase() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();

    for case in &golden.list_cases {
        let actual =
            list::list_paginated(&connection, &case.inventory_id, &from_golden(&case.params))
                .unwrap();
        for (row, expected) in actual.data.iter().zip(&case.expected_rows) {
            let shape = serde_json::to_value(row).unwrap();
            let net_total = shape
                .get("netTotal")
                .and_then(Value::as_f64)
                .unwrap_or_else(|| panic!("purchase {} netTotal is missing or null", row.id));
            assert!(
                (net_total - (expected.total_cost - expected.discount)).abs() < 1e-9,
                "purchase {}: netTotal {}, expected {} - {}",
                row.id,
                net_total,
                expected.total_cost,
                expected.discount
            );
        }
    }
}

#[test]
fn computed_sorts_page_across_ties_in_both_directions() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    for property in [PurchaseSort::TotalCost, PurchaseSort::RemainingCost] {
        for direction in [SortDirection::Asc, SortDirection::Desc] {
            let cases = golden
                .list_cases
                .iter()
                .filter(|case| {
                    let params = from_golden(&case.params);
                    case.inventory_id == golden.inventories[0].id
                        && params.sort == Some(property)
                        && params.direction == Some(direction)
                        && params.filter == PurchaseFilter::default()
                })
                .collect::<Vec<_>>();
            assert!(cases.len() > 1);
            let mut expected = Vec::new();
            for case in &cases {
                expected.extend(case.expected_rows.iter().map(|row| row.id.clone()));
            }
            let mut actual = Vec::new();
            for page in 1..=u32::try_from(cases.len()).unwrap() {
                let result = list::list_paginated(
                    &connection,
                    &golden.inventories[0].id,
                    &params_with(
                        PurchaseFilter::default(),
                        Some(property),
                        Some(direction),
                        page,
                    ),
                )
                .unwrap();
                actual.extend(result.data.into_iter().map(|row| row.id));
            }
            assert_eq!(actual, expected, "sort {property:?} {direction:?}");
        }
    }
}

#[test]
fn purchase_list_applies_filters_zero_cent_tolerance_and_inventory_scope() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    let inventory_a = &golden.inventories[0].id;
    let inventory_b = &golden.inventories[1].id;

    let date_filter = PurchaseFilter {
        date: Some(inventory_management::products::DayRange {
            from: "2026-06-09T21:00:00.000Z".to_owned(),
            to: "2026-06-10T20:59:59.999Z".to_owned(),
        }),
        ..PurchaseFilter::default()
    };
    let dated = all_ids(&connection, inventory_a, date_filter);
    assert!(dated.contains(&"purchases-a-001".to_owned()));
    assert!(dated.contains(&"purchases-a-002".to_owned()));
    assert!(dated.contains(&"purchases-a-003".to_owned()));
    assert!(!dated.contains(&"purchases-a-004".to_owned()));

    let acme = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            provider_name: Some("ACME".to_owned()),
            ..PurchaseFilter::default()
        },
    );
    assert!(!acme.is_empty());
    assert!(acme.iter().all(|id| id.starts_with("purchases-a-")));
    let arabic = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            provider_name: Some("شركة".to_owned()),
            ..PurchaseFilter::default()
        },
    );
    assert!(!arabic.is_empty());
    for wildcard in ["%", "_"] {
        let matched = all_ids(
            &connection,
            inventory_a,
            PurchaseFilter {
                provider_name: Some(wildcard.to_owned()),
                ..PurchaseFilter::default()
            },
        );
        assert_eq!(matched.len(), 30, "provider LIKE wildcard {wildcard}");
    }

    let no_items = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            items_count: Some(0),
            ..PurchaseFilter::default()
        },
    );
    assert_eq!(no_items, ["purchases-a-030"]);
    let total_zero = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            total_cost: Some(0.0),
            ..PurchaseFilter::default()
        },
    );
    assert_eq!(total_zero, ["purchases-a-030"]);
    let paid_zero = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            paid_amount: Some(0.0),
            ..PurchaseFilter::default()
        },
    );
    assert!(!paid_zero.is_empty());
    let remaining_zero = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            remaining_cost: Some(0.0),
            ..PurchaseFilter::default()
        },
    );
    assert!(remaining_zero.contains(&"purchases-a-001".to_owned()));
    assert!(remaining_zero.contains(&"purchases-a-006".to_owned()));
    assert!(!remaining_zero.contains(&"purchases-a-030".to_owned()));
    let paid = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            status: Some(PurchaseStatus::Paid),
            ..PurchaseFilter::default()
        },
    );
    assert!(paid.contains(&"purchases-a-006".to_owned()));
    let partial = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            status: Some(PurchaseStatus::Partial),
            ..PurchaseFilter::default()
        },
    );
    assert!(!partial.is_empty());
    assert!(!partial.contains(&"purchases-a-006".to_owned()));

    let combined = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            date: Some(inventory_management::products::DayRange {
                from: "2026-06-09T21:00:00.000Z".to_owned(),
                to: "2026-06-10T20:59:59.999Z".to_owned(),
            }),
            provider_name: Some("شركة".to_owned()),
            status: Some(PurchaseStatus::Partial),
            ..PurchaseFilter::default()
        },
    );
    assert!(combined.iter().all(|id| dated.contains(id)));
    let second_combined = all_ids(
        &connection,
        inventory_a,
        PurchaseFilter {
            provider_name: Some("Acme".to_owned()),
            items_count: Some(1),
            ..PurchaseFilter::default()
        },
    );
    assert!(!second_combined.is_empty());

    let rows_a = all_ids(&connection, inventory_a, PurchaseFilter::default());
    let rows_b = all_ids(&connection, inventory_b, PurchaseFilter::default());
    assert_eq!(rows_a.len(), 30);
    assert_eq!(rows_b.len(), 5);
    let first_page = list::list_paginated(
        &connection,
        inventory_a,
        &params_with(PurchaseFilter::default(), None, None, 1),
    )
    .unwrap();
    assert_eq!(first_page.data.len(), 10);
    assert_eq!(first_page.total, 30);
    assert!(rows_a.iter().all(|id| id.starts_with("purchases-a-")));
    assert!(rows_b.iter().all(|id| id.starts_with("purchases-b-")));
}

#[test]
fn purchase_money_filters_use_cent_tolerance_for_sql_sums_and_paid_amount() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('purchases-cent-tolerance', 'purchases-user-a', 'purchases-provider-a-001', 'default', ?1, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
        [0.1_f64 + 0.2_f64],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES ('purchases-cent-item', 'purchases-cent-tolerance', 'purchases-product-main', 'purchases-batch-main-null', 3, 0.1)",
        [],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('purchases-cent-remaining', 'purchases-user-a', 'purchases-provider-a-001', 'default', 0, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
        [],
    )).unwrap();
    common::seed(&connection, |connection| connection.execute(
        "INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES ('purchases-cent-remaining-item', 'purchases-cent-remaining', 'purchases-product-main', 'purchases-batch-main-null', 3, 0.1)",
        [],
    )).unwrap();
    let inventory_id = &golden.inventories[0].id;
    for filter in [
        PurchaseFilter {
            total_cost: Some(0.3),
            ..PurchaseFilter::default()
        },
        PurchaseFilter {
            paid_amount: Some(0.3),
            ..PurchaseFilter::default()
        },
    ] {
        let matched = all_ids(&connection, inventory_id, filter);
        assert!(matched.contains(&"purchases-cent-tolerance".to_owned()));
    }
    let remaining = all_ids(
        &connection,
        inventory_id,
        PurchaseFilter {
            remaining_cost: Some(0.3),
            ..PurchaseFilter::default()
        },
    );
    assert!(remaining.contains(&"purchases-cent-remaining".to_owned()));
    let fully_paid = all_ids(
        &connection,
        inventory_id,
        PurchaseFilter {
            remaining_cost: Some(0.0),
            ..PurchaseFilter::default()
        },
    );
    assert!(fully_paid.contains(&"purchases-cent-tolerance".to_owned()));
}

#[test]
fn invalid_purchase_list_page_and_unknown_params_are_rejected() {
    let (_path, db, _) = fixture();
    let connection = db.0.lock().unwrap();
    let error = list::list_paginated(
        &connection,
        "default",
        &params_with(PurchaseFilter::default(), None, None, 0),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Internal);

    let unknown = serde_json::json!({ "page": 1, "filter": {}, "unexpected": true });
    assert!(serde_json::from_value::<PurchaseListParams>(unknown).is_err());
}

#[test]
fn total_cost_sort_uses_indexed_bounded_query_plan() {
    let (_path, db, _) = fixture();
    let connection = db.0.lock().unwrap();
    let plan = plan_details(
        &connection,
        "EXPLAIN QUERY PLAN SELECT p.id FROM Purchase p LEFT JOIN (SELECT purchaseId, COUNT(*) AS itemsCount, SUM(unitPrice * quantity) AS totalCost FROM PurchaseItem GROUP BY purchaseId) AS a ON a.purchaseId = p.id WHERE p.inventoryId = ?1 ORDER BY COALESCE(a.totalCost, 0) ASC, p.rowid ASC LIMIT 10 OFFSET 0",
        "default",
    );
    assert_eq!(
        plan,
        [
            "MATERIALIZE a",
            "SCAN PurchaseItem USING INDEX PurchaseItem_purchaseId_idx",
            "SEARCH p USING INDEX Purchase_inventoryId_idx (inventoryId=?)",
            "BLOOM FILTER ON a (purchaseId=?)",
            "SEARCH a USING AUTOMATIC COVERING INDEX (purchaseId=?) LEFT-JOIN",
            "USE TEMP B-TREE FOR ORDER BY",
        ]
    );
}

#[test]
fn purchase_items_replay_every_golden_case_as_flat_merged_rows() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    assert_eq!(golden.item_cases.len(), 35);
    for case in &golden.item_cases {
        let actual = list::get_purchase_items(&connection, &case.purchase_id).unwrap();
        assert_eq!(
            actual.len(),
            case.expected_rows.len(),
            "purchase {}",
            case.purchase_id
        );
        let purchase_inventory: String = connection
            .query_row(
                "SELECT inventoryId FROM Purchase WHERE id = ?1",
                [&case.purchase_id],
                |row| row.get(0),
            )
            .unwrap();
        for (row, expected) in actual.iter().zip(&case.expected_rows) {
            assert_eq!(row.id, expected.id);
            assert_eq!(row.purchase_id, expected.purchase_id);
            assert_eq!(row.product_id, expected.product_id);
            assert_eq!(row.batch_id, expected.batch_id);
            assert_eq!(row.quantity, expected.quantity);
            assert_close(row.unit_price, expected.unit_price, "item.unitPrice");
            assert_eq!(row.name, expected.name);
            assert_eq!(row.description, expected.description);
            assert_eq!(row.is_expirable, expected.is_expirable);
            assert_eq!(row.inventory_id, purchase_inventory);
            assert_eq!(row.updated_at, expected.updated_at);
            assert_eq!(row.production_date, expected.production_date);
            assert_eq!(row.expiration_date, expected.expiration_date);
            assert_eq!(row.created_at, expected.created_at);
            let shape = serde_json::to_value(row).unwrap();
            assert!(shape.get("product").is_none());
            assert!(shape.get("batch").is_none());
        }
    }
    assert!(list::get_purchase_items(&connection, "unknown-purchase")
        .unwrap()
        .is_empty());
}

#[test]
fn purchase_items_query_uses_purchase_id_index_and_keeps_item_insertion_order() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    let plan = plan_details(
        &connection,
        "EXPLAIN QUERY PLAN SELECT id, purchaseId, productId, batchId, quantity, unitPrice FROM PurchaseItem WHERE purchaseId = ?1",
        "purchases-a-029",
    );
    assert_eq!(
        plan,
        ["SEARCH PurchaseItem USING INDEX PurchaseItem_purchaseId_idx (purchaseId=?)"]
    );
    let two_items = list::get_purchase_items(&connection, "purchases-a-029").unwrap();
    let golden_two_items = golden
        .item_cases
        .iter()
        .find(|case| case.purchase_id == "purchases-a-029")
        .unwrap();
    assert_eq!(
        two_items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        golden_two_items
            .expected_rows
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>()
    );
}

#[test]
fn provider_history_replays_golden_and_uses_the_discount_aware_list_calculation() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    assert_eq!(golden.provider_history.len(), 6);
    let mut list_rows = HashMap::new();
    for case in &golden.list_cases {
        if case.params["sort"].is_null()
            && case.params["filter"]
                == serde_json::json!({ "date": null, "providerName": null, "itemsCount": null, "totalCost": null, "paidAmount": null, "remainingCost": null, "status": null })
        {
            for row in &case.expected_rows {
                list_rows.insert(row.id.as_str(), row);
            }
        }
    }
    for history in &golden.provider_history {
        let actual =
            list::get_provider_purchases(&connection, &history.inventory_id, &history.provider_id)
                .unwrap();
        assert_eq!(
            actual.len(),
            history.purchases.len(),
            "provider {}",
            history.provider_id
        );
        for (row, expected) in actual.iter().zip(&history.purchases) {
            assert_eq!(row.id, expected.id);
            assert_eq!(row.date, expected.date);
            assert_eq!(row.pay_due_date, expected.pay_due_date);
            assert_close(row.total_cost, expected.total_cost, "history.totalCost");
            assert_close(row.paid_amount, expected.paid_amount, "history.paidAmount");
            let list_row = list_rows
                .get(expected.id.as_str())
                .expect("list row for history purchase");
            assert_close(
                row.remaining_cost,
                list_row.remaining_cost,
                "history remaining agrees with list",
            );
            assert_eq!(status_name(row.status), list_row.status);
            if (expected.history_remaining_cost - expected.list_remaining_cost).abs() < 0.005 {
                assert_close(
                    expected.history_remaining_cost,
                    row.remaining_cost,
                    "legacy current history remaining",
                );
            }
            assert_eq!(
                row.items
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
    assert!(
        list::get_provider_purchases(&connection, "default", "purchases-provider-b-001")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn provider_history_query_uses_inventory_provider_filters_and_date_order() {
    let (_path, db, _) = fixture();
    let connection = db.0.lock().unwrap();
    let plan = plan_details(
        &connection,
        "EXPLAIN QUERY PLAN SELECT id FROM Purchase WHERE providerId = 'purchases-provider-a-001' AND inventoryId = ?1 ORDER BY date DESC",
        "purchases-provider-a-001",
    );
    assert_eq!(
        plan,
        [
            "SEARCH Purchase USING INDEX Purchase_inventoryId_idx (inventoryId=?)",
            "USE TEMP B-TREE FOR ORDER BY",
        ]
    );
}

/// SC-004: the table row, the provider history entry and the sum of the items give the same
/// total cost, remaining and status for every purchase of the fixture.
#[test]
fn list_row_provider_history_and_item_sum_agree_for_every_purchase() {
    let (_path, db, golden) = fixture();
    let connection = db.0.lock().unwrap();
    let mut checked = 0;
    for inventory in &golden.inventories {
        let mut rows = Vec::new();
        for page in 1..=10 {
            let result = list::list_paginated(
                &connection,
                &inventory.id,
                &params_with(PurchaseFilter::default(), None, None, page),
            )
            .unwrap();
            rows.extend(result.data);
            if rows.len() >= result.total as usize {
                break;
            }
        }
        let mut history = HashMap::new();
        for provider_id in rows
            .iter()
            .map(|row| row.provider_id.clone())
            .collect::<std::collections::BTreeSet<_>>()
        {
            for entry in
                list::get_provider_purchases(&connection, &inventory.id, &provider_id).unwrap()
            {
                history.insert(entry.id.clone(), entry);
            }
        }
        for row in &rows {
            let items = list::get_purchase_items(&connection, &row.id).unwrap();
            let item_total: f64 = items
                .iter()
                .map(|item| item.unit_price * f64::from(item.quantity))
                .sum();
            let item_remaining = item_total - row.discount - row.paid_amount;
            let item_status = if item_remaining < 0.005 {
                PurchaseStatus::Paid
            } else {
                PurchaseStatus::Partial
            };
            let entry = history
                .get(&row.id)
                .unwrap_or_else(|| panic!("purchase {} missing from provider history", row.id));
            assert_close(row.total_cost, item_total, &row.id);
            assert_close(entry.total_cost, row.total_cost, &row.id);
            assert_close(row.remaining_cost, item_remaining, &row.id);
            assert_close(entry.remaining_cost, row.remaining_cost, &row.id);
            assert_eq!(row.status, item_status, "row status {}", row.id);
            assert_eq!(entry.status, row.status, "history status {}", row.id);
            assert_eq!(
                items.len() as i32,
                row.items_count,
                "items count {}",
                row.id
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
    for (purchase_id, unit_price, paid) in [
        ("purchases-noise-under", 0.7_f64, 2.1_f64),
        ("purchases-noise-over", 0.1_f64, 0.3_f64),
    ] {
        common::seed(&connection, |connection| connection.execute(
            "INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES (?1, 'purchases-user-a', 'purchases-provider-a-001', 'default', ?2, 0, '2026-06-10T12:00:00.000+00:00', '2026-06-30T00:00:00.000+00:00', '2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00')",
            rusqlite::params![purchase_id, paid],
        )).unwrap();
        common::seed(&connection, |connection| connection.execute(
            "INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES (?1 || '-item', ?1, 'purchases-product-main', 'purchases-batch-main-null', 3, ?2)",
            rusqlite::params![purchase_id, unit_price],
        )).unwrap();
    }

    let inventory_id = &golden.inventories[0].id;
    let mut rows = Vec::new();
    for page in 1..=8 {
        let params = params_with(PurchaseFilter::default(), None, None, page);
        rows.extend(
            list::list_paginated(&connection, inventory_id, &params)
                .unwrap()
                .data,
        );
    }
    let history =
        list::get_provider_purchases(&connection, inventory_id, "purchases-provider-a-001")
            .unwrap();
    for purchase_id in ["purchases-noise-under", "purchases-noise-over"] {
        let row = rows.iter().find(|row| row.id == purchase_id).unwrap();
        assert_eq!(row.remaining_cost, 0.0, "{purchase_id} in the list");
        assert_eq!(row.status, PurchaseStatus::Paid);
        let entry = history
            .iter()
            .find(|purchase| purchase.id == purchase_id)
            .unwrap();
        assert_eq!(entry.remaining_cost, 0.0, "{purchase_id} in the history");
    }
}

fn purchase_query_plan(connection: &Connection, sql: &str) -> Vec<String> {
    connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("plan")
        .query_map([], |row| row.get::<_, String>(3))
        .expect("plan rows")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("plan values")
}

#[test]
fn has_issue_is_true_only_for_a_purchase_with_an_open_issue() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let (purchase_id, inventory_id): (String, String) = connection
        .query_row(
            "SELECT id, inventoryId FROM Purchase ORDER BY id LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, purchaseId, detectedAt) VALUES ('issue-purchase', ?1, 'rounded', ?2, '2026-01-01T00:00:00.000Z')",
            rusqlite::params![inventory_id, purchase_id],
        )
        .unwrap();

    let page = list::list_paginated(
        &connection,
        &inventory_id,
        &params_with(PurchaseFilter::default(), None, None, 1),
    )
    .unwrap();
    assert!(
        page.data.iter().any(|row| row.id == purchase_id),
        "the purchase is on the first page"
    );
    let mut open: Vec<String> = connection
        .prepare("SELECT DISTINCT purchaseId FROM DataIssue WHERE resolvedAt IS NULL AND purchaseId IS NOT NULL")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    open.retain(|id: &String| page.data.iter().any(|row| row.id == *id));
    for row in &page.data {
        assert_eq!(row.has_issue, open.contains(&row.id), "row {}", row.id);
    }
    assert!(page
        .data
        .iter()
        .any(|row| row.id == purchase_id && row.has_issue));
}

#[test]
fn purchase_has_issue_uses_the_data_issue_index_and_never_scans_the_table() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let plan = purchase_query_plan(
        &connection,
        &format!(
            "SELECT {} FROM Purchase p",
            inventory_management::ledger::issues::has_open_issue_sql("p.id")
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
