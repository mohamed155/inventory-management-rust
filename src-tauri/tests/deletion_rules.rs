#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010, story 3: a batch or product used on a sale or purchase cannot be deleted, an unused batch
//! deletes with its movements, and deleting an inventory removes only its own data (tasks T033, research
//! R4 and R5). Each step is followed by `assert_ledger_consistent`.

mod common;

use std::fs;
use std::path::PathBuf;

use inventory_management::error::{AppError, ErrorCode};
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::purchases::{write as purchase_write, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::{
    list as sale_list, write as sale_write, SaleInput, SaleLineInput,
};
use inventory_management::startup::migrate;
use rusqlite::{params, Connection};

const INVENTORY: &str = "inv-1";
const OTHER_INVENTORY: &str = "inv-2";
const PRODUCT: &str = "prod-1";
const OTHER_PRODUCT: &str = "prod-2";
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

/// A migrated database with foreign keys on and two inventories. The first one holds the sales,
/// purchases and customer; the second holds only a product, so that its data can be checked.
fn database() -> (TempDirGuard, Connection) {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("deletion-rules.db");
    let connection = Connection::open(&path).expect("new database");
    migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
    migrate::apply_pending(&connection).expect("apply migrations");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    common::seed_dashboard_inventory(&connection, INVENTORY, "Main").expect("inventory");
    common::seed_dashboard_inventory(&connection, OTHER_INVENTORY, "Second").expect("inventory");
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, 'Olga', 'Owner', ?1, 'fixture-only', 'admin', ?3, ?3), (?2, 'Carl', 'Clerk', ?2, 'fixture-only', 'user', ?3, ?3)",
            params![OWNER, CLERK, NOW],
        ))
        .expect("users");
    common::seed_dashboard_product(&connection, PRODUCT, "Rice", INVENTORY, 2.0).expect("product");
    common::seed_dashboard_product(&connection, OTHER_PRODUCT, "Beans", OTHER_INVENTORY, 3.0)
        .expect("other product");
    common::seed_dashboard_customer(&connection, CUSTOMER, INVENTORY, "Sara", "Hassan", None)
        .expect("customer");
    common::seed_dashboard_provider(&connection, PROVIDER, INVENTORY, "Nile Supplies", None)
        .expect("provider");
    (TempDirGuard(directory), connection)
}

/// A batch created through the product path, which writes its starting movement.
fn stock_batch(connection: &Connection, id: &str, product: &str, inventory: &str, quantity: i32) {
    products::create(
        connection,
        inventory,
        &ProductBatchInput {
            id: Some(id.to_owned()),
            product_id: Some(product.to_owned()),
            name: None,
            description: None,
            unit_price: None,
            is_expirable: None,
            quantity,
            production_date: None,
            expiration_date: None,
            user_id: OWNER.to_owned(),
            note: None,
        },
    )
    .expect("create batch");
}

fn sale_input(paid: f64, quantity: i32, unit_price: f64) -> SaleInput {
    SaleInput {
        user_id: CLERK.to_owned(),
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
            quantity,
            unit_price,
        }],
    }
}

fn purchase_input(paid: f64, quantity: i32, unit_price: f64) -> PurchaseInput {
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
            quantity,
            unit_price,
            production_date: None,
            expiration_date: None,
        }],
    }
}

fn consistent(connection: &Connection) {
    common::assert_ledger_consistent(connection).expect("ledger consistent");
}

fn code<T>(result: Result<T, AppError>) -> ErrorCode {
    result.err().expect("the delete should be refused").code
}

/// The error code the database gives for a raw delete of one row (its trigger's abort).
fn refused_by_database(connection: &Connection, sql: &str, id: &str) -> ErrorCode {
    let error = common::seed(connection, |connection| connection.execute(sql, [id]))
        .expect_err("the database should refuse the delete");
    AppError::from(error).code
}

fn count_where(connection: &Connection, sql: &str, value: &str) -> i64 {
    connection
        .query_row(sql, [value], |row| row.get(0))
        .expect("count")
}

fn count_all(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("count")
}

/// Everything a refused delete must leave untouched.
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

#[test]
fn story_3_ac1_a_batch_used_on_a_sale_is_refused_and_the_invoice_is_unchanged() {
    let (_guard, connection) = database();
    stock_batch(
        &connection,
        "ba7c0000-0000-4000-8000-000000000001",
        PRODUCT,
        INVENTORY,
        10,
    );
    let sale =
        sale_write::create(&connection, INVENTORY, &sale_input(0.0, 2, 100.0)).expect("sale");
    let items_before =
        serde_json::to_value(sale_list::get_sale_items(&connection, &sale.id).expect("items"))
            .expect("items json");
    let before = snapshot(&connection);

    assert_eq!(
        code(products::delete(
            &connection,
            "ba7c0000-0000-4000-8000-000000000001",
            OWNER
        )),
        ErrorCode::BatchInUse
    );
    assert_eq!(
        refused_by_database(
            &connection,
            "DELETE FROM ProductBatch WHERE id = ?1",
            "ba7c0000-0000-4000-8000-000000000001"
        ),
        ErrorCode::BatchInUse
    );

    assert!(
        snapshot(&connection) == before,
        "a refused delete changed nothing"
    );
    assert_eq!(
        serde_json::to_value(sale_list::get_sale_items(&connection, &sale.id).expect("items"))
            .expect("items json"),
        items_before,
        "the sale's items are byte-identical"
    );
    consistent(&connection);
}

