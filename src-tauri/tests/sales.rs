#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

/*
 * Current app parity map: tests/unit/prisma-actions/sales.test.ts
 * createSale:
 * - "decrements batch quantity by sold amount" -> create_decrements_batch_quantity_by_sold_amount
 * - "picks earliest-expiring batch first" -> create_picks_earliest_expiring_batch_first
 * - "rejects products from another inventory" -> create_rejects_product_from_another_inventory
 * - "throws when requested quantity exceeds stock" -> create_rejects_quantity_above_available_stock
 * - "creates new customer inline..." -> create_inserts_inline_customer
 * - "rejects an inline customer whose phone already exists" -> create_rejects_inline_customer_phone_conflict
 * - "creates a distinct inline customer when phone is blank..." -> create_allows_distinct_inline_customer_without_phone
 * - "computes correct remaining amount with discount" -> create_defaults_discount_and_keeps_product_price_unchanged
 * updateSale: "updates paidAmount on an existing sale" -> update_payment_adds_amount_and_changes_only_payment_fields
 *   (translated to D7: the payment adds to paidAmount instead of replacing it; research R9)
 * updateSaleWithItems:
 * - "returns stock when the sold quantity is reduced" -> update_can_reduce_and_reuse_held_stock_or_swap_products
 * - "consumes more stock when the sold quantity is increased" -> update_reconciles_stock_and_replaces_items_and_header
 * - "lets an edit use stock the sale itself is holding" -> update_can_reduce_and_reuse_held_stock_or_swap_products
 * - "rejects an increase beyond available stock and rolls back" -> update_insufficient_stock_reports_available_after_return_and_rolls_back
 * - "regroups a FIFO-split sale into the requested quantity" -> update_reconciles_stock_and_replaces_items_and_header
 * - "swaps to a different product, returning the original stock" -> update_can_reduce_and_reuse_held_stock_or_swap_products
 * - "updates the sale scalar fields" -> update_reconciles_stock_and_replaces_items_and_header
 * deleteSale: "removes the sale record" -> delete_returns_batch_stock_and_cascades_sale_items
 * getAllSaleItems: "returns joined product and batch data for each item"
 *   -> tests/sales_list.rs sale_items_replay_every_golden_case_as_flat_merged_rows
 * getAllSalesPaginated: "paginates correctly with page size 10"
 *   -> tests/sales_list.rs computed_sales_sorts_continue_across_pages_with_ties_in_both_directions
 *      and paginated_sales_replay_every_golden_case_and_computed_row
 * All 19 current-app tests map (SC-001).
 */

mod common;

use inventory_management::error::ErrorCode;
use inventory_management::sales::{self, SaleInput, SaleLineInput, SalePaymentInput};
use inventory_management::sync::format::stored_bytes;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::{mpsc, Arc, Barrier};
use std::time::Duration;

const INVENTORY_A: &str = "default";
const INVENTORY_B: &str = "sales-inventory-b";
const USER_A: &str = "sales-user-a";
const CUSTOMER_A: &str = "sales-customer-a-001";
const CUSTOMER_B: &str = "sales-customer-b-001";
const PRODUCT_A: &str = "sales-product-a";
const PRODUCT_A2: &str = "sales-product-a2";
const PRODUCT_B: &str = "sales-product-b";
const TEST_PRODUCT: &str = "sales-write-test-product";
const TEST_BATCH_A: &str = "sales-write-test-batch-a";
const TEST_BATCH_B: &str = "sales-write-test-batch-b";
const TEST_BATCH_C: &str = "5eed0000-0000-4000-8000-000000000004";
const FIXED_CREATED_AT: &str = "2026-01-02T03:04:05.000+00:00";
const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

fn line(product_id: &str, quantity: i32, unit_price: f64) -> SaleLineInput {
    SaleLineInput {
        id: product_id.to_owned(),
        quantity,
        unit_price,
    }
}

fn input(customer_id: Option<&str>, products: Vec<SaleLineInput>) -> SaleInput {
    SaleInput {
        user_id: USER_A.to_owned(),
        paid_amount: 0.0,
        discount: Some(0.0),
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        customer_id: customer_id.map(str::to_owned),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products,
    }
}

fn edit_input(
    sale: &inventory_management::sales::Sale,
    customer_id: Option<&str>,
    paid_amount: f64,
    discount: Option<f64>,
    products: Vec<SaleLineInput>,
) -> SaleInput {
    SaleInput {
        user_id: sale.user_id.clone(),
        paid_amount,
        discount,
        date: "2026-02-02T00:00:00.000Z".to_owned(),
        pay_due_date: "2027-03-31T00:00:00.000Z".to_owned(),
        customer_id: customer_id.map(str::to_owned),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products,
    }
}

fn seed_sale(
    connection: &Connection,
    product_id: &str,
    quantity: i32,
) -> inventory_management::sales::Sale {
    sales::write::create(
        connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(product_id, quantity, 10.0)]),
    )
    .unwrap()
}

/// Runs an insert as a logged change, or as part of the change the caller's [`common::seed`] holds open.
fn insert_logged(
    connection: &Connection,
    write: impl FnOnce(&Connection) -> rusqlite::Result<usize>,
) -> rusqlite::Result<usize> {
    if connection.is_autocommit() {
        common::seed(connection, write)
    } else {
        write(connection)
    }
}

fn insert_product(connection: &Connection, id: &str, inventory_id: &str) {
    insert_logged(connection, |connection| connection.execute(
            "INSERT INTO Product (id, name, description, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES (?1, 'Write test product', NULL, 17.5, 1, ?2, ?3, ?3)",
            params![id, inventory_id, FIXED_CREATED_AT],
        ))
        .unwrap();
}

fn insert_customer(connection: &Connection, id: &str, inventory_id: &str) {
    insert_logged(connection, |connection| connection.execute(
        "INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES (?1, 'Sales', 'Write', NULL, NULL, ?2, ?3, ?3) ON CONFLICT(id) DO UPDATE SET inventoryId=excluded.inventoryId",
        params![id, inventory_id, FIXED_CREATED_AT],
    )).unwrap();
}

fn insert_batch(
    connection: &Connection,
    id: &str,
    product_id: &str,
    production_date: Option<&str>,
    expiration_date: Option<&str>,
    quantity: i32,
    created_at: &str,
) {
    insert_logged(connection, |connection| connection.execute(
            "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, product_id, production_date, expiration_date, quantity, created_at],
        ))
        .unwrap();
}

