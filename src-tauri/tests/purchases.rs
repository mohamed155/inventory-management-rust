#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

/*
 * Current app parity map: tests/unit/prisma-actions/purchases.test.ts
 * createPurchase:
 * - "creates new batch..." -> create_new_batch_when_no_matching_batch_exists
 * - "merges into existing batch..." -> create_merges_into_existing_batch_with_matching_dates
 * - "creates inline provider..." -> create_inline_provider_normalizes_phone_and_inserts_purchase
 * - "rejects an inline provider..." -> create_rejects_inline_provider_phone_conflict_without_mutations
 * - "creates a distinct inline provider..." -> create_inline_provider_with_blank_phone_allows_another_phone_less_provider
 * - "creates inline product..." -> create_inline_product_inserts_a_new_product
 * - "sets isExpirable on a newly created product..." -> create_sets_is_expirable_on_a_new_product_from_the_line
 * - "updates isExpirable on an existing product..." -> create_updates_existing_product_price_and_expirable_flag_when_sent
 * - "leaves isExpirable unchanged..." -> create_leaves_existing_product_expirable_flag_unchanged_when_absent
 * updatePurchase -> update_payment_adds_amount_to_paid_amount_and_sets_due_date
 * updatePurchaseWithItems:
 * - "increases batch stock..." -> update_increases_batch_stock_when_quantity_is_increased
 * - "decreases batch stock..." -> update_decreases_batch_stock_when_quantity_is_reduced_within_headroom
 * - "allows a reduction down to exactly..." -> update_allows_a_reduction_to_the_already_sold_floor
 * - "rejects a reduction below..." -> update_rejects_reduction_below_sold_floor_with_detail_and_rolls_back
 * - "reports the reduction floor..." -> update_reports_the_reduction_floor_not_remaining_stock
 * - (spec US2 scenario 3, extra) -> update_reduction_to_eight_leaves_one_unit_after_seven_were_sold
 * - "moves stock between batches..." -> update_moves_stock_between_batches_when_line_dates_change
 * - "updates the purchase scalar fields" and "replaces purchase items..." -> update_replaces_items_and_updates_header_fields
 * - "creates a brand new product added during an edit" -> update_creates_inline_product_and_provider_in_the_same_operation
 * deletePurchase:
 * - "removes the purchase record" -> delete_removes_purchase_and_cascades_its_items
 * - "reverses purchased stock..." -> delete_reverses_purchased_stock
 * - "does not delete ... stock has already been sold" -> delete_rejects_when_shared_batch_stock_is_less_than_purchase_lines
 * Extra write tests cover inventory scoping, rollback at each SQL write, date/storage parity,
 * concurrent sale reconciliation, legacy batch keys, input shape, and golden operation replay.
 * getAllPurchaseItems:
 * - "returns joined product and batch data..." -> purchases_list.rs
 *   purchase_items_replay_every_golden_case_as_flat_merged_rows
 * getAllPurchasesPaginated:
 * - "returns page 1 of 10 with correct total" -> purchases_list.rs
 *   paginated_purchase_list_replays_every_golden_case_and_computed_row (first page size and total)
 * The payment test is translated to the add semantics of D7 (research R9): the entered amount is
 * added to the paid amount instead of replacing it. 24 of 24 tests are mapped.
 */

mod common;

use inventory_management::error::ErrorCode;
use inventory_management::purchases::{
    self, PurchaseInput, PurchaseLineInput, PurchasePaymentInput,
};
use inventory_management::sync::format::stored_bytes;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::Duration;

const INVENTORY_A: &str = "default";
const USER_A: &str = "purchases-user-a";
const PROVIDER_A: &str = "purchases-provider-a-001";
const PRODUCT_MAIN: &str = "purchases-product-main";
const TEST_PRODUCTION_DATE: &str = "2030-01-01T00:00:00.000Z";
const TEST_EXPIRATION_DATE: &str = "2031-01-01T00:00:00.000Z";
const TEST_PRODUCTION_STORAGE: &str = "2030-01-01T00:00:00.000+00:00";
const TEST_EXPIRATION_STORAGE: &str = "2031-01-01T00:00:00.000+00:00";

fn line(
    product_id: Option<&str>,
    name: Option<&str>,
    is_expirable: Option<bool>,
    quantity: i32,
    unit_price: f64,
    production_date: Option<&str>,
    expiration_date: Option<&str>,
) -> PurchaseLineInput {
    PurchaseLineInput {
        id: product_id.map(str::to_owned),
        name: name.map(str::to_owned),
        is_expirable,
        quantity,
        unit_price,
        production_date: production_date.map(str::to_owned),
        expiration_date: expiration_date.map(str::to_owned),
    }
}

fn purchase_input(
    provider_id: Option<&str>,
    provider_name: Option<&str>,
    provider_phone: Option<&str>,
    provider_address: Option<&str>,
    paid_amount: f64,
    discount: Option<f64>,
    products: Vec<PurchaseLineInput>,
) -> PurchaseInput {
    PurchaseInput {
        user_id: USER_A.to_owned(),
        paid_amount,
        discount,
        date: "2026-06-10T20:30:00.000Z".to_owned(),
        pay_due_date: "2026-12-31T00:00:00.000Z".to_owned(),
        provider_id: provider_id.map(str::to_owned),
        provider_name: provider_name.map(str::to_owned),
        provider_phone: provider_phone.map(str::to_owned),
        provider_address: provider_address.map(str::to_owned),
        products,
    }
}

fn seed_purchase(
    connection: &Connection,
    product_id: &str,
    quantity: i32,
    production_date: Option<&str>,
    expiration_date: Option<&str>,
) -> inventory_management::purchases::Purchase {
    purchases::write::create(
        connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            50.0,
            Some(0.0),
            vec![line(
                Some(product_id),
                None,
                None,
                quantity,
                10.0,
                production_date,
                expiration_date,
            )],
        ),
    )
    .unwrap()
}

fn edit_input(
    purchase: &inventory_management::purchases::Purchase,
    provider_id: Option<&str>,
    paid_amount: f64,
    discount: Option<f64>,
    products: Vec<PurchaseLineInput>,
) -> PurchaseInput {
    PurchaseInput {
        user_id: purchase.user_id.clone(),
        paid_amount,
        discount,
        date: "2026-02-02T00:00:00.000Z".to_owned(),
        pay_due_date: "2027-03-31T00:00:00.000Z".to_owned(),
        provider_id: provider_id.map(str::to_owned),
        provider_name: None,
        provider_phone: None,
        provider_address: None,
        products,
    }
}

fn batch_quantity(
    connection: &Connection,
    product_id: &str,
    production_date: Option<&str>,
    expiration_date: Option<&str>,
) -> Option<i32> {
    match (production_date, expiration_date) {
        (Some(production_date), Some(expiration_date)) => connection.query_row(
            "SELECT quantity FROM ProductBatch WHERE productId=?1 AND productionDate=?2 AND expirationDate=?3",
            params![product_id, production_date, expiration_date],
            |row| row.get(0),
        ).optional().unwrap(),
        (Some(production_date), None) => connection.query_row(
            "SELECT quantity FROM ProductBatch WHERE productId=?1 AND productionDate=?2 AND expirationDate IS NULL",
            params![product_id, production_date],
            |row| row.get(0),
        ).optional().unwrap(),
        (None, Some(expiration_date)) => connection.query_row(
            "SELECT quantity FROM ProductBatch WHERE productId=?1 AND productionDate IS NULL AND expirationDate=?2",
            params![product_id, expiration_date],
            |row| row.get(0),
        ).optional().unwrap(),
        (None, None) => connection.query_row(
            "SELECT quantity FROM ProductBatch WHERE productId=?1 AND productionDate IS NULL AND expirationDate IS NULL",
            [product_id],
            |row| row.get(0),
        ).optional().unwrap(),
    }
}

