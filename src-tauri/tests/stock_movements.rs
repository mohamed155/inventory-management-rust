#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010, story 1: every stock change writes movements in the same transaction (tasks T014).
//! Each step is followed by `assert_ledger_consistent`, so quantity = sum of movements at every point.

mod common;

use std::fs;
use std::path::PathBuf;

use inventory_management::error::{AppError, ErrorCode};
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::purchases::{write as purchase_write, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::{write as sale_write, SaleInput, SaleLineInput};
use inventory_management::startup::migrate;
use rusqlite::{params, Connection};

const INVENTORY: &str = "inv-1";
const PRODUCT: &str = "prod-1";
const CUSTOMER: &str = "cust-1";
const PROVIDER: &str = "prov-1";
const OWNER: &str = "owner";
const CLERK: &str = "clerk";
const NOW: &str = "2026-01-02T03:04:05.000+00:00";
const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";
const EARLY_EXPIRY: &str = "2027-01-31T00:00:00.000Z";
const LATE_EXPIRY: &str = "2027-06-30T00:00:00.000Z";

/// Removes the temporary folder when the test ends.
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A migrated database with foreign keys on, one inventory, an admin, a clerk, a product, a
/// customer and a provider. No batches: every batch in a test is created through the product path.
fn database() -> (TempDirGuard, Connection) {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("stock-movements.db");
    let connection = Connection::open(&path).expect("new database");
    migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
    migrate::apply_pending(&connection).expect("apply migrations");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    common::seed_dashboard_inventory(&connection, INVENTORY, "Main").expect("inventory");
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, 'Olga', 'Owner', ?1, 'fixture-only', 'admin', ?3, ?3), (?2, 'Carl', 'Clerk', ?2, 'fixture-only', 'user', ?3, ?3)",
            params![OWNER, CLERK, NOW],
        ))
        .expect("users");
    common::seed_dashboard_product(&connection, PRODUCT, "Rice", INVENTORY, 2.0).expect("product");
    common::seed_dashboard_customer(&connection, CUSTOMER, INVENTORY, "Sara", "Hassan", None)
        .expect("customer");
    common::seed_dashboard_provider(&connection, PROVIDER, INVENTORY, "Nile Supplies", None)
        .expect("provider");
    (TempDirGuard(directory), connection)
}

fn batch_input(
    id: &str,
    quantity: i32,
    expiration: Option<&str>,
    user: &str,
    note: Option<&str>,
) -> ProductBatchInput {
    ProductBatchInput {
        id: Some(id.to_owned()),
        product_id: Some(PRODUCT.to_owned()),
        name: None,
        description: None,
        unit_price: None,
        is_expirable: None,
        quantity,
        production_date: None,
        expiration_date: expiration.map(str::to_owned),
        user_id: user.to_owned(),
        note: note.map(str::to_owned),
    }
}

/// A new batch with a starting quantity, created by the admin.
fn create_batch(connection: &Connection, id: &str, quantity: i32, expiration: Option<&str>) {
    products::create(
        connection,
        INVENTORY,
        &batch_input(id, quantity, expiration, OWNER, None),
    )
    .expect("create batch");
}

fn edit_batch(
    connection: &Connection,
    id: &str,
    quantity: i32,
    expiration: Option<&str>,
    user: &str,
    note: Option<&str>,
) -> Result<(), AppError> {
    products::update(
        connection,
        id,
        &batch_input(id, quantity, expiration, user, note),
    )
    .map(|_| ())
}

