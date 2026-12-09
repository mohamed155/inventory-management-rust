/*
 * Current app parity map: tests/unit/prisma-actions/products.test.ts
 *
 * In scope (16):
 * - createProductBatch / "creates a new product when no productId is provided" ->
 *   create_new_product_saves_product_and_first_batch_and_ignores_supplied_batch_id
 * - createProductBatch / "links to existing product when productId is provided" ->
 *   create_existing_product_uses_supplied_id_and_updates_only_sent_expirable_flag
 * - createProductBatch / "throws when productId refers to a non-existent product" ->
 *   create_rejects_products_outside_inventory_and_missing_inventory
 * - createProductBatch / "sets isExpirable on a newly created product" ->
 *   create_new_product_saves_product_and_first_batch_and_ignores_supplied_batch_id
 * - createProductBatch / "defaults isExpirable to true when not provided for a new product" ->
 *   create_defaults_price_and_expirable_flag_and_requires_a_name
 * - createProductBatch / "updates isExpirable on an existing product when provided" ->
 *   create_existing_product_uses_supplied_id_and_updates_only_sent_expirable_flag
 * - createProductBatch / "returns the created batch (not the product update result) when isExpirable is provided" ->
 *   create_existing_product_uses_supplied_id_and_updates_only_sent_expirable_flag
 * - createProductBatch / "leaves isExpirable unchanged on an existing product when not provided" ->
 *   create_existing_product_uses_supplied_id_and_updates_only_sent_expirable_flag
 * - updateProductBatch / "updates product name and batch fields" ->
 *   update_changes_product_and_batch_fields_and_returns_the_batch
 * - updateProductBatch / "updates isExpirable alongside other product fields" ->
 *   update_changes_product_and_batch_fields_and_returns_the_batch
 * - updateProductBatch / "leaves isExpirable unchanged when not provided" ->
 *   update_defaults_price_to_zero_preserves_unsent_flag_and_clears_missing_dates
 * - updateProductBatch / "clears productionDate and expirationDate when they are sent as undefined (Expirable unchecked)" ->
 *   update_defaults_price_to_zero_preserves_unsent_flag_and_clears_missing_dates
 * - deleteProductBatch / "removes the batch record" ->
 *   delete_returns_removed_batch_and_keeps_product_after_its_last_batch
 * - getAllProductBatchesPaginated / "returns page 1 of 10 with correct total" ->
 *   paginated_batch_list_returns_ten_rows_and_the_total_across_pages
 * - getAllProductBatchesPaginated / "returns page 2 with remaining records" ->
 *   paginated_batch_list_returns_ten_rows_and_the_total_across_pages
 * - getAllProducts / "includes isExpirable in the returned fields" ->
 *   get_all_products_returns_is_expirable
 *
 * Out of scope (2): getProductBatch / "returns batch with joined product data" and
 * getProductBatch / "returns null for unknown id". Batch lookup is not ported (FR-021).
 */
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use inventory_management::contacts::SortDirection;
use inventory_management::error::ErrorCode;
use inventory_management::products::repo;
use inventory_management::products::{
    ProductBatchFilter, ProductBatchInput, ProductBatchListParams, ProductBatchSort, StockRow,
};
use rusqlite::Connection;

fn params_from_golden(value: &serde_json::Value) -> ProductBatchListParams {
    serde_json::from_value(value.clone()).expect("deserialize golden closed params")
}

fn ids(rows: &[StockRow]) -> Vec<&str> {
    rows.iter().map(|row| row.id.as_str()).collect()
}

fn default_params(page: u32) -> ProductBatchListParams {
    ProductBatchListParams {
        page,
        sort: None,
        direction: None,
        filter: ProductBatchFilter::default(),
    }
}