#[test]
fn purchases_write_helpers_load_the_operation_script_and_fixture() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let operations = common::purchases_golden_operations().unwrap();
    assert_eq!(operations.operations.len(), 8);
    assert_eq!(
        operations.operations[0].operation.action,
        common::PurchaseGoldenAction::Create
    );
    assert_eq!(operations.operations[0].product_batches.len(), 10);
    assert!(!common::purchases_snapshot(&connection)
        .unwrap()
        .purchases
        .is_empty());
}

#[test]
fn create_new_batch_when_no_matching_batch_exists() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let before: i64 = connection
        .query_row("SELECT count(*) FROM ProductBatch", [], |row| row.get(0))
        .unwrap();
    let created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                30,
                15.0,
                Some("2025-01-01T00:00:00.000Z"),
                Some("2027-01-01T00:00:00.000Z"),
            )],
        ),
    )
    .unwrap();
    let after: i64 = connection
        .query_row("SELECT count(*) FROM ProductBatch", [], |row| row.get(0))
        .unwrap();
    let quantity: i32 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE productId = ?1 AND productionDate = ?2 AND expirationDate = ?3",
            params![PRODUCT_MAIN, "2025-01-01T00:00:00.000+00:00", "2027-01-01T00:00:00.000+00:00"],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(after, before + 1);
    assert_eq!(quantity, 30);
    assert_eq!(created.inventory_id, INVENTORY_A);
}

#[test]
fn create_merges_into_existing_batch_with_matching_dates() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let before: i64 = connection
        .query_row("SELECT count(*) FROM ProductBatch", [], |row| row.get(0))
        .unwrap();
    purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(Some(PRODUCT_MAIN), None, None, 15, 10.0, None, None)],
        ),
    )
    .unwrap();
    let after: i64 = connection
        .query_row("SELECT count(*) FROM ProductBatch", [], |row| row.get(0))
        .unwrap();
    let quantity: i32 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = 'purchases-batch-main-null'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(after, before);
    assert_eq!(quantity, 64);
}

#[test]
fn create_inline_provider_normalizes_phone_and_inserts_purchase() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            None,
            Some("Inline Provider"),
            Some(" 01288888888 "),
            Some("Inline Road"),
            200.0,
            None,
            vec![line(Some(PRODUCT_MAIN), None, None, 10, 20.0, None, None)],
        ),
    )
    .unwrap();
    let provider: (String, Option<String>, String) = connection
        .query_row(
            "SELECT name, phone, inventoryId FROM Provider WHERE id = ?1",
            [&created.provider_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        provider,
        (
            "Inline Provider".to_owned(),
            Some("01288888888".to_owned()),
            INVENTORY_A.to_owned()
        )
    );
    assert_eq!(created.paid_amount, 200.0);
}

#[test]
fn create_rejects_inline_provider_phone_conflict_without_mutations() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Provider SET phone = '01266666666' WHERE id = ?1",
            [PROVIDER_A],
        )
    })
    .unwrap();
    let before = common::purchases_snapshot(&connection).unwrap();
    let error = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            None,
            Some("Clashing Provider"),
            Some("01266666666"),
            None,
            0.0,
            None,
            vec![line(Some(PRODUCT_MAIN), None, None, 1, 5.0, None, None)],
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PhoneConflict);
    assert_eq!(common::purchases_snapshot(&connection).unwrap(), before);
}

#[test]
fn create_inline_provider_with_blank_phone_allows_another_phone_less_provider() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            None,
            Some("Blank Phone Provider"),
            Some("  "),
            Some("Somewhere"),
            0.0,
            None,
            vec![line(Some(PRODUCT_MAIN), None, None, 1, 5.0, None, None)],
        ),
    )
    .unwrap();
    let phone: Option<String> = connection
        .query_row(
            "SELECT phone FROM Provider WHERE id = ?1",
            [&created.provider_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(phone, None);
}

#[test]
fn create_inline_product_inserts_a_new_product() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let _created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(
                None,
                Some("Brand New Product"),
                None,
                5,
                60.0,
                None,
                None,
            )],
        ),
    )
    .unwrap();
    let product: (String, String) = connection
        .query_row(
            "SELECT name, inventoryId FROM Product WHERE name = 'Brand New Product'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        product,
        ("Brand New Product".to_owned(), INVENTORY_A.to_owned())
    );
}

#[test]
fn create_inline_product_uses_unnamed_default_and_expirable_default() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let _created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(None, Some(""), None, 5, 20.0, None, None)],
        ),
    )
    .unwrap();
    let product: (String, bool) = connection
        .query_row(
            "SELECT name, isExpirable FROM Product WHERE name = 'Unnamed Product'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(product, ("Unnamed Product".to_owned(), true));
}

#[test]
fn create_sets_is_expirable_on_a_new_product_from_the_line() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let _created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(
                None,
                Some("Non Expirable"),
                Some(false),
                5,
                20.0,
                None,
                None,
            )],
        ),
    )
    .unwrap();
    let is_expirable: bool = connection
        .query_row(
            "SELECT isExpirable FROM Product WHERE name = 'Non Expirable'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!is_expirable);
}

#[test]
fn create_updates_existing_product_price_and_expirable_flag_when_sent() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                Some(false),
                5,
                12.5,
                None,
                None,
            )],
        ),
    )
    .unwrap();
    let values: (f64, bool) = connection
        .query_row(
            "SELECT unitPrice, isExpirable FROM Product WHERE id = ?1",
            [PRODUCT_MAIN],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(values, (12.5, false));
}

#[test]
fn create_leaves_existing_product_expirable_flag_unchanged_when_absent() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Product SET isExpirable = 0 WHERE id = ?1",
            [PRODUCT_MAIN],
        )
    })
    .unwrap();
    purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(Some(PRODUCT_MAIN), None, None, 5, 12.5, None, None)],
        ),
    )
    .unwrap();
    let is_expirable: bool = connection
        .query_row(
            "SELECT isExpirable FROM Product WHERE id = ?1",
            [PRODUCT_MAIN],
            |row| row.get(0),
        )
        .unwrap();
    assert!(!is_expirable);
}

#[test]
fn create_rejects_provider_from_another_inventory() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let error = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some("purchases-provider-b-001"),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(Some(PRODUCT_MAIN), None, None, 1, 5.0, None, None)],
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::ProviderNotInInventory);
}

#[test]
fn create_rejects_second_line_from_another_inventory_and_rolls_back_everything() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let before = common::purchases_snapshot(&connection).unwrap();
    let error = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            None,
            Some("Must roll back"),
            Some("01999999999"),
            None,
            0.0,
            None,
            vec![
                line(Some(PRODUCT_MAIN), None, None, 1, 5.0, None, None),
                line(Some("purchases-product-b"), None, None, 1, 5.0, None, None),
            ],
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::ProductNotInInventory);
    assert_eq!(common::purchases_snapshot(&connection).unwrap(), before);
}