fn insert_test_product(connection: &Connection) {
    insert_product(connection, TEST_PRODUCT, INVENTORY_A);
}

fn stock(connection: &Connection, batch_id: &str) -> i32 {
    connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id=?1",
            [batch_id],
            |row| row.get(0),
        )
        .unwrap()
}

fn item_rows(connection: &Connection, sale_id: &str) -> Vec<(String, String, i32, f64)> {
    connection
        .prepare(
            "SELECT productId, batchId, quantity, unitPrice FROM SaleItem WHERE saleId=?1 ORDER BY rowid",
        )
        .unwrap()
        .query_map([sale_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn stored_sale(
    connection: &Connection,
    sale_id: &str,
) -> (f64, f64, String, String, String, String) {
    connection
        .query_row(
            "SELECT paidAmount, discount, date, payDueDate, createdAt, updatedAt FROM Sale WHERE id=?1",
            [sale_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
        )
        .unwrap()
}

fn sale_batches_json(connection: &Connection) -> Vec<Value> {
    let mut statement = connection
        .prepare(
            "SELECT id, productId, productionDate, expirationDate, quantity, createdAt FROM ProductBatch ORDER BY id",
        )
        .unwrap();
    statement
        .query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "productId": row.get::<_, String>(1)?,
                "productionDate": row.get::<_, Option<String>>(2)?,
                "expirationDate": row.get::<_, Option<String>>(3)?,
                "quantity": row.get::<_, i32>(4)?,
                "createdAt": row.get::<_, String>(5)?,
            }))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn operation_input(value: &Value, customer_id: Option<&str>) -> SaleInput {
    let mut object = value.as_object().unwrap().clone();
    object.remove("customerRef");
    if let Some(customer_id) = customer_id {
        object.insert(
            "customerId".to_owned(),
            Value::String(customer_id.to_owned()),
        );
    }
    serde_json::from_value(Value::Object(object)).unwrap()
}

#[test]
fn create_decrements_batch_quantity_by_sold_amount() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        50,
        FIXED_CREATED_AT,
    );

    let sale = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 10, 10.0)]),
    )
    .unwrap();

    assert_eq!(stock(&connection, TEST_BATCH_A), 40);
    assert_eq!(
        item_rows(&connection, &sale.id),
        vec![(TEST_PRODUCT.to_owned(), TEST_BATCH_A.to_owned(), 10, 10.0)]
    );
}

#[test]
fn create_picks_earliest_expiring_batch_first() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        Some("2026-06-01T00:00:00.000+00:00"),
        20,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        TEST_PRODUCT,
        None,
        Some("2027-12-31T00:00:00.000+00:00"),
        30,
        FIXED_CREATED_AT,
    );

    let sale = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 10, 10.0)]),
    )
    .unwrap();

    assert_eq!(stock(&connection, TEST_BATCH_A), 10);
    assert_eq!(stock(&connection, TEST_BATCH_B), 30);
    assert_eq!(item_rows(&connection, &sale.id)[0].1, TEST_BATCH_A);
}

#[test]
fn create_rejects_product_from_another_inventory() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let before = common::sales_snapshot(&connection).unwrap();

    let error = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(PRODUCT_B, 5, 20.0)]),
    )
    .unwrap_err();

    assert_eq!(error.code, ErrorCode::ProductNotInInventory);
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
}

#[test]
fn create_rejects_quantity_above_available_stock() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        5,
        FIXED_CREATED_AT,
    );
    let before = common::sales_snapshot(&connection).unwrap();

    let error = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 10, 10.0)]),
    )
    .unwrap_err();

    assert_eq!(error.code, ErrorCode::InsufficientStock);
    assert_eq!(error.detail.as_deref(), Some("sales-write-test-product:5"));
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
}

#[test]
fn create_inserts_inline_customer() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        20,
        FIXED_CREATED_AT,
    );
    let mut request = input(None, vec![line(TEST_PRODUCT, 5, 20.0)]);
    request.customer_firstname = Some("Inline".to_owned());
    request.customer_lastname = Some("Customer".to_owned());
    request.customer_phone = Some("01299999999".to_owned());
    request.customer_address = Some("Inline Street".to_owned());
    let customer_count: i64 = connection
        .query_row("SELECT count(*) FROM Customer", [], |row| row.get(0))
        .unwrap();

    let sale = sales::write::create(&connection, INVENTORY_A, &request).unwrap();

    let customer: (String, String, Option<String>, Option<String>) = connection
        .query_row(
            "SELECT firstname, lastname, phone, address FROM Customer WHERE id=?1",
            [&sale.customer_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    let next_count: i64 = connection
        .query_row("SELECT count(*) FROM Customer", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        customer,
        (
            "Inline".to_owned(),
            "Customer".to_owned(),
            Some("01299999999".to_owned()),
            Some("Inline Street".to_owned())
        )
    );
    assert_eq!(next_count, customer_count + 1);
}

#[test]
fn create_rejects_inline_customer_phone_conflict() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Customer SET phone='01277777777' WHERE id=?1",
            [CUSTOMER_A],
        )
    })
    .unwrap();
    let mut request = input(None, vec![]);
    request.customer_firstname = Some("Clashing".to_owned());
    request.customer_lastname = Some("Customer".to_owned());
    request.customer_phone = Some("01277777777".to_owned());
    let before = common::sales_snapshot(&connection).unwrap();

    let error = sales::write::create(&connection, INVENTORY_A, &request).unwrap_err();

    assert_eq!(error.code, ErrorCode::PhoneConflict);
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
}

#[test]
fn create_allows_distinct_inline_customer_without_phone() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let mut request = input(None, vec![]);
    request.customer_firstname = Some("Blank".to_owned());
    request.customer_lastname = Some("Phone".to_owned());
    request.customer_phone = Some("".to_owned());

    let sale = sales::write::create(&connection, INVENTORY_A, &request).unwrap();

    let phone: Option<String> = connection
        .query_row(
            "SELECT phone FROM Customer WHERE id=?1",
            [&sale.customer_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(phone, None);
    assert_ne!(sale.customer_id, CUSTOMER_A);
}

#[test]
fn create_defaults_discount_and_keeps_product_price_unchanged() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        100,
        FIXED_CREATED_AT,
    );
    let original_price: f64 = connection
        .query_row(
            "SELECT unitPrice FROM Product WHERE id=?1",
            [TEST_PRODUCT],
            |row| row.get(0),
        )
        .unwrap();
    let original_products = common::sales_snapshot(&connection).unwrap().products;
    let mut request = input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 10, 10.0)]);
    request.discount = None;

    let sale = sales::write::create(&connection, INVENTORY_A, &request).unwrap();

    let (paid, discount, _, _, _, _) = stored_sale(&connection, &sale.id);
    let product_price: f64 = connection
        .query_row(
            "SELECT unitPrice FROM Product WHERE id=?1",
            [TEST_PRODUCT],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(paid, 0.0);
    assert_eq!(discount, 0.0);
    assert_eq!(product_price, original_price);
    assert_eq!(
        common::sales_snapshot(&connection).unwrap().products,
        original_products
    );
}

