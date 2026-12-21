#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::fs;
use std::path::PathBuf;

use inventory_management::startup::migrate::{self, MIGRATIONS};
use rusqlite::{params, Connection};

const NOW: &str = "2026-01-02T03:04:05.000+00:00";

/// Removes the temporary folder when the test ends (declared before the connection, so the
/// connection closes first).
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn new_database_path() -> (TempDirGuard, PathBuf) {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("ledger.db");
    (TempDirGuard(directory), path)
}

/// Seeds the rows that exist before spec 010: one inventory, two users-worth of ids, products,
/// batches, a customer, a provider, a sale and a purchase. Only pre-spec-010 tables are touched.
fn seed(connection: &Connection) {
    common::seed_dashboard_inventory(connection, "inv-1", "Main").expect("inventory");
    common::seed_dashboard_user(connection, "user-1").expect("user");
    common::seed_dashboard_product(connection, "prod-1", "Rice", "inv-1", 2.0).expect("product");
    common::seed_dashboard_batch(connection, "batch-1", "prod-1", None, 0).expect("batch 1");
    common::seed_dashboard_batch(connection, "batch-2", "prod-1", None, 0).expect("batch 2");
    common::seed_dashboard_customer(connection, "cust-1", "inv-1", "Ada", "Lovelace", None)
        .expect("customer");
    common::seed_dashboard_provider(connection, "prov-1", "inv-1", "Supplier", None)
        .expect("provider");
    connection
        .execute(
            "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES ('sale-1', 'user-1', 'cust-1', 'inv-1', 0, ?1, ?1, 0, ?1, ?1)",
            [NOW],
        )
        .expect("sale");
    connection
        .execute(
            "INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, date, payDueDate, createdAt, updatedAt, discount) VALUES ('purchase-1', 'user-1', 'prov-1', 'inv-1', 0, ?1, ?1, ?1, ?1, 0)",
            [NOW],
        )
        .expect("purchase");
}

/// Every embedded migration except the last, recorded as applied, with the seed rows in place.
/// This is the state a pre-spec-010 database is in just before the new migration runs.
fn database_before_ledger_migration() -> (TempDirGuard, Connection) {
    let (guard, path) = new_database_path();
    let connection = Connection::open(&path).expect("new database");
    migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
    for (name, sql) in &MIGRATIONS[..MIGRATIONS.len() - 1] {
        connection
            .pragma_update(None, "foreign_keys", "OFF")
            .expect("disable foreign keys");
        connection
            .execute_batch(sql)
            .expect("apply earlier migration");
        connection
            .execute("INSERT INTO _applied_migrations (name) VALUES (?1)", [name])
            .expect("record earlier migration");
    }
    seed(&connection);
    (guard, connection)
}

/// A fully migrated database with foreign keys on, as the app runs it.
fn migrated_database() -> (TempDirGuard, Connection) {
    let (guard, connection) = database_before_ledger_migration();
    migrate::apply_pending(&connection).expect("apply ledger migration");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    (guard, connection)
}

fn movement(
    connection: &Connection,
    id: &str,
    batch: &str,
    change: i64,
    kind: &str,
    sale: Option<&str>,
    purchase: Option<&str>,
) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, saleId, purchaseId, beforeUpgrade) VALUES (?1, ?2, ?3, ?4, ?5, 'user-1', 'admin', ?6, ?7, 0)",
        params![id, batch, change, kind, NOW, sale, purchase],
    )
}

fn payment(
    connection: &Connection,
    id: &str,
    sale: Option<&str>,
    purchase: Option<&str>,
    cents: i64,
    kind: &str,
) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO Payment (id, saleId, purchaseId, amountCents, kind, createdAt, userId, userName) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'user-1', 'admin')",
        params![id, sale, purchase, cents, kind, NOW],
    )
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

fn paid(connection: &Connection, table: &str, id: &str) -> f64 {
    connection
        .query_row(
            &format!("SELECT paidAmount FROM {table} WHERE id = ?1"),
            [id],
            |row| row.get(0),
        )
        .expect("paid amount")
}

