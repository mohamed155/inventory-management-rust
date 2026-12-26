#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010, story 2: payments are recorded, not overwritten (tasks T025). Sales and purchases follow
//! the same rules. Each step is followed by `assert_ledger_consistent`, so paid = sum of payments.

mod common;

use common::sync::{converge, Replica, Shop, INVENTORY as SHOP, PRICE};

use std::fs;
use std::path::PathBuf;

use inventory_management::error::{AppError, ErrorCode};
use inventory_management::ledger::payments::{
    purchase_payments, remove_payment, return_payment, sale_payments, PaymentTarget,
};
use inventory_management::ledger::{PaymentPurpose, PaymentRecord};
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::purchases::{
    write as purchase_write, PurchaseInput, PurchaseLineInput, PurchasePaymentInput,
};
use inventory_management::sales::{
    write as sale_write, SaleInput, SaleLineInput, SalePaymentInput,
};
use inventory_management::startup::migrate;
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::transaction::LoggedTransaction;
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

/// Removes the temporary folder when the test ends.
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A migrated database with foreign keys on, one inventory, an admin, a clerk, a product with a
/// batch of 1000 units (created through the product path), a customer and a provider.
fn database() -> (TempDirGuard, Connection) {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("payments.db");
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
    products::create(
        &connection,
        INVENTORY,
        &ProductBatchInput {
            id: Some("ba7c0000-0000-4000-8000-000000000001".to_owned()),
            product_id: Some(PRODUCT.to_owned()),
            name: None,
            description: None,
            unit_price: None,
            is_expirable: None,
            quantity: 1000,
            production_date: None,
            expiration_date: None,
            user_id: OWNER.to_owned(),
            note: None,
        },
    )
    .expect("stock batch");
    (TempDirGuard(directory), connection)
}

/// A sale of `quantity` units at `unit_price` (total = quantity × unit_price − discount) with `paid`
/// recorded as its first payment.
fn sale_input(
    user: &str,
    paid: f64,
    quantity: i32,
    unit_price: f64,
    discount: Option<f64>,
) -> SaleInput {
    SaleInput {
        user_id: user.to_owned(),
        paid_amount: paid,
        discount,
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        customer_id: Some(CUSTOMER.to_owned()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: PRODUCT.to_owned(),
            quantity,
            unit_price,
        }],
    }
}

fn sale_payment(user: &str, amount: f64) -> SalePaymentInput {
    SalePaymentInput {
        user_id: user.to_owned(),
        amount,
        pay_due_date: DUE_DATE.to_owned(),
    }
}

fn purchase_input(user: &str, paid: f64, quantity: i32, unit_price: f64) -> PurchaseInput {
    PurchaseInput {
        user_id: user.to_owned(),
        paid_amount: paid,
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
            unit_price,
            production_date: None,
            expiration_date: None,
        }],
    }
}

fn purchase_payment(user: &str, amount: f64) -> PurchasePaymentInput {
    PurchasePaymentInput {
        user_id: user.to_owned(),
        amount,
        pay_due_date: DUE_DATE.to_owned(),
    }
}

fn paid(connection: &Connection, table: &str, id: &str) -> f64 {
    connection
        .query_row(
            &format!("SELECT paidAmount FROM {table} WHERE id = ?1"),
            [id],
            |row| row.get(0),
        )
        .expect("paid amount")
}