#[test]
fn create_allocates_across_batches_and_replays_each_line_in_order() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        Some("2027-01-01T00:00:00.000+00:00"),
        3,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        TEST_PRODUCT,
        None,
        Some("2027-06-01T00:00:00.000+00:00"),
        10,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_C,
        TEST_PRODUCT,
        None,
        None,
        5,
        FIXED_CREATED_AT,
    );

    let sale = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 6, 7.25)]),
    )
    .unwrap();

    assert_eq!(
        (
            stock(&connection, TEST_BATCH_A),
            stock(&connection, TEST_BATCH_B),
            stock(&connection, TEST_BATCH_C)
        ),
        (0, 7, 5)
    );
    assert_eq!(
        item_rows(&connection, &sale.id),
        vec![
            (TEST_PRODUCT.to_owned(), TEST_BATCH_A.to_owned(), 3, 7.25),
            (TEST_PRODUCT.to_owned(), TEST_BATCH_B.to_owned(), 3, 7.25),
        ]
    );
}

#[test]
fn create_second_line_reports_stock_left_after_the_first_line_and_rolls_back() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        8,
        FIXED_CREATED_AT,
    );
    let before = common::sales_snapshot(&connection).unwrap();

    let error = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(
            Some(CUSTOMER_A),
            vec![line(TEST_PRODUCT, 4, 10.0), line(TEST_PRODUCT, 5, 10.0)],
        ),
    )
    .unwrap_err();

    assert_eq!(error.detail.as_deref(), Some("sales-write-test-product:4"));
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
}

#[test]
fn create_rejects_customer_from_another_inventory() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let before = common::sales_snapshot(&connection).unwrap();

    let error = sales::write::create(&connection, INVENTORY_A, &input(Some(CUSTOMER_B), vec![]))
        .unwrap_err();

    assert_eq!(error.code, ErrorCode::CustomerNotInInventory);
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
}

#[test]
fn create_second_line_product_from_another_inventory_rolls_back() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        10,
        FIXED_CREATED_AT,
    );
    let before = common::sales_snapshot(&connection).unwrap();

    let error = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(
            Some(CUSTOMER_A),
            vec![line(TEST_PRODUCT, 2, 10.0), line(PRODUCT_B, 1, 10.0)],
        ),
    )
    .unwrap_err();

    assert_eq!(error.code, ErrorCode::ProductNotInInventory);
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
}

#[test]
fn create_requires_existing_user_and_stores_dates_in_database_format() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let sale =
        sales::write::create(&connection, INVENTORY_A, &input(Some(CUSTOMER_A), vec![])).unwrap();
    let (_, _, date, due_date, created_at, updated_at) = stored_sale(&connection, &sale.id);
    assert_eq!(date, "2026-06-10T20:30:00.000+00:00");
    assert_eq!(due_date, "2026-12-31T00:00:00.000+00:00");
    assert!(created_at.ends_with("+00:00"));
    assert_eq!(created_at, updated_at);
    assert!(sale.date.ends_with('Z'));
    assert!(sale.created_at.ends_with('Z'));

    let mut invalid = input(Some(CUSTOMER_A), vec![]);
    invalid.user_id = "missing-user".to_owned();
    assert_eq!(
        sales::write::create(&connection, INVENTORY_A, &invalid)
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
}

#[test]
fn sale_line_input_rejects_batch_id_and_unknown_fields() {
    assert!(serde_json::from_str::<SaleLineInput>(
        r#"{"id":"product","quantity":1,"unitPrice":1,"batchId":"batch"}"#
    )
    .is_err());
    assert!(serde_json::from_str::<SaleLineInput>(
        r#"{"id":"product","quantity":1,"unitPrice":1,"unexpected":true}"#
    )
    .is_err());
}

#[test]
fn create_rolls_back_every_write_step_when_a_trigger_fails() {
    use common::{PurchaseFixtureWrite as Write, SaleFixtureTable as Table};

    let cases = [
        (Table::Customer, Write::Insert, true),
        (Table::Sale, Write::Insert, false),
        (Table::ProductBatch, Write::Update, false),
        (Table::SaleItem, Write::Insert, false),
    ];
    for (table, operation, inline_customer) in cases {
        let (_path, db) = common::sales_fixture().unwrap();
        let connection = db.0.lock().unwrap();
        insert_test_product(&connection);
        insert_batch(
            &connection,
            TEST_BATCH_A,
            TEST_PRODUCT,
            None,
            None,
            10,
            FIXED_CREATED_AT,
        );
        let before = common::sales_snapshot(&connection).unwrap();
        common::install_sales_failure_trigger(&connection, table, operation).unwrap();
        let mut request = input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 2, 10.0)]);
        if inline_customer {
            request.customer_id = None;
            request.customer_firstname = Some("Rollback".to_owned());
            request.customer_lastname = Some("Customer".to_owned());
            request.customer_phone = Some("01999999999".to_owned());
        }

        let error = sales::write::create(&connection, INVENTORY_A, &request).unwrap_err();

        assert_eq!(error.code, ErrorCode::Database);
        assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
    }
}

#[test]
fn create_replays_golden_operation_snapshot() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::sales_golden().unwrap();
    let operation = &golden["operations"][0];
    let request = operation_input(&operation["operation"]["input"], None);

    let sale = sales::write::create(&connection, INVENTORY_A, &request).unwrap();

    assert_eq!(
        sale_batches_json(&connection),
        operation["productBatches"].as_array().unwrap().to_vec()
    );
    let expected_items = operation["saleItems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["productId"].as_str().unwrap().to_owned(),
                item["batchId"].as_str().unwrap().to_owned(),
                item["quantity"].as_i64().unwrap() as i32,
                item["unitPrice"].as_f64().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(item_rows(&connection, &sale.id), expected_items);
}

