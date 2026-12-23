#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeSet;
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

/// Every embedded migration before the spec 010 ledger migration, recorded as applied, with the seed
/// rows in place. This is the state a pre-spec-010 database is in just before the ledger migration runs.
/// The cut is by name, so later migrations do not move it.
fn database_before_ledger_migration() -> (TempDirGuard, Connection) {
    let (guard, path) = new_database_path();
    let connection = Connection::open(&path).expect("new database");
    migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
    let earlier = MIGRATIONS
        .iter()
        .take_while(|(name, _)| *name != common::STOCK_PAYMENT_MIGRATION);
    for (name, sql) in earlier {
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

/// [`movement`] as a logged change, for writes made while no capture mode is set.
fn seed_movement(
    connection: &Connection,
    id: &str,
    batch: &str,
    change: i64,
    kind: &str,
    sale: Option<&str>,
    purchase: Option<&str>,
) -> rusqlite::Result<usize> {
    common::seed(connection, |connection| {
        movement(connection, id, batch, change, kind, sale, purchase)
    })
}

/// [`payment`] as a logged change, for writes made while no capture mode is set.
fn seed_payment(
    connection: &Connection,
    id: &str,
    sale: Option<&str>,
    purchase: Option<&str>,
    cents: i64,
    kind: &str,
) -> rusqlite::Result<usize> {
    common::seed(connection, |connection| {
        payment(connection, id, sale, purchase, cents, kind)
    })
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
    seed_movement(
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

    seed_movement(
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
    common::seed(&connection, |connection| {
        connection.execute("UPDATE Sale SET paidAmount = 99.0 WHERE id = 'sale-1'", [])
    })
    .expect("stale paid amount");

    seed_payment(&connection, "p1", Some("sale-1"), None, 1050, "payment").expect("first payment");
    assert_close(paid(&connection, "Sale", "sale-1"), 10.5);

    seed_payment(&connection, "p2", Some("sale-1"), None, 250, "payment").expect("second payment");
    assert_close(paid(&connection, "Sale", "sale-1"), 13.0);
}

#[test]
fn payment_insert_keeps_sub_cent_remainder_from_before_upgrade() {
    let (_guard, connection) = migrated_database();
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Sale SET paidAmount = 33.333 WHERE id = 'sale-1'",
            [],
        )
    })
    .expect("pre-upgrade paid amount");
    // The starting change stores the remainder once (research R7); this test stands in for that step.
    connection
        .execute(
            "INSERT INTO PaidRemainder (recordId, amount) VALUES ('sale-1', 0.003)",
            [],
        )
        .expect("stored remainder");
    seed_payment(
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

    seed_payment(&connection, "p2", Some("sale-1"), None, 1000, "payment").expect("new payment");
    assert_close(paid(&connection, "Sale", "sale-1"), 43.333);
}

#[test]
fn purchase_payment_recomputes_paid_amount_from_cents() {
    let (_guard, connection) = migrated_database();
    common::seed(&connection, |connection| {
        connection.execute(
            "UPDATE Purchase SET paidAmount = 99.0 WHERE id = 'purchase-1'",
            [],
        )
    })
    .expect("stale paid amount");

    seed_payment(&connection, "p1", None, Some("purchase-1"), 4000, "payment").expect("payment");
    assert_close(paid(&connection, "Purchase", "purchase-1"), 40.0);
}

#[test]
fn movements_and_payments_cannot_be_updated_or_deleted_while_parent_exists() {
    let (_guard, connection) = migrated_database();
    seed_movement(
        &connection,
        "m1",
        "batch-1",
        5,
        "starting_quantity",
        None,
        None,
    )
    .expect("movement");
    seed_payment(&connection, "p1", Some("sale-1"), None, 1000, "payment").expect("payment");

    assert_refused(
        common::seed(&connection, |connection| {
            connection.execute("UPDATE StockMovement SET change = 6 WHERE id = 'm1'", [])
        }),
        "IMMUTABLE",
    );
    assert_refused(
        common::seed(&connection, |connection| {
            connection.execute("DELETE FROM StockMovement WHERE id = 'm1'", [])
        }),
        "IMMUTABLE",
    );
    assert_refused(
        common::seed(&connection, |connection| {
            connection.execute("UPDATE Payment SET amountCents = 1 WHERE id = 'p1'", [])
        }),
        "IMMUTABLE",
    );
    assert_refused(
        common::seed(&connection, |connection| {
            connection.execute("DELETE FROM Payment WHERE id = 'p1'", [])
        }),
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
        common::seed(&connection, |connection| {
            connection.execute(
            "INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES ('batch-neg', 'prod-1', -1, ?1)",
            [NOW],
        )
        }),
        "NEGATIVE_STOCK",
    );
}

#[test]
fn batch_cannot_be_lowered_below_zero() {
    let (_guard, connection) = migrated_database();
    assert_refused(
        seed_movement(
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
        common::seed(&connection, |connection| {
            connection.execute(
                "UPDATE ProductBatch SET quantity = -1 WHERE id = 'batch-1'",
                [],
            )
        }),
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

    seed_movement(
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
    seed_movement(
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
        seed_movement(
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
    seed_movement(
        &connection,
        "m1",
        "batch-1",
        5,
        "starting_quantity",
        None,
        None,
    )
    .expect("movement");

    common::seed(&connection, |connection| {
        connection.execute("DELETE FROM ProductBatch WHERE id = 'batch-1'", [])
    })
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
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('item-1', 'sale-1', 'prod-1', 'batch-1', 1, 2.0)",
            [],
        ))
        .expect("sale item");
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES ('pitem-1', 'purchase-1', 'prod-1', 'batch-2', 1, 2.0)",
            [],
        ))
        .expect("purchase item");

    assert_refused(
        common::seed(&connection, |connection| {
            connection.execute("DELETE FROM ProductBatch WHERE id = 'batch-1'", [])
        }),
        "BATCH_IN_USE",
    );
    assert_refused(
        common::seed(&connection, |connection| {
            connection.execute("DELETE FROM ProductBatch WHERE id = 'batch-2'", [])
        }),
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
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('item-1', 'sale-1', 'prod-1', 'batch-1', 1, 2.0)",
            [],
        ))
        .expect("sale item");

    assert_refused(
        common::seed(&connection, |connection| {
            connection.execute("DELETE FROM Product WHERE id = 'prod-1'", [])
        }),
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
    seed_movement(
        &connection,
        "m1",
        "batch-1",
        3,
        "starting_quantity",
        None,
        None,
    )
    .expect("stock");
    seed_movement(
        &connection,
        "m2",
        "batch-1",
        -1,
        "sale",
        Some("sale-1"),
        None,
    )
    .expect("sale movement");
    seed_payment(&connection, "p1", Some("sale-1"), None, 1000, "payment").expect("payment");

    common::seed(&connection, |connection| {
        connection.execute("DELETE FROM Sale WHERE id = 'sale-1'", [])
    })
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
    seed_movement(
        &connection,
        "m1",
        "batch-1",
        4,
        "purchase_received",
        None,
        Some("purchase-1"),
    )
    .expect("purchase movement");
    seed_payment(&connection, "p1", None, Some("purchase-1"), 500, "payment").expect("payment");

    common::seed(&connection, |connection| {
        connection.execute("DELETE FROM Purchase WHERE id = 'purchase-1'", [])
    })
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
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, beforeUpgrade) VALUES ('m-user', 'batch-1', 2, 'starting_quantity', ?1, 'user-2', 'second', 0)",
            [NOW],
        ))
        .expect("movement by second user");
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO Payment (id, saleId, amountCents, kind, createdAt, userId, userName) VALUES ('p-user', 'sale-1', 300, 'payment', ?1, 'user-2', 'second')",
            [NOW],
        ))
        .expect("payment by second user");

    common::seed(&connection, |connection| {
        connection.execute("DELETE FROM User WHERE id = 'user-2'", [])
    })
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
    seed_movement(
        &connection,
        "m1",
        "batch-1",
        5,
        "starting_quantity",
        None,
        None,
    )
    .expect("movement");
    seed_payment(&connection, "p1", Some("sale-1"), None, 1000, "payment").expect("payment");

    common::seed(&connection, |connection| {
        connection.execute("DELETE FROM ProductBatch WHERE id = 'batch-1'", [])
    })
    .expect("cascade from batch deletes its movement");
    common::seed(&connection, |connection| {
        connection.execute("DELETE FROM Sale WHERE id = 'sale-1'", [])
    })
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
        seed_movement(&connection, "m1", "batch-1", 0, "sale", None, None),
        "CHECK",
    );
    assert_refused(
        seed_movement(&connection, "m2", "batch-1", 1, "unknown_type", None, None),
        "CHECK",
    );
    assert_refused(
        seed_movement(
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
        seed_payment(&connection, "p1", None, None, 100, "payment"),
        "CHECK",
    );
    assert_refused(
        seed_payment(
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
        seed_payment(&connection, "p3", Some("sale-1"), None, 0, "correction"),
        "CHECK",
    );
    assert_refused(
        seed_payment(&connection, "p4", Some("sale-1"), None, -100, "payment"),
        "CHECK",
    );
    seed_payment(&connection, "p5", Some("sale-1"), None, -100, "correction")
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

/// Runs `body` as a logged transaction, the way the commit code will (research R1): the change id is
/// reserved in `SyncState.currentChange`, the mode is `local`, and the change row exists before the
/// commit. The real commit empties `PendingOp`; this helper does the same after `body` has read it.
fn logged_transaction(connection: &Connection, change_id: i64, body: impl FnOnce(&Connection)) {
    // The upgrade's starting changes hold the low ids and sequence numbers.
    let change_id = change_id + 1_000;
    connection
        .execute_batch("BEGIN")
        .expect("begin logged transaction");
    connection
        .execute(
            "INSERT OR IGNORE INTO Device (localId, deviceId) VALUES (1, 'device-1')",
            [],
        )
        .expect("device");
    connection
        .execute(
            "UPDATE SyncState SET mode = 'local', currentChange = ?1 WHERE id = 1",
            [change_id],
        )
        .expect("local mode");
    connection
        .execute(
            "INSERT INTO Change (id, device, seq, clockMs, counter, formatVersion, appVersion, recordedAt, resolves, payload, status) VALUES (?1, 1, ?1, ?1, 0, 1, 'test', ?2, 0, X'00', 'ready')",
            params![change_id, NOW],
        )
        .expect("change row");
    body(connection);
    connection
        .execute("DELETE FROM PendingOp", [])
        .expect("clear pending operations");
    connection
        .execute(
            "UPDATE SyncState SET mode = 'none', currentChange = NULL WHERE id = 1",
            [],
        )
        .expect("mode none");
    connection
        .execute_batch("COMMIT")
        .expect("commit logged transaction");
}

type PendingOp = (String, String, String, Option<String>);

/// The pending operations of the current transaction, in order: table, row id, operation, columns.
fn pending_ops(connection: &Connection) -> Vec<PendingOp> {
    let mut statement = connection
        .prepare("SELECT tableName, rowId, op, columns FROM PendingOp ORDER BY n")
        .expect("prepare pending operations");
    statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("read pending operations")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect pending operations")
}

fn pending(table: &str, row: &str, op: &str, columns: Option<&str>) -> PendingOp {
    (
        table.to_owned(),
        row.to_owned(),
        op.to_owned(),
        columns.map(str::to_owned),
    )
}

fn set_mode(connection: &Connection, mode: &str) {
    connection
        .execute("UPDATE SyncState SET mode = ?1 WHERE id = 1", [mode])
        .expect("set mode");
}

#[test]
fn capture_triggers_cover_twelve_tables_with_three_operations_each() {
    let (_guard, connection) = migrated_database();
    let mut statement = connection
        .prepare("SELECT tbl_name, name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'capture_%' ORDER BY name")
        .expect("prepare trigger list");
    let triggers = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .expect("read triggers")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect triggers");
    assert_eq!(triggers.len(), 36);
    let tables: BTreeSet<&str> = triggers.iter().map(|(table, _)| table.as_str()).collect();
    let expected: BTreeSet<&str> = [
        "User",
        "Inventory",
        "Customer",
        "Provider",
        "Product",
        "ProductBatch",
        "Purchase",
        "PurchaseItem",
        "Sale",
        "SaleItem",
        "StockMovement",
        "Payment",
    ]
    .into_iter()
    .collect();
    assert_eq!(tables, expected);
    for table in &expected {
        for operation in ["insert", "update", "delete"] {
            let name = format!("capture_{table}_{operation}");
            assert!(
                triggers.iter().any(|(t, n)| t == table && *n == name),
                "missing trigger {name}"
            );
        }
    }
}

#[test]
fn capture_refuses_in_mode_none_and_is_silent_in_mode_apply() {
    let (_guard, connection) = migrated_database();
    common::seed_dashboard_customer(&connection, "cust-2", "inv-1", "Grace", "Hopper", None)
        .expect("logged customer");
    for sql in [
        "INSERT INTO Customer (id, firstname, lastname, inventoryId, createdAt, updatedAt) SELECT 'cust-4', firstname, lastname, inventoryId, createdAt, updatedAt FROM Customer WHERE id = 'cust-2'",
        "UPDATE Customer SET lastname = 'Murray' WHERE id = 'cust-2'",
        "DELETE FROM Customer WHERE id = 'cust-2'",
    ] {
        let error = connection.execute(sql, []).expect_err("write in mode none");
        assert!(error.to_string().contains("UNLOGGED_WRITE"), "{sql}: {error}");
    }
    assert_eq!(count(&connection, "SELECT COUNT(*) FROM PendingOp"), 0);

    set_mode(&connection, "apply");
    common::seed_dashboard_customer(&connection, "cust-3", "inv-1", "Edsger", "Dijkstra", None)
        .expect("customer in mode apply");
    connection
        .execute(
            "UPDATE Customer SET lastname = 'Dijkstra' WHERE id = 'cust-3'",
            [],
        )
        .expect("update in mode apply");
    connection
        .execute("DELETE FROM Customer WHERE id = 'cust-3'", [])
        .expect("delete in mode apply");
    assert_eq!(count(&connection, "SELECT COUNT(*) FROM PendingOp"), 0);
    set_mode(&connection, "none");
}

#[test]
fn local_insert_and_update_record_only_really_changed_columns() {
    let (_guard, connection) = migrated_database();
    logged_transaction(&connection, 1, |connection| {
        common::seed_dashboard_customer(connection, "cust-2", "inv-1", "Grace", "Hopper", None)
            .expect("customer");
        assert_eq!(
            pending_ops(connection),
            vec![pending("Customer", "cust-2", "insert", None)]
        );
    });

    logged_transaction(&connection, 2, |connection| {
        // Same values, NULL to NULL included: nothing is recorded, not even an empty update.
        connection
            .execute(
                "UPDATE Customer SET firstname = 'Ada', lastname = 'Lovelace', address = NULL WHERE id = 'cust-1'",
                [],
            )
            .expect("unchanged update");
        assert!(pending_ops(connection).is_empty());

        // Only the columns whose value changed are listed, in table order.
        connection
            .execute(
                "UPDATE Customer SET lastname = 'Byron', address = 'Main St' WHERE id = 'cust-1'",
                [],
            )
            .expect("changed update");
        assert_eq!(
            pending_ops(connection),
            vec![pending(
                "Customer",
                "cust-1",
                "update",
                Some(r#"["lastname","address"]"#)
            )]
        );
    });
}

#[test]
fn movement_and_payment_inserts_do_not_log_quantity_or_paid_updates() {
    let (_guard, connection) = migrated_database();
    logged_transaction(&connection, 1, |connection| {
        movement(
            connection,
            "m-local",
            "batch-1",
            5,
            "stock_correction",
            None,
            None,
        )
        .expect("local movement");
        assert_eq!(quantity(connection, "batch-1"), 5);
        assert_eq!(
            pending_ops(connection),
            vec![pending("StockMovement", "m-local", "insert", None)]
        );

        payment(connection, "p-local", Some("sale-1"), None, 500, "payment")
            .expect("local payment");
        assert_close(paid(connection, "Sale", "sale-1"), 5.0);
        // The batch and the sale changed too, but only the two inserted rows are recorded.
        assert_eq!(
            pending_ops(connection),
            vec![
                pending("StockMovement", "m-local", "insert", None),
                pending("Payment", "p-local", "insert", None),
            ]
        );
    });
}

#[test]
fn updates_of_derived_columns_alone_log_nothing() {
    let (_guard, connection) = migrated_database();
    logged_transaction(&connection, 1, |connection| {
        connection
            .execute(
                "UPDATE ProductBatch SET quantity = 7 WHERE id = 'batch-1'",
                [],
            )
            .expect("batch quantity");
        connection
            .execute("UPDATE Sale SET paidAmount = 3 WHERE id = 'sale-1'", [])
            .expect("sale paid amount");
        connection
            .execute(
                "UPDATE Purchase SET paidAmount = 4 WHERE id = 'purchase-1'",
                [],
            )
            .expect("purchase paid amount");
        assert!(pending_ops(connection).is_empty());
    });
}

#[test]
fn cascaded_deletes_are_captured() {
    let (_guard, connection) = migrated_database();
    seed_payment(&connection, "p-old", Some("sale-1"), None, 500, "payment").expect("old payment");
    seed_movement(
        &connection,
        "m-old",
        "batch-2",
        3,
        "stock_correction",
        None,
        None,
    )
    .expect("old movement");
    logged_transaction(&connection, 1, |connection| {
        connection
            .execute("DELETE FROM Sale WHERE id = 'sale-1'", [])
            .expect("delete sale");
        connection
            .execute("DELETE FROM ProductBatch WHERE id = 'batch-2'", [])
            .expect("delete batch");
        let operations = pending_ops(connection);
        assert!(operations.contains(&pending("Sale", "sale-1", "delete", None)));
        assert!(operations.contains(&pending("Payment", "p-old", "delete", None)));
        assert!(operations.contains(&pending("ProductBatch", "batch-2", "delete", None)));
        assert!(operations.contains(&pending("StockMovement", "m-old", "delete", None)));
    });
}

#[test]
fn applied_amounts_replace_full_amounts_in_quantity_and_paid_amount() {
    let (_guard, connection) = migrated_database();
    seed_movement(
        &connection,
        "m-in",
        "batch-1",
        10,
        "stock_correction",
        None,
        None,
    )
    .expect("stock in");
    connection
        .execute(
            "INSERT INTO AppliedAmount (recordId, applied, held) VALUES ('m-short', -2, -2)",
            [],
        )
        .expect("applied amount of a short movement");
    seed_movement(
        &connection,
        "m-short",
        "batch-1",
        -4,
        "stock_correction",
        None,
        None,
    )
    .expect("short movement");
    assert_eq!(quantity(&connection, "batch-1"), 8);

    seed_payment(&connection, "p-full", Some("sale-1"), None, 1000, "payment").expect("payment");
    connection
        .execute(
            "INSERT INTO AppliedAmount (recordId, applied, held) VALUES ('p-part', 300, 300)",
            [],
        )
        .expect("applied amount of a partly applied payment");
    seed_payment(&connection, "p-part", Some("sale-1"), None, 600, "payment")
        .expect("partly applied payment");
    assert_close(paid(&connection, "Sale", "sale-1"), 13.0);
}

#[test]
fn apply_mode_is_silent_and_exempts_only_a_matching_negative_baseline() {
    let (_guard, connection) = migrated_database();
    set_mode(&connection, "apply");
    movement(
        &connection,
        "m-merged",
        "batch-1",
        5,
        "stock_correction",
        None,
        None,
    )
    .expect("merged movement");
    payment(
        &connection,
        "p-merged",
        Some("sale-1"),
        None,
        500,
        "payment",
    )
    .expect("merged payment");
    assert_eq!(quantity(&connection, "batch-1"), 0);
    assert_close(paid(&connection, "Sale", "sale-1"), 0.0);

    connection
        .execute(
            "INSERT INTO BatchBaseline (batchId, quantity) VALUES ('batch-neg', -2)",
            [],
        )
        .expect("negative baseline");
    common::seed_dashboard_batch(&connection, "batch-neg", "prod-1", None, -2)
        .expect("batch restored at its negative baseline");
    assert_refused(
        common::seed_dashboard_batch(&connection, "batch-bad", "prod-1", None, -3),
        "NEGATIVE_STOCK",
    );
    set_mode(&connection, "none");
    assert_refused(
        common::seed_dashboard_batch(&connection, "batch-none", "prod-1", None, -2),
        "NEGATIVE_STOCK",
    );
}

#[test]
fn upgrade_stores_each_sub_cent_remainder_once() {
    let (_guard, connection) = database_before_ledger_migration();
    connection
        .execute(
            "UPDATE Sale SET paidAmount = 33.333 WHERE id = 'sale-1'",
            [],
        )
        .expect("pre-upgrade paid amount");
    migrate::apply_pending(&connection).expect("apply ledger and change log migrations");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");

    assert_close(paid(&connection, "Sale", "sale-1"), 33.333);
    let remainder: f64 = connection
        .query_row(
            "SELECT amount FROM PaidRemainder WHERE recordId = 'sale-1'",
            [],
            |row| row.get(0),
        )
        .expect("remainder of the upgraded sale");
    assert_close(remainder, 0.003);
    assert_eq!(count(&connection, "SELECT COUNT(*) FROM PaidRemainder"), 1);

    seed_payment(&connection, "p-new", Some("sale-1"), None, 1000, "payment").expect("new payment");
    assert_close(paid(&connection, "Sale", "sale-1"), 43.333);
}