/// Remaining = total − paid, where total = Σ(quantity × unit price) − discount.
fn remaining(
    connection: &Connection,
    table: &str,
    item_table: &str,
    id: &str,
    column: &str,
) -> f64 {
    let (gross, discount, paid): (f64, f64, f64) = connection
        .query_row(
            &format!(
                "SELECT COALESCE((SELECT SUM(unitPrice * quantity) FROM {item_table} WHERE {column} = ?1), 0), discount, paidAmount FROM {table} WHERE id = ?1"
            ),
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("remaining amount");
    gross - discount - paid
}

/// `(amountCents, kind, userName)` of every payment of one sale or purchase, oldest first.
fn payments(connection: &Connection, column: &str, id: &str) -> Vec<(i64, String, String)> {
    connection
        .prepare(&format!(
            "SELECT amountCents, kind, userName FROM Payment WHERE {column} = ?1 ORDER BY createdAt, rowid"
        ))
        .expect("payment query")
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("payment rows")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("payment values")
}

fn expect_payments(connection: &Connection, column: &str, id: &str, expected: &[(i64, &str)]) {
    let actual: Vec<(i64, String)> = payments(connection, column, id)
        .into_iter()
        .map(|(cents, kind, _)| (cents, kind))
        .collect();
    let expected: Vec<(i64, String)> = expected
        .iter()
        .map(|(cents, kind)| (*cents, (*kind).to_owned()))
        .collect();
    assert_eq!(actual, expected, "payments of {id}");
}

fn consistent(connection: &Connection) {
    common::assert_ledger_consistent(connection).expect("ledger consistent");
}

fn code<T>(result: Result<T, AppError>) -> ErrorCode {
    result.err().expect("the operation should be refused").code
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

fn sale_id(connection: &Connection) -> String {
    connection
        .query_row("SELECT id FROM Sale LIMIT 1", [], |row| row.get(0))
        .expect("one sale")
}

// ---- Sales ----

#[test]
fn story_2_ac1_sale_paid_600_then_400_is_paid_in_full_with_two_payments() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 600.0, 10, 100.0, None),
    )
    .expect("sale of 1000 with 600 paid");
    expect_payments(&connection, "saleId", &sale.id, &[(60_000, "payment")]);
    consistent(&connection);

    let updated = sale_write::update_payment(&connection, &sale.id, &sale_payment(OWNER, 400.0))
        .expect("record 400");
    assert_eq!(updated.paid_amount, 1000.0);
    assert_eq!(
        remaining(&connection, "Sale", "SaleItem", &sale.id, "saleId"),
        0.0
    );
    expect_payments(
        &connection,
        "saleId",
        &sale.id,
        &[(60_000, "payment"), (40_000, "payment")],
    );
    let users: Vec<String> = payments(&connection, "saleId", &sale.id)
        .into_iter()
        .map(|(_, _, user)| user)
        .collect();
    assert_eq!(users, [CLERK, OWNER], "each payment shows who recorded it");
    consistent(&connection);
}

#[test]
fn story_2_ac2_a_fifty_cent_payment_is_kept_to_the_cent() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 600.0, 10, 100.0, None),
    )
    .expect("sale");

    let updated = sale_write::update_payment(&connection, &sale.id, &sale_payment(OWNER, 0.5))
        .expect("record 0.50");
    assert_eq!(updated.paid_amount, 600.5);
    expect_payments(
        &connection,
        "saleId",
        &sale.id,
        &[(60_000, "payment"), (50, "payment")],
    );
    consistent(&connection);
}

#[test]
fn story_2_ac3_a_payment_of_zero_or_above_the_remaining_amount_is_refused() {
    let (_guard, connection) = database();
    // 1000 total, 700 paid: 300 remaining.
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 700.0, 10, 100.0, None),
    )
    .expect("sale");
    let before = snapshot(&connection);

    for amount in [0.0, 300.01, -5.0] {
        assert_eq!(
            code(sale_write::update_payment(
                &connection,
                &sale.id,
                &sale_payment(OWNER, amount)
            )),
            ErrorCode::InvalidPaymentAmount,
            "amount {amount}"
        );
    }
    assert!(
        snapshot(&connection) == before,
        "refused payments saved nothing"
    );
    consistent(&connection);
}

#[test]
fn story_2_ac4_lowering_the_paid_amount_in_the_edit_form_saves_a_negative_correction() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 600.0, 10, 100.0, None),
    )
    .expect("sale");

    let updated = sale_write::update_with_items(
        &connection,
        INVENTORY,
        &sale.id,
        &sale_input(OWNER, 550.0, 10, 100.0, None),
    )
    .expect("edit paid to 550");
    assert_eq!(updated.paid_amount, 550.0);
    expect_payments(
        &connection,
        "saleId",
        &sale.id,
        &[(60_000, "payment"), (-5_000, "correction")],
    );
    consistent(&connection);
}