fn sale_input(user: &str, lines: &[(&str, i32)]) -> SaleInput {
    SaleInput {
        user_id: user.to_owned(),
        paid_amount: 0.0,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        customer_id: Some(CUSTOMER.to_owned()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: lines
            .iter()
            .map(|(id, quantity)| SaleLineInput {
                id: (*id).to_owned(),
                quantity: *quantity,
                unit_price: 2.0,
            })
            .collect(),
    }
}

/// A sale of `quantity` units of the product, recorded by `user`.
fn sell(user: &str, quantity: i32) -> SaleInput {
    sale_input(user, &[(PRODUCT, quantity)])
}

/// A purchase receiving `quantity` units of the product (no dates: matches the undated batch).
fn purchase_input(user: &str, quantity: i32) -> PurchaseInput {
    PurchaseInput {
        user_id: user.to_owned(),
        paid_amount: 0.0,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        provider_id: Some(PROVIDER.to_owned()),
        provider_name: None,
        provider_phone: None,
        provider_address: None,
        products: vec![PurchaseLineInput {
            id: Some(PRODUCT.to_owned()),
            name: None,
            is_expirable: None,
            quantity,
            unit_price: 1.0,
            production_date: None,
            expiration_date: None,
        }],
    }
}

fn quantity(connection: &Connection, batch: &str) -> i64 {
    connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = ?1",
            [batch],
            |row| row.get(0),
        )
        .expect("batch quantity")
}

/// `(type, change)` of every movement of one batch, in the order the app shows them.
fn history(connection: &Connection, batch: &str) -> Vec<(String, i64)> {
    connection
        .prepare(
            "SELECT type, change FROM StockMovement WHERE batchId = ?1 ORDER BY createdAt, rowid",
        )
        .expect("history query")
        .query_map([batch], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("history rows")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("history values")
}

fn expect_history(connection: &Connection, batch: &str, expected: &[(&str, i64)]) {
    let actual = history(connection, batch);
    let expected: Vec<(String, i64)> = expected
        .iter()
        .map(|(kind, change)| ((*kind).to_owned(), *change))
        .collect();
    assert_eq!(actual, expected, "movements of {batch}");
}

/// The user name copied into each movement of one batch, in order.
fn users_of(connection: &Connection, batch: &str) -> Vec<String> {
    connection
        .prepare("SELECT userName FROM StockMovement WHERE batchId = ?1 ORDER BY createdAt, rowid")
        .expect("user query")
        .query_map([batch], |row| row.get(0))
        .expect("user rows")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("user values")
}

fn movement_count(connection: &Connection) -> i64 {
    connection
        .query_row("SELECT COUNT(*) FROM StockMovement", [], |row| row.get(0))
        .expect("movement count")
}

/// The only batch of the product, for tests that create exactly one.
fn only_batch(connection: &Connection) -> String {
    connection
        .query_row(
            "SELECT id FROM ProductBatch WHERE productId = ?1",
            [PRODUCT],
            |row| row.get(0),
        )
        .expect("one batch of the product")
}

fn consistent(connection: &Connection) {
    common::assert_ledger_consistent(connection).expect("ledger consistent");
}

/// Everything a refused operation must leave untouched.
fn snapshot(
    connection: &Connection,
) -> (
    common::SalesSnapshot,
    common::PurchasesSnapshot,
    common::LedgerSnapshot,
) {
    (
        common::sales_snapshot(connection).expect("sales snapshot"),
        common::purchases_snapshot(connection).expect("purchases snapshot"),
        common::ledger_snapshot(connection).expect("ledger snapshot"),
    )
}

fn code<T>(result: Result<T, AppError>) -> ErrorCode {
    result.err().expect("the operation should be refused").code
}

#[test]
fn story_1_ac1_sale_edit_and_correction_are_all_in_the_history() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-a", 10, None);
    expect_history(&connection, "batch-a", &[("starting_quantity", 10)]);
    consistent(&connection);

    let sale = sale_write::create(&connection, INVENTORY, &sell(CLERK, 4)).expect("sell 4");
    expect_history(
        &connection,
        "batch-a",
        &[("starting_quantity", 10), ("sale", -4)],
    );
    assert_eq!(quantity(&connection, "batch-a"), 6);
    consistent(&connection);

    sale_write::update_with_items(&connection, INVENTORY, &sale.id, &sell(OWNER, 3))
        .expect("edit the sale to 3");
    expect_history(
        &connection,
        "batch-a",
        &[("starting_quantity", 10), ("sale", -4), ("sale_edited", 1)],
    );
    assert_eq!(quantity(&connection, "batch-a"), 7);
    consistent(&connection);

    // The spec's AC1 text says "−1 (correction)", but 7 → 5 is −2, and the list's resulting
    // quantities (10, 6, 7, 5) and the stated quantity 5 both require −2.
    edit_batch(
        &connection,
        "batch-a",
        5,
        None,
        CLERK,
        Some("  recount after shelf check  "),
    )
    .expect("correct the count to 5");
    expect_history(
        &connection,
        "batch-a",
        &[
            ("starting_quantity", 10),
            ("sale", -4),
            ("sale_edited", 1),
            ("stock_correction", -2),
        ],
    );
    assert_eq!(quantity(&connection, "batch-a"), 5);
    assert_eq!(
        users_of(&connection, "batch-a"),
        ["owner", "clerk", "owner", "clerk"],
        "each entry shows who made it"
    );
    let note: Option<String> = connection
        .query_row(
            "SELECT note FROM StockMovement WHERE type = 'stock_correction'",
            [],
            |row| row.get(0),
        )
        .expect("correction note");
    assert_eq!(note.as_deref(), Some("recount after shelf check"));
    consistent(&connection);
}