fn insert_page_fixture(connection: &Connection) {
    connection
        .execute(
            "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('products-page-inventory', 'Page test', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00')",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES ('products-page-product', 'Page test', 0, 1, 'products-page-inventory', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00')",
            [],
        )
        .unwrap();
    for index in 0..15 {
        connection
            .execute(
                "INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES (?1, 'products-page-product', ?2, '2026-01-01T00:00:00.000+00:00')",
                rusqlite::params![format!("products-page-batch-{index:02}"), index],
            )
            .unwrap();
    }
}

#[allow(clippy::too_many_arguments)]
fn input(
    product_id: Option<&str>,
    id: Option<&str>,
    name: Option<&str>,
    description: Option<&str>,
    unit_price: Option<f64>,
    is_expirable: Option<bool>,
    quantity: i32,
    production_date: Option<&str>,
    expiration_date: Option<&str>,
) -> ProductBatchInput {
    ProductBatchInput {
        id: id.map(str::to_owned),
        product_id: product_id.map(str::to_owned),
        name: name.map(str::to_owned),
        description: description.map(str::to_owned),
        unit_price,
        is_expirable,
        quantity,
        production_date: production_date.map(str::to_owned),
        expiration_date: expiration_date.map(str::to_owned),
    }
}

fn product_flag(connection: &Connection, product_id: &str) -> (bool, String) {
    connection
        .query_row(
            "SELECT isExpirable, updatedAt FROM Product WHERE id = ?1",
            [product_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn paginated_batch_list_returns_ten_rows_and_the_total_across_pages() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_page_fixture(&connection);

    let first =
        repo::list_paginated(&connection, "products-page-inventory", &default_params(1)).unwrap();
    assert_eq!(first.data.len(), 10);
    assert_eq!(first.total, 15);

    let second =
        repo::list_paginated(&connection, "products-page-inventory", &default_params(2)).unwrap();
    assert_eq!(second.data.len(), 5);
    assert_eq!(second.total, 15);
}

#[test]
fn paginated_batch_list_matches_every_golden_case_in_order_and_total_quantity() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::products_golden().unwrap();

    for case in &golden.cases {
        let actual = repo::list_paginated(
            &connection,
            &case.inventory_id,
            &params_from_golden(&case.params),
        )
        .unwrap();
        assert_eq!(
            ids(&actual.data),
            case.expected_rows
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            "golden params: {}",
            case.params
        );
        assert_eq!(
            actual
                .data
                .iter()
                .map(|row| i64::from(row.total_quantity))
                .collect::<Vec<_>>(),
            case.expected_rows
                .iter()
                .map(|row| row.total_quantity)
                .collect::<Vec<_>>(),
            "golden params: {}",
            case.params
        );
        assert_eq!(actual.total, i32::try_from(case.total).unwrap());
    }
}

#[test]
fn total_quantity_is_independent_of_filters_and_page_size() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let params = ProductBatchListParams {
        page: 2,
        sort: Some(ProductBatchSort::Name),
        direction: Some(SortDirection::Asc),
        filter: ProductBatchFilter {
            name: Some("Milk".to_owned()),
            ..ProductBatchFilter::default()
        },
    };
    let page = repo::list_paginated(&connection, "default", &params).unwrap();
    assert!(page
        .data
        .iter()
        .any(|row| { row.product_id == "products-a-001" && row.total_quantity == 133 }));
}

#[test]
fn list_is_scoped_to_inventory_and_returns_iso_bridge_dates() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let page = repo::list_paginated(&connection, "default", &default_params(1)).unwrap();
    assert!(page.data.iter().all(|row| row.inventory_id == "default"));
    assert!(page.data.iter().all(|row| row.created_at.ends_with('Z')));
    assert!(page.data.iter().all(|row| row.updated_at.ends_with('Z')));
    assert!(page.data.iter().all(|row| {
        row.production_date
            .as_deref()
            .is_none_or(|value| value.ends_with('Z'))
            && row
                .expiration_date
                .as_deref()
                .is_none_or(|value| value.ends_with('Z'))
    }));
}

#[test]
fn page_past_end_is_empty_with_the_correct_total_and_page_zero_is_internal() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let mut past_end = default_params(100);
    past_end.filter.name = Some("Tea".to_owned());
    let page = repo::list_paginated(&connection, "default", &past_end).unwrap();
    assert!(page.data.is_empty());
    assert_eq!(page.total, 4);

    let error = repo::list_paginated(&connection, "default", &default_params(0)).unwrap_err();
    assert_eq!(error.code, ErrorCode::Internal);
}

#[test]
fn product_batch_list_params_reject_unknown_fields() {
    let result = serde_json::from_str::<ProductBatchListParams>(
        r#"{"page":1,"sort":"quantity","direction":"asc","filter":{},"orderBy":"id"}"#,
    );
    assert!(result.is_err());
}