#[test]
fn story_2_ac5_an_edit_that_lowers_the_total_below_the_paid_amount_is_refused() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 900.0, 10, 100.0, None),
    )
    .expect("sale of 1000 with 900 paid");
    let before = snapshot(&connection);

    // Total becomes 800 while 900 stays paid.
    assert_eq!(
        code(sale_write::update_with_items(
            &connection,
            INVENTORY,
            &sale.id,
            &sale_input(OWNER, 900.0, 8, 100.0, None)
        )),
        ErrorCode::PaidExceedsTotal
    );
    assert!(
        snapshot(&connection) == before,
        "refused edit changed nothing"
    );
    consistent(&connection);
}

#[test]
fn story_2_invalid_amounts_and_negative_paid_on_edit_are_refused() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 100.0, 10, 100.0, None),
    )
    .expect("sale");
    let before = snapshot(&connection);

    for amount in [33.333, f64::NAN] {
        assert_eq!(
            code(sale_write::update_payment(
                &connection,
                &sale.id,
                &sale_payment(OWNER, amount)
            )),
            ErrorCode::InvalidPaymentAmount,
            "amount {amount}"
        );
    }
    assert_eq!(
        code(sale_write::update_with_items(
            &connection,
            INVENTORY,
            &sale.id,
            &sale_input(OWNER, 33.333, 10, 100.0, None)
        )),
        ErrorCode::InvalidPaymentAmount
    );
    assert_eq!(
        code(sale_write::update_with_items(
            &connection,
            INVENTORY,
            &sale.id,
            &sale_input(OWNER, -1.0, 10, 100.0, None)
        )),
        ErrorCode::PaidBelowZero
    );
    assert!(
        snapshot(&connection) == before,
        "refused amounts changed nothing"
    );
    consistent(&connection);
}

#[test]
fn story_2_a_sale_created_with_an_invalid_paid_amount_is_not_saved() {
    let (_guard, connection) = database();
    let before = snapshot(&connection);
    assert_eq!(
        code(sale_write::create(
            &connection,
            INVENTORY,
            &sale_input(CLERK, 33.333, 10, 100.0, None)
        )),
        ErrorCode::InvalidPaymentAmount
    );
    assert!(
        snapshot(&connection) == before,
        "a refused sale saved nothing"
    );
}

#[test]
fn story_2_one_thousand_payments_of_one_cent_sum_to_exactly_ten() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 0.0, 1, 10.0, None),
    )
    .expect("sale of 10");

    for _ in 0..1000 {
        sale_write::update_payment(&connection, &sale.id, &sale_payment(OWNER, 0.01))
            .expect("one cent");
    }
    assert_eq!(paid(&connection, "Sale", &sale.id), 10.0);
    let cents: i64 = connection
        .query_row(
            "SELECT SUM(amountCents) FROM Payment WHERE saleId = ?1",
            [&sale.id],
            |row| row.get(0),
        )
        .expect("cents sum");
    assert_eq!(cents, 1000);
    consistent(&connection);
}

#[test]
fn story_2_a_flagged_sale_can_only_be_edited_by_an_admin() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(OWNER, 600.0, 10, 100.0, None),
    )
    .expect("sale");
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, saleId, detail, detectedAt) VALUES ('issue-rounded', ?1, 'rounded', ?2, '600.004', ?3)",
            params![INVENTORY, sale.id, NOW],
        )
        .expect("open rounded issue");
    let before = snapshot(&connection);

    assert_eq!(
        code(sale_write::update_with_items(
            &connection,
            INVENTORY,
            &sale.id,
            &sale_input(CLERK, 650.0, 10, 100.0, None)
        )),
        ErrorCode::NotAdmin
    );
    assert!(
        snapshot(&connection) == before,
        "refused edit changed nothing"
    );

    sale_write::update_with_items(
        &connection,
        INVENTORY,
        &sale.id,
        &sale_input(OWNER, 650.0, 10, 100.0, None),
    )
    .expect("the admin edits the flagged sale");
    assert_eq!(paid(&connection, "Sale", &sale.id), 650.0);
    consistent(&connection);
}