fn count(connection: &Connection, sql: &str) -> i64 {
    connection
        .query_row(sql, [], |row| row.get(0))
        .expect("row count")
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "expected {expected}, got {actual}"
    );
}

fn assert_refused<T: std::fmt::Debug>(result: rusqlite::Result<T>, message: &str) {
    let error = result.expect_err("the database should refuse this write");
    assert!(
        error.to_string().contains(message),
        "expected a refusal mentioning {message}, got {error}"
    );
}

#[test]
fn movement_insert_adjusts_batch_quantity() {
    let (_guard, connection) = migrated_database();
    movement(
        &connection,
        "m1",
        "batch-1",
        5,
        "starting_quantity",
        None,
        None,
    )
    .expect("starting movement");
    assert_eq!(quantity(&connection, "batch-1"), 5);

    movement(
        &connection,
        "m2",
        "batch-1",
        -2,
        "sale",
        Some("sale-1"),
        None,
    )
    .expect("sale movement");
    assert_eq!(quantity(&connection, "batch-1"), 3);
}

#[test]
fn payment_insert_recomputes_paid_amount_from_cents() {
    let (_guard, connection) = migrated_database();
    // A stale stored value must be replaced by the sum, not incremented from it.
    connection
        .execute("UPDATE Sale SET paidAmount = 99.0 WHERE id = 'sale-1'", [])
        .expect("stale paid amount");

    payment(&connection, "p1", Some("sale-1"), None, 1050, "payment").expect("first payment");
    assert_close(paid(&connection, "Sale", "sale-1"), 10.5);

    payment(&connection, "p2", Some("sale-1"), None, 250, "payment").expect("second payment");
    assert_close(paid(&connection, "Sale", "sale-1"), 13.0);
}

#[test]
fn payment_insert_keeps_sub_cent_remainder_from_before_upgrade() {
    let (_guard, connection) = migrated_database();
    connection
        .execute(
            "UPDATE Sale SET paidAmount = 33.333 WHERE id = 'sale-1'",
            [],
        )
        .expect("pre-upgrade paid amount");
    payment(
        &connection,
        "p1",
        Some("sale-1"),
        None,
        3333,
        "before_upgrade",
    )
    .expect("before_upgrade payment");
    // 33.33 from the cents plus the 0.003 remainder that was stored before the upgrade.
    assert_close(paid(&connection, "Sale", "sale-1"), 33.333);

    payment(&connection, "p2", Some("sale-1"), None, 1000, "payment").expect("new payment");
    assert_close(paid(&connection, "Sale", "sale-1"), 43.333);
}

#[test]
fn purchase_payment_recomputes_paid_amount_from_cents() {
    let (_guard, connection) = migrated_database();
    connection
        .execute(
            "UPDATE Purchase SET paidAmount = 99.0 WHERE id = 'purchase-1'",
            [],
        )
        .expect("stale paid amount");

    payment(&connection, "p1", None, Some("purchase-1"), 4000, "payment").expect("payment");
    assert_close(paid(&connection, "Purchase", "purchase-1"), 40.0);
}

#[test]
fn movements_and_payments_cannot_be_updated_or_deleted_while_parent_exists() {
    let (_guard, connection) = migrated_database();
    movement(
        &connection,
        "m1",
        "batch-1",
        5,
        "starting_quantity",
        None,
        None,
    )
    .expect("movement");
    payment(&connection, "p1", Some("sale-1"), None, 1000, "payment").expect("payment");

    assert_refused(
        connection.execute("UPDATE StockMovement SET change = 6 WHERE id = 'm1'", []),
        "IMMUTABLE",
    );
    assert_refused(
        connection.execute("DELETE FROM StockMovement WHERE id = 'm1'", []),
        "IMMUTABLE",
    );
    assert_refused(
        connection.execute("UPDATE Payment SET amountCents = 1 WHERE id = 'p1'", []),
        "IMMUTABLE",
    );
    assert_refused(
        connection.execute("DELETE FROM Payment WHERE id = 'p1'", []),
        "IMMUTABLE",
    );

    // Refused writes change nothing.
    assert_eq!(quantity(&connection, "batch-1"), 5);
    assert_close(paid(&connection, "Sale", "sale-1"), 10.0);
}