#[test]
fn create_combines_same_key_lines_into_one_batch_and_keeps_two_items() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![
                line(Some(PRODUCT_MAIN), None, None, 4, 3.5, None, None),
                line(Some(PRODUCT_MAIN), None, None, 6, 4.5, None, None),
            ],
        ),
    )
    .unwrap();
    let batch_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM ProductBatch WHERE productId = ?1 AND productionDate IS NULL AND expirationDate IS NULL",
            [PRODUCT_MAIN],
            |row| row.get(0),
        )
        .unwrap();
    let quantity: i32 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = 'purchases-batch-main-null'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let item_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM PurchaseItem WHERE purchaseId = ?1",
            [&created.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(batch_count, 1);
    assert_eq!(quantity, 59);
    assert_eq!(item_count, 2);
}

#[test]
fn create_updates_product_values_for_each_line_and_last_line_wins() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![
                line(Some(PRODUCT_MAIN), None, Some(false), 1, 3.25, None, None),
                line(Some(PRODUCT_MAIN), None, Some(true), 2, 9.75, None, None),
            ],
        ),
    )
    .unwrap();
    let (unit_price, is_expirable): (f64, bool) = connection
        .query_row(
            "SELECT unitPrice, isExpirable FROM Product WHERE id = ?1",
            [PRODUCT_MAIN],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((unit_price, is_expirable), (9.75, true));
}

#[test]
fn create_defaults_discount_and_missing_user_is_not_found() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(Some(PRODUCT_MAIN), None, None, 1, 5.0, None, None)],
        ),
    )
    .unwrap();
    let discount: f64 = connection
        .query_row(
            "SELECT discount FROM Purchase WHERE id = ?1",
            [&created.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(discount, 0.0);

    let mut missing_user =
        purchase_input(Some(PROVIDER_A), None, None, None, 0.0, Some(0.0), vec![]);
    missing_user.user_id = "missing-user".to_owned();
    let error = purchases::write::create(&connection, INVENTORY_A, &missing_user).unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn create_writes_purchase_dates_and_timestamps_in_storage_format() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            1.0,
            Some(2.0),
            vec![line(Some(PRODUCT_MAIN), None, None, 1, 5.0, None, None)],
        ),
    )
    .unwrap();
    let stored: (String, String, String, String) = connection
        .query_row(
            "SELECT date, payDueDate, createdAt, updatedAt FROM Purchase WHERE id = ?1",
            [&created.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(stored.0, "2026-06-10T20:30:00.000+00:00");
    assert_eq!(stored.1, "2026-12-31T00:00:00.000+00:00");
    assert!(stored.2.ends_with("+00:00"));
    assert_eq!(stored.2, stored.3);
    assert!(created.date.ends_with('Z'));
    assert!(created.created_at.ends_with('Z'));
}

#[test]
fn create_matches_a_batch_stored_by_the_current_app() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let count_before: i64 = connection
        .query_row("SELECT count(*) FROM ProductBatch", [], |row| row.get(0))
        .unwrap();
    purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                4,
                5.0,
                Some("2026-06-09T21:00:00.000Z"),
                None,
            )],
        ),
    )
    .unwrap();
    let count_after: i64 = connection
        .query_row("SELECT count(*) FROM ProductBatch", [], |row| row.get(0))
        .unwrap();
    let quantity: i32 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = 'purchases-batch-main-midnight'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count_after, count_before);
    assert_eq!(quantity, 6);
}

#[test]
fn purchase_input_rejects_unknown_fields() {
    let result = serde_json::from_str::<PurchaseInput>(
        r#"{"userId":"u","paidAmount":0,"date":"2026-01-01T00:00:00.000Z","payDueDate":"2026-01-01T00:00:00.000Z","products":[],"unexpected":true}"#,
    );
    assert!(result.is_err());
}

#[test]
fn create_rolls_back_every_write_step_when_a_trigger_fails() {
    use common::{PurchaseFixtureTable as Table, PurchaseFixtureWrite as Write};

    let cases = [
        (
            Table::Provider,
            Write::Insert,
            true,
            Some("purchases-product-main"),
            None,
            None,
        ),
        (
            Table::Purchase,
            Write::Insert,
            false,
            Some("purchases-product-main"),
            None,
            None,
        ),
        (
            Table::Product,
            Write::Insert,
            false,
            None,
            Some("Inline rollback product"),
            None,
        ),
        (
            Table::ProductBatch,
            Write::Insert,
            false,
            Some("purchases-product-main"),
            None,
            Some("2030-01-01T00:00:00.000Z"),
        ),
        (
            Table::ProductBatch,
            Write::Update,
            false,
            Some("purchases-product-main"),
            None,
            None,
        ),
        (
            Table::PurchaseItem,
            Write::Insert,
            false,
            Some("purchases-product-main"),
            None,
            None,
        ),
        (
            Table::Product,
            Write::Update,
            false,
            Some("purchases-product-main"),
            None,
            None,
        ),
    ];

    for (table, operation, inline_provider, product_id, new_product_name, production_date) in cases
    {
        let (_path, db) = common::purchases_fixture().unwrap();
        let connection = db.0.lock().unwrap();
        let before = common::purchases_snapshot(&connection).unwrap();
        common::install_purchases_failure_trigger(&connection, table, operation).unwrap();
        let input = purchase_input(
            if inline_provider {
                None
            } else {
                Some(PROVIDER_A)
            },
            inline_provider.then_some("Rollback provider"),
            inline_provider.then_some("01999999999"),
            None,
            0.0,
            None,
            vec![line(
                product_id,
                new_product_name,
                None,
                3,
                7.5,
                production_date,
                None,
            )],
        );
        let error = purchases::write::create(&connection, INVENTORY_A, &input).unwrap_err();
        assert_eq!(error.code, ErrorCode::Database);
        assert_eq!(common::purchases_snapshot(&connection).unwrap(), before);
    }
}

#[test]
fn update_increases_batch_stock_when_quantity_is_increased() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        100,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(PROVIDER_A),
            50.0,
            Some(0.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                130,
                10.0,
                Some(TEST_PRODUCTION_DATE),
                Some(TEST_EXPIRATION_DATE),
            )],
        ),
    )
    .unwrap();
    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some(TEST_PRODUCTION_STORAGE),
            Some(TEST_EXPIRATION_STORAGE)
        ),
        Some(130)
    );
}

#[test]
fn update_decreases_batch_stock_when_quantity_is_reduced_within_headroom() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        100,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(PROVIDER_A),
            50.0,
            Some(0.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                60,
                10.0,
                Some(TEST_PRODUCTION_DATE),
                Some(TEST_EXPIRATION_DATE),
            )],
        ),
    )
    .unwrap();
    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some(TEST_PRODUCTION_STORAGE),
            Some(TEST_EXPIRATION_STORAGE)
        ),
        Some(60)
    );
}

#[test]
fn update_allows_a_reduction_to_the_already_sold_floor() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        10,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE ProductBatch SET quantity = 3 WHERE productId=?1 AND productionDate=?2 AND expirationDate=?3",
            params![PRODUCT_MAIN, TEST_PRODUCTION_STORAGE, TEST_EXPIRATION_STORAGE],
        )
    })
    .unwrap();
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(PROVIDER_A),
            50.0,
            Some(0.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                7,
                10.0,
                Some(TEST_PRODUCTION_DATE),
                Some(TEST_EXPIRATION_DATE),
            )],
        ),
    )
    .unwrap();
    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some(TEST_PRODUCTION_STORAGE),
            Some(TEST_EXPIRATION_STORAGE)
        ),
        Some(0)
    );
}