// ---- Purchases (story 2 AC6: the same results as for a sale) ----

#[test]
fn story_2_ac6_purchase_payments_follow_the_same_rules_as_sales() {
    let (_guard, connection) = database();
    let purchase = purchase_write::create(
        &connection,
        INVENTORY,
        &purchase_input(OWNER, 600.0, 10, 100.0),
    )
    .expect("purchase of 1000 with 600 paid");
    expect_payments(
        &connection,
        "purchaseId",
        &purchase.id,
        &[(60_000, "payment")],
    );
    consistent(&connection);

    purchase_write::update_payment(&connection, &purchase.id, &purchase_payment(CLERK, 400.0))
        .expect("record 400");
    assert_eq!(paid(&connection, "Purchase", &purchase.id), 1000.0);
    assert_eq!(
        remaining(
            &connection,
            "Purchase",
            "PurchaseItem",
            &purchase.id,
            "purchaseId"
        ),
        0.0
    );
    consistent(&connection);

    assert_eq!(
        code(purchase_write::update_payment(
            &connection,
            &purchase.id,
            &purchase_payment(CLERK, 0.5)
        )),
        ErrorCode::InvalidPaymentAmount
    );
    consistent(&connection);
}

#[test]
fn story_2_ac6_purchase_edit_saves_a_correction_and_refuses_a_total_below_paid() {
    let (_guard, connection) = database();
    let purchase = purchase_write::create(
        &connection,
        INVENTORY,
        &purchase_input(OWNER, 600.0, 10, 100.0),
    )
    .expect("purchase");

    purchase_write::update_with_items(
        &connection,
        INVENTORY,
        &purchase.id,
        &purchase_input(OWNER, 550.0, 10, 100.0),
    )
    .expect("edit paid to 550");
    expect_payments(
        &connection,
        "purchaseId",
        &purchase.id,
        &[(60_000, "payment"), (-5_000, "correction")],
    );
    consistent(&connection);

    let before = snapshot(&connection);
    assert_eq!(
        code(purchase_write::update_with_items(
            &connection,
            INVENTORY,
            &purchase.id,
            &purchase_input(OWNER, 550.0, 5, 100.0)
        )),
        ErrorCode::PaidExceedsTotal
    );
    assert!(
        snapshot(&connection) == before,
        "refused edit changed nothing"
    );
}

#[test]
fn story_2_purchase_invalid_amounts_are_refused_and_a_flagged_purchase_is_admin_only() {
    let (_guard, connection) = database();
    let purchase = purchase_write::create(
        &connection,
        INVENTORY,
        &purchase_input(OWNER, 600.0, 10, 100.0),
    )
    .expect("purchase");
    assert_eq!(
        code(purchase_write::update_payment(
            &connection,
            &purchase.id,
            &purchase_payment(OWNER, 33.333)
        )),
        ErrorCode::InvalidPaymentAmount
    );
    assert_eq!(
        code(purchase_write::update_payment(
            &connection,
            &purchase.id,
            &purchase_payment(OWNER, 401.0)
        )),
        ErrorCode::InvalidPaymentAmount
    );

    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, purchaseId, detail, detectedAt) VALUES ('issue-purchase', ?1, 'rounded', ?2, '600.004', ?3)",
            params![INVENTORY, purchase.id, NOW],
        )
        .expect("open rounded issue");
    assert_eq!(
        code(purchase_write::update_with_items(
            &connection,
            INVENTORY,
            &purchase.id,
            &purchase_input(CLERK, 650.0, 10, 100.0)
        )),
        ErrorCode::NotAdmin
    );
    purchase_write::update_with_items(
        &connection,
        INVENTORY,
        &purchase.id,
        &purchase_input(OWNER, 650.0, 10, 100.0),
    )
    .expect("the admin edits the flagged purchase");
    consistent(&connection);
}