#[test]
fn allocation_orders_equal_dates_by_production_then_created_then_fixture_rowid() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        Some("2024-01-01T00:00:00.000+00:00"),
        Some("2035-01-01T00:00:00.000+00:00"),
        1,
        "2026-01-02T03:04:05.000+00:00",
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        TEST_PRODUCT,
        Some("2025-01-01T00:00:00.000+00:00"),
        Some("2035-01-01T00:00:00.000+00:00"),
        1,
        "2026-01-02T03:04:05.000+00:00",
    );
    insert_batch(
        &connection,
        TEST_BATCH_C,
        TEST_PRODUCT,
        None,
        Some("2035-01-01T00:00:00.000+00:00"),
        1,
        "2026-01-02T03:04:05.000+00:00",
    );
    let same_date_a = "sales-write-tie-created-a";
    let same_date_b = "sales-write-tie-created-b";
    insert_batch(
        &connection,
        same_date_a,
        TEST_PRODUCT,
        Some("2025-01-01T00:00:00.000+00:00"),
        Some("2035-01-01T00:00:00.000+00:00"),
        1,
        "2026-01-01T00:00:00.000+00:00",
    );
    insert_batch(
        &connection,
        same_date_b,
        TEST_PRODUCT,
        Some("2025-01-01T00:00:00.000+00:00"),
        Some("2035-01-01T00:00:00.000+00:00"),
        1,
        "2026-01-03T00:00:00.000+00:00",
    );
    let same_created_tie = "sales-write-tie-created-equal";
    insert_batch(
        &connection,
        same_created_tie,
        TEST_PRODUCT,
        Some("2025-01-01T00:00:00.000+00:00"),
        Some("2035-01-01T00:00:00.000+00:00"),
        1,
        FIXED_CREATED_AT,
    );

    let sale = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 6, 5.0)]),
    )
    .unwrap();

    let batches = item_rows(&connection, &sale.id)
        .into_iter()
        .map(|row| row.1)
        .collect::<Vec<_>>();
    assert_eq!(
        batches,
        vec![
            TEST_BATCH_A,
            same_date_a,
            TEST_BATCH_B,
            same_created_tie,
            same_date_b,
            TEST_BATCH_C
        ]
    );
}

#[test]
fn allocation_uses_legacy_expiration_text_before_same_day_iso_and_skips_zero_batches() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        Some("2027-01-01 00:00:00"),
        1,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        TEST_PRODUCT,
        None,
        Some("2027-01-01T00:00:00.000+00:00"),
        2,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_C,
        TEST_PRODUCT,
        None,
        Some("2020-01-01T00:00:00.000+00:00"),
        0,
        FIXED_CREATED_AT,
    );

    let sale = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 2, 5.0)]),
    )
    .unwrap();

    let rows = item_rows(&connection, &sale.id);
    assert_eq!(
        rows.iter().map(|row| row.1.as_str()).collect::<Vec<_>>(),
        vec![TEST_BATCH_A, TEST_BATCH_B]
    );
    assert_eq!(stock(&connection, TEST_BATCH_C), 0);
}

#[test]
fn allocation_includes_expired_batches_first() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        Some("2020-01-01T00:00:00.000+00:00"),
        2,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        TEST_PRODUCT,
        None,
        Some("2099-01-01T00:00:00.000+00:00"),
        10,
        FIXED_CREATED_AT,
    );

    let sale = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 5, 5.0)]),
    )
    .unwrap();

    assert_eq!(
        item_rows(&connection, &sale.id),
        vec![
            (TEST_PRODUCT.to_owned(), TEST_BATCH_A.to_owned(), 2, 5.0),
            (TEST_PRODUCT.to_owned(), TEST_BATCH_B.to_owned(), 3, 5.0),
        ]
    );
}

#[test]
fn allocation_query_uses_product_batch_index() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let plan = connection
        .prepare("EXPLAIN QUERY PLAN SELECT id, quantity FROM ProductBatch WHERE productId = ?1 AND quantity > 0 ORDER BY CASE WHEN expirationDate IS NULL THEN 1 ELSE 0 END, expirationDate ASC, CASE WHEN productionDate IS NULL THEN 1 ELSE 0 END, productionDate ASC, createdAt ASC")
        .unwrap()
        .query_map([PRODUCT_A], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join(" ");
    assert!(plan.contains("ProductBatch_productId_idx"), "{plan}");
}

#[test]
fn concurrent_sales_on_the_last_unit_allow_exactly_one_writer_in_both_start_orders() {
    for first_is_connection_a in [true, false] {
        let (path, db) = common::sales_fixture().unwrap();
        {
            let connection = db.0.lock().unwrap();
            insert_test_product(&connection);
            insert_batch(
                &connection,
                TEST_BATCH_A,
                TEST_PRODUCT,
                None,
                None,
                1,
                FIXED_CREATED_AT,
            );
        }
        drop(db);

        let barrier = Arc::new(Barrier::new(3));
        let (ready_tx, ready_rx) = mpsc::channel();
        let mut workers = Vec::new();
        for (connection_id, is_first) in
            [("a", first_is_connection_a), ("b", !first_is_connection_a)]
        {
            let worker_path = path.clone();
            let worker_barrier = Arc::clone(&barrier);
            let ready = ready_tx.clone();
            workers.push(std::thread::spawn(move || {
                let connection = Connection::open(worker_path).unwrap();
                connection.busy_timeout(Duration::from_secs(5)).unwrap();
                connection
                    .pragma_update(None, "foreign_keys", "ON")
                    .unwrap();
                ready.send(()).unwrap();
                worker_barrier.wait();
                if !is_first {
                    std::thread::sleep(Duration::from_millis(20));
                }
                let result = sales::write::create(
                    &connection,
                    INVENTORY_A,
                    &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 1, 8.0)]),
                );
                (connection_id, result)
            }));
        }
        drop(ready_tx);
        ready_rx.recv().unwrap();
        ready_rx.recv().unwrap();
        barrier.wait();
        let outcomes = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            outcomes.iter().filter(|(_, result)| result.is_ok()).count(),
            1
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, result)| result
                    .as_ref()
                    .is_err_and(|error| error.code == ErrorCode::InsufficientStock))
                .count(),
            1
        );
        let connection = Connection::open(path).unwrap();
        let remaining: i32 = connection
            .query_row(
                "SELECT quantity FROM ProductBatch WHERE id=?1",
                [TEST_BATCH_A],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining, 0);
    }
}

