#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010, story 4 (startup check, tasks T041, research R9): stored totals that disagree with their
//! movements or payments get one open `mismatch` issue each. The check is idempotent and changes no data.

mod common;

use std::fs;
use std::path::PathBuf;

use inventory_management::ledger::check;
use inventory_management::ledger::issues::acknowledge_data_issue;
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

/// A migrated database with one admin, a product, a batch of 10, a customer and a provider.
fn database() -> (TempDirGuard, Connection) {
    let directory = common::temp_dir().expect("temporary directory");
    let connection = Connection::open(directory.join("startup-check.db")).expect("new database");
    migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
    migrate::apply_pending(&connection).expect("apply migrations");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    common::seed_dashboard_inventory(&connection, INVENTORY, "Main").expect("inventory");
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, 'Olga', 'Owner', ?1, 'fixture-only', 'admin', ?2, ?2)",
            params![OWNER, NOW],
        ))
        .expect("user");
    common::seed_dashboard_product(&connection, PRODUCT, "Rice", INVENTORY, 2.0).expect("product");
    common::seed_dashboard_customer(&connection, CUSTOMER, INVENTORY, "Sara", "Hassan", None)
        .expect("customer");
    common::seed_dashboard_provider(&connection, PROVIDER, INVENTORY, "Nile Supplies", None)
        .expect("provider");
    products::create(
        &connection,
        INVENTORY,
        &ProductBatchInput {
            id: Some("batch-a".to_owned()),
            product_id: Some(PRODUCT.to_owned()),
            name: None,
            description: None,
            unit_price: None,
            is_expirable: None,
            quantity: 10,
            production_date: None,
            expiration_date: None,
            user_id: OWNER.to_owned(),
            note: None,
        },
    )
    .expect("batch");
    (TempDirGuard(directory), connection)
}

fn open_mismatches(connection: &Connection) -> i64 {
    connection
        .query_row(
            "SELECT COUNT(*) FROM DataIssue WHERE kind = 'mismatch' AND resolvedAt IS NULL",
            [],
            |row| row.get(0),
        )
        .expect("count")
}

fn mismatch_targets(
    connection: &Connection,
) -> Vec<(Option<String>, Option<String>, Option<String>)> {
    connection
        .prepare("SELECT batchId, saleId, purchaseId FROM DataIssue WHERE kind = 'mismatch' AND resolvedAt IS NULL ORDER BY id")
        .expect("query")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("rows")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("values")
}

fn sale_input(paid: f64) -> SaleInput {
    SaleInput {
        user_id: OWNER.to_owned(),
        paid_amount: paid,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        customer_id: Some(CUSTOMER.to_owned()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: PRODUCT.to_owned(),
            quantity: 2,
            unit_price: 100.0,
        }],
    }
}

fn purchase_input(paid: f64) -> PurchaseInput {
    PurchaseInput {
        user_id: OWNER.to_owned(),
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
            quantity: 3,
            unit_price: 50.0,
            production_date: None,
            expiration_date: None,
        }],
    }
}

#[test]
fn a_consistent_database_has_no_mismatch_and_the_check_changes_nothing() {
    let (_guard, connection) = database();
    sale_write::create(&connection, INVENTORY, &sale_input(100.0)).expect("sale");
    let quantities_before = count_rows(&connection, "ProductBatch");
    let movements_before = count_rows(&connection, "StockMovement");

    let found = check::run(&connection).expect("check");

    assert_eq!(found, 0);
    assert_eq!(open_mismatches(&connection), 0);
    assert_eq!(count_rows(&connection, "ProductBatch"), quantities_before);
    assert_eq!(count_rows(&connection, "StockMovement"), movements_before);
}

#[test]
fn a_batch_whose_quantity_differs_from_its_movements_gets_one_open_issue_each_run() {
    let (_guard, connection) = database();
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE ProductBatch SET quantity = 13 WHERE id = 'batch-a'",
            [],
        )
    })
    .expect("corrupt the stored copy");
    let movements_before = count_rows(&connection, "StockMovement");

    assert_eq!(check::run(&connection).expect("first run"), 1);
    assert_eq!(check::run(&connection).expect("second run"), 1);

    assert_eq!(
        open_mismatches(&connection),
        1,
        "one open issue, not one per run"
    );
    assert_eq!(
        mismatch_targets(&connection),
        vec![(Some("batch-a".to_owned()), None, None)]
    );
    let quantity: i64 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = 'batch-a'",
            [],
            |row| row.get(0),
        )
        .expect("quantity");
    assert_eq!(quantity, 13, "the check changes no quantity");
    assert_eq!(count_rows(&connection, "StockMovement"), movements_before);
}

#[test]
fn a_sale_or_purchase_whose_paid_amount_differs_from_its_payments_gets_a_mismatch() {
    let (_guard, connection) = database();
    let sale = sale_write::create(&connection, INVENTORY, &sale_input(100.0)).expect("sale");
    let purchase =
        purchase_write::create(&connection, INVENTORY, &purchase_input(40.0)).expect("purchase");
    common::seed(&connection, |connection| {
        connection.execute("UPDATE Sale SET paidAmount = 150 WHERE id = ?1", [&sale.id])
    })
    .expect("corrupt the sale");
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Purchase SET paidAmount = 45 WHERE id = ?1",
            [&purchase.id],
        )
    })
    .expect("corrupt the purchase");

    assert_eq!(check::run(&connection).expect("check"), 2);

    let targets = mismatch_targets(&connection);
    assert!(
        targets.contains(&(None, Some(sale.id.clone()), None)),
        "{targets:?}"
    );
    assert!(
        targets.contains(&(None, None, Some(purchase.id.clone()))),
        "{targets:?}"
    );
    assert_eq!(open_mismatches(&connection), 2);

    // The detail holds numbers only ("stored|expected", amounts with two decimals), so the app can
    // word it in the user's language.
    let details: Vec<String> = connection
        .prepare("SELECT detail FROM DataIssue WHERE kind = 'mismatch' ORDER BY detail")
        .expect("prepare")
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("details");
    assert_eq!(details, vec!["150.00|100.00", "45.00|40.00"]);
}

fn count_rows(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("count")
}

#[test]
fn an_acknowledged_mismatch_is_not_raised_again_until_the_values_change() {
    let (_guard, connection) = database();
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE ProductBatch SET quantity = 13 WHERE id = 'batch-a'",
            [],
        )
    })
    .expect("corrupt the stored copy");
    check::run(&connection).expect("first run");
    let issue_id: String = connection
        .query_row(
            "SELECT id FROM DataIssue WHERE kind = 'mismatch' AND resolvedAt IS NULL",
            [],
            |row| row.get(0),
        )
        .expect("open mismatch");

    acknowledge_data_issue(&connection, &issue_id, OWNER).expect("acknowledged");
    assert_eq!(open_mismatches(&connection), 0);

    // The same disagreement at the next start stays acknowledged, and no resolved row piles up.
    assert_eq!(check::run(&connection).expect("next start"), 1);
    assert_eq!(open_mismatches(&connection), 0);
    assert_eq!(
        count_rows(&connection, "DataIssue"),
        1,
        "no new row for the same values"
    );

    // Different values are a new disagreement and open a new issue.
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE ProductBatch SET quantity = 14 WHERE id = 'batch-a'",
            [],
        )
    })
    .expect("change the stored copy again");
    check::run(&connection).expect("changed values");
    assert_eq!(open_mismatches(&connection), 1);
}