#[test]
fn story_2_each_payment_is_a_new_row_and_the_sale_or_purchase_ids_are_the_only_links() {
    let (_guard, connection) = database();
    sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 100.0, 10, 100.0, None),
    )
    .expect("sale");
    let sale = sale_id(&connection);
    sale_write::update_payment(&connection, &sale, &sale_payment(OWNER, 50.0)).expect("payment");
    let count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM Payment WHERE saleId = ?1",
            [&sale],
            |row| row.get(0),
        )
        .expect("payment count");
    assert_eq!(count, 2, "a payment is never overwritten in place");
    let purchase_rows: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM Payment WHERE purchaseId IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .expect("purchase payments");
    assert_eq!(purchase_rows, 0);
}

#[test]
fn story_2_update_payment_on_a_flagged_sale_or_purchase_needs_an_admin_on_both() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(OWNER, 600.0, 10, 100.0, None),
    )
    .expect("sale");
    let purchase = purchase_write::create(
        &connection,
        INVENTORY,
        &purchase_input(OWNER, 600.0, 10, 100.0),
    )
    .expect("purchase");
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, saleId, detail, detectedAt) VALUES ('issue-sale', ?1, 'rounded', ?2, '600.004', ?3)",
            params![INVENTORY, sale.id, NOW],
        )
        .expect("sale issue");
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, purchaseId, detail, detectedAt) VALUES ('issue-purchase', ?1, 'rounded', ?2, '600.004', ?3)",
            params![INVENTORY, purchase.id, NOW],
        )
        .expect("purchase issue");
    let before = snapshot(&connection);

    assert_eq!(
        code(sale_write::update_payment(
            &connection,
            &sale.id,
            &sale_payment(CLERK, 10.0)
        )),
        ErrorCode::NotAdmin
    );
    assert_eq!(
        code(purchase_write::update_payment(
            &connection,
            &purchase.id,
            &purchase_payment(CLERK, 10.0)
        )),
        ErrorCode::NotAdmin
    );
    assert!(
        snapshot(&connection) == before,
        "refused payments saved nothing"
    );

    sale_write::update_payment(&connection, &sale.id, &sale_payment(OWNER, 10.0))
        .expect("an admin records a payment on the flagged sale");
    purchase_write::update_payment(&connection, &purchase.id, &purchase_payment(OWNER, 10.0))
        .expect("an admin records a payment on the flagged purchase");
    assert_eq!(paid(&connection, "Sale", &sale.id), 610.0);
    assert_eq!(paid(&connection, "Purchase", &purchase.id), 610.0);
    consistent(&connection);
}

#[test]
fn story_5_payment_history_is_newest_first_and_shows_corrections() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 600.0, 10, 100.0, None),
    )
    .expect("sale");
    sale_write::update_payment(&connection, &sale.id, &sale_payment(OWNER, 400.0))
        .expect("payment");
    sale_write::update_with_items(
        &connection,
        INVENTORY,
        &sale.id,
        &sale_input(OWNER, 950.0, 10, 100.0, None),
    )
    .expect("correction to 950");

    let records = inventory_management::ledger::payments::sale_payments(&connection, &sale.id)
        .expect("history");
    let summary: Vec<(f64, &str, &str)> = records
        .iter()
        .map(|record| {
            (
                record.amount,
                record.kind.as_str(),
                record.user_name.as_deref().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (-50.0, "correction", OWNER),
            (400.0, "payment", OWNER),
            (600.0, "payment", CLERK),
        ]
    );

    let purchase = purchase_write::create(
        &connection,
        INVENTORY,
        &purchase_input(OWNER, 600.0, 10, 100.0),
    )
    .expect("purchase");
    let purchase_records =
        inventory_management::ledger::payments::purchase_payments(&connection, &purchase.id)
            .expect("purchase history");
    assert_eq!(purchase_records.len(), 1);
    assert_eq!(purchase_records[0].amount, 600.0);
}