#[test]
fn story_3_ac2_a_product_with_a_batch_used_on_a_purchase_is_refused_by_every_path() {
    let (_guard, connection) = database();
    let purchase = purchase_write::create(&connection, INVENTORY, &purchase_input(0.0, 3, 50.0))
        .expect("purchase");
    let purchase_batch: String = connection
        .query_row(
            "SELECT batchId FROM PurchaseItem WHERE purchaseId = ?1",
            [&purchase.id],
            |row| row.get(0),
        )
        .expect("the purchase's batch");
    let before = snapshot(&connection);

    assert_eq!(
        refused_by_database(&connection, "DELETE FROM Product WHERE id = ?1", PRODUCT),
        ErrorCode::ProductInUse
    );
    assert_eq!(
        refused_by_database(
            &connection,
            "DELETE FROM ProductBatch WHERE id = ?1",
            &purchase_batch
        ),
        ErrorCode::BatchInUse
    );
    assert_eq!(
        code(products::delete(&connection, &purchase_batch, OWNER)),
        ErrorCode::BatchInUse
    );

    assert!(
        snapshot(&connection) == before,
        "a refused delete changed nothing"
    );
    assert_eq!(
        count_all(&connection, "Product"),
        2,
        "the product is still there"
    );
    consistent(&connection);
}

#[test]
fn story_3_ac3_an_unused_batch_with_stock_deletes_together_with_its_movements() {
    let (_guard, connection) = database();
    stock_batch(
        &connection,
        "ba7c0000-0000-4000-8000-000000000009",
        PRODUCT,
        INVENTORY,
        5,
    );
    assert_eq!(
        count_where(
            &connection,
            "SELECT COUNT(*) FROM StockMovement WHERE batchId = ?1",
            "ba7c0000-0000-4000-8000-000000000009"
        ),
        1,
        "the starting stock is one movement"
    );

    products::delete(&connection, "ba7c0000-0000-4000-8000-000000000009", OWNER)
        .expect("an unused batch deletes");

    assert_eq!(
        count_where(
            &connection,
            "SELECT COUNT(*) FROM StockMovement WHERE batchId = ?1",
            "ba7c0000-0000-4000-8000-000000000009"
        ),
        0,
        "its movements leave with it"
    );
    assert_eq!(
        count_where(
            &connection,
            "SELECT COUNT(*) FROM ProductBatch WHERE id = ?1",
            "ba7c0000-0000-4000-8000-000000000009"
        ),
        0
    );
    consistent(&connection);
}

#[test]
fn story_3_ac4_deleting_an_inventory_removes_its_movements_payments_and_issues_only() {
    let (_guard, connection) = database();
    stock_batch(
        &connection,
        "ba7c0000-0000-4000-8000-000000000001",
        PRODUCT,
        INVENTORY,
        10,
    );
    stock_batch(
        &connection,
        "ba7c0000-0000-4000-8000-000000000002",
        OTHER_PRODUCT,
        OTHER_INVENTORY,
        7,
    );
    sale_write::create(&connection, INVENTORY, &sale_input(600.0, 10, 100.0))
        .expect("a sale with a payment");
    purchase_write::create(&connection, INVENTORY, &purchase_input(0.0, 3, 50.0))
        .expect("a purchase");
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, batchId, detectedAt) VALUES ('issue-a', ?1, 'mismatch', 'ba7c0000-0000-4000-8000-000000000001', ?2)",
            params![INVENTORY, NOW],
        )
        .expect("issue in the first inventory");
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, batchId, detectedAt) VALUES ('issue-b', ?1, 'mismatch', 'ba7c0000-0000-4000-8000-000000000002', ?2)",
            params![OTHER_INVENTORY, NOW],
        )
        .expect("issue in the second inventory");
    let other_movements_before = count_where(
        &connection,
        "SELECT COUNT(*) FROM StockMovement WHERE batchId = ?1",
        "ba7c0000-0000-4000-8000-000000000002",
    );
    assert!(count_all(&connection, "Payment") > 0);
    consistent(&connection);

    inventories::delete(&connection, INVENTORY, OWNER)
        .expect("an admin deletes the first inventory");

    assert_eq!(
        count_all(&connection, "Payment"),
        0,
        "its payments are removed"
    );
    assert_eq!(count_all(&connection, "Sale"), 0, "its sales are removed");
    assert_eq!(
        count_where(
            &connection,
            "SELECT COUNT(*) FROM StockMovement WHERE batchId = ?1",
            "ba7c0000-0000-4000-8000-000000000002"
        ),
        other_movements_before,
        "the second inventory keeps its movements"
    );
    assert_eq!(
        count_all(&connection, "StockMovement"),
        other_movements_before,
        "only the second inventory's movements remain"
    );
    assert_eq!(
        count_where(
            &connection,
            "SELECT COUNT(*) FROM DataIssue WHERE id = ?1",
            "issue-a"
        ),
        0,
        "the first inventory's issue is removed"
    );
    assert_eq!(
        count_where(
            &connection,
            "SELECT COUNT(*) FROM DataIssue WHERE id = ?1",
            "issue-b"
        ),
        1,
        "the second inventory's issue stays"
    );
    assert_eq!(
        count_where(
            &connection,
            "SELECT COUNT(*) FROM Inventory WHERE id = ?1",
            INVENTORY
        ),
        0,
        "the inventory is gone"
    );
    assert_eq!(
        count_where(
            &connection,
            "SELECT COUNT(*) FROM Inventory WHERE id = ?1",
            OTHER_INVENTORY
        ),
        1,
        "the other inventory stays"
    );
    consistent(&connection);
}
