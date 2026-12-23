#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010, SC-005 and research R12 (tasks T016 and T026): a stock change or payment that fails
//! part-way leaves every table unchanged. For each operation, a TEMP trigger raises on the N-th
//! insert into `StockMovement` (stock) or `Payment` (money) of that operation, for every N the
//! operation writes when nothing interrupts it. The whole database file (schema and rows) must be
//! byte-for-byte the same as before the attempt.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use inventory_management::error::{AppError, ErrorCode};
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::purchases::PurchasePaymentInput;
use inventory_management::purchases::{write as purchase_write, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::{
    write as sale_write, SaleInput, SaleLineInput, SalePaymentInput,
};
use inventory_management::startup::migrate;
use rusqlite::{params, Connection};

const INVENTORY: &str = "inv-1";
const PRODUCT: &str = "prod-1";
const BATCH: &str = "ba7c0000-0000-4000-8000-000000000001";
const CUSTOMER: &str = "cust-1";
const PROVIDER: &str = "prov-1";
const OWNER: &str = "owner";
const CLERK: &str = "clerk";
const NOW: &str = "2026-01-02T03:04:05.000+00:00";
const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";
const FORCED: &str = "forced rollback test";

/// Removes the temporary folder when the test ends.
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A new migrated database file with foreign keys on, the seeded parties and product, and one
/// batch of 10 units created by the owner (its starting movement is part of the base state).
fn fresh_database() -> (TempDirGuard, PathBuf, Connection) {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("interruption.db");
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
        &batch_input(Some(BATCH), 10, OWNER, None),
    )
    .expect("create the batch");
    (TempDirGuard(directory), path, connection)
}

fn batch_input(
    id: Option<&str>,
    quantity: i32,
    user: &str,
    note: Option<&str>,
) -> ProductBatchInput {
    ProductBatchInput {
        id: id.map(str::to_owned),
        product_id: Some(PRODUCT.to_owned()),
        name: None,
        description: None,
        unit_price: None,
        is_expirable: None,
        quantity,
        production_date: None,
        expiration_date: None,
        user_id: user.to_owned(),
        note: note.map(str::to_owned),
    }
}

fn sale_input(user: &str, quantity: i32) -> SaleInput {
    sale_with_paid(user, quantity, 0.0)
}

fn sale_with_paid(user: &str, quantity: i32, paid: f64) -> SaleInput {
    SaleInput {
        user_id: user.to_owned(),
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
            unit_price: 2.0,
        }],
    }
}

fn purchase_input(user: &str, quantity: i32) -> PurchaseInput {
    purchase_with_paid(user, quantity, 0.0)
}

fn purchase_with_paid(user: &str, quantity: i32, paid: f64) -> PurchaseInput {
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
            unit_price: 1.0,
            production_date: None,
            expiration_date: None,
        }],
    }
}

/// Counts the rows of one table. Only the fixed table names of this file are passed in.
fn row_count(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("row count")
}

/// Sets up the state an operation starts from and returns the id the operation acts on.
type Setup = fn(&Connection) -> String;
/// The operation under test, acting on the id that its setup returned.
type Operation = fn(&Connection, &str) -> Result<(), AppError>;

fn no_setup(_connection: &Connection) -> String {
    String::new()
}

fn sale_setup(connection: &Connection) -> String {
    sale_write::create(connection, INVENTORY, &sale_input(CLERK, 4))
        .expect("sell 4 for the edit or delete")
        .id
}

fn purchase_setup(connection: &Connection) -> String {
    purchase_write::create(connection, INVENTORY, &purchase_input(OWNER, 5))
        .expect("receive 5 for the edit or delete")
        .id
}

/// A sale of 4 units (total 8) with 2 paid, so that a payment can be added, corrected or refused.
fn sale_setup_with_payment(connection: &Connection) -> String {
    sale_write::create(connection, INVENTORY, &sale_with_paid(CLERK, 4, 2.0))
        .expect("sell 4 with 2 paid")
        .id
}

/// A purchase of 5 units (total 5) with 2 paid.
fn purchase_setup_with_payment(connection: &Connection) -> String {
    purchase_write::create(connection, INVENTORY, &purchase_with_paid(OWNER, 5, 2.0))
        .expect("receive 5 with 2 paid")
        .id
}