/// Spec 011 R7: a merge can hold a payment. Two devices correct the paid amount of one record, to 3
/// and then to 5: the second correction, of 4, is held. Both databases are returned after the merge.
fn corrected_twice(
    record: impl FnOnce(&Replica, &Shop) -> String,
    correct: impl Fn(&Replica, &Shop, &str, f64),
) -> (Replica, Replica, Shop, String) {
    let (a, b) = (Replica::new_install(), Replica::new_install());
    let shop = Shop::open(&a, "owner");
    let id = record(&a, &shop);
    b.pull(&a);
    std::thread::sleep(std::time::Duration::from_millis(3));
    correct(&a, &shop, &id, 3.0);
    std::thread::sleep(std::time::Duration::from_millis(3));
    correct(&b, &shop, &id, 5.0);
    converge(&[&a, &b]);
    (a, b, shop, id)
}

/// Ten units at [`PRICE`]: a total of 20.
fn shop_sale(shop: &Shop, paid: f64) -> SaleInput {
    SaleInput {
        customer_id: Some(shop.customer.clone()),
        products: vec![SaleLineInput {
            id: shop.product.clone(),
            quantity: 10,
            unit_price: PRICE,
        }],
        ..sale_input(&shop.user, paid, 10, PRICE, None)
    }
}

fn shop_purchase(shop: &Shop, paid: f64) -> PurchaseInput {
    let mut input = purchase_input(&shop.user, paid, 10, PRICE);
    input.provider_id = Some(shop.provider.clone());
    input.products[0].id = Some(shop.product.clone());
    input
}

#[test]
fn a_held_payment_is_left_out_of_the_history_and_of_the_paid_amount() {
    let (a, _b, shop, sale) = corrected_twice(
        |replica, shop| replica.sell(shop, 10),
        |replica, shop, sale, amount| {
            sale_write::update_with_items(replica, SHOP, sale, &shop_sale(shop, amount))
                .expect("correct the paid amount");
        },
    );
    assert_eq!(paid(&a, "Sale", &sale), 3.0);

    // Only 3 of 20 counts, so 17 can still be paid.
    sale_write::update_payment(&a, &sale, &sale_payment(&shop.user, 17.0))
        .expect("the held amount is still to pay");
    assert_eq!(paid(&a, "Sale", &sale), 20.0);
    let history: Vec<f64> = inventory_management::ledger::payments::sale_payments(&a, &sale)
        .expect("history")
        .iter()
        .map(|record| record.amount)
        .collect();
    assert_eq!(history, vec![17.0, 2.0, 1.0]);
}

/// An edit of the paid amount of a purchase corrects what counts, not the held payment.
#[test]
fn a_held_payment_is_left_out_when_a_purchase_edit_corrects_the_paid_amount() {
    let (a, _b, shop, purchase) = corrected_twice(
        |replica, shop| replica.buy(shop, 10),
        |replica, shop, purchase, amount| {
            purchase_write::update_with_items(
                replica,
                SHOP,
                purchase,
                &shop_purchase(shop, amount),
            )
            .expect("correct the paid amount");
        },
    );
    assert_eq!(paid(&a, "Purchase", &purchase), 3.0);

    purchase_write::update_with_items(&a, SHOP, &purchase, &shop_purchase(&shop, 10.0))
        .expect("edit the paid amount");

    assert_eq!(paid(&a, "Purchase", &purchase), 10.0);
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
fn story_5_before_upgrade_payments_keep_their_kind_and_the_history_reads_the_sale_index() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(CLERK, 600.0, 10, 100.0, None),
    )
    .expect("sale");
    // A row exactly as the upgrade backfill writes it: an older payment of 250.00, flagged.
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO Payment (id, saleId, purchaseId, amountCents, kind, createdAt, userId, userName)
             VALUES ('5eed0000-0000-4000-8000-000000000003', ?1, NULL, 25000, 'before_upgrade', '2025-12-31T00:00:00.000+00:00', ?2, 'Olga Owner')",
            params![sale.id, OWNER],
        ))
        .expect("an upgrade-style payment");
    consistent(&connection);

    let records = inventory_management::ledger::payments::sale_payments(&connection, &sale.id)
        .expect("history");
    let summary: Vec<(f64, &str, &str)> = records
        .iter()
        .map(|record| {
            (
                record.amount,
                record.kind.as_str(),
                record.user_name.as_deref().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (600.0, "payment", CLERK),
            (250.0, "before_upgrade", "Olga Owner")
        ]
    );

    let plan = query_plan(
        &connection,
        "SELECT id FROM Payment WHERE saleId = ?1 ORDER BY createdAt DESC, rowid DESC",
        &sale.id,
    );
    assert!(
        plan.contains("Payment_saleId_idx"),
        "the payment history must read through the sale index: {plan}"
    );
}