#[test]
fn update_rejects_reduction_below_sold_floor_with_detail_and_rolls_back() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        10,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE ProductBatch SET quantity = 3 WHERE productId=?1 AND productionDate=?2 AND expirationDate=?3",
            params![PRODUCT_MAIN, TEST_PRODUCTION_STORAGE, TEST_EXPIRATION_STORAGE],
        )
    })
    .unwrap();
    let before = common::purchases_snapshot(&connection).unwrap();
    let error = purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(PROVIDER_A),
            50.0,
            Some(0.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                2,
                10.0,
                Some(TEST_PRODUCTION_DATE),
                Some(TEST_EXPIRATION_DATE),
            )],
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InsufficientStock);
    assert_eq!(error.detail.as_deref(), Some("purchases-product-main:7"));
    assert_eq!(common::purchases_snapshot(&connection).unwrap(), before);
}

#[test]
fn update_reports_the_reduction_floor_not_remaining_stock() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        100,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE ProductBatch SET quantity = 30 WHERE productId=?1 AND productionDate=?2 AND expirationDate=?3",
            params![PRODUCT_MAIN, TEST_PRODUCTION_STORAGE, TEST_EXPIRATION_STORAGE],
        )
    })
    .unwrap();
    let before = common::purchases_snapshot(&connection).unwrap();
    let error = purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(PROVIDER_A),
            100.0,
            Some(0.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                50,
                10.0,
                Some(TEST_PRODUCTION_DATE),
                Some(TEST_EXPIRATION_DATE),
            )],
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::InsufficientStock);
    assert_eq!(error.detail.as_deref(), Some("purchases-product-main:70"));
    assert_eq!(common::purchases_snapshot(&connection).unwrap(), before);
}

#[test]
fn update_reduction_to_eight_leaves_one_unit_after_seven_were_sold() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        10,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE ProductBatch SET quantity = 3 WHERE productId=?1 AND productionDate=?2 AND expirationDate=?3",
            params![PRODUCT_MAIN, TEST_PRODUCTION_STORAGE, TEST_EXPIRATION_STORAGE],
        )
    })
    .unwrap();
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(PROVIDER_A),
            50.0,
            Some(0.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                8,
                10.0,
                Some(TEST_PRODUCTION_DATE),
                Some(TEST_EXPIRATION_DATE),
            )],
        ),
    )
    .unwrap();
    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some(TEST_PRODUCTION_STORAGE),
            Some(TEST_EXPIRATION_STORAGE)
        ),
        Some(1)
    );
}

#[test]
fn update_moves_stock_between_batches_when_line_dates_change() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        40,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(PROVIDER_A),
            50.0,
            Some(0.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                40,
                10.0,
                Some("2030-06-01T00:00:00.000Z"),
                Some("2031-06-30T00:00:00.000Z"),
            )],
        ),
    )
    .unwrap();
    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some(TEST_PRODUCTION_STORAGE),
            Some(TEST_EXPIRATION_STORAGE)
        ),
        Some(0)
    );
    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some("2030-06-01T00:00:00.000+00:00"),
            Some("2031-06-30T00:00:00.000+00:00")
        ),
        Some(40)
    );
}

#[test]
fn update_removes_purchase_items_and_subtracts_batch_stock_when_line_is_removed() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        10,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(&purchase, Some(PROVIDER_A), 0.0, Some(0.0), vec![]),
    )
    .unwrap();
    let item_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM PurchaseItem WHERE purchaseId=?1",
            [&purchase.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(item_count, 0);
    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some(TEST_PRODUCTION_STORAGE),
            Some(TEST_EXPIRATION_STORAGE)
        ),
        Some(0)
    );
}

#[test]
fn update_replaces_items_and_updates_header_fields() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        10,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    let second_provider = "purchases-provider-a-002";
    let updated = purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(second_provider),
            40.0,
            Some(55.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                Some(false),
                12,
                12.0,
                Some(TEST_PRODUCTION_DATE),
                Some(TEST_EXPIRATION_DATE),
            )],
        ),
    )
    .unwrap();
    let stored: (f64, f64, String, String, String) = connection
        .query_row(
            "SELECT paidAmount, discount, date, payDueDate, updatedAt FROM Purchase WHERE id=?1",
            [&purchase.id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    let (item_count, quantity, price): (i64, i32, f64) = connection
        .query_row(
            "SELECT count(*), MAX(quantity), MAX(unitPrice) FROM PurchaseItem WHERE purchaseId=?1",
            [&purchase.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let product_flag: bool = connection
        .query_row(
            "SELECT isExpirable FROM Product WHERE id=?1",
            [PRODUCT_MAIN],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(updated.provider_id, second_provider);
    assert_eq!(stored.0, 40.0);
    assert_eq!(stored.1, 55.0);
    assert_eq!(stored.2, "2026-02-02T00:00:00.000+00:00");
    assert_eq!(stored.3, "2027-03-31T00:00:00.000+00:00");
    assert!(stored.4.ends_with("+00:00"));
    assert_eq!((item_count, quantity, price), (1, 12, 12.0));
    assert!(!product_flag);
}

#[test]
fn update_requires_a_purchase_in_the_selected_inventory() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(&connection, PRODUCT_MAIN, 10, None, None);
    let error = purchases::write::update_with_items(
        &connection,
        "purchases-inventory-b",
        &purchase.id,
        &edit_input(&purchase, Some(PROVIDER_A), 50.0, Some(0.0), vec![]),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PurchaseNotInInventory);
    let missing = purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        "missing-purchase",
        &edit_input(&purchase, Some(PROVIDER_A), 50.0, Some(0.0), vec![]),
    )
    .unwrap_err();
    assert_eq!(missing.code, ErrorCode::PurchaseNotInInventory);
}

#[test]
fn update_creates_inline_product_and_provider_in_the_same_operation() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(&connection, PRODUCT_MAIN, 10, None, None);
    let updated = purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &PurchaseInput {
            provider_id: None,
            provider_name: Some("Edit Provider".to_owned()),
            provider_phone: Some("01911111111".to_owned()),
            provider_address: Some("Edit Road".to_owned()),
            products: vec![
                line(Some(PRODUCT_MAIN), None, None, 10, 10.0, None, None),
                line(
                    None,
                    Some("Added During Edit"),
                    Some(false),
                    6,
                    30.0,
                    None,
                    None,
                ),
            ],
            ..edit_input(&purchase, None, 100.0, Some(0.0), vec![])
        },
    )
    .unwrap();
    let provider_name: String = connection
        .query_row(
            "SELECT name FROM Provider WHERE id=?1",
            [&updated.provider_id],
            |row| row.get(0),
        )
        .unwrap();
    let product_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM Product WHERE name='Added During Edit'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(provider_name, "Edit Provider");
    assert_eq!(product_count, 1);
}

#[test]
fn update_inline_provider_phone_conflict_rolls_back_everything() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(&connection, PRODUCT_MAIN, 10, None, None);
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Provider SET phone='01266666666' WHERE id=?1",
            [PROVIDER_A],
        )
    })
    .unwrap();
    let before = common::purchases_snapshot(&connection).unwrap();
    let error = purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &PurchaseInput {
            provider_id: None,
            provider_name: Some("Clash".to_owned()),
            provider_phone: Some("01266666666".to_owned()),
            provider_address: None,
            ..edit_input(&purchase, None, 200.0, Some(5.0), vec![])
        },
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PhoneConflict);
    assert_eq!(common::purchases_snapshot(&connection).unwrap(), before);
}