/// Runs `operation` once with no interruption to count its inserts into `table`, then once per insert
/// with a trigger that raises on exactly that insert. Every attempt must fail with the trigger's error
/// and leave the database file exactly as it was.
fn rolls_back_at_every_insert(table: &str, setup: Setup, operation: Operation) {
    let (_guard, _path, connection) = fresh_database();
    let id = setup(&connection);
    let before = row_count(&connection, table);
    operation(&connection, &id).expect("the operation succeeds when nothing interrupts it");
    let inserts = row_count(&connection, table) - before;
    assert!(
        inserts >= 1,
        "the operation must write at least one {table} row"
    );

    for insert_number in 1..=inserts {
        let (_guard, path, connection) = fresh_database();
        let id = setup(&connection);
        let base = row_count(&connection, table);
        let dump_before = common::dump(&path).expect("dump before the attempt");
        connection
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_insert BEFORE INSERT ON {table} \
                 WHEN (SELECT COUNT(*) FROM {table}) = {} \
                 BEGIN SELECT RAISE(ABORT, '{FORCED}'); END;",
                base + insert_number - 1
            ))
            .expect("install the failing trigger");

        let error = operation(&connection, &id)
            .err()
            .unwrap_or_else(|| panic!("insert {insert_number} of {inserts} must be refused"));
        assert_eq!(error.code, ErrorCode::Database, "insert {insert_number}");
        assert!(
            error
                .internal_detail()
                .is_some_and(|detail| detail.contains(FORCED)),
            "insert {insert_number} must fail from the trigger, not from another rule: {:?}",
            error.internal_detail()
        );
        drop(connection);
        assert_eq!(
            common::dump(&path).expect("dump after the attempt"),
            dump_before,
            "insert {insert_number} of {inserts} changed the database"
        );
    }
}

#[test]
fn creating_a_sale_rolls_back_at_every_movement() {
    rolls_back_at_every_insert("StockMovement", no_setup, |connection, _| {
        sale_write::create(connection, INVENTORY, &sale_input(CLERK, 4)).map(|_| ())
    });
}

#[test]
fn editing_a_sale_rolls_back_at_every_movement() {
    rolls_back_at_every_insert("StockMovement", sale_setup, |connection, id| {
        sale_write::update_with_items(connection, INVENTORY, id, &sale_input(OWNER, 1)).map(|_| ())
    });
}

#[test]
fn deleting_a_sale_rolls_back_at_every_movement() {
    rolls_back_at_every_insert("StockMovement", sale_setup, |connection, id| {
        sale_write::delete(connection, id, OWNER).map(|_| ())
    });
}

#[test]
fn creating_a_purchase_rolls_back_at_every_movement() {
    rolls_back_at_every_insert("StockMovement", no_setup, |connection, _| {
        purchase_write::create(connection, INVENTORY, &purchase_input(OWNER, 5)).map(|_| ())
    });
}

#[test]
fn editing_a_purchase_rolls_back_at_every_movement() {
    rolls_back_at_every_insert("StockMovement", purchase_setup, |connection, id| {
        purchase_write::update_with_items(connection, INVENTORY, id, &purchase_input(OWNER, 8))
            .map(|_| ())
    });
}

#[test]
fn deleting_a_purchase_rolls_back_at_every_movement() {
    rolls_back_at_every_insert("StockMovement", purchase_setup, |connection, id| {
        purchase_write::delete(connection, id, OWNER).map(|_| ())
    });
}

#[test]
fn a_batch_correction_rolls_back_at_every_movement() {
    rolls_back_at_every_insert("StockMovement", no_setup, |connection, _| {
        products::update(
            connection,
            BATCH,
            &batch_input(Some(BATCH), 12, CLERK, Some("recount")),
        )
        .map(|_| ())
    });
}

#[test]
fn creating_a_sale_with_a_payment_rolls_back_at_every_payment() {
    rolls_back_at_every_insert("Payment", no_setup, |connection, _| {
        sale_write::create(connection, INVENTORY, &sale_with_paid(CLERK, 4, 5.0)).map(|_| ())
    });
}

#[test]
fn editing_a_sale_payment_rolls_back_at_every_payment() {
    rolls_back_at_every_insert("Payment", sale_setup_with_payment, |connection, id| {
        sale_write::update_with_items(connection, INVENTORY, id, &sale_with_paid(OWNER, 4, 5.0))
            .map(|_| ())
    });
}

#[test]
fn update_payment_on_a_sale_rolls_back_at_every_payment() {
    rolls_back_at_every_insert("Payment", sale_setup_with_payment, |connection, id| {
        sale_write::update_payment(
            connection,
            id,
            &SalePaymentInput {
                user_id: CLERK.to_owned(),
                amount: 3.0,
                pay_due_date: DUE_DATE.to_owned(),
            },
        )
        .map(|_| ())
    });
}

#[test]
fn creating_a_purchase_with_a_payment_rolls_back_at_every_payment() {
    rolls_back_at_every_insert("Payment", no_setup, |connection, _| {
        purchase_write::create(connection, INVENTORY, &purchase_with_paid(OWNER, 5, 5.0))
            .map(|_| ())
    });
}

