#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 task T034: `rebuild_all` computes the data from the log. It changes nothing on a database
//! that is already right, repairs one that is not, and builds the same data from the log alone, on a
//! database that has nothing but a copy of that log.

mod common;

use std::ops::Deref;
use std::path::PathBuf;

use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::inventories::repo as inventories;
use inventory_management::ledger::movements::{record_movement, MovementLink};
use inventory_management::ledger::payments::{record_payment, PaymentTarget};
use inventory_management::ledger::{MovementType, PaymentKind};
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::providers::{repo as providers, ProviderInput};
use inventory_management::purchases::{
    write as purchase_write, PurchaseInput, PurchaseLineInput, PurchasePaymentInput,
};
use inventory_management::sales::{
    write as sale_write, SaleInput, SaleLineInput, SalePaymentInput,
};
use inventory_management::startup::migrate;
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::format::{compress, stored_bytes};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::sync::transaction::LoggedTransaction;
use rusqlite::types::Value;
use rusqlite::{params, Connection};
use serde_json::json;

const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

/// The tables whose content must follow from the log.
const DERIVED_TABLES: [&str; 15] = [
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
    "BatchBaseline",
    "PaidRemainder",
    "FieldHead",
];

// ---- helpers ------------------------------------------------------------------------------------

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A database in a folder of its own, removed with it.
struct Database {
    // Fields drop in this order, so the file is closed before its folder goes.
    connection: Connection,
    _directory: TempDir,
}

impl Deref for Database {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.connection
    }
}

fn open_database() -> Database {
    let directory = common::temp_dir().unwrap();
    let connection = Connection::open(directory.join("app.db")).unwrap();
    Database {
        connection,
        _directory: TempDir(directory),
    }
}