#[test]
fn pickers_match_golden_order_and_include_products_without_batches() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::products_golden().unwrap();

    for picker in &golden.pickers {
        let products = repo::list_products(&connection, &picker.inventory_id).unwrap();
        let batches = repo::list_batches(&connection, &picker.inventory_id).unwrap();
        assert_eq!(
            products
                .iter()
                .map(|product| product.id.as_str())
                .collect::<Vec<_>>(),
            picker
                .product_ids
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            "product picker inventory {}",
            picker.inventory_id
        );
        assert_eq!(
            batches
                .iter()
                .map(|batch| batch.id.as_str())
                .collect::<Vec<_>>(),
            picker
                .batch_ids
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            "batch picker inventory {}",
            picker.inventory_id
        );
    }
    let products = repo::list_products(&connection, "default").unwrap();
    assert!(products
        .iter()
        .any(|product| product.id == "products-a-empty"));
}

#[test]
fn batch_picker_returns_full_product_and_iso_dates() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let batches = repo::list_batches(&connection, "default").unwrap();
    let batch = batches
        .iter()
        .find(|batch| batch.id == "products-a-batch-001")
        .unwrap();
    assert_eq!(batch.product.id, "products-a-001");
    assert_eq!(batch.product.name, "Milk%_special");
    assert_eq!(batch.product.inventory_id, "default");
    assert!(batch.product.created_at.ends_with('Z'));
    assert!(batch.product.updated_at.ends_with('Z'));
    assert!(batch.created_at.ends_with('Z'));
    assert!(batch
        .production_date
        .as_deref()
        .is_none_or(|value| value.ends_with('Z')));
    assert!(batch
        .expiration_date
        .as_deref()
        .is_none_or(|value| value.ends_with('Z')));
}

fn explain_details(connection: &Connection, query: &str) -> Vec<String> {
    connection
        .prepare(query)
        .unwrap()
        .query_map(["default"], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

#[test]
fn picker_query_plans_use_the_inventory_and_product_batch_indexes() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let product_plan = explain_details(
        &connection,
        "EXPLAIN QUERY PLAN SELECT id, name, isExpirable FROM Product WHERE inventoryId = ? LIMIT -1 OFFSET 0",
    );
    assert_eq!(
        product_plan,
        ["SEARCH Product USING INDEX Product_inventoryId_idx (inventoryId=?)"]
    );
    let batch_plan = explain_details(
        &connection,
        "EXPLAIN QUERY PLAN SELECT b.* FROM ProductBatch b LEFT JOIN Product AS j0 ON j0.id = b.productId WHERE (j0.inventoryId = ? AND (j0.id IS NOT NULL)) LIMIT -1 OFFSET 0",
    );
    assert_eq!(
        batch_plan,
        [
            "SEARCH j0 USING INDEX Product_inventoryId_idx (inventoryId=?)",
            "SEARCH b USING INDEX ProductBatch_productId_idx (productId=?)"
        ]
    );
}

#[test]
fn get_all_products_returns_is_expirable() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    connection
        .execute(
            "INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES ('products-flagged-picker', 'Flagged picker product', 0, 0, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00')",
            [],
        )
        .unwrap();
    let products = repo::list_products(&connection, "default").unwrap();
    let product = products
        .iter()
        .find(|product| product.id == "products-flagged-picker")
        .unwrap();
    assert!(!product.is_expirable);
}

#[test]
fn delete_returns_removed_batch_and_keeps_product_after_its_last_batch() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = repo::create(
        &connection,
        "default",
        &input(
            None,
            None,
            Some("Last batch product"),
            None,
            None,
            None,
            5,
            None,
            None,
        ),
    )
    .unwrap();
    let deleted = repo::delete(&connection, &created.id).unwrap();
    assert_eq!(deleted, created);
    let product_exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM Product WHERE id = ?1)",
            [&created.product_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(product_exists);
    assert!(repo::list_products(&connection, "default")
        .unwrap()
        .iter()
        .any(|product| product.id == created.product_id));
    let batch_exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM ProductBatch WHERE id = ?1)",
            [&created.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!batch_exists);
}