#[test]
fn story_1_ac2_short_batch_refuses_sale_and_edit_without_saving_anything() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-a", 2, None);
    let before = snapshot(&connection);

    assert_eq!(
        code(sale_write::create(&connection, INVENTORY, &sell(CLERK, 3))),
        ErrorCode::InsufficientStock
    );
    assert!(
        snapshot(&connection) == before,
        "refused sale saved nothing"
    );
    consistent(&connection);

    let sale = sale_write::create(&connection, INVENTORY, &sell(CLERK, 2)).expect("sell 2");
    let before = snapshot(&connection);
    assert_eq!(
        code(sale_write::update_with_items(
            &connection,
            INVENTORY,
            &sale.id,
            &sell(OWNER, 3)
        )),
        ErrorCode::InsufficientStock
    );
    assert!(
        snapshot(&connection) == before,
        "refused edit saved nothing"
    );
    assert_eq!(quantity(&connection, "batch-a"), 0);
    consistent(&connection);
}

#[test]
fn story_1_ac3_deleting_a_sale_adds_a_reversal_and_keeps_the_original_entry() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-a", 10, None);
    let sale = sale_write::create(&connection, INVENTORY, &sell(CLERK, 4)).expect("sell 4");
    let reference_before: Option<String> = connection
        .query_row(
            "SELECT reference FROM StockMovement WHERE type = 'sale'",
            [],
            |row| row.get(0),
        )
        .expect("sale reference");

    sale_write::delete(&connection, &sale.id, OWNER).expect("delete the sale");

    expect_history(
        &connection,
        "batch-a",
        &[("starting_quantity", 10), ("sale", -4), ("sale_deleted", 4)],
    );
    assert_eq!(quantity(&connection, "batch-a"), 10);
    let (linked, reference): (Option<String>, Option<String>) = connection
        .query_row(
            "SELECT saleId, reference FROM StockMovement WHERE type = 'sale'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("original sale movement");
    assert_eq!(linked.as_deref(), Some(sale.id.as_str()));
    assert!(reference.is_some(), "the reference survives the deletion");
    assert_eq!(reference, reference_before);
    let reference = reference.expect("reference");
    assert!(reference.contains("Sara Hassan"), "{reference}");
    assert!(
        reference.ends_with(&format!("#{}", &sale.id[..8])),
        "{reference}"
    );
    let remaining: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM Sale WHERE id = ?1",
            [&sale.id],
            |row| row.get(0),
        )
        .expect("sale count");
    assert_eq!(remaining, 0);
    consistent(&connection);
}