#[test]
fn batch_cannot_be_inserted_below_zero() {
    let (_guard, connection) = migrated_database();
    assert_refused(
        connection.execute(
            "INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES ('batch-neg', 'prod-1', -1, ?1)",
            [NOW],
        ),
        "NEGATIVE_STOCK",
    );
}

#[test]
fn batch_cannot_be_lowered_below_zero() {
    let (_guard, connection) = migrated_database();
    assert_refused(
        movement(
            &connection,
            "m1",
            "batch-1",
            -1,
            "sale",
            Some("sale-1"),
            None,
        ),
        "NEGATIVE_STOCK",
    );
    assert_refused(
        connection.execute(
            "UPDATE ProductBatch SET quantity = -1 WHERE id = 'batch-1'",
            [],
        ),
        "NEGATIVE_STOCK",
    );
    assert_eq!(quantity(&connection, "batch-1"), 0);
}

#[test]
fn batch_below_zero_from_before_upgrade_may_rise_but_not_fall() {
    let (_guard, connection) = database_before_ledger_migration();
    connection
        .execute(
            "UPDATE ProductBatch SET quantity = -2 WHERE id = 'batch-1'",
            [],
        )
        .expect("pre-upgrade negative batch");
    migrate::apply_pending(&connection).expect("apply ledger migration");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");

    movement(
        &connection,
        "m1",
        "batch-1",
        1,
        "stock_correction",
        None,
        None,
    )
    .expect("rise to -1");
    assert_eq!(quantity(&connection, "batch-1"), -1);
    movement(
        &connection,
        "m2",
        "batch-1",
        5,
        "stock_correction",
        None,
        None,
    )
    .expect("rise to 4");
    assert_eq!(quantity(&connection, "batch-1"), 4);
    assert_refused(
        movement(
            &connection,
            "m3",
            "batch-1",
            -5,
            "stock_correction",
            None,
            None,
        ),
        "NEGATIVE_STOCK",
    );
    assert_eq!(quantity(&connection, "batch-1"), 4);
}

#[test]
fn deleting_unused_batch_removes_its_movements() {
    let (_guard, connection) = migrated_database();
    movement(
        &connection,
        "m1",
        "batch-1",
        5,
        "starting_quantity",
        None,
        None,
    )
    .expect("movement");

    connection
        .execute("DELETE FROM ProductBatch WHERE id = 'batch-1'", [])
        .expect("delete unused batch");
    assert_eq!(
        count(
            &connection,
            "SELECT count(*) FROM StockMovement WHERE batchId = 'batch-1'"
        ),
        0
    );
}

#[test]
fn deleting_batch_used_by_an_item_is_refused() {
    let (_guard, connection) = migrated_database();
    connection
        .execute(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('item-1', 'sale-1', 'prod-1', 'batch-1', 1, 2.0)",
            [],
        )
        .expect("sale item");
    connection
        .execute(
            "INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES ('pitem-1', 'purchase-1', 'prod-1', 'batch-2', 1, 2.0)",
            [],
        )
        .expect("purchase item");

    assert_refused(
        connection.execute("DELETE FROM ProductBatch WHERE id = 'batch-1'", []),
        "BATCH_IN_USE",
    );
    assert_refused(
        connection.execute("DELETE FROM ProductBatch WHERE id = 'batch-2'", []),
        "BATCH_IN_USE",
    );
    assert_eq!(
        count(
            &connection,
            "SELECT count(*) FROM ProductBatch WHERE id IN ('batch-1', 'batch-2')"
        ),
        2
    );
}