#[test]
fn delete_missing_batch_returns_not_found() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let error = repo::delete(&connection, "missing-batch").unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn delete_refuses_batches_with_purchase_or_sale_items_without_changing_data() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    for (batch_id, table, ref_col, item_id) in [
        (
            "products-a-batch-001",
            "PurchaseItem",
            "purchaseId",
            "products-fixture-purchase-item",
        ),
        (
            "products-a-batch-002",
            "SaleItem",
            "saleId",
            "products-fixture-sale-item",
        ),
    ] {
        let batch_before: (String, Option<String>, Option<String>, i32, String) = connection
            .query_row(
                "SELECT id, productionDate, expirationDate, quantity, createdAt FROM ProductBatch WHERE id = ?1",
                [batch_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        let item_before: Vec<(String, String, String, i32, f64)> = connection
            .prepare(&format!("SELECT id, {ref_col}, productId, quantity, unitPrice FROM {table} WHERE batchId = ?1"))
            .unwrap()
            .query_map([batch_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(item_before.iter().any(|item| item.0 == item_id));
        let error = repo::delete(&connection, batch_id).unwrap_err();
        assert_eq!(error.code, ErrorCode::BatchInUse);
        let batch_after: (String, Option<String>, Option<String>, i32, String) = connection
            .query_row(
                "SELECT id, productionDate, expirationDate, quantity, createdAt FROM ProductBatch WHERE id = ?1",
                [batch_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        assert_eq!(batch_after, batch_before);
        let item_after: Vec<(String, String, String, i32, f64)> = connection
            .prepare(&format!("SELECT id, {ref_col}, productId, quantity, unitPrice FROM {table} WHERE batchId = ?1"))
            .unwrap()
            .query_map([batch_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(item_after, item_before);
    }
}

#[test]
fn inventory_delete_still_cascades_to_products_and_batches() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    connection
        .execute(
            "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('products-cascade-inventory', 'Cascade test', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00')",
            [],
        )
        .unwrap();
    let product = repo::create(
        &connection,
        "products-cascade-inventory",
        &input(
            None,
            None,
            Some("Cascade product"),
            None,
            None,
            None,
            5,
            None,
            None,
        ),
    )
    .unwrap();
    connection
        .execute(
            "DELETE FROM Inventory WHERE id = 'products-cascade-inventory'",
            [],
        )
        .unwrap();
    let product_exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM Product WHERE id = ?1)",
            [&product.product_id],
            |row| row.get(0),
        )
        .unwrap();
    let batch_exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM ProductBatch WHERE id = ?1)",
            [&product.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!product_exists);
    assert!(!batch_exists);
}

#[test]
fn create_new_product_saves_product_and_first_batch_and_ignores_supplied_batch_id() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = repo::create(
        &connection,
        "default",
        &input(
            None,
            Some("ignored-batch-id"),
            Some("New Product"),
            Some("description"),
            Some(2.375),
            Some(false),
            50,
            Some("2025-01-01T00:00:00.123Z"),
            Some("2026-12-31T23:59:59.999Z"),
        ),
    )
    .unwrap();
    assert_ne!(created.id, "ignored-batch-id");
    assert_eq!(created.quantity, 50);
    assert_eq!(
        created.production_date.as_deref(),
        Some("2025-01-01T00:00:00.123Z")
    );
    assert_eq!(
        created.expiration_date.as_deref(),
        Some("2026-12-31T23:59:59.999Z")
    );
    let product: (String, String, f64, bool, String, String) = connection
        .query_row(
            "SELECT name, description, unitPrice, isExpirable, createdAt, updatedAt FROM Product WHERE id = ?1",
            [&created.product_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
        )
        .unwrap();
    assert_eq!(product.0, "New Product");
    assert_eq!(product.1, "description");
    assert_eq!(product.2, 2.375);
    assert!(!product.3);
    assert_eq!(product.4, product.5);
    assert!(product.4.ends_with("+00:00"));
    assert!(created.created_at.ends_with('Z'));
    assert_eq!(
        created.production_date.as_deref(),
        Some("2025-01-01T00:00:00.123Z")
    );
    let stored_dates: (String, String, String) = connection
        .query_row(
            "SELECT productionDate, expirationDate, createdAt FROM ProductBatch WHERE id = ?1",
            [&created.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(stored_dates.0, "2025-01-01T00:00:00.123+00:00");
    assert_eq!(stored_dates.1, "2026-12-31T23:59:59.999+00:00");
    assert!(stored_dates.2.ends_with("+00:00"));
}

#[test]
fn create_defaults_price_and_expirable_flag_and_requires_a_name() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = repo::create(
        &connection,
        "default",
        &input(
            None,
            None,
            Some("Defaults"),
            None,
            None,
            None,
            1,
            None,
            None,
        ),
    )
    .unwrap();
    let defaults: (f64, bool) = connection
        .query_row(
            "SELECT unitPrice, isExpirable FROM Product WHERE id = ?1",
            [&created.product_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(defaults, (0.0, true));
    let missing_name = repo::create(
        &connection,
        "default",
        &input(None, None, None, None, None, None, 1, None, None),
    )
    .unwrap_err();
    assert_eq!(missing_name.code, ErrorCode::Internal);
}

#[test]
fn create_existing_product_uses_supplied_id_and_updates_only_sent_expirable_flag() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let before = product_flag(&connection, "products-a-001");
    let created = repo::create(
        &connection,
        "default",
        &input(
            Some("products-a-001"),
            Some("provided-batch-id"),
            Some("ignored name"),
            Some("ignored description"),
            Some(999.0),
            Some(false),
            42,
            None,
            None,
        ),
    )
    .unwrap();
    assert_eq!(created.id, "provided-batch-id");
    assert_eq!(created.product_id, "products-a-001");
    assert_eq!(created.quantity, 42);
    let product: (String, f64, bool) = connection
        .query_row(
            "SELECT name, unitPrice, isExpirable FROM Product WHERE id = 'products-a-001'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(product.0, "Milk%_special");
    assert_eq!(product.1, 2.35);
    assert!(!product.2);
    assert_ne!(product_flag(&connection, "products-a-001").1, before.1);

    let no_flag_update = repo::create(
        &connection,
        "default",
        &input(
            Some("products-a-001"),
            None,
            None,
            None,
            None,
            None,
            1,
            None,
            None,
        ),
    )
    .unwrap();
    assert!(!product_flag(&connection, "products-a-001").0);
    assert_ne!(no_flag_update.id, created.id);
}

#[test]
fn create_rejects_products_outside_inventory_and_missing_inventory() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let other_inventory = repo::create(
        &connection,
        "default",
        &input(
            Some("products-b-001"),
            None,
            None,
            None,
            None,
            None,
            1,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(other_inventory.code, ErrorCode::ProductNotInInventory);
    let absent_product = repo::create(
        &connection,
        "default",
        &input(
            Some("missing-product"),
            None,
            None,
            None,
            None,
            None,
            1,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(absent_product.code, ErrorCode::ProductNotInInventory);
    let missing_inventory = repo::create(
        &connection,
        "missing-inventory",
        &input(
            None,
            None,
            Some("Missing inventory"),
            None,
            None,
            None,
            1,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(missing_inventory.code, ErrorCode::NotFound);
}

#[test]
fn create_batch_failure_rolls_back_new_product_and_existing_product_flag_update() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    common::install_products_failure_trigger(
        &connection,
        common::ProductFixtureTable::ProductBatch,
        common::ProductFixtureWrite::Insert,
    )
    .unwrap();
    let new_product = repo::create(
        &connection,
        "default",
        &input(
            None,
            None,
            Some("Rollback product"),
            None,
            None,
            None,
            1,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(new_product.code, ErrorCode::Database);
    let products: i64 = connection
        .query_row(
            "SELECT count(*) FROM Product WHERE name = 'Rollback product'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(products, 0);

    let before = product_flag(&connection, "products-a-001");
    let existing_product = repo::create(
        &connection,
        "default",
        &input(
            Some("products-a-001"),
            None,
            None,
            None,
            None,
            Some(!before.0),
            1,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(existing_product.code, ErrorCode::Database);
    assert_eq!(product_flag(&connection, "products-a-001"), before);
}

#[test]
fn create_preserves_decimal_price_and_long_names_and_descriptions() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let long_name = "N".repeat(10_000);
    let long_description = "D".repeat(10_000);
    let created = repo::create(
        &connection,
        "default",
        &input(
            None,
            None,
            Some(&long_name),
            Some(&long_description),
            Some(12.5),
            None,
            3,
            None,
            None,
        ),
    )
    .unwrap();
    let product: (String, String, f64) = connection
        .query_row(
            "SELECT name, description, unitPrice FROM Product WHERE id = ?1",
            [&created.product_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(product.0, long_name);
    assert_eq!(product.1, long_description);
    assert_eq!(product.2, 12.5);
}

#[test]
fn update_changes_product_and_batch_fields_and_returns_the_batch() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let updated = repo::update(
        &connection,
        "products-a-batch-001",
        &input(
            Some("products-a-001"),
            None,
            Some("Updated name"),
            Some("Updated description"),
            Some(12.5),
            Some(false),
            75,
            Some("2025-02-01T00:00:00.456Z"),
            Some("2026-11-30T23:59:59.999Z"),
        ),
    )
    .unwrap();
    assert_eq!(updated.id, "products-a-batch-001");
    assert_eq!(updated.product_id, "products-a-001");
    assert_eq!(updated.quantity, 75);
    assert_eq!(
        updated.production_date.as_deref(),
        Some("2025-02-01T00:00:00.456Z")
    );
    assert_eq!(
        updated.expiration_date.as_deref(),
        Some("2026-11-30T23:59:59.999Z")
    );
    let product: (String, String, f64, bool, String) = connection
        .query_row(
            "SELECT name, description, unitPrice, isExpirable, updatedAt FROM Product WHERE id = 'products-a-001'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .unwrap();
    assert_eq!(product.0, "Updated name");
    assert_eq!(product.1, "Updated description");
    assert_eq!(product.2, 12.5);
    assert!(!product.3);
    assert!(product.4.ends_with("+00:00"));
    let stored_dates: (String, String, String) = connection
        .query_row(
            "SELECT productionDate, expirationDate, createdAt FROM ProductBatch WHERE id = 'products-a-batch-001'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(stored_dates.0, "2025-02-01T00:00:00.456+00:00");
    assert_eq!(stored_dates.1, "2026-11-30T23:59:59.999+00:00");
}

#[test]
fn update_defaults_price_to_zero_preserves_unsent_flag_and_clears_missing_dates() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let updated = repo::update(
        &connection,
        "products-a-batch-001",
        &input(
            Some("products-a-001"),
            None,
            Some("Milk%_special"),
            None,
            None,
            None,
            11,
            None,
            None,
        ),
    )
    .unwrap();
    assert_eq!(updated.quantity, 11);
    assert_eq!(updated.production_date, None);
    assert_eq!(updated.expiration_date, None);
    let (unit_price, is_expirable): (f64, bool) = connection
        .query_row(
            "SELECT unitPrice, isExpirable FROM Product WHERE id = 'products-a-001'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(unit_price, 0.0);
    assert!(is_expirable);
}

#[test]
fn update_missing_batch_or_product_returns_not_found_without_partial_changes() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let original_name: String = connection
        .query_row(
            "SELECT name FROM Product WHERE id = 'products-a-001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let missing_batch = repo::update(
        &connection,
        "missing-batch",
        &input(
            Some("products-a-001"),
            None,
            Some("Changed"),
            None,
            None,
            None,
            99,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(missing_batch.code, ErrorCode::NotFound);
    let name_after_missing_batch: String = connection
        .query_row(
            "SELECT name FROM Product WHERE id = 'products-a-001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(name_after_missing_batch, original_name);

    let original_batch: (String, i32) = connection
        .query_row(
            "SELECT productId, quantity FROM ProductBatch WHERE id = 'products-a-batch-001'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let missing_product = repo::update(
        &connection,
        "products-a-batch-001",
        &input(
            Some("missing-product"),
            None,
            Some("Changed"),
            None,
            None,
            None,
            99,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(missing_product.code, ErrorCode::NotFound);
    let batch_after_missing_product: (String, i32) = connection
        .query_row(
            "SELECT productId, quantity FROM ProductBatch WHERE id = 'products-a-batch-001'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(batch_after_missing_product, original_batch);
}

#[test]
fn update_requires_product_id() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let error = repo::update(
        &connection,
        "products-a-batch-001",
        &input(
            None,
            None,
            Some("Changed"),
            None,
            None,
            None,
            99,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Internal);
}

#[test]
fn batch_update_trigger_failure_rolls_back_product_changes() {
    let (_path, db) = common::products_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let before = product_flag(&connection, "products-a-001");
    let name_before: String = connection
        .query_row(
            "SELECT name FROM Product WHERE id = 'products-a-001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    common::install_products_failure_trigger(
        &connection,
        common::ProductFixtureTable::ProductBatch,
        common::ProductFixtureWrite::Update,
    )
    .unwrap();
    let error = repo::update(
        &connection,
        "products-a-batch-001",
        &input(
            Some("products-a-001"),
            None,
            Some("Changed"),
            None,
            None,
            Some(false),
            99,
            None,
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Database);
    assert_eq!(product_flag(&connection, "products-a-001"), before);
    let name_after: String = connection
        .query_row(
            "SELECT name FROM Product WHERE id = 'products-a-001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(name_after, name_before);
    let quantity: i32 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = 'products-a-batch-001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(quantity, 10);
}