#[test]
fn update_waits_for_concurrent_sale_and_checks_the_committed_batch_quantity() {
    let (path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        10,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    let (locked_tx, locked_rx) = mpsc::channel();
    let product_id = PRODUCT_MAIN.to_owned();
    let production_date = TEST_PRODUCTION_STORAGE.to_owned();
    let expiration_date = TEST_EXPIRATION_STORAGE.to_owned();
    let sale_path = path.clone();
    let sale = std::thread::spawn(move || {
        let sale_connection = Connection::open(sale_path).unwrap();
        sale_connection
            .busy_timeout(Duration::from_secs(5))
            .unwrap();
        common::seed(&sale_connection, |transaction| {
            locked_tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            transaction.execute(
                "UPDATE ProductBatch SET quantity=3 WHERE productId=?1 AND productionDate=?2 AND expirationDate=?3",
                params![product_id, production_date, expiration_date],
            )
        })
        .unwrap();
    });
    locked_rx.recv().unwrap();
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(
            &purchase,
            Some(PROVIDER_A),
            50.0,
            Some(0.0),
            vec![line(
                Some(PRODUCT_MAIN),
                None,
                None,
                8,
                10.0,
                Some(TEST_PRODUCTION_DATE),
                Some(TEST_EXPIRATION_DATE),
            )],
        ),
    )
    .unwrap();
    sale.join().unwrap();
    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some(TEST_PRODUCTION_STORAGE),
            Some(TEST_EXPIRATION_STORAGE)
        ),
        Some(1)
    );
}

#[test]
fn update_legacy_batch_key_lowers_the_batch_the_line_already_uses() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let before_count: i64 = connection
        .query_row("SELECT count(*) FROM ProductBatch", [], |row| row.get(0))
        .unwrap();
    let existing_quantity: i32 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id='purchases-batch-legacy'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let old_line_quantity: i32 = connection
        .query_row(
            "SELECT quantity FROM PurchaseItem WHERE purchaseId='purchases-a-028'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(old_line_quantity > 2, "the edit lowers the line");
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        "purchases-a-028",
        &PurchaseInput {
            user_id: USER_A.to_owned(),
            paid_amount: 4.0,
            discount: Some(0.0),
            date: "2026-06-10T23:00:00.000Z".to_owned(),
            pay_due_date: "2026-12-31T00:00:00.000Z".to_owned(),
            provider_id: Some(PROVIDER_A.to_owned()),
            provider_name: None,
            provider_phone: None,
            provider_address: None,
            products: vec![line(
                Some("purchases-product-legacy"),
                None,
                None,
                2,
                4.1,
                Some("2026-06-10T23:00:00.000Z"),
                Some("2026-06-11T23:00:00.000Z"),
            )],
        },
    )
    .unwrap();
    let after_count: i64 = connection
        .query_row("SELECT count(*) FROM ProductBatch", [], |row| row.get(0))
        .unwrap();
    let new_quantity: i32 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id='purchases-batch-legacy'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let item_batch: String = connection
        .query_row(
            "SELECT batchId FROM PurchaseItem WHERE purchaseId='purchases-a-028'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    // The batch's dates are stored as other text than the app writes. A new batch here would leave
    // the units on the old one, with no movement for the lines' change (spec 011).
    assert_eq!(after_count, before_count);
    assert_eq!(existing_quantity, 4);
    assert_eq!(new_quantity, existing_quantity - (old_line_quantity - 2));
    assert_eq!(item_batch, "purchases-batch-legacy");
}