#[test]
fn update_reconciles_stock_and_replaces_items_and_header() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    // A second customer of this inventory: the app never moves one between inventories.
    let second_customer = "sales-customer-a-002";
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        Some("2035-01-01T00:00:00.000+00:00"),
        5,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        TEST_PRODUCT,
        None,
        Some("2036-01-01T00:00:00.000+00:00"),
        2,
        FIXED_CREATED_AT,
    );
    insert_customer(&connection, second_customer, INVENTORY_A);
    let sale = seed_sale(&connection, TEST_PRODUCT, 5);
    assert_eq!(stock(&connection, TEST_BATCH_A), 0);
    assert_eq!(stock(&connection, TEST_BATCH_B), 2);
    let updated = sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        &sale.id,
        &edit_input(
            &sale,
            Some(second_customer),
            12.0,
            None,
            vec![line(TEST_PRODUCT, 7, 8.0)],
        ),
    )
    .unwrap();
    assert_eq!(stock(&connection, TEST_BATCH_A), 0);
    assert_eq!(stock(&connection, TEST_BATCH_B), 0);
    assert_eq!(
        item_rows(&connection, &sale.id),
        vec![
            (TEST_PRODUCT.to_owned(), TEST_BATCH_A.to_owned(), 5, 8.0),
            (TEST_PRODUCT.to_owned(), TEST_BATCH_B.to_owned(), 2, 8.0)
        ]
    );
    assert_eq!(updated.customer_id, second_customer);
    assert_eq!(updated.paid_amount, 12.0);
    assert_eq!(updated.discount, 0.0);
    assert!(updated.updated_at >= sale.updated_at);
}

#[test]
fn update_can_reduce_and_reuse_held_stock_or_swap_products() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        Some("2035-01-01T00:00:00.000+00:00"),
        20,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        PRODUCT_A2,
        None,
        Some("2035-01-01T00:00:00.000+00:00"),
        50,
        FIXED_CREATED_AT,
    );
    let sale = seed_sale(&connection, TEST_PRODUCT, 20);

    sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        &sale.id,
        &edit_input(
            &sale,
            Some(CUSTOMER_A),
            50.0,
            Some(0.0),
            vec![line(TEST_PRODUCT, 5, 10.0)],
        ),
    )
    .unwrap();
    assert_eq!(stock(&connection, TEST_BATCH_A), 15);
    sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        &sale.id,
        &edit_input(
            &sale,
            Some(CUSTOMER_A),
            50.0,
            Some(0.0),
            vec![line(TEST_PRODUCT, 20, 10.0)],
        ),
    )
    .unwrap();
    assert_eq!(stock(&connection, TEST_BATCH_A), 0);
    sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        &sale.id,
        &edit_input(
            &sale,
            Some(CUSTOMER_A),
            50.0,
            Some(0.0),
            vec![line(PRODUCT_A2, 10, 10.0)],
        ),
    )
    .unwrap();
    assert_eq!(stock(&connection, TEST_BATCH_A), 20);
    assert_eq!(stock(&connection, TEST_BATCH_B), 40);
    assert_eq!(
        item_rows(&connection, &sale.id),
        vec![(PRODUCT_A2.to_owned(), TEST_BATCH_B.to_owned(), 10, 10.0)]
    );
}

#[test]
fn update_insufficient_stock_reports_available_after_return_and_rolls_back() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        Some("2035-01-01T00:00:00.000+00:00"),
        5,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        TEST_PRODUCT,
        None,
        Some("2036-01-01T00:00:00.000+00:00"),
        2,
        FIXED_CREATED_AT,
    );
    let sale = seed_sale(&connection, TEST_PRODUCT, 5);
    let before = common::sales_snapshot(&connection).unwrap();
    let error = sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        &sale.id,
        &edit_input(
            &sale,
            Some(CUSTOMER_A),
            10.0,
            Some(0.0),
            vec![line(TEST_PRODUCT, 8, 10.0)],
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InsufficientStock);
    assert_eq!(
        error.detail.as_deref(),
        Some(format!("{TEST_PRODUCT}:7").as_str())
    );
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
}

#[test]
fn update_missing_and_foreign_inventory_sale_return_scoped_error() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let missing = sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        "missing-sale",
        &input(Some(CUSTOMER_A), vec![]),
    )
    .unwrap_err();
    assert_eq!(missing.code, ErrorCode::SaleNotInInventory);
    insert_customer(&connection, "sales-customer-foreign", INVENTORY_B);
    let foreign = sales::write::create(
        &connection,
        INVENTORY_B,
        &input(Some("sales-customer-foreign"), vec![]),
    )
    .unwrap();
    let error = sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        &foreign.id,
        &input(Some(CUSTOMER_A), vec![]),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::SaleNotInInventory);
}