#[test]
fn story_2_a_flagged_sale_or_purchase_can_only_be_deleted_by_an_admin() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(OWNER, 600.0, 10, 100.0, None),
    )
    .expect("sale");
    let purchase = purchase_write::create(
        &connection,
        INVENTORY,
        &purchase_input(OWNER, 600.0, 10, 100.0),
    )
    .expect("purchase");
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, saleId, detail, detectedAt) VALUES ('issue-sale', ?1, 'rounded', ?2, '600.004', ?3)",
            params![INVENTORY, sale.id, NOW],
        )
        .expect("sale issue");
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, purchaseId, detail, detectedAt) VALUES ('issue-purchase', ?1, 'rounded', ?2, '600.004', ?3)",
            params![INVENTORY, purchase.id, NOW],
        )
        .expect("purchase issue");
    let before = snapshot(&connection);

    assert_eq!(
        code(sale_write::delete(&connection, &sale.id, CLERK)),
        ErrorCode::NotAdmin
    );
    assert_eq!(
        code(purchase_write::delete(&connection, &purchase.id, CLERK)),
        ErrorCode::NotAdmin
    );
    assert!(
        snapshot(&connection) == before,
        "refused deletes changed nothing"
    );

    sale_write::delete(&connection, &sale.id, OWNER).expect("an admin deletes the flagged sale");
    purchase_write::delete(&connection, &purchase.id, OWNER)
        .expect("an admin deletes the flagged purchase");
    consistent(&connection);
}

#[test]
fn story_2_an_admin_edit_that_brings_the_paid_amount_in_range_closes_its_issue() {
    let (_guard, connection) = database();
    let sale = sale_write::create(
        &connection,
        INVENTORY,
        &sale_input(OWNER, 600.0, 10, 100.0, None),
    )
    .expect("sale");
    let purchase = purchase_write::create(
        &connection,
        INVENTORY,
        &purchase_input(OWNER, 600.0, 10, 100.0),
    )
    .expect("purchase");
    for (id, column, record) in [
        ("issue-sale", "saleId", &sale.id),
        ("issue-purchase", "purchaseId", &purchase.id),
    ] {
        connection
            .execute(
                &format!("INSERT INTO DataIssue (id, inventoryId, kind, {column}, detail, detectedAt) VALUES (?1, ?2, 'paid_out_of_range', ?3, '1200', ?4)"),
                params![id, INVENTORY, record, NOW],
            )
            .expect("open issue");
    }

    sale_write::update_with_items(
        &connection,
        INVENTORY,
        &sale.id,
        &sale_input(OWNER, 650.0, 10, 100.0, None),
    )
    .expect("an admin edits the sale");
    purchase_write::update_with_items(
        &connection,
        INVENTORY,
        &purchase.id,
        &purchase_input(OWNER, 650.0, 10, 100.0),
    )
    .expect("an admin edits the purchase");

    let open: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM DataIssue WHERE kind = 'paid_out_of_range' AND resolvedAt IS NULL",
            [],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(open, 0, "both issues are closed by the edit");
    let closed_by: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM DataIssue WHERE kind = 'paid_out_of_range' AND resolvedBy = ?1",
            [OWNER],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(closed_by, 2, "the admin who fixed them is recorded");

    // The records are no longer flagged, so a clerk may change them again.
    sale_write::update_payment(&connection, &sale.id, &sale_payment(CLERK, 10.0))
        .expect("clerk pays on the fixed sale");
    purchase_write::update_payment(&connection, &purchase.id, &purchase_payment(CLERK, 10.0))
        .expect("clerk pays on the fixed purchase");
    consistent(&connection);
}