// Spec 010 changed this test. It used to delete a batch that a purchase line still used (with
// foreign keys off) and check that the edit skipped the missing batch. A used batch can no longer be
// deleted (spec story 3, FR-011; the `product_batch_in_use` trigger), so the test now checks that
// refusal, and the edit that removes the line runs against the batch that still exists.
#[test]
fn update_skips_a_removed_line_when_its_old_batch_no_longer_exists() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        10,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );
    let batch_id: String = connection
        .query_row(
            "SELECT id FROM ProductBatch WHERE productId=?1 AND productionDate=?2 AND expirationDate=?3",
            params![PRODUCT_MAIN, TEST_PRODUCTION_STORAGE, TEST_EXPIRATION_STORAGE],
            |row| row.get(0),
        )
        .unwrap();
    let refused = common::seed(&connection, |connection| {
        connection.execute("DELETE FROM ProductBatch WHERE id=?1", [&batch_id])
    })
    .unwrap_err();
    assert!(
        refused.to_string().contains("BATCH_IN_USE"),
        "the database refuses to delete a used batch: {refused}"
    );
    let batch_still_there: i64 = connection
        .query_row(
            "SELECT count(*) FROM ProductBatch WHERE id=?1",
            [&batch_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(batch_still_there, 1);
    purchases::write::update_with_items(
        &connection,
        INVENTORY_A,
        &purchase.id,
        &edit_input(&purchase, Some(PROVIDER_A), 0.0, None, vec![]),
    )
    .unwrap();
    let item_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM PurchaseItem WHERE purchaseId=?1",
            [&purchase.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(item_count, 0);
}

#[test]
fn update_rolls_back_all_writes_when_any_edit_step_fails() {
    use common::{PurchaseFixtureTable as Table, PurchaseFixtureWrite as Write};

    let steps = [
        (Table::Provider, Write::Insert, "provider"),
        (Table::Product, Write::Insert, "product"),
        (Table::ProductBatch, Write::Insert, "batch-insert"),
        (Table::ProductBatch, Write::Update, "batch-update"),
        (Table::PurchaseItem, Write::Delete, "item-delete"),
        (Table::PurchaseItem, Write::Insert, "item-insert"),
        (Table::Product, Write::Update, "product-update"),
        (Table::Purchase, Write::Update, "purchase-update"),
    ];
    for (table, operation, step) in steps {
        let (_path, db) = common::purchases_fixture().unwrap();
        let connection = db.0.lock().unwrap();
        let purchase = seed_purchase(
            &connection,
            PRODUCT_MAIN,
            10,
            Some(TEST_PRODUCTION_DATE),
            Some(TEST_EXPIRATION_DATE),
        );
        let before = common::purchases_snapshot(&connection).unwrap();
        common::install_purchases_failure_trigger(&connection, table, operation).unwrap();
        let mut products = vec![line(
            Some(PRODUCT_MAIN),
            None,
            None,
            11,
            12.0,
            Some(TEST_PRODUCTION_DATE),
            Some(TEST_EXPIRATION_DATE),
        )];
        if step == "product" {
            products.push(line(None, Some("Edit rollback"), None, 1, 2.0, None, None));
        }
        if step == "batch-insert" {
            products.push(line(
                Some(PRODUCT_MAIN),
                None,
                None,
                1,
                2.0,
                Some("2032-01-01T00:00:00.000Z"),
                None,
            ));
        }
        let input = if step == "provider" {
            PurchaseInput {
                provider_id: None,
                provider_name: Some("Rollback edit provider".to_owned()),
                provider_phone: Some("01922222222".to_owned()),
                provider_address: None,
                ..edit_input(&purchase, None, 90.0, Some(5.0), products)
            }
        } else {
            edit_input(&purchase, Some(PROVIDER_A), 90.0, Some(5.0), products)
        };
        let error =
            purchases::write::update_with_items(&connection, INVENTORY_A, &purchase.id, &input)
                .unwrap_err();
        assert_eq!(error.code, ErrorCode::Database, "failed step {step}");
        assert_eq!(common::purchases_snapshot(&connection).unwrap(), before);
    }
}

#[test]
fn update_replays_golden_operation_edit_steps_and_full_stock_states() {
    use std::collections::HashMap;

    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::purchases_golden_operations().unwrap();
    let mut purchase_ids = HashMap::new();
    for case in golden.operations.iter().take(5) {
        let input: PurchaseInput = serde_json::from_value(case.operation.input.clone()).unwrap();
        match case.operation.action {
            common::PurchaseGoldenAction::Create => {
                let purchase = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
                purchase_ids.insert(case.operation.purchase_ref.clone(), purchase.id);
            }
            common::PurchaseGoldenAction::Edit => {
                let purchase_id = purchase_ids.get(&case.operation.purchase_ref).unwrap();
                purchases::write::update_with_items(&connection, INVENTORY_A, purchase_id, &input)
                    .unwrap();
            }
            common::PurchaseGoldenAction::Delete => panic!("delete is outside T012"),
        }
        let batches = connection
            .prepare("SELECT id, productId, productionDate, expirationDate, quantity, createdAt FROM ProductBatch ORDER BY id")
            .unwrap()
            .query_map([], |row| {
                Ok(common::PurchaseGoldenBatch {
                    id: row.get(0)?,
                    product_id: row.get(1)?,
                    production_date: row.get(2)?,
                    expiration_date: row.get(3)?,
                    quantity: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let mut item_indexes = HashMap::<String, usize>::new();
        let items = connection
            .prepare("SELECT id, purchaseId, productId, batchId, quantity, unitPrice FROM PurchaseItem ORDER BY id")
            .unwrap()
            .query_map([], |row| {
                let mut id: String = row.get(0)?;
                let mut purchase_id: String = row.get(1)?;
                if let Some((reference, _)) = purchase_ids.iter().find(|(_, value)| **value == purchase_id) {
                    let index = item_indexes.entry(reference.clone()).or_default();
                    *index += 1;
                    id = format!("{reference}-item-{:02}", index);
                    purchase_id = reference.clone();
                }
                Ok(common::PurchaseGoldenItem {
                    id,
                    purchase_id,
                    product_id: row.get(2)?,
                    batch_id: row.get(3)?,
                    quantity: row.get(4)?,
                    unit_price: row.get(5)?,
                })
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            batches, case.product_batches,
            "batch state after {:?}",
            case.operation.action
        );
        assert_eq!(
            items, case.purchase_items,
            "item state after {:?}",
            case.operation.action
        );
    }
}

#[test]
fn update_payment_adds_amount_to_paid_amount_and_sets_due_date() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let mut input = purchase_input(
        Some(PROVIDER_A),
        None,
        None,
        None,
        50.0,
        Some(0.0),
        vec![line(Some(PRODUCT_MAIN), None, None, 10, 10.0, None, None)],
    );
    input.date = "2026-01-01T00:00:00.000Z".to_owned();
    let purchase = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
    let before_items = connection
        .query_row(
            "SELECT count(*), SUM(quantity), SUM(unitPrice) FROM PurchaseItem WHERE purchaseId=?1",
            [&purchase.id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, f64>(2)?,
                ))
            },
        )
        .unwrap();
    let updated = purchases::write::update_payment(
        &connection,
        &purchase.id,
        &PurchasePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 50.0,
            pay_due_date: "2027-01-15T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap();
    let stored = connection
        .query_row(
            "SELECT paidAmount, payDueDate, date, discount, userId, providerId, inventoryId, createdAt, updatedAt FROM Purchase WHERE id=?1",
            [&purchase.id],
            |row| {
                Ok((
                    row.get::<_, f64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, f64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                ))
            },
        )
        .unwrap();
    let after_items = connection
        .query_row(
            "SELECT count(*), SUM(quantity), SUM(unitPrice) FROM PurchaseItem WHERE purchaseId=?1",
            [&purchase.id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, f64>(2)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(stored.0, 100.0);
    assert_eq!(stored.1, "2027-01-15T00:00:00.000+00:00");
    assert_eq!(stored.2, "2026-01-01T00:00:00.000+00:00");
    assert_eq!(stored.3, 0.0);
    assert_eq!(stored.4, USER_A);
    assert_eq!(stored.5, PROVIDER_A);
    assert_eq!(stored.6, INVENTORY_A);
    assert_eq!(stored.7, purchase.created_at.replace('Z', "+00:00"));
    assert_ne!(stored.8, stored.7);
    assert_eq!(before_items, after_items);
    assert_eq!(updated.paid_amount, 100.0);
    let total_cost = before_items.1 as f64 * before_items.2;
    let remaining = total_cost - updated.discount - updated.paid_amount;
    assert!(remaining < 0.005);
}

#[test]
fn update_payment_adds_twenty_to_fifty_paid() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let input = purchase_input(
        Some(PROVIDER_A),
        None,
        None,
        None,
        50.0,
        Some(0.0),
        vec![line(Some(PRODUCT_MAIN), None, None, 10, 10.0, None, None)],
    );
    let purchase = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
    let updated = purchases::write::update_payment(
        &connection,
        &purchase.id,
        &PurchasePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 20.0,
            pay_due_date: "2027-02-01T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(updated.paid_amount, 70.0);
}

#[test]
fn update_payment_missing_purchase_returns_not_found() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let error = purchases::write::update_payment(
        &connection,
        "missing-purchase",
        &PurchasePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 10.0,
            pay_due_date: "2027-02-01T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn purchase_payment_input_rejects_unknown_fields() {
    let result = serde_json::from_str::<PurchasePaymentInput>(
        r#"{"amount":10,"payDueDate":"2027-02-01T00:00:00.000Z","extra":1}"#,
    );
    assert!(result.is_err());
}

#[test]
fn delete_removes_purchase_and_cascades_its_items() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        5,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );

    let deleted = purchases::write::delete(&connection, &purchase.id, USER_A).unwrap();

    assert_eq!(deleted.id, purchase.id);
    let purchase_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM Purchase WHERE id=?1",
            [&purchase.id],
            |row| row.get(0),
        )
        .unwrap();
    let item_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM PurchaseItem WHERE purchaseId=?1",
            [&purchase.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(purchase_count, 0);
    assert_eq!(item_count, 0);
}

#[test]
fn delete_reverses_purchased_stock() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = seed_purchase(
        &connection,
        PRODUCT_MAIN,
        5,
        Some(TEST_PRODUCTION_DATE),
        Some(TEST_EXPIRATION_DATE),
    );

    purchases::write::delete(&connection, &purchase.id, USER_A).unwrap();

    assert_eq!(
        batch_quantity(
            &connection,
            PRODUCT_MAIN,
            Some(TEST_PRODUCTION_STORAGE),
            Some(TEST_EXPIRATION_STORAGE),
        ),
        Some(0)
    );
}

#[test]
fn delete_rejects_when_shared_batch_stock_is_less_than_purchase_lines() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let purchase = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            None,
            vec![
                line(
                    Some(PRODUCT_MAIN),
                    None,
                    None,
                    5,
                    10.0,
                    Some(TEST_PRODUCTION_DATE),
                    Some(TEST_EXPIRATION_DATE),
                ),
                line(
                    Some(PRODUCT_MAIN),
                    None,
                    None,
                    5,
                    10.0,
                    Some(TEST_PRODUCTION_DATE),
                    Some(TEST_EXPIRATION_DATE),
                ),
            ],
        ),
    )
    .unwrap();
    let batch_id: String = connection
        .query_row(
            "SELECT batchId FROM PurchaseItem WHERE purchaseId=?1 LIMIT 1",
            [&purchase.id],
            |row| row.get(0),
        )
        .unwrap();
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE ProductBatch SET quantity=8 WHERE id=?1",
            [&batch_id],
        )
    })
    .unwrap();
    let before = common::purchases_snapshot(&connection).unwrap();

    let error = purchases::write::delete(&connection, &purchase.id, USER_A).unwrap_err();

    assert_eq!(error.code, ErrorCode::PurchaseStockSold);
    assert_eq!(common::purchases_snapshot(&connection).unwrap(), before);
}