#[test]
fn deleting_product_used_by_an_item_is_refused() {
    let (_guard, connection) = migrated_database();
    connection
        .execute(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('item-1', 'sale-1', 'prod-1', 'batch-1', 1, 2.0)",
            [],
        )
        .expect("sale item");

    assert_refused(
        connection.execute("DELETE FROM Product WHERE id = 'prod-1'", []),
        "PRODUCT_IN_USE",
    );
    assert_eq!(
        count(
            &connection,
            "SELECT count(*) FROM Product WHERE id = 'prod-1'"
        ),
        1
    );
}

#[test]
fn deleting_sale_removes_its_payments_and_keeps_its_movements() {
    let (_guard, connection) = migrated_database();
    movement(
        &connection,
        "m1",
        "batch-1",
        3,
        "starting_quantity",
        None,
        None,
    )
    .expect("stock");
    movement(
        &connection,
        "m2",
        "batch-1",
        -1,
        "sale",
        Some("sale-1"),
        None,
    )
    .expect("sale movement");
    payment(&connection, "p1", Some("sale-1"), None, 1000, "payment").expect("payment");

    connection
        .execute("DELETE FROM Sale WHERE id = 'sale-1'", [])
        .expect("delete sale");
    assert_eq!(
        count(
            &connection,
            "SELECT count(*) FROM Payment WHERE saleId = 'sale-1'"
        ),
        0
    );
    let kept: Option<String> = connection
        .query_row(
            "SELECT saleId FROM StockMovement WHERE id = 'm2'",
            [],
            |row| row.get(0),
        )
        .expect("movement still present");
    assert_eq!(kept.as_deref(), Some("sale-1"));
    assert_eq!(quantity(&connection, "batch-1"), 2);
}

#[test]
fn deleting_purchase_removes_its_payments_and_keeps_its_movements() {
    let (_guard, connection) = migrated_database();
    movement(
        &connection,
        "m1",
        "batch-1",
        4,
        "purchase_received",
        None,
        Some("purchase-1"),
    )
    .expect("purchase movement");
    payment(&connection, "p1", None, Some("purchase-1"), 500, "payment").expect("payment");

    connection
        .execute("DELETE FROM Purchase WHERE id = 'purchase-1'", [])
        .expect("delete purchase");
    assert_eq!(
        count(
            &connection,
            "SELECT count(*) FROM Payment WHERE purchaseId = 'purchase-1'"
        ),
        0
    );
    let kept: Option<String> = connection
        .query_row(
            "SELECT purchaseId FROM StockMovement WHERE id = 'm1'",
            [],
            |row| row.get(0),
        )
        .expect("movement still present");
    assert_eq!(kept.as_deref(), Some("purchase-1"));
    assert_eq!(quantity(&connection, "batch-1"), 4);
}