#[test]
fn story_1_sale_spread_over_two_batches_then_edited_saves_one_net_movement_per_changed_batch() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-a", 3, Some(EARLY_EXPIRY));
    create_batch(&connection, "batch-b", 5, Some(LATE_EXPIRY));

    // FIFO by expiry: batch A gives 3, batch B gives 3.
    let sale = sale_write::create(&connection, INVENTORY, &sell(CLERK, 6)).expect("sell 6");
    expect_history(
        &connection,
        "batch-a",
        &[("starting_quantity", 3), ("sale", -3)],
    );
    expect_history(
        &connection,
        "batch-b",
        &[("starting_quantity", 5), ("sale", -3)],
    );
    consistent(&connection);

    // An edit that keeps the same allocation writes nothing.
    sale_write::update_with_items(&connection, INVENTORY, &sale.id, &sell(OWNER, 6))
        .expect("edit with the same quantity");
    assert_eq!(movement_count(&connection), 4);
    consistent(&connection);

    // Down to 2: A keeps 2 of its 3 (+1 back), B gives nothing back (+3). One movement each.
    sale_write::update_with_items(&connection, INVENTORY, &sale.id, &sell(OWNER, 2))
        .expect("edit to 2");
    expect_history(
        &connection,
        "batch-a",
        &[("starting_quantity", 3), ("sale", -3), ("sale_edited", 1)],
    );
    expect_history(
        &connection,
        "batch-b",
        &[("starting_quantity", 5), ("sale", -3), ("sale_edited", 3)],
    );
    assert_eq!(quantity(&connection, "batch-a"), 1);
    assert_eq!(quantity(&connection, "batch-b"), 5);
    consistent(&connection);
}

#[test]
fn story_1_purchase_received_edited_and_deleted_leaves_net_movements_and_a_reversal() {
    let (_guard, connection) = database();
    let purchase = purchase_write::create(&connection, INVENTORY, &purchase_input(OWNER, 5))
        .expect("receive 5");
    let batch = only_batch(&connection);
    expect_history(&connection, &batch, &[("purchase_received", 5)]);
    assert_eq!(quantity(&connection, &batch), 5);
    consistent(&connection);

    purchase_write::update_with_items(
        &connection,
        INVENTORY,
        &purchase.id,
        &purchase_input(OWNER, 8),
    )
    .expect("edit to 8");
    expect_history(
        &connection,
        &batch,
        &[("purchase_received", 5), ("purchase_edited", 3)],
    );
    assert_eq!(quantity(&connection, &batch), 8);
    consistent(&connection);

    purchase_write::delete(&connection, &purchase.id, OWNER).expect("delete the purchase");
    expect_history(
        &connection,
        &batch,
        &[
            ("purchase_received", 5),
            ("purchase_edited", 3),
            ("purchase_deleted", -8),
        ],
    );
    assert_eq!(quantity(&connection, &batch), 0);
    let linked: Option<String> = connection
        .query_row(
            "SELECT purchaseId FROM StockMovement WHERE type = 'purchase_received'",
            [],
            |row| row.get(0),
        )
        .expect("received movement");
    assert_eq!(linked.as_deref(), Some(purchase.id.as_str()));
    consistent(&connection);
}

#[test]
fn story_1_purchase_line_adding_to_an_existing_shared_batch_writes_one_movement_on_it() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-shared", 2, None);

    purchase_write::create(&connection, INVENTORY, &purchase_input(OWNER, 3)).expect("receive 3");

    expect_history(
        &connection,
        "batch-shared",
        &[("starting_quantity", 2), ("purchase_received", 3)],
    );
    assert_eq!(quantity(&connection, "batch-shared"), 5);
    let batches: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM ProductBatch WHERE productId = ?1",
            [PRODUCT],
            |row| row.get(0),
        )
        .expect("batch count");
    assert_eq!(batches, 1, "the purchase joins the shared batch");
    consistent(&connection);
}

#[test]
fn story_1_purchase_edit_that_drops_below_sold_stock_is_refused_and_saves_nothing() {
    let (_guard, connection) = database();
    let purchase = purchase_write::create(&connection, INVENTORY, &purchase_input(OWNER, 5))
        .expect("receive 5");
    sale_write::create(&connection, INVENTORY, &sell(CLERK, 3)).expect("sell 3");
    let before = snapshot(&connection);

    assert_eq!(
        code(purchase_write::update_with_items(
            &connection,
            INVENTORY,
            &purchase.id,
            &purchase_input(OWNER, 2)
        )),
        ErrorCode::InsufficientStock
    );
    assert!(
        snapshot(&connection) == before,
        "refused purchase edit saved nothing"
    );
    consistent(&connection);
}