#[test]
fn delete_missing_purchase_returns_not_found() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let error = purchases::write::delete(&connection, "missing-purchase", USER_A).unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn delete_rolls_back_when_a_write_step_fails() {
    use common::{PurchaseFixtureTable as Table, PurchaseFixtureWrite as Write};

    for (table, operation, step) in [
        (Table::ProductBatch, Write::Update, "batch update"),
        (Table::Purchase, Write::Delete, "purchase delete"),
    ] {
        let (_path, db) = common::purchases_fixture().unwrap();
        let connection = db.0.lock().unwrap();
        let purchase = seed_purchase(
            &connection,
            PRODUCT_MAIN,
            5,
            Some(TEST_PRODUCTION_DATE),
            Some(TEST_EXPIRATION_DATE),
        );
        let before = common::purchases_snapshot(&connection).unwrap();
        common::install_purchases_failure_trigger(&connection, table, operation).unwrap();

        let error = purchases::write::delete(&connection, &purchase.id, USER_A).unwrap_err();

        assert_eq!(error.code, ErrorCode::Database, "failed {step}");
        assert_eq!(
            common::purchases_snapshot(&connection).unwrap(),
            before,
            "failed {step}"
        );
    }
}

#[test]
fn delete_replays_golden_operation_delete_steps() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::purchases_golden_operations().unwrap();
    let mut purchase_ids = std::collections::HashMap::new();
    for case in golden.operations.iter().take(8) {
        match case.operation.action {
            common::PurchaseGoldenAction::Create => {
                let input: PurchaseInput =
                    serde_json::from_value(case.operation.input.clone()).unwrap();
                let purchase = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
                purchase_ids.insert(case.operation.purchase_ref.clone(), purchase.id);
            }
            common::PurchaseGoldenAction::Edit => {
                let input: PurchaseInput =
                    serde_json::from_value(case.operation.input.clone()).unwrap();
                let id = purchase_ids.get(&case.operation.purchase_ref).unwrap();
                purchases::write::update_with_items(&connection, INVENTORY_A, id, &input).unwrap();
            }
            common::PurchaseGoldenAction::Delete => {
                let id = purchase_ids.get(&case.operation.purchase_ref).unwrap();
                purchases::write::delete(&connection, id, USER_A).unwrap();
            }
        }
        if !matches!(case.operation.action, common::PurchaseGoldenAction::Delete) {
            continue;
        }
        let batches = connection.prepare(
            "SELECT id, productId, productionDate, expirationDate, quantity, createdAt FROM ProductBatch ORDER BY id"
        ).unwrap().query_map([], |row| Ok(common::PurchaseGoldenBatch {
            id: row.get(0)?, product_id: row.get(1)?, production_date: row.get(2)?,
            expiration_date: row.get(3)?, quantity: row.get(4)?, created_at: row.get(5)?,
        })).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        let items = connection.prepare(
            "SELECT id, purchaseId, productId, batchId, quantity, unitPrice FROM PurchaseItem ORDER BY id"
        ).unwrap().query_map([], |row| Ok(common::PurchaseGoldenItem {
            id: row.get(0)?, purchase_id: row.get(1)?, product_id: row.get(2)?,
            batch_id: row.get(3)?, quantity: row.get(4)?, unit_price: row.get(5)?,
        })).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(
            batches, case.product_batches,
            "batches after deleting {}",
            case.operation.purchase_ref
        );
        assert_eq!(
            items, case.purchase_items,
            "items after deleting {}",
            case.operation.purchase_ref
        );
    }
}

fn change_count(connection: &Connection) -> i64 {
    connection
        .query_row("SELECT count(*) FROM \"Change\"", [], |row| row.get(0))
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

fn ops_named<'a>(ops: &'a [Value], name: &str) -> Vec<&'a Value> {
    ops.iter().filter(|op| op["op"] == name).collect()
}