/// Every row of the derived tables, columns by name and rows by content, so that databases whose
/// columns or rows were made in another order compare equal.
fn content(connection: &Connection) -> Vec<String> {
    let mut lines = Vec::new();
    for table in DERIVED_TABLES {
        let mut columns = connection
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .unwrap()
            .query_map([table], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        columns.sort();
        let list = columns
            .iter()
            .map(|column| format!("\"{column}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let mut statement = connection
            .prepare(&format!("SELECT {list} FROM \"{table}\""))
            .unwrap();
        let mut rows = statement
            .query_map([], |row| {
                let values = (0..columns.len())
                    .map(|index| row.get::<_, Value>(index))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(format!("{table} {values:?}"))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        rows.sort();
        lines.extend(rows);
    }
    lines
}

/// Every row of every table in stored order, so that a rewrite of an unchanged row shows.
fn everything(connection: &Connection) -> String {
    common::dump(std::path::Path::new(connection.path().unwrap())).unwrap()
}

fn assert_rebuild_changes_nothing(connection: &Connection) {
    let before = everything(connection);
    rebuild_all(connection).expect("rebuild");
    assert_eq!(everything(connection), before);
}

fn empty_database() -> Database {
    let connection = open_database();
    migrate::ensure_bookkeeping(&connection).unwrap();
    migrate::apply_pending(&connection).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    connection
}

/// Copies the rows of `table` as they are.
fn copy_rows(source: &Connection, target: &Connection, table: &str) {
    let mut statement = source
        .prepare(&format!("SELECT * FROM \"{table}\""))
        .unwrap();
    let count = statement.column_count();
    let names = statement
        .column_names()
        .map(|name| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let marks = vec!["?"; count].join(", ");
    let insert = format!("INSERT INTO \"{table}\" ({names}) VALUES ({marks})");
    let mut rows = statement.query([]).unwrap();
    while let Some(row) = rows.next().unwrap() {
        let values = (0..count)
            .map(|index| row.get::<_, Value>(index).unwrap())
            .collect::<Vec<_>>();
        target
            .execute(&insert, rusqlite::params_from_iter(values))
            .unwrap();
    }
}

/// A database that has only the log of `source`, rebuilt from it.
fn rebuilt_from_log(source: &Connection) -> Database {
    let target = empty_database();
    copy_rows(source, &target, "Device");
    copy_rows(source, &target, "Change");
    rebuild_all(&target).expect("rebuild from the log");
    target
}

fn assert_log_reproduces(connection: &Connection) {
    let rebuilt = rebuilt_from_log(connection);
    assert_eq!(content(&rebuilt), content(connection));
    let violations: i64 = rebuilt
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(violations, 0);
    let mode: String = rebuilt
        .query_row("SELECT mode FROM SyncState", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "none");
    assert_rebuild_changes_nothing(&rebuilt);
}

fn scalar<T: rusqlite::types::FromSql>(connection: &Connection, sql: &str) -> T {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn batch_input(product: &str, id: &str, quantity: i32, user: &str) -> ProductBatchInput {
    ProductBatchInput {
        id: Some(id.to_owned()),
        product_id: Some(product.to_owned()),
        name: None,
        description: None,
        unit_price: None,
        is_expirable: None,
        quantity,
        production_date: None,
        expiration_date: None,
        user_id: user.to_owned(),
        note: None,
    }
}

fn sale_input(user: &str, customer: &str, product: &str, quantity: i32, paid: f64) -> SaleInput {
    SaleInput {
        user_id: user.to_owned(),
        paid_amount: paid,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        customer_id: Some(customer.to_owned()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: product.to_owned(),
            quantity,
            unit_price: 2.0,
        }],
    }
}

fn purchase_input(user: &str, provider: &str, quantity: i32, paid: f64) -> PurchaseInput {
    PurchaseInput {
        user_id: user.to_owned(),
        paid_amount: paid,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        provider_id: Some(provider.to_owned()),
        provider_name: None,
        provider_phone: None,
        provider_address: None,
        products: vec![PurchaseLineInput {
            id: Some("5eed0000-0000-4000-8000-000000000008".to_owned()),
            name: None,
            is_expirable: None,
            quantity,
            unit_price: 1.25,
            production_date: None,
            expiration_date: None,
        }],
    }
}

/// A new install used through every kind of write.
fn used_database() -> Database {
    let connection = empty_database();
    common::seed(&connection, |connection| {
        connection.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
             VALUES ('owner', 'Olga', 'Owner', 'olga', 'x', 'admin', ?1, ?1)",
            [DATE],
        )
    })
    .unwrap();
    inventories::update(&connection, "default", Some("Central"), None, "owner").unwrap();
    let spare = inventories::create(&connection, "Spare", None, "owner")
        .unwrap()
        .id;
    let customer_input = |name: &str, phone: Option<&str>| CustomerInput {
        firstname: name.to_owned(),
        lastname: "Hassan".to_owned(),
        phone: phone.map(str::to_owned),
        address: None,
    };
    let provider_input = |name: &str| ProviderInput {
        name: name.to_owned(),
        phone: Some("0111".to_owned()),
        address: None,
    };
    let customer = customers::create(
        &connection,
        "default",
        &customer_input("Sara", Some("0100")),
        "owner",
    )
    .unwrap()
    .id;
    let provider = providers::create(&connection, "default", &provider_input("Nile"), "owner")
        .unwrap()
        .id;
    common::seed_dashboard_product(
        &connection,
        "5eed0000-0000-4000-8000-000000000008",
        "Rice",
        "default",
        2.0,
    )
    .unwrap();
    products::create(
        &connection,
        "default",
        &batch_input(
            "5eed0000-0000-4000-8000-000000000008",
            "ba7c0000-0000-4000-8000-000000000001",
            10,
            "owner",
        ),
    )
    .unwrap();

    // A sale: edited, paid, and a second one deleted.
    let sale = sale_write::create(
        &connection,
        "default",
        &sale_input(
            "owner",
            &customer,
            "5eed0000-0000-4000-8000-000000000008",
            4,
            5.0,
        ),
    )
    .unwrap()
    .id;
    sale_write::update_with_items(
        &connection,
        "default",
        &sale,
        &sale_input(
            "owner",
            &customer,
            "5eed0000-0000-4000-8000-000000000008",
            3,
            4.0,
        ),
    )
    .unwrap();
    sale_write::update_payment(
        &connection,
        &sale,
        &SalePaymentInput {
            user_id: "owner".to_owned(),
            amount: 0.1,
            pay_due_date: DUE_DATE.to_owned(),
        },
    )
    .unwrap();
    let gone = sale_write::create(
        &connection,
        "default",
        &sale_input(
            "owner",
            &customer,
            "5eed0000-0000-4000-8000-000000000008",
            2,
            1.0,
        ),
    )
    .unwrap()
    .id;
    sale_write::delete(&connection, &gone, "owner").unwrap();

    // A purchase: edited and paid, and a second one deleted.
    let purchase = purchase_write::create(
        &connection,
        "default",
        &purchase_input("owner", &provider, 5, 2.0),
    )
    .unwrap()
    .id;
    purchase_write::update_with_items(
        &connection,
        "default",
        &purchase,
        &purchase_input("owner", &provider, 7, 3.0),
    )
    .unwrap();
    purchase_write::update_payment(
        &connection,
        &purchase,
        &PurchasePaymentInput {
            user_id: "owner".to_owned(),
            amount: 0.2,
            pay_due_date: DUE_DATE.to_owned(),
        },
    )
    .unwrap();
    let gone = purchase_write::create(
        &connection,
        "default",
        &purchase_input("owner", &provider, 1, 0.0),
    )
    .unwrap()
    .id;
    purchase_write::delete(&connection, &gone, "owner").unwrap();

    // A stock correction, a deleted batch and an inventory deleted with everything in it.
    products::update(
        &connection,
        "ba7c0000-0000-4000-8000-000000000001",
        &batch_input(
            "5eed0000-0000-4000-8000-000000000008",
            "ba7c0000-0000-4000-8000-000000000001",
            20,
            "owner",
        ),
    )
    .unwrap();
    products::create(
        &connection,
        "default",
        &batch_input(
            "5eed0000-0000-4000-8000-000000000008",
            "ba7c0000-0000-4000-8000-000000000002",
            1,
            "owner",
        ),
    )
    .unwrap();
    products::delete(&connection, "ba7c0000-0000-4000-8000-000000000002", "owner").unwrap();
    common::seed_dashboard_product(
        &connection,
        "5eed0000-0000-4000-8000-000000000009",
        "Salt",
        &spare,
        1.0,
    )
    .unwrap();
    let other = customers::create(&connection, &spare, &customer_input("Omar", None), "owner")
        .unwrap()
        .id;
    providers::create(&connection, &spare, &provider_input("Delta"), "owner").unwrap();
    products::create(
        &connection,
        &spare,
        &batch_input(
            "5eed0000-0000-4000-8000-000000000009",
            "ba7c0000-0000-4000-8000-000000000006",
            3,
            "owner",
        ),
    )
    .unwrap();
    sale_write::create(
        &connection,
        &spare,
        &sale_input(
            "owner",
            &other,
            "5eed0000-0000-4000-8000-000000000009",
            1,
            1.0,
        ),
    )
    .unwrap();
    inventories::delete(&connection, &spare, "owner").unwrap();
    connection
}

/// Runs `write` as one change of `user`.
fn logged(connection: &Connection, user: &str, write: impl FnOnce(&LoggedTransaction<'_>)) {
    let actor = acting_user(connection, user).unwrap();
    let transaction = LoggedTransaction::begin(connection, &actor).unwrap();
    write(&transaction);
    transaction.commit().unwrap();
}

// ---- upgraded database --------------------------------------------------------------------------

/// Written with the pre-spec-010 schema: a batch at -2, a sale with a sub-cent paid amount, and no
/// built-in inventory.
const OLD_DATA: &str = "
DELETE FROM Inventory WHERE id = 'default';
INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES
    ('inv-1', 'Main', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('5eed0000-0000-4000-8000-000000000008', 'Rice', NULL, 1.5, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('ba7c0000-0000-4000-8000-000000000004', '5eed0000-0000-4000-8000-000000000008', NULL, NULL, 2, '2026-01-02T03:04:05.000+00:00'),
    ('ba7c0000-0000-4000-8000-000000000005', '5eed0000-0000-4000-8000-000000000008', NULL, NULL, -2, '2026-01-02T03:04:05.000+00:00');
INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES
    ('sale-sub', 'user-ada', 'cust-ali', 'inv-1', 33.333, '2026-06-09T21:00:00.000+00:00', '2026-06-09T21:00:00.000+00:00', 0, '2026-06-09T21:00:00.000+00:00', '2026-06-09T21:00:00.000+00:00');
INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES
    ('sale-sub-item', 'sale-sub', '5eed0000-0000-4000-8000-000000000008', 'ba7c0000-0000-4000-8000-000000000004', 1, 43.333);
";

/// Written after spec 010: 1,200 corrections that add up to nothing, more than one change holds.
const MANY_MOVEMENTS: &str = "
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1200)
INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, note, saleId, purchaseId, reference, beforeUpgrade)
SELECT printf('many-%05d', i), 'ba7c0000-0000-4000-8000-000000000004', CASE WHEN i % 2 = 1 THEN 1 ELSE -1 END, 'stock_correction',
       '2026-07-01T00:00:00.000+00:00', 'user-ada', 'ada', NULL, NULL, NULL, NULL, 0 FROM n;
";

fn upgraded_database() -> Database {
    let connection = open_database();
    common::migrate_to_before_upgrade(&connection).unwrap();
    connection.execute_batch(OLD_DATA).unwrap();
    let spec_010 = migrate::MIGRATIONS
        .iter()
        .find(|(name, _)| *name == common::STOCK_PAYMENT_MIGRATION)
        .unwrap()
        .1;
    migrate::apply_migration(&connection, common::STOCK_PAYMENT_MIGRATION, spec_010).unwrap();
    connection.execute_batch(MANY_MOVEMENTS).unwrap();
    migrate::apply_pending(&connection).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    connection
}

// ---- tests --------------------------------------------------------------------------------------

#[test]
fn rebuilding_a_used_database_changes_nothing() {
    let connection = used_database();
    assert_rebuild_changes_nothing(&connection);
}

#[test]
fn the_log_alone_rebuilds_a_used_database() {
    let connection = used_database();
    assert_log_reproduces(&connection);
}

#[test]
fn rebuilding_repairs_data_that_differs_from_the_log() {
    let connection = used_database();
    let right = content(&connection);
    connection
        .execute_batch(
            "UPDATE SyncState SET mode = 'apply';
             UPDATE ProductBatch SET quantity = quantity + 5;
             UPDATE Sale SET paidAmount = 0, payDueDate = 'wrong';
             UPDATE Purchase SET paidAmount = 99;
             UPDATE Customer SET firstname = 'Wrong', phone = 'wrong';
             UPDATE Inventory SET name = 'Wrong' WHERE id = 'default';
             DELETE FROM SaleItem;
             DELETE FROM FieldHead;
             UPDATE SyncState SET mode = 'none';",
        )
        .unwrap();

    rebuild_all(&connection).expect("rebuild");

    assert_eq!(content(&connection), right);
}

#[test]
fn an_upgraded_database_is_rebuilt_from_its_starting_changes() {
    let connection = upgraded_database();
    assert_rebuild_changes_nothing(&connection);
    assert_log_reproduces(&connection);

    let rebuilt = rebuilt_from_log(&connection);
    // Its two parts of the baseline count the starting stock once.
    let many: i64 = scalar(
        &rebuilt,
        "SELECT quantity FROM ProductBatch WHERE id = 'ba7c0000-0000-4000-8000-000000000004'",
    );
    assert_eq!(many, 2);
    let negative: i64 = scalar(
        &rebuilt,
        "SELECT quantity FROM ProductBatch WHERE id = 'ba7c0000-0000-4000-8000-000000000005'",
    );
    assert_eq!(negative, -2);
    let paid: f64 = scalar(
        &rebuilt,
        "SELECT paidAmount FROM Sale WHERE id = 'sale-sub'",
    );
    assert_eq!(paid.to_bits(), 33.333f64.to_bits());
    let inventories: i64 = scalar(
        &rebuilt,
        "SELECT COUNT(*) FROM Inventory WHERE id = 'default'",
    );
    assert_eq!(inventories, 0);
}

#[test]
fn changes_made_after_the_upgrade_are_rebuilt_on_top_of_the_starting_ones() {
    let connection = upgraded_database();
    let sale = sale_write::create(
        &connection,
        "inv-1",
        &sale_input(
            "user-ada",
            "cust-ali",
            "5eed0000-0000-4000-8000-000000000008",
            2,
            3.0,
        ),
    )
    .unwrap()
    .id;
    sale_write::update_with_items(
        &connection,
        "inv-1",
        &sale,
        &sale_input(
            "user-ada",
            "cust-ali",
            "5eed0000-0000-4000-8000-000000000008",
            1,
            1.0,
        ),
    )
    .unwrap();
    sale_write::update_payment(
        &connection,
        "sale-sub",
        &SalePaymentInput {
            user_id: "user-ada".to_owned(),
            amount: 1.01,
            pay_due_date: DUE_DATE.to_owned(),
        },
    )
    .unwrap();
    // The batch below zero rises, so its stock is below zero but no longer the starting one.
    logged(&connection, "user-ada", |transaction| {
        let actor = acting_user(transaction, "user-ada").unwrap();
        record_movement(
            transaction,
            &actor,
            "ba7c0000-0000-4000-8000-000000000005",
            1,
            MovementType::StockCorrection,
            None,
            MovementLink::None,
        )
        .unwrap();
    });

    assert_rebuild_changes_nothing(&connection);
    assert_log_reproduces(&connection);
}

#[test]
fn the_paid_corrections_of_one_change_all_apply() {
    let connection = used_database();
    let sale: String = scalar(&connection, "SELECT id FROM Sale");
    let paid: f64 = scalar(&connection, "SELECT paidAmount FROM Sale");
    logged(&connection, "owner", |transaction| {
        let actor = acting_user(transaction, "owner").unwrap();
        for cents in [-100, -50] {
            record_payment(
                transaction,
                &actor,
                PaymentTarget::Sale(&sale),
                cents,
                PaymentKind::Correction,
            )
            .unwrap();
        }
    });

    assert_rebuild_changes_nothing(&connection);
    let rebuilt = rebuilt_from_log(&connection);
    let after: f64 = scalar(&rebuilt, "SELECT paidAmount FROM Sale");
    assert!((after - (paid - 1.5)).abs() < 1e-9);
}

#[test]
fn a_log_that_cannot_be_applied_leaves_the_database_unchanged() {
    let source = used_database();
    let target = empty_database();
    copy_rows(&source, &target, "Device");
    copy_rows(&source, &target, "Change");
    // Without the change that created the second inventory's contents, later ones name unknown records.
    let stored: Vec<(i64, Vec<u8>)> = target
        .prepare("SELECT id, payload FROM \"Change\" ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let (dropped, _) = stored
        .iter()
        .find(|(_, payload)| {
            String::from_utf8_lossy(&stored_bytes(payload).unwrap()).contains(r#""name":"Spare""#)
        })
        .unwrap();
    let dropped = *dropped;
    target
        .execute_batch("DROP TRIGGER change_no_delete;")
        .unwrap();
    target
        .execute("DELETE FROM \"Change\" WHERE id <= ?1", params![dropped])
        .unwrap();
    let before = everything(&target);

    rebuild_all(&target).expect_err("unknown records");

    assert_eq!(everything(&target), before);
}

/// The device ids sort A before B.
const DEVICE_A: &str = "00000000-0000-4000-8000-00000000000a";
const DEVICE_B: &str = "00000000-0000-4000-8000-00000000000b";

/// Stores a change of another device that sets one field of the built-in inventory.
fn store_set(
    connection: &Connection,
    device: &str,
    seq: i64,
    clock_ms: i64,
    status: &str,
    field: &str,
    value: &str,
) {
    let payload = json!({
        "v": 1, "app": "3.0.0", "device": device, "seq": seq, "clock": [clock_ms, 0], "at": DATE,
        "user": {"id": "owner", "name": "olga"}, "seen": {}, "unapplied": [], "touches": [],
        "start": false, "proof": null,
        "body": {"ops": [{"op": "set", "type": "Inventory", "id": "default",
                          "fields": {field: {"value": value, "replaces": "builtin"}}}]},
    });
    connection
        .execute(
            "INSERT OR IGNORE INTO Device (deviceId) VALUES (?1)",
            [device],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO \"Change\" (device, seq, clockMs, counter, formatVersion, appVersion, recordedAt, resolves, payload, status)
             SELECT localId, ?2, ?3, 0, 1, '3.0.0', ?4, 0, ?5, ?6 FROM Device WHERE deviceId = ?1",
            params![device, seq, clock_ms, DATE, compress(payload.to_string().as_bytes()).unwrap(), status],
        )
        .unwrap();
}

#[test]
fn ready_changes_apply_in_agreed_order_and_others_do_not() {
    let connection = empty_database();
    // Stored against the agreed order: the later write first, and B before A.
    store_set(&connection, DEVICE_B, 1, 2_000, "ready", "name", "later");
    store_set(&connection, DEVICE_A, 1, 1_000, "ready", "name", "earlier");
    // The same clock, so the device id decides.
    store_set(&connection, DEVICE_B, 2, 3_000, "ready", "currency", "USD");
    store_set(&connection, DEVICE_A, 2, 3_000, "ready", "currency", "SAR");
    store_set(
        &connection,
        DEVICE_B,
        3,
        9_000,
        "waiting",
        "name",
        "waiting",
    );
    store_set(
        &connection,
        DEVICE_A,
        3,
        9_000,
        "rejected",
        "name",
        "rejected",
    );

    rebuild_all(&connection).expect("rebuild");

    let inventory: (String, String) = connection
        .query_row(
            "SELECT name, currency FROM Inventory WHERE id = 'default'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    // Neither side of each pair had seen the other, so the earlier one applies (research R5).
    assert_eq!(inventory, ("earlier".to_owned(), "SAR".to_owned()));
    let heads = connection
        .prepare(
            "SELECT h.field, d.deviceId, h.seq FROM FieldHead h JOIN Device d ON d.localId = h.device
             ORDER BY h.field",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        heads,
        [
            ("currency".to_owned(), DEVICE_A.to_owned(), 2),
            ("name".to_owned(), DEVICE_A.to_owned(), 1),
        ]
    );
}