#[test]
fn update_phone_conflict_and_write_failures_roll_back_every_table() {
    use common::{PurchaseFixtureWrite as Write, SaleFixtureTable as Table};
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        5,
        FIXED_CREATED_AT,
    );
    let sale = seed_sale(&connection, TEST_PRODUCT, 2);
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Customer SET phone='01277777777' WHERE id=?1",
            [CUSTOMER_A],
        )
    })
    .unwrap();
    let before = common::sales_snapshot(&connection).unwrap();
    let conflict = sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        &sale.id,
        &SaleInput {
            customer_phone: Some("01277777777".to_owned()),
            customer_firstname: Some("New".to_owned()),
            customer_lastname: Some("Customer".to_owned()),
            customer_id: None,
            ..edit_input(
                &sale,
                None,
                0.0,
                Some(0.0),
                vec![line(TEST_PRODUCT, 2, 10.0)],
            )
        },
    )
    .unwrap_err();
    assert_eq!(conflict.code, ErrorCode::PhoneConflict);
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
    for (table, operation) in [
        (Table::ProductBatch, Write::Update),
        (Table::SaleItem, Write::Delete),
        (Table::SaleItem, Write::Insert),
        (Table::Sale, Write::Update),
    ] {
        common::install_sales_failure_trigger(&connection, table, operation).unwrap();
        assert!(sales::write::update_with_items(
            &connection,
            INVENTORY_A,
            &sale.id,
            &edit_input(
                &sale,
                Some(CUSTOMER_A),
                1.0,
                Some(2.0),
                vec![line(TEST_PRODUCT, 3, 11.0)]
            )
        )
        .is_err());
        assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
        connection.execute_batch("DROP TRIGGER IF EXISTS fail_sale_customer_insert; DROP TRIGGER IF EXISTS fail_sale_batch_update; DROP TRIGGER IF EXISTS fail_sale_item_delete; DROP TRIGGER IF EXISTS fail_sale_item_insert; DROP TRIGGER IF EXISTS fail_sale_sale_update;").unwrap();
    }
    connection.execute_batch("CREATE TEMP TRIGGER fail_sale_batch_decrement BEFORE UPDATE ON ProductBatch WHEN NEW.quantity < OLD.quantity BEGIN SELECT RAISE(ABORT, 'forced batch decrement failure'); END;").unwrap();
    assert!(sales::write::update_with_items(
        &connection,
        INVENTORY_A,
        &sale.id,
        &edit_input(
            &sale,
            Some(CUSTOMER_A),
            1.0,
            Some(2.0),
            vec![line(TEST_PRODUCT, 3, 11.0)],
        ),
    )
    .is_err());
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
    connection
        .execute_batch("DROP TRIGGER IF EXISTS fail_sale_batch_decrement;")
        .unwrap();

    let customer_edit = || SaleInput {
        customer_id: None,
        customer_firstname: Some("Rollback".to_owned()),
        customer_lastname: Some("Customer".to_owned()),
        customer_phone: Some("01288888888".to_owned()),
        customer_address: Some("New customer from edit".to_owned()),
        ..edit_input(
            &sale,
            None,
            1.0,
            Some(2.0),
            vec![line(TEST_PRODUCT, 3, 11.0)],
        )
    };

    common::install_sales_failure_trigger(&connection, Table::Customer, Write::Insert).unwrap();
    let customer_insert_error =
        sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &customer_edit())
            .unwrap_err();
    assert_eq!(customer_insert_error.code, ErrorCode::Database);
    assert!(customer_insert_error
        .internal_detail()
        .is_some_and(|detail| detail.contains("forced sales fixture failure")));
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
    connection
        .execute_batch("DROP TRIGGER IF EXISTS fail_sale_customer_insert;")
        .unwrap();

    common::install_sales_failure_trigger(&connection, Table::Sale, Write::Update).unwrap();
    let later_step_error =
        sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &customer_edit())
            .unwrap_err();
    assert_eq!(later_step_error.code, ErrorCode::Database);
    assert!(later_step_error
        .internal_detail()
        .is_some_and(|detail| detail.contains("forced sales fixture failure")));
    assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
    connection
        .execute_batch("DROP TRIGGER IF EXISTS fail_sale_sale_update;")
        .unwrap();

    let successful_edit =
        sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &customer_edit())
            .unwrap();
    assert_ne!(successful_edit.customer_id, CUSTOMER_A);
    let after_control = common::sales_snapshot(&connection).unwrap();
    assert_eq!(after_control.customers.len(), before.customers.len() + 1);
    assert_eq!(after_control.sales.len(), before.sales.len());
    assert_eq!(
        after_control
            .sales
            .iter()
            .find(|row| row[0] == rusqlite::types::Value::Text(successful_edit.id.clone()))
            .unwrap()[2],
        rusqlite::types::Value::Text(successful_edit.customer_id)
    );
}