#[test]
fn story_2_a_purchase_cannot_be_created_with_more_paid_than_its_total() {
    let (_guard, connection) = database();
    let before = snapshot(&connection);

    assert_eq!(
        code(purchase_write::create(
            &connection,
            INVENTORY,
            &purchase_input(OWNER, 1500.0, 10, 100.0)
        )),
        ErrorCode::PaidExceedsTotal
    );
    assert_eq!(
        code(purchase_write::create(
            &connection,
            INVENTORY,
            &purchase_input(OWNER, -1.0, 10, 100.0)
        )),
        ErrorCode::PaidBelowZero
    );
    assert!(snapshot(&connection) == before, "nothing was saved");

    purchase_write::create(
        &connection,
        INVENTORY,
        &purchase_input(OWNER, 1000.0, 10, 100.0),
    )
    .expect("paid exactly the total");
    consistent(&connection);
}

/// `(cents, purpose, conflict entry, removed)` of a payment history, smallest amount first.
fn marks(records: &[PaymentRecord]) -> Vec<(i64, Option<PaymentPurpose>, Option<&str>, bool)> {
    let mut rows: Vec<_> = records
        .iter()
        .map(|record| {
            (
                (record.amount * 100.0).round() as i64,
                record.purpose,
                record.conflict_entry_id.as_deref(),
                record.removed,
            )
        })
        .collect();
    rows.sort_by_key(|row| row.0);
    rows
}

/// Spec 012 FR-043, FR-044 and FR-052: removed and returned money are named entries that link to the
/// history, and a removed payment is marked while its removal counts.
#[test]
fn payment_history_names_removed_and_returned_entries_of_a_resolution() {
    let replica = Replica::new_install();
    let shop = Shop::open_with_stock(&replica, "sam", 5);
    let sale = replica.sell(&shop, 2);
    let purchase = replica.buy(&shop, 1);
    let original = sale_payments(&replica, &sale).expect("history");
    assert_eq!(marks(&original), vec![(100, None, None, false)]);
    let actor = acting_user(&replica, &shop.user).expect("actor");
    let transaction = LoggedTransaction::begin(&replica, &actor).expect("transaction");

    remove_payment(&transaction, &actor, &original[0].id, "conflict-1").expect("remove");
    return_payment(
        &transaction,
        &actor,
        PaymentTarget::Purchase(&purchase),
        40,
        "conflict-2",
    )
    .expect("return");

    let records = sale_payments(&transaction, &sale).expect("history");
    assert_eq!(
        marks(&records),
        vec![
            (
                -100,
                Some(PaymentPurpose::Removed),
                Some("conflict-1"),
                false
            ),
            (100, None, None, true),
        ]
    );
    assert!(
        marks(&purchase_payments(&transaction, &purchase).expect("history")).contains(&(
            -40,
            Some(PaymentPurpose::Returned),
            Some("conflict-2"),
            false
        ))
    );

    // A removal that a merge holds does not count, and is not listed.
    transaction
        .execute(
            "INSERT INTO AppliedAmount (recordId, applied, held)
             SELECT id, amountCents, 1 FROM Payment WHERE purpose = 'removed'",
            [],
        )
        .expect("hold the removal");
    assert_eq!(
        marks(&sale_payments(&transaction, &sale).expect("history")),
        vec![(100, None, None, false)]
    );
}