fn item_ids(connection: &Connection, purchase_id: &str) -> Vec<String> {
    connection
        .prepare("SELECT id FROM PurchaseItem WHERE purchaseId = ?1 ORDER BY id")
        .unwrap()
        .query_map([purchase_id], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn assert_nothing_pending(connection: &Connection) {
    let clean: bool = connection
        .query_row(
            "SELECT mode = 'none' AND currentChange IS NULL AND NOT EXISTS(SELECT 1 FROM PendingOp) FROM SyncState",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(clean);
}

/// Two lines of the main product in different batches, 100.0 in total with 50.0 paid.
fn logged_lines() -> Vec<PurchaseLineInput> {
    vec![
        line(
            Some(PRODUCT_MAIN),
            None,
            None,
            6,
            10.0,
            Some(TEST_PRODUCTION_DATE),
            Some(TEST_EXPIRATION_DATE),
        ),
        line(Some(PRODUCT_MAIN), None, None, 4, 10.0, None, None),
    ]
}

fn logged_input(paid_amount: f64, products: Vec<PurchaseLineInput>) -> PurchaseInput {
    purchase_input(
        Some(PROVIDER_A),
        None,
        None,
        None,
        paid_amount,
        Some(0.0),
        products,
    )
}

#[test]
fn every_purchase_write_is_one_change() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let start = change_count(&connection);

    let input = purchase_input(
        None,
        Some("Logged provider"),
        Some("01555555555"),
        None,
        0.0,
        None,
        vec![line(
            None,
            Some("Logged product"),
            None,
            3,
            10.0,
            None,
            None,
        )],
    );
    let created = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
    assert_eq!(change_count(&connection), start + 1);
    let (user, ops) = last_change(&connection);
    assert_eq!(user, USER_A);
    let items = ops_named(&ops, "items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["replaces"], json!([]));

    purchases::write::update_payment(
        &connection,
        &created.id,
        &PurchasePaymentInput {
            user_id: USER_A.to_owned(),
            amount: 5.0,
            pay_due_date: "2027-01-01T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(change_count(&connection), start + 2);
    let (user, ops) = last_change(&connection);
    assert_eq!(user, USER_A);
    assert_eq!(ops_named(&ops, "payment").len(), 1);
    assert!(ops_named(&ops, "items").is_empty());

    purchases::write::delete(&connection, &created.id, USER_A).unwrap();
    assert_eq!(change_count(&connection), start + 3);
    let (user, ops) = last_change(&connection);
    assert_eq!(user, USER_A);
    let deletes = ops_named(&ops, "delete");
    assert_eq!(deletes.len(), 1);
    assert_eq!(deletes[0]["type"], "Purchase");
    assert_eq!(deletes[0]["movements"].as_array().unwrap().len(), 1);
    assert_nothing_pending(&connection);
}

#[test]
fn an_edit_of_only_the_due_date_logs_no_items() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let mut input = logged_input(50.0, logged_lines());
    let created = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
    let ids = item_ids(&connection, &created.id);
    let start = change_count(&connection);

    input.pay_due_date = "2027-03-31T00:00:00.000Z".to_owned();
    purchases::write::update_with_items(&connection, INVENTORY_A, &created.id, &input).unwrap();

    assert_eq!(change_count(&connection), start + 1);
    let (_, ops) = last_change(&connection);
    assert!(ops_named(&ops, "items").is_empty(), "{ops:?}");
    let purchase = ops
        .iter()
        .find(|op| op["op"] == "set" && op["type"] == "Purchase")
        .unwrap();
    assert!(purchase["fields"].get("payDueDate").is_some());
    assert!(purchase["fields"].get("date").is_none());
    assert_eq!(item_ids(&connection, &created.id), ids);
}

#[test]
fn a_paid_edit_with_unchanged_lines_is_a_payment_without_items() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let mut input = logged_input(50.0, logged_lines());
    let created = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();

    input.paid_amount = 80.0;
    purchases::write::update_with_items(&connection, INVENTORY_A, &created.id, &input).unwrap();

    let (_, ops) = last_change(&connection);
    assert!(ops_named(&ops, "items").is_empty(), "{ops:?}");
    let payments = ops_named(&ops, "payment");
    assert_eq!(payments.len(), 1);
    assert!(payments[0].get("replaces").is_some());
}

#[test]
fn an_edit_that_only_reorders_the_lines_is_saved_as_one_items_unit() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let mut input = logged_input(0.0, logged_lines());
    let created = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
    let start = change_count(&connection);
    let quantities = || -> Vec<i64> {
        connection
            .prepare("SELECT quantity FROM PurchaseItem WHERE purchaseId = ?1 ORDER BY rowid")
            .unwrap()
            .query_map([&created.id], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    assert_eq!(quantities(), vec![6, 4]);

    input.products.reverse();
    purchases::write::update_with_items(&connection, INVENTORY_A, &created.id, &input).unwrap();

    assert_eq!(quantities(), vec![4, 6]);
    assert_eq!(change_count(&connection), start + 1);
    let (_, ops) = last_change(&connection);
    let items = ops_named(&ops, "items");
    assert_eq!(items.len(), 1, "{ops:?}");
    // Reordering moves no stock.
    assert_eq!(items[0]["movements"], json!([]));
}

#[test]
fn an_edit_of_a_line_logs_one_items_unit() {
    for (quantity, unit_price) in [(7, 10.0), (6, 11.0)] {
        let (_path, db) = common::purchases_fixture().unwrap();
        let connection = db.0.lock().unwrap();
        let mut input = logged_input(0.0, logged_lines());
        let created = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
        let ids = item_ids(&connection, &created.id);
        let start = change_count(&connection);

        input.products[0].quantity = quantity;
        input.products[0].unit_price = unit_price;
        purchases::write::update_with_items(&connection, INVENTORY_A, &created.id, &input).unwrap();

        assert_eq!(change_count(&connection), start + 1);
        let (_, ops) = last_change(&connection);
        assert_eq!(ops_named(&ops, "items").len(), 1);
        assert_ne!(item_ids(&connection, &created.id), ids);
    }
}

#[test]
fn an_edit_of_only_a_batch_date_logs_one_items_unit() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let mut input = logged_input(0.0, logged_lines());
    let created = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
    let ids = item_ids(&connection, &created.id);

    input.products[0].expiration_date = Some("2032-01-01T00:00:00.000Z".to_owned());
    purchases::write::update_with_items(&connection, INVENTORY_A, &created.id, &input).unwrap();

    let (_, ops) = last_change(&connection);
    let items = ops_named(&ops, "items");
    assert_eq!(items.len(), 1);
    // Out of the old batch and into the new one.
    assert_eq!(items[0]["movements"].as_array().unwrap().len(), 2);
    assert_ne!(item_ids(&connection, &created.id), ids);
}

#[test]
fn a_refused_purchase_write_logs_nothing() {
    let (_path, db) = common::purchases_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let mut input = logged_input(0.0, logged_lines());
    let created = purchases::write::create(&connection, INVENTORY_A, &input).unwrap();
    let start = change_count(&connection);

    input.paid_amount = 1000.0;
    let error = purchases::write::update_with_items(&connection, INVENTORY_A, &created.id, &input)
        .unwrap_err();

    assert_eq!(error.code, ErrorCode::PaidExceedsTotal);
    assert_eq!(change_count(&connection), start);
    assert_nothing_pending(&connection);
}

/// The fixture upgraded with one record whose line has the negative price that old data may hold.
fn database_with_an_old_negative_price() -> inventory_management::db::Db {
    let path = common::copy_fixture("electron-purchases.db").unwrap();
    let connection = Connection::open(&path).unwrap();
    common::migrate_to_before_upgrade(&connection).unwrap();
    connection
        .execute_batch(&format!(
            "INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt)
                 VALUES ('old-price-product', 'Old price', 10, 0, '{INVENTORY_A}', '{TEST_PRODUCTION_STORAGE}', '{TEST_PRODUCTION_STORAGE}');
             INSERT INTO ProductBatch (id, productId, quantity, createdAt)
                 VALUES ('old-price-batch', 'old-price-product', 5, '{TEST_PRODUCTION_STORAGE}');
             INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt)
                 VALUES ('old-price-purchase', '{USER_A}', '{PROVIDER_A}', '{INVENTORY_A}', 0, -500, '{TEST_PRODUCTION_STORAGE}', '{TEST_PRODUCTION_STORAGE}', '{TEST_PRODUCTION_STORAGE}', '{TEST_PRODUCTION_STORAGE}');
             INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice)
                 VALUES ('old-price-line', 'old-price-purchase', 'old-price-product', 'old-price-batch', 5, -2);"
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
    let new_line = |id: Option<&str>, quantity, price| {
        line(id, Some("New item"), None, quantity, price, None, None)
    };
    let error = purchases::write::create(
        &connection,
        INVENTORY_A,
        &purchase_input(
            Some(PROVIDER_A),
            None,
            None,
            None,
            0.0,
            Some(0.0),
            vec![new_line(Some(PRODUCT_MAIN), 1, -1.0)],
        ),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PriceBelowZero);

    let save = |lines: Vec<PurchaseLineInput>| {
        purchases::write::update_with_items(
            &connection,
            INVENTORY_A,
            "old-price-purchase",
            &purchase_input(Some(PROVIDER_A), None, None, None, 0.0, Some(-500.0), lines),
        )
    };
    let error = save(vec![new_line(Some("old-price-product"), 5, -1.0)]).unwrap_err();
    assert_eq!(error.code, ErrorCode::PriceBelowZero);
    // A new product starts with no old price, whatever the other lines hold.
    let error = save(vec![
        new_line(Some("old-price-product"), 5, -2.0),
        new_line(None, 1, -2.0),
    ])
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::PriceBelowZero);
    // The product has a later, valid price: the old line must not write its own over it.
    save(vec![new_line(Some("old-price-product"), 6, -2.0)]).unwrap();
    let price: f64 = connection
        .query_row(
            "SELECT unitPrice FROM Product WHERE id = 'old-price-product'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(price, 10.0);
}