#[test]
fn update_payment_adds_amount_and_changes_only_payment_fields() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        10,
        FIXED_CREATED_AT,
    );
    let sale = seed_sale(&connection, TEST_PRODUCT, 2);
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Sale SET paidAmount=0, discount=3 WHERE id=?1",
            [&sale.id],
        )
    })
    .unwrap();
    let before_items = item_rows(&connection, &sale.id);
    let before_stock = stock(&connection, TEST_BATCH_A);
    let before = stored_sale(&connection, &sale.id);
    let updated = sales::write::update_payment(
        &connection,
        &sale.id,
        &SalePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 10.0,
            pay_due_date: "2027-01-01T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(updated.paid_amount, 10.0);
    assert_eq!(item_rows(&connection, &sale.id), before_items);
    assert_eq!(stock(&connection, TEST_BATCH_A), before_stock);
    let after = stored_sale(&connection, &sale.id);
    assert_eq!(after.0, 10.0);
    assert_eq!(after.1, before.1);
    assert_eq!(after.2, before.2);
    assert_ne!(after.3, before.3);
    assert_eq!(after.4, before.4);
    let plus_twenty = sales::write::update_payment(
        &connection,
        &sale.id,
        &SalePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 5.0,
            pay_due_date: "2027-01-01T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(plus_twenty.paid_amount, 15.0);
    let half = sales::write::update_payment(
        &connection,
        &sale.id,
        &SalePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 0.5,
            pay_due_date: "2027-01-01T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap();
    let paid = sales::write::update_payment(
        &connection,
        &sale.id,
        &SalePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 0.5,
            pay_due_date: "2027-01-01T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(half.paid_amount, 15.5);
    assert_eq!(paid.paid_amount, 16.0);
}

#[test]
fn update_payment_missing_sale_is_not_found_and_unknown_input_is_rejected() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let error = sales::write::update_payment(
        &connection,
        "missing-sale",
        &SalePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 1.0,
            pay_due_date: DUE_DATE.to_owned(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(serde_json::from_value::<SalePaymentInput>(
        json!({"paidAmount":1,"payDueDate":DUE_DATE,"extra":true})
    )
    .is_err());
}

#[test]
fn delete_returns_batch_stock_and_cascades_sale_items() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        Some("2035-01-01T00:00:00.000+00:00"),
        5,
        FIXED_CREATED_AT,
    );
    insert_batch(
        &connection,
        TEST_BATCH_B,
        TEST_PRODUCT,
        None,
        Some("2036-01-01T00:00:00.000+00:00"),
        4,
        FIXED_CREATED_AT,
    );
    let sale = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(
            Some(CUSTOMER_A),
            vec![
                line(TEST_PRODUCT, 3, 10.0),
                line(TEST_PRODUCT, 2, 10.0),
                line(TEST_PRODUCT, 4, 10.0),
            ],
        ),
    )
    .unwrap();
    assert_eq!(stock(&connection, TEST_BATCH_A), 0);
    assert_eq!(stock(&connection, TEST_BATCH_B), 0);
    assert_eq!(
        item_rows(&connection, &sale.id)
            .iter()
            .map(|item| (item.1.as_str(), item.2))
            .collect::<Vec<_>>(),
        vec![(TEST_BATCH_A, 3), (TEST_BATCH_A, 2), (TEST_BATCH_B, 4)]
    );
    sales::write::delete(&connection, &sale.id, USER_A).unwrap();
    assert_eq!(stock(&connection, TEST_BATCH_A), 5);
    assert_eq!(stock(&connection, TEST_BATCH_B), 4);
    let count: i64 = connection
        .query_row("SELECT count(*) FROM Sale WHERE id=?1", [&sale.id], |row| {
            row.get(0)
        })
        .unwrap();
    let item_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM SaleItem WHERE saleId=?1",
            [&sale.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(item_count, 0);
}

#[test]
fn golden_edit_raise_lower_swap_and_delete_replay_expected_batches_and_items() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::sales_golden().unwrap();
    let operations = golden["operations"].as_array().unwrap();
    let created = sales::write::create(
        &connection,
        INVENTORY_A,
        &operation_input(&operations[0]["operation"]["input"], None),
    )
    .unwrap();
    for operation in operations.iter().take(4).skip(1) {
        let request = operation_input(&operation["operation"]["input"], Some(&created.customer_id));
        sales::write::update_with_items(&connection, INVENTORY_A, &created.id, &request).unwrap();
        assert_eq!(
            sale_batches_json(&connection),
            operation["productBatches"].as_array().unwrap().to_vec()
        );
        let expected = operation["saleItems"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                (
                    item["productId"].as_str().unwrap().to_owned(),
                    item["batchId"].as_str().unwrap().to_owned(),
                    item["quantity"].as_i64().unwrap() as i32,
                    item["unitPrice"].as_f64().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(item_rows(&connection, &created.id), expected);
    }
    let delete_operation = &operations[4];
    let deleted = sales::write::delete(&connection, &created.id, USER_A).unwrap();
    assert_eq!(deleted.id, created.id);
    assert_eq!(
        sale_batches_json(&connection),
        delete_operation["productBatches"]
            .as_array()
            .unwrap()
            .to_vec()
    );
    assert!(item_rows(&connection, &created.id).is_empty());
}

#[test]
fn delete_missing_sale_and_write_failures_roll_back() {
    use common::{PurchaseFixtureWrite as Write, SaleFixtureTable as Table};
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    insert_test_product(&connection);
    insert_batch(
        &connection,
        TEST_BATCH_A,
        TEST_PRODUCT,
        None,
        None,
        5,
        FIXED_CREATED_AT,
    );
    let sale = seed_sale(&connection, TEST_PRODUCT, 2);
    assert_eq!(
        sales::write::delete(&connection, "missing-sale", USER_A)
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    let before = common::sales_snapshot(&connection).unwrap();
    for (table, operation) in [
        (Table::ProductBatch, Write::Update),
        (Table::Sale, Write::Delete),
    ] {
        common::install_sales_failure_trigger(&connection, table, operation).unwrap();
        assert!(sales::write::delete(&connection, &sale.id, USER_A).is_err());
        assert_eq!(common::sales_snapshot(&connection).unwrap(), before);
        connection.execute_batch("DROP TRIGGER IF EXISTS fail_sale_batch_update; DROP TRIGGER IF EXISTS fail_sale_sale_delete;").unwrap();
    }
}

fn change_count(connection: &Connection) -> i64 {
    connection
        .query_row("SELECT COUNT(*) FROM \"Change\"", [], |row| row.get(0))
        .unwrap()
}

/// The user and operations of the newest change.
fn last_change(connection: &Connection) -> (String, Vec<Value>) {
    let payload: Vec<u8> = connection
        .query_row(
            "SELECT payload FROM \"Change\" ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let change: Value = serde_json::from_slice(&stored_bytes(&payload).unwrap()).unwrap();
    (
        change["user"]["id"].as_str().unwrap().to_owned(),
        change["body"]["ops"].as_array().unwrap().clone(),
    )
}

fn op_names(ops: &[Value]) -> Vec<&str> {
    ops.iter().map(|op| op["op"].as_str().unwrap()).collect()
}

fn item_ids(connection: &Connection, sale_id: &str) -> Vec<String> {
    connection
        .prepare("SELECT id FROM SaleItem WHERE saleId=?1 ORDER BY rowid")
        .unwrap()
        .query_map([sale_id], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn movement_count(connection: &Connection) -> i64 {
    connection
        .query_row("SELECT COUNT(*) FROM StockMovement", [], |row| row.get(0))
        .unwrap()
}

/// Two batches of the test product, and a sale of 7 units split across them (5 + 2).
fn split_sale(connection: &Connection) -> (SaleInput, inventory_management::sales::Sale) {
    common::seed(connection, |connection| {
        insert_test_product(connection);
        insert_batch(
            connection,
            TEST_BATCH_A,
            TEST_PRODUCT,
            None,
            Some("2035-01-01T00:00:00.000+00:00"),
            5,
            FIXED_CREATED_AT,
        );
        insert_batch(
            connection,
            TEST_BATCH_B,
            TEST_PRODUCT,
            None,
            Some("2036-01-01T00:00:00.000+00:00"),
            10,
            FIXED_CREATED_AT,
        );
        Ok(())
    })
    .unwrap();
    let mut request = input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 7, 10.0)]);
    request.paid_amount = 20.0;
    let sale = sales::write::create(connection, INVENTORY_A, &request).unwrap();
    (request, sale)
}

#[test]
fn an_edit_of_only_the_due_date_keeps_the_item_rows_and_logs_no_items() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let (mut request, sale) = split_sale(&connection);
    let ids = item_ids(&connection, &sale.id);
    assert_eq!(ids.len(), 2);
    let movements = movement_count(&connection);
    let changes = change_count(&connection);

    request.pay_due_date = "2027-03-31T00:00:00.000Z".to_owned();
    sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &request).unwrap();

    assert_eq!(item_ids(&connection, &sale.id), ids);
    assert_eq!(movement_count(&connection), movements);
    assert_eq!(stock(&connection, TEST_BATCH_B), 8);
    assert_eq!(change_count(&connection), changes + 1);
    let (user, ops) = last_change(&connection);
    assert_eq!(user, USER_A);
    assert_eq!(op_names(&ops), ["set"]);
    assert_eq!(ops[0]["type"], "Sale");
    assert!(ops[0]["fields"].get("payDueDate").is_some());
    assert!(ops[0]["fields"].get("date").is_none());
}

#[test]
fn an_edit_of_only_the_paid_amount_logs_a_correction_and_no_items() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let (mut request, sale) = split_sale(&connection);
    let ids = item_ids(&connection, &sale.id);

    request.paid_amount = 30.0;
    sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &request).unwrap();

    assert_eq!(item_ids(&connection, &sale.id), ids);
    let (_, ops) = last_change(&connection);
    assert!(!op_names(&ops).contains(&"items"));
    let payment = ops.iter().find(|op| op["op"] == "payment").unwrap();
    assert!(payment["replaces"].is_array());
}