#[test]
fn story_1_ac4_purchase_whose_stock_was_sold_cannot_be_deleted_and_nothing_changes() {
    let (_guard, connection) = database();
    let purchase = purchase_write::create(&connection, INVENTORY, &purchase_input(OWNER, 5))
        .expect("receive 5");
    sale_write::create(&connection, INVENTORY, &sell(CLERK, 2)).expect("sell 2");
    let before = snapshot(&connection);

    assert_eq!(
        code(purchase_write::delete(&connection, &purchase.id, OWNER)),
        ErrorCode::PurchaseStockSold
    );
    assert!(
        snapshot(&connection) == before,
        "refused delete saved nothing"
    );
    consistent(&connection);
}

#[test]
fn story_1_ac5_dates_only_batch_edit_saves_no_movement() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-a", 7, None);

    edit_batch(&connection, "batch-a", 7, Some(EARLY_EXPIRY), OWNER, None).expect("dates only");
    expect_history(&connection, "batch-a", &[("starting_quantity", 7)]);
    let expiration: Option<String> = connection
        .query_row(
            "SELECT expirationDate FROM ProductBatch WHERE id = 'batch-a'",
            [],
            |row| row.get(0),
        )
        .expect("expiration");
    assert!(expiration.is_some(), "the date change itself is saved");

    // A note without a quantity change is not saved either.
    edit_batch(
        &connection,
        "batch-a",
        7,
        Some(LATE_EXPIRY),
        CLERK,
        Some("moved to the back shelf"),
    )
    .expect("dates and note only");
    expect_history(&connection, "batch-a", &[("starting_quantity", 7)]);
    assert_eq!(quantity(&connection, "batch-a"), 7);
    consistent(&connection);
}

#[test]
fn story_1_ac6_quantity_correction_carries_the_optional_note_and_a_refused_one_saves_nothing() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-a", 2, None);

    edit_batch(
        &connection,
        "batch-a",
        3,
        None,
        CLERK,
        Some("  found one more  "),
    )
    .expect("correct");
    expect_history(
        &connection,
        "batch-a",
        &[("starting_quantity", 2), ("stock_correction", 1)],
    );
    let note: Option<String> = connection
        .query_row(
            "SELECT note FROM StockMovement WHERE type = 'stock_correction'",
            [],
            |row| row.get(0),
        )
        .expect("correction note");
    assert_eq!(note.as_deref(), Some("found one more"), "trimmed");
    consistent(&connection);

    let before = snapshot(&connection);
    let refused = edit_batch(&connection, "batch-a", -1, None, CLERK, None);
    assert_eq!(
        refused.expect_err("refused").code,
        ErrorCode::InsufficientStock
    );
    assert!(
        snapshot(&connection) == before,
        "refused correction saved nothing"
    );
    consistent(&connection);
}

#[test]
fn story_1_sale_by_an_unknown_user_is_not_found_and_saves_nothing() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-a", 5, None);
    let before = snapshot(&connection);

    assert_eq!(
        code(sale_write::create(
            &connection,
            INVENTORY,
            &sell("ghost", 1)
        )),
        ErrorCode::NotFound
    );
    assert!(
        snapshot(&connection) == before,
        "refused sale saved nothing"
    );
    assert_eq!(movement_count(&connection), 1);
}