#[test]
fn editing_a_purchase_payment_rolls_back_at_every_payment() {
    rolls_back_at_every_insert("Payment", purchase_setup_with_payment, |connection, id| {
        purchase_write::update_with_items(
            connection,
            INVENTORY,
            id,
            &purchase_with_paid(OWNER, 5, 4.0),
        )
        .map(|_| ())
    });
}

#[test]
fn update_payment_on_a_purchase_rolls_back_at_every_payment() {
    rolls_back_at_every_insert("Payment", purchase_setup_with_payment, |connection, id| {
        purchase_write::update_payment(
            connection,
            id,
            &PurchasePaymentInput {
                user_id: OWNER.to_owned(),
                amount: 3.0,
                pay_due_date: DUE_DATE.to_owned(),
            },
        )
        .map(|_| ())
    });
}

// ---- Killed process (research R12, part 2) ----
//
// The test binary runs itself as a child. The child opens its transaction, writes part of the work,
// writes a ready file and blocks. The parent kills it (SIGKILL) and checks that the database file
// is exactly as it was before the attempt, or that the attempt was never started. These tests do
// nothing unless the child environment is set.

const CHILD_MODE: &str = "IM_INTERRUPTION_CHILD_MODE";
const CHILD_DATABASE: &str = "IM_INTERRUPTION_CHILD_DATABASE";
const CHILD_READY: &str = "IM_INTERRUPTION_CHILD_READY";
/// The child blocks at most this long; the parent kills it long before.
const CHILD_LIMIT: Duration = Duration::from_secs(120);

/// A child process that is killed when the guard is dropped, so a failing assertion never leaves one
/// blocked behind.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_child(mode: &str, path: &Path, ready: &Path) -> ChildGuard {
    let child = Command::new(std::env::current_exe().expect("the test binary's path"))
        .args(["killed_process_child", "--exact", "--test-threads=1"])
        .env(CHILD_MODE, mode)
        .env(CHILD_DATABASE, path)
        .env(CHILD_READY, ready)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the child process");
    ChildGuard(child)
}

/// Waits until the child has opened its transaction and written its part of the work.
fn wait_until_ready(child: &mut ChildGuard, ready: &Path) {
    let started = Instant::now();
    while !ready.exists() {
        if let Some(status) = child.0.try_wait().expect("poll the child") {
            panic!("the child exited before it was ready: {status}");
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the child never reported that it was ready"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// The part of the spec 010 migration before its second backfill step: the new tables and the first
/// purchase-line movements. A child runs this and blocks inside its transaction.
fn migration_prefix() -> &'static str {
    let (_, sql) = migrate::MIGRATIONS
        .iter()
        .find(|(name, _)| *name == common::STOCK_PAYMENT_MIGRATION)
        .expect("the upgrade is embedded");
    sql.split("-- 2. Sale lines")
        .next()
        .expect("the backfill has a second step")
}

/// Runs only in a child process started by the tests below. It writes its part and blocks.
#[test]
fn killed_process_child() {
    let Ok(mode) = std::env::var(CHILD_MODE) else {
        return;
    };
    let path = PathBuf::from(std::env::var_os(CHILD_DATABASE).expect("child database path"));
    let ready = PathBuf::from(std::env::var_os(CHILD_READY).expect("child ready path"));
    let connection = Connection::open(&path).expect("the child opens the database");
    match mode.as_str() {
        "sale" => {
            connection
                .pragma_update(None, "foreign_keys", "ON")
                .expect("foreign keys on");
            // The rows a sale of 4 writes, the first two of them before the stock movement.
            common::seed::<()>(&connection, |connection| {
                connection.execute_batch(&format!(
                    "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt)
                         VALUES ('sale-killed', '{OWNER}', '{CUSTOMER}', '{INVENTORY}', 0, '{DATE}', '{DUE_DATE}', 0, '{NOW}', '{NOW}');
                     INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice)
                         VALUES ('sale-killed-item', 'sale-killed', '{PRODUCT}', '{BATCH}', 4, 2.0);
                     INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, note, saleId, purchaseId, reference, beforeUpgrade)
                         VALUES ('movement-killed', '{BATCH}', -4, 'sale', '{DATE}', '{OWNER}', 'Olga Owner', NULL, 'sale-killed', NULL, NULL, 0);"
                ))?;
                report_and_block(&ready);
            })
            .expect("the child writes part of the sale");
        }
        "migration" => {
            connection
                .pragma_update(None, "foreign_keys", "OFF")
                .expect("foreign keys off, as the migration runner sets them");
            connection
                .execute_batch("BEGIN IMMEDIATE")
                .expect("the child opens the upgrade transaction");
            connection
                .execute_batch(migration_prefix())
                .expect("the child runs the first part of the upgrade");
        }
        other => panic!("unknown child mode {other}"),
    }
    report_and_block(&ready);
}