#[test]
fn an_edit_of_a_quantity_or_a_price_logs_items() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let (mut request, sale) = split_sale(&connection);

    request.products = vec![line(TEST_PRODUCT, 7, 11.0)];
    sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &request).unwrap();
    let (_, ops) = last_change(&connection);
    let items = ops.iter().find(|op| op["op"] == "items").unwrap();
    assert_eq!(items["movements"].as_array().unwrap().len(), 0);
    assert_eq!(items["lines"].as_array().unwrap().len(), 2);

    request.products = vec![line(TEST_PRODUCT, 6, 11.0)];
    sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &request).unwrap();
    let (_, ops) = last_change(&connection);
    let items = ops.iter().find(|op| op["op"] == "items").unwrap();
    assert_eq!(items["movements"].as_array().unwrap().len(), 1);
}

#[test]
fn each_successful_sale_write_logs_exactly_one_change_by_the_actor() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let start = change_count(&connection);
    let (_, sale) = split_sale(&connection);
    // The setup is one change and the sale another.
    assert_eq!(change_count(&connection), start + 2);
    let (user, ops) = last_change(&connection);
    assert_eq!(user, USER_A);
    assert!(op_names(&ops).contains(&"items"));

    sales::write::update_payment(
        &connection,
        &sale.id,
        &SalePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 5.0,
            pay_due_date: DUE_DATE.to_owned(),
        },
    )
    .unwrap();
    assert_eq!(change_count(&connection), start + 3);
    assert_eq!(last_change(&connection).0, USER_A);

    sales::write::delete(&connection, &sale.id, USER_A).unwrap();
    assert_eq!(change_count(&connection), start + 4);
    let (user, ops) = last_change(&connection);
    assert_eq!(user, USER_A);
    assert_eq!(op_names(&ops), ["delete"]);
}

#[test]
fn a_failed_sale_write_logs_no_change_and_checks_the_sale_before_the_user() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let (mut request, sale) = split_sale(&connection);
    let changes = change_count(&connection);

    request.products = vec![line(TEST_PRODUCT, 100, 10.0)];
    assert_eq!(
        sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &request)
            .unwrap_err()
            .code,
        ErrorCode::InsufficientStock
    );
    assert_eq!(
        sales::write::create(&connection, INVENTORY_A, &request)
            .unwrap_err()
            .code,
        ErrorCode::InsufficientStock
    );
    request.user_id = "nobody".to_owned();
    assert_eq!(
        sales::write::update_with_items(&connection, INVENTORY_A, "missing-sale", &request)
            .unwrap_err()
            .code,
        ErrorCode::SaleNotInInventory
    );
    assert_eq!(change_count(&connection), changes);
}

/// FIFO is planned again on every edit, so stock that now expires earlier is taken even when only the
/// due date changed.
#[test]
fn a_due_date_edit_moves_to_an_earlier_expiring_batch_and_logs_items() {
    let (_path, db) = common::sales_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let (mut request, sale) = split_sale(&connection);
    common::seed(&connection, |connection| {
        insert_batch(
            connection,
            TEST_BATCH_C,
            TEST_PRODUCT,
            None,
            Some("2034-01-01T00:00:00.000+00:00"),
            7,
            FIXED_CREATED_AT,
        );
        Ok(())
    })
    .unwrap();

    request.pay_due_date = "2027-03-31T00:00:00.000Z".to_owned();
    sales::write::update_with_items(&connection, INVENTORY_A, &sale.id, &request).unwrap();

    assert_eq!(
        item_rows(&connection, &sale.id),
        vec![(TEST_PRODUCT.to_owned(), TEST_BATCH_C.to_owned(), 7, 10.0)]
    );
    let (_, ops) = last_change(&connection);
    assert!(op_names(&ops).contains(&"items"));
}

/// The fixture upgraded with one record whose line has the negative price that old data may hold.
fn database_with_an_old_negative_price() -> inventory_management::db::Db {
    let path = common::copy_fixture("electron-sales.db").unwrap();
    let connection = Connection::open(&path).unwrap();
    common::migrate_to_before_upgrade(&connection).unwrap();
    connection
        .execute_batch(&format!(
            "INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt)
                 VALUES ('{TEST_PRODUCT}', 'Old price', 10, 0, '{INVENTORY_A}', '{FIXED_CREATED_AT}', '{FIXED_CREATED_AT}');
             INSERT INTO ProductBatch (id, productId, quantity, createdAt)
                 VALUES ('{TEST_BATCH_A}', '{TEST_PRODUCT}', 7, '{FIXED_CREATED_AT}');
             INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt)
                 VALUES ('old-price-sale', '{USER_A}', '{CUSTOMER_A}', '{INVENTORY_A}', 0, -100, '{FIXED_CREATED_AT}', '{FIXED_CREATED_AT}', '{FIXED_CREATED_AT}', '{FIXED_CREATED_AT}');
             INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice)
                 VALUES ('old-price-line', 'old-price-sale', '{TEST_PRODUCT}', '{TEST_BATCH_A}', 2, -2);"
        ))
        .unwrap();
    inventory_management::startup::migrate::apply_pending(&connection).unwrap();
    drop(connection);
    inventory_management::db::Db::open_existing(&path).unwrap()
}

#[test]
fn a_negative_price_is_refused_and_an_unchanged_old_line_is_kept() {
    let db = database_with_an_old_negative_price();
    let connection = db.0.lock().unwrap();
    let error = sales::write::create(
        &connection,
        INVENTORY_A,
        &input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, 1, -1.0)]),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PriceBelowZero);
    let save = |quantity, price| {
        let mut input = input(Some(CUSTOMER_A), vec![line(TEST_PRODUCT, quantity, price)]);
        input.discount = Some(-100.0);
        sales::write::update_with_items(&connection, INVENTORY_A, "old-price-sale", &input)
    };
    assert_eq!(save(2, -3.0).unwrap_err().code, ErrorCode::PriceBelowZero);
    assert_eq!(stock(&connection, TEST_BATCH_A), 7);
    save(2, -2.0).unwrap();
    save(3, -2.0).unwrap();
    assert_eq!(stock(&connection, TEST_BATCH_A), 6);
}