#[test]
fn deleting_user_with_movements_or_payments_is_not_blocked() {
    let (_guard, connection) = migrated_database();
    common::seed_dashboard_user(&connection, "user-2").expect("second user");
    connection
        .execute(
            "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, beforeUpgrade) VALUES ('m-user', 'batch-1', 2, 'starting_quantity', ?1, 'user-2', 'second', 0)",
            [NOW],
        )
        .expect("movement by second user");
    connection
        .execute(
            "INSERT INTO Payment (id, saleId, amountCents, kind, createdAt, userId, userName) VALUES ('p-user', 'sale-1', 300, 'payment', ?1, 'user-2', 'second')",
            [NOW],
        )
        .expect("payment by second user");

    connection
        .execute("DELETE FROM User WHERE id = 'user-2'", [])
        .expect("delete user with history");
    let (user_id, user_name): (String, String) = connection
        .query_row(
            "SELECT userId, userName FROM StockMovement WHERE id = 'm-user'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("movement keeps the copied user");
    assert_eq!((user_id.as_str(), user_name.as_str()), ("user-2", "second"));
}

/// Research R5 open point: during an ON DELETE CASCADE, does the child's BEFORE DELETE trigger still
/// see the deleted parent? Two temporary probe triggers record what they see, and the permanent
/// guards must allow both cascades, which proves the parent is already gone.
#[test]
fn cascaded_child_trigger_does_not_see_deleted_parent() {
    let (_guard, connection) = migrated_database();
    connection
        .execute_batch(
            "CREATE TEMP TABLE probe (parent_visible INTEGER NOT NULL);
             CREATE TEMP TRIGGER probe_movement BEFORE DELETE ON StockMovement
             BEGIN
                 INSERT INTO probe SELECT (SELECT count(*) FROM ProductBatch WHERE id = OLD.batchId);
             END;
             CREATE TEMP TRIGGER probe_payment BEFORE DELETE ON Payment
             BEGIN
                 INSERT INTO probe SELECT (SELECT count(*) FROM Sale WHERE id = OLD.saleId)
                     + (SELECT count(*) FROM Purchase WHERE id = OLD.purchaseId);
             END;",
        )
        .expect("probe triggers");
    movement(
        &connection,
        "m1",
        "batch-1",
        5,
        "starting_quantity",
        None,
        None,
    )
    .expect("movement");
    payment(&connection, "p1", Some("sale-1"), None, 1000, "payment").expect("payment");

    connection
        .execute("DELETE FROM ProductBatch WHERE id = 'batch-1'", [])
        .expect("cascade from batch deletes its movement");
    connection
        .execute("DELETE FROM Sale WHERE id = 'sale-1'", [])
        .expect("cascade from sale deletes its payment");

    assert_eq!(count(&connection, "SELECT count(*) FROM probe"), 2);
    assert_eq!(
        count(
            &connection,
            "SELECT count(*) FROM probe WHERE parent_visible <> 0"
        ),
        0,
        "a cascaded child's BEFORE DELETE trigger saw its deleted parent"
    );
}

#[test]
fn check_constraints_reject_invalid_rows() {
    let (_guard, connection) = migrated_database();
    assert_refused(
        movement(&connection, "m1", "batch-1", 0, "sale", None, None),
        "CHECK",
    );
    assert_refused(
        movement(&connection, "m2", "batch-1", 1, "unknown_type", None, None),
        "CHECK",
    );
    assert_refused(
        movement(
            &connection,
            "m3",
            "batch-1",
            1,
            "sale",
            Some("sale-1"),
            Some("purchase-1"),
        ),
        "CHECK",
    );
    assert_refused(
        payment(&connection, "p1", None, None, 100, "payment"),
        "CHECK",
    );
    assert_refused(
        payment(
            &connection,
            "p2",
            Some("sale-1"),
            Some("purchase-1"),
            100,
            "payment",
        ),
        "CHECK",
    );
    assert_refused(
        payment(&connection, "p3", Some("sale-1"), None, 0, "correction"),
        "CHECK",
    );
    assert_refused(
        payment(&connection, "p4", Some("sale-1"), None, -100, "payment"),
        "CHECK",
    );
    payment(&connection, "p5", Some("sale-1"), None, -100, "correction")
        .expect("a negative correction is allowed");
}

#[test]
fn data_issue_allows_one_open_issue_per_record_and_kind() {
    let (_guard, connection) = migrated_database();
    let insert = |id: &str, batch: Option<&str>, sale: Option<&str>| {
        connection.execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, batchId, saleId, detectedAt) VALUES (?1, 'inv-1', 'negative_stock', ?2, ?3, ?4)",
            params![id, batch, sale, NOW],
        )
    };

    insert("i1", Some("batch-1"), None).expect("first open issue");
    assert_refused(insert("i2", Some("batch-1"), None), "UNIQUE");
    assert_refused(insert("i3", Some("batch-1"), Some("sale-1")), "CHECK");
    assert_refused(insert("i4", None, None), "CHECK");

    connection
        .execute(
            "UPDATE DataIssue SET resolvedAt = ?1 WHERE id = 'i1'",
            [NOW],
        )
        .expect("resolve first issue");
    insert("i5", Some("batch-1"), None).expect("a new issue after the old one is resolved");
}