#[test]
fn story_5_batch_history_is_newest_first_with_running_totals_and_links() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-history", 10, None);
    let sale = sale_write::create(&connection, INVENTORY, &sell(CLERK, 4)).expect("sale of 4");

    let entries =
        inventory_management::ledger::movements::batch_history(&connection, "batch-history")
            .expect("history");
    let summary: Vec<(&str, i32, i32, Option<&str>)> = entries
        .iter()
        .map(|entry| {
            (
                entry.movement_type.as_str(),
                entry.change,
                entry.resulting_quantity,
                entry.sale_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("sale", -4, 6, Some(sale.id.as_str())),
            ("starting_quantity", 10, 10, None),
        ]
    );
    assert_eq!(
        entries[0].user_name.as_deref(),
        Some(CLERK),
        "who made the sale"
    );

    sale_write::delete(&connection, &sale.id, OWNER).expect("delete the sale");
    let after =
        inventory_management::ledger::movements::batch_history(&connection, "batch-history")
            .expect("history after the delete");
    assert_eq!(after[0].movement_type.as_str(), "sale_deleted");
    assert_eq!((after[0].change, after[0].resulting_quantity), (4, 10));
    let original = after
        .iter()
        .find(|entry| entry.change == -4)
        .expect("the sale entry");
    assert_eq!(
        original.sale_id, None,
        "the link is gone after the sale is deleted"
    );
    assert!(
        original
            .reference
            .as_deref()
            .is_some_and(|text| text.contains(" · #")),
        "the readable reference stays: {:?}",
        original.reference
    );
    consistent(&connection);
}

fn query_plan(connection: &Connection, sql: &str, value: &str) -> String {
    let mut statement = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("prepare the plan query");
    let details = statement
        .query_map([value], |row| row.get::<_, String>(3))
        .expect("run the plan query")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("read the plan rows");
    details.join("; ")
}

#[test]
fn story_5_upgrade_rows_are_flagged_in_the_history_and_the_history_reads_the_batch_index() {
    let (_guard, connection) = database();
    create_batch(&connection, "batch-upgraded", 10, None);
    // A row exactly as the upgrade backfill writes it: an older opening balance, flagged.
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, note, saleId, purchaseId, reference, beforeUpgrade)
             VALUES ('mov-before-upgrade', 'batch-upgraded', 3, 'opening_balance', '2025-12-31T00:00:00.000+00:00', NULL, NULL, NULL, NULL, NULL, NULL, 1)",
            [],
        ))
        .expect("an upgrade-style row");
    consistent(&connection);

    let entries =
        inventory_management::ledger::movements::batch_history(&connection, "batch-upgraded")
            .expect("history");
    let summary: Vec<(inventory_management::ledger::MovementType, i32, i32, bool)> = entries
        .iter()
        .map(|entry| {
            (
                entry.movement_type,
                entry.change,
                entry.resulting_quantity,
                entry.before_upgrade,
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                inventory_management::ledger::MovementType::StartingQuantity,
                10,
                13,
                false
            ),
            (
                inventory_management::ledger::MovementType::OpeningBalance,
                3,
                3,
                true
            ),
        ]
    );

    let plan = query_plan(
        &connection,
        "SELECT id FROM StockMovement WHERE batchId = ?1 ORDER BY createdAt, rowid",
        "batch-upgraded",
    );
    assert!(
        plan.contains("StockMovement_batchId_createdAt_idx"),
        "the history must read through the batch index: {plan}"
    );
}

#[test]
fn story_5_purchase_reference_stays_in_the_history_after_the_purchase_is_deleted() {
    let (_guard, connection) = database();
    let purchase = purchase_write::create(&connection, INVENTORY, &purchase_input(OWNER, 5))
        .expect("receive 5");
    let batch = only_batch(&connection);
    purchase_write::delete(&connection, &purchase.id, OWNER).expect("delete the purchase");

    let entries = inventory_management::ledger::movements::batch_history(&connection, &batch)
        .expect("history");
    assert_eq!(entries.len(), 2, "the receipt and its reversal");
    assert_eq!(
        entries[0].movement_type,
        inventory_management::ledger::MovementType::PurchaseDeleted
    );
    assert_eq!((entries[0].change, entries[0].resulting_quantity), (-5, 0));
    assert_eq!(entries[0].purchase_id, None);

    let receipt = &entries[1];
    assert_eq!(
        receipt.movement_type,
        inventory_management::ledger::MovementType::PurchaseReceived
    );
    assert_eq!(
        receipt.purchase_id, None,
        "the link is gone after the delete"
    );
    assert_eq!(
        receipt.reference.as_deref(),
        Some(format!("2026-06-10 · Nile Supplies · #{}", &purchase.id[..8]).as_str()),
        "the reference copied at write time stays"
    );
    consistent(&connection);
}