/// Tells the parent the child's writes are in place, then holds its transaction open until killed.
fn report_and_block(ready: &Path) -> ! {
    fs::write(ready, b"ready").expect("report readiness");
    thread::sleep(CHILD_LIMIT);
    panic!("the parent did not kill this child");
}

#[test]
fn a_killed_process_in_the_middle_of_a_sale_leaves_the_database_as_it_was() {
    let (guard, path, connection) = fresh_database();
    drop(connection);
    let before = common::dump(&path).expect("dump before the attempt");
    let ready = guard.0.join("ready");
    let mut child = spawn_child("sale", &path, &ready);
    wait_until_ready(&mut child, &ready);
    drop(child); // kill and reap the child, as a crash would

    // Opening the file rolls back the killed transaction (its journal is left behind).
    let connection = Connection::open(&path).expect("reopen after the kill");
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity check");
    assert_eq!(integrity, "ok");
    common::assert_ledger_consistent(&connection).expect("ledger invariants after the kill");
    let batch_quantity: i64 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = ?1",
            [BATCH],
            |row| row.get(0),
        )
        .expect("batch quantity");
    assert_eq!(batch_quantity, 10, "the killed sale took no stock");
    drop(connection);
    assert_eq!(
        common::dump(&path).expect("dump after the kill"),
        before,
        "the killed sale changed the database"
    );

    // The same sale now goes through: nothing was left locked or half-written.
    let connection = Connection::open(&path).expect("reopen for the retry");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys on");
    sale_write::create(&connection, INVENTORY, &sale_input(OWNER, 4)).expect("the retry succeeds");
    common::assert_ledger_consistent(&connection).expect("ledger invariants after the retry");
}

#[test]
fn a_killed_process_in_the_middle_of_the_upgrade_leaves_the_database_as_it_was() {
    let directory = common::temp_dir().expect("temporary directory");
    let _guard = TempDirGuard(directory.clone());
    let path = directory.join("killed-upgrade.db");
    {
        let connection = Connection::open(&path).expect("new database");
        common::migrate_to_before_upgrade(&connection).expect("before the upgrade");
        connection
            .execute_batch(&format!(
                "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('{INVENTORY}', 'Main', '{NOW}', '{NOW}');
                 INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES ('{OWNER}', 'Olga', 'Owner', '{OWNER}', 'fixture-only', 'admin', '{NOW}', '{NOW}');
                 INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) VALUES ('{PROVIDER}', 'Nile Supplies', NULL, NULL, '{INVENTORY}', '{NOW}', '{NOW}');
                 INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES ('{PRODUCT}', 'Rice', NULL, 0, '{INVENTORY}', '{NOW}', '{NOW}');
                 INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES ('{BATCH}', '{PRODUCT}', NULL, NULL, 3, '{NOW}');
                 INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, date, payDueDate, createdAt, updatedAt, discount) VALUES ('purchase-killed', '{OWNER}', '{PROVIDER}', '{INVENTORY}', 0, '{DATE}', '{DUE_DATE}', '{NOW}', '{NOW}', 0);
                 INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES ('purchase-killed-item', 'purchase-killed', '{PRODUCT}', '{BATCH}', 3, 1.0);"
            ))
            .expect("seed a pre-upgrade purchase");
    }
    let before = common::dump(&path).expect("dump before the upgrade");

    let ready = directory.join("ready");
    let mut child = spawn_child("migration", &path, &ready);
    wait_until_ready(&mut child, &ready);
    drop(child);

    let connection = Connection::open(&path).expect("reopen after the kill");
    assert!(
        migrate::pending(&connection)
            .expect("pending migrations")
            .contains(&common::STOCK_PAYMENT_MIGRATION),
        "the upgrade is still pending after the kill"
    );
    let stock_table: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'StockMovement'",
            [],
            |row| row.get(0),
        )
        .expect("look for the new table");
    assert_eq!(stock_table, 0, "the killed upgrade created no table");
    drop(connection);
    assert_eq!(
        common::dump(&path).expect("dump after the kill"),
        before,
        "the killed upgrade changed the database"
    );

    // The upgrade then runs to completion and the ledger is consistent.
    let connection = Connection::open(&path).expect("reopen for the upgrade");
    common::apply_stock_payment_upgrade(&connection).expect("the upgrade runs");
    common::assert_ledger_consistent(&connection).expect("ledger invariants after the upgrade");
}
