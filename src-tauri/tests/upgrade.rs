#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010 story 4: the upgrade fills the new tables from existing data and changes no figure.

mod common;

use std::fs;
use std::path::Path;

use chrono::{TimeZone, Utc};
use rusqlite::{params, Connection};

/// A small pre-upgrade database covering every case of spec story 4 acceptance criteria 1 to 5, plus
/// a zero-quantity line. Written with the old schema only, so the upgrade is the first thing that
/// creates movements or payments for these rows.
const PRE_UPGRADE_SEED: &str = "
INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES
    ('inv-1', 'Main', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('prov-nile', 'Nile Supplies', NULL, NULL, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('prod-rice', 'Rice', NULL, 0, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00'),
    ('prod-sugar', 'Sugar', NULL, 0, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
-- Batch with no purchase line: three sales of 1 leave 2, so the opening balance is 2 + 3 = 5 (AC1).
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-open', 'prod-rice', NULL, NULL, 2, '2026-01-02T03:04:05.000+00:00');
-- Batch bought once and sold beyond stock: ends at -2 and must be kept and flagged (AC3).
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-neg', 'prod-sugar', NULL, NULL, -2, '2026-01-02T03:04:05.000+00:00');
INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, date, payDueDate, createdAt, updatedAt, discount) VALUES
    ('pur-sugar', 'user-ada', 'prov-nile', 'inv-1', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0),
    ('pur-negpaid', 'user-ada', 'prov-nile', 'inv-1', -5, '2026-03-02T10:00:00.000+00:00', '2026-03-02T10:00:00.000+00:00', '2026-03-02T10:00:00.000+00:00', '2026-03-02T10:00:00.000+00:00', 0);
INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES
    ('pur-sugar-item-1', 'pur-sugar', 'prod-sugar', 'batch-neg', 1, 2),
    ('pur-sugar-item-0', 'pur-sugar', 'prod-sugar', 'batch-neg', 0, 2);
-- AC5: 33.333 paid on a total of 43.333; AC2: its payment carries the sale date.
INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES
    ('sale-round-id', 'user-ada', 'cust-ali', 'inv-1', 33.333, '2026-06-09T21:00:00.000+00:00', '2026-06-09T21:00:00.000+00:00', 0, '2026-06-09T21:00:00.000+00:00', '2026-06-09T21:00:00.000+00:00'),
    -- Float noise from repeated addition: 0.1 + 0.2 is 0.30000000000000004 and must not be flagged as rounded.
    ('sale-noise-id', 'user-ada', 'cust-ali', 'inv-1', (0.1 + 0.2), '2026-06-10T20:30:00.000+00:00', '2026-06-10T20:30:00.000+00:00', 0, '2026-06-10T20:30:00.000+00:00', '2026-06-10T20:30:00.000+00:00'),
    -- AC4: more paid than the total is kept and listed.
    ('sale-over-id', 'user-ada', 'cust-ali', 'inv-1', 50, '2026-06-11T10:00:00.000+00:00', '2026-06-11T10:00:00.000+00:00', 0, '2026-06-11T10:00:00.000+00:00', '2026-06-11T10:00:00.000+00:00'),
    -- AC4: negative paid (no lines, so the total is 0) is kept and listed.
    ('sale-negpaid-id', 'user-ada', 'cust-ali', 'inv-1', -5, '2026-06-12T10:00:00.000+00:00', '2026-06-12T10:00:00.000+00:00', 0, '2026-06-12T10:00:00.000+00:00', '2026-06-12T10:00:00.000+00:00'),
    ('sale-neg-id', 'user-ada', 'cust-ali', 'inv-1', 0, '2026-06-13T10:00:00.000+00:00', '2026-06-13T10:00:00.000+00:00', 0, '2026-06-13T10:00:00.000+00:00', '2026-06-13T10:00:00.000+00:00');
INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES
    ('sale-round-item', 'sale-round-id', 'prod-rice', 'batch-open', 1, 43.333),
    ('sale-noise-item', 'sale-noise-id', 'prod-rice', 'batch-open', 1, 1),
    ('sale-over-item', 'sale-over-id', 'prod-rice', 'batch-open', 1, 40),
    ('sale-neg-item', 'sale-neg-id', 'prod-sugar', 'batch-neg', 3, 1);
";

fn committed_electron_fixtures() -> Vec<String> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let mut names = fs::read_dir(directory)
        .expect("fixtures directory is readable")
        .map(|entry| {
            entry
                .expect("fixture entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with("electron-") && name.ends_with(".db"))
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn assert_no_figure_changed(before: &common::UpgradeFigures, after: &common::UpgradeFigures) {
    let differences = common::upgrade_differences(before, after);
    assert!(
        differences.is_empty(),
        "the upgrade changed stored or displayed figures:\n{}",
        differences.join("\n")
    );
}

/// Each committed Electron fixture, copied and migrated as an existing user's database would be.
#[test]
fn committed_fixtures_keep_every_figure_through_the_upgrade() {
    let names = committed_electron_fixtures();
    assert!(!names.is_empty(), "the committed Electron fixtures exist");
    for name in names {
        let path = common::copy_fixture(&name).expect("copy fixture");
        let connection = Connection::open(&path).expect("fixture copy opens");
        common::migrate_to_before_upgrade(&connection)
            .unwrap_or_else(|error| panic!("{name}: before the upgrade: {error}"));
        let before = common::upgrade_figures(&connection)
            .unwrap_or_else(|error| panic!("{name}: figures before: {error}"));

        common::apply_stock_payment_upgrade(&connection)
            .unwrap_or_else(|error| panic!("{name}: upgrade: {error}"));
        let after = common::upgrade_figures(&connection)
            .unwrap_or_else(|error| panic!("{name}: figures after: {error}"));

        let differences = common::upgrade_differences(&before, &after);
        assert!(
            differences.is_empty(),
            "{name}: the upgrade changed figures:\n{}",
            differences.join("\n")
        );
        common::assert_ledger_consistent(&connection)
            .unwrap_or_else(|error| panic!("{name}: ledger after upgrade: {error}"));
        drop(connection);
        fs::remove_file(path).expect("remove fixture copy");
    }
}

fn is_version_4_uuid(id: &str) -> bool {
    let bytes = id.as_bytes();
    id.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
        && bytes[14] == b'4'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
        && id.chars().enumerate().all(|(index, character)| {
            matches!(index, 8 | 13 | 18 | 23)
                || (character.is_ascii_hexdigit() && !character.is_ascii_uppercase())
        })
}

#[test]
fn synthetic_upgrade_fills_the_ledger_and_keeps_every_figure() {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("pre-upgrade.db");
    let connection = Connection::open(&path).expect("open a new database");
    common::migrate_to_before_upgrade(&connection)
        .expect("bring the database to before the upgrade");
    connection
        .execute_batch(PRE_UPGRADE_SEED)
        .expect("seed the pre-upgrade rows");

    let before = common::upgrade_figures(&connection).expect("figures before the upgrade");
    common::apply_stock_payment_upgrade(&connection).expect("apply the upgrade");
    let after = common::upgrade_figures(&connection).expect("figures after the upgrade");
    assert_no_figure_changed(&before, &after);
    common::assert_ledger_consistent(&connection).expect("ledger invariants after the upgrade");

    // AC1: the opening stock of a batch with no purchase line is one opening balance, dated with
    // the batch, with no user. The batch then sits at 1 after the sales that were recorded.
    let opening: (
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
    ) = connection
        .query_row(
            "SELECT change, createdAt, userId, userName, reference, beforeUpgrade
             FROM StockMovement WHERE batchId = 'batch-open' AND type = 'opening_balance'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .expect("one opening balance for batch-open");
    assert_eq!(opening.0, 5, "AC1: opening balance of batch-open");
    assert_eq!(opening.1, "2026-01-02T03:04:05.000+00:00");
    assert_eq!(opening.2, None, "an opening balance has no user");
    assert_eq!(opening.3, None);
    assert_eq!(opening.4, None);
    assert_eq!(opening.5, 1, "opening balances are marked before-upgrade");

    // The purchase line is a receipt, dated with the purchase, the reference copied as the app
    // writes it. The zero-quantity line writes nothing.
    let receipt: (String, i64, String, String, Option<String>) = connection
        .query_row(
            "SELECT type, change, createdAt, reference, userName FROM StockMovement WHERE purchaseId = 'pur-sugar'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .expect("one receipt movement for the purchase");
    assert_eq!(
        receipt,
        (
            "purchase_received".to_owned(),
            1,
            "2026-03-01T10:00:00.000+00:00".to_owned(),
            "2026-03-01 · Nile Supplies · #pur-suga".to_owned(),
            Some("ada".to_owned())
        )
    );
    let zero_line_movements: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM StockMovement WHERE purchaseId = 'pur-sugar' AND change = 0",
            [],
            |row| row.get(0),
        )
        .expect("count zero-quantity movements");
    assert_eq!(zero_line_movements, 0);

    // A sale line is one sale movement, with the reference the app writes (date, full customer
    // name, first 8 characters of the id).
    let sale_movement: (String, i64, String, String, i64) = connection
        .query_row(
            "SELECT type, change, reference, userName, beforeUpgrade FROM StockMovement WHERE saleId = 'sale-round-id'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .expect("one sale movement");
    assert_eq!(
        sale_movement,
        (
            "sale".to_owned(),
            -1,
            "2026-06-09 · Ali Hassan · #sale-rou".to_owned(),
            "ada".to_owned(),
            1
        )
    );

    // Every movement and payment id is a version 4 UUID.
    let ids = connection
        .prepare("SELECT id FROM StockMovement UNION ALL SELECT id FROM Payment")
        .expect("prepare id query")
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query ids")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect ids");
    assert!(!ids.is_empty());
    for id in &ids {
        assert!(is_version_4_uuid(id), "{id} is a version 4 UUID");
    }

    // AC2 and AC4: payments recorded before the upgrade, with the sale date, in cents; paid stays.
    let payments = connection
        .prepare(
            "SELECT COALESCE(saleId, purchaseId), amountCents, kind, createdAt, userName
             FROM Payment ORDER BY COALESCE(saleId, purchaseId)",
        )
        .expect("prepare payments query")
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })
        .expect("query payments")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect payments");
    let owner = Some("ada".to_owned());
    let expected_payments = vec![
        (
            "pur-negpaid".to_owned(),
            -500,
            "before_upgrade".to_owned(),
            "2026-03-02T10:00:00.000+00:00".to_owned(),
            owner.clone(),
        ),
        (
            "sale-negpaid-id".to_owned(),
            -500,
            "before_upgrade".to_owned(),
            "2026-06-12T10:00:00.000+00:00".to_owned(),
            owner.clone(),
        ),
        (
            "sale-noise-id".to_owned(),
            30,
            "before_upgrade".to_owned(),
            "2026-06-10T20:30:00.000+00:00".to_owned(),
            owner.clone(),
        ),
        (
            "sale-over-id".to_owned(),
            5000,
            "before_upgrade".to_owned(),
            "2026-06-11T10:00:00.000+00:00".to_owned(),
            owner.clone(),
        ),
        (
            "sale-round-id".to_owned(),
            3333,
            "before_upgrade".to_owned(),
            "2026-06-09T21:00:00.000+00:00".to_owned(),
            owner.clone(),
        ),
    ];
    assert_eq!(payments, expected_payments);

    // AC3, AC4, AC5 and the rounding rule: the issues listed, and nothing else.
    let issues = connection
        .prepare(
            "SELECT kind, COALESCE(batchId, saleId, purchaseId), detail
             FROM DataIssue WHERE resolvedAt IS NULL ORDER BY kind, COALESCE(batchId, saleId, purchaseId)",
        )
        .expect("prepare issues query")
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })
        .expect("query issues")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect issues");
    let expected_issues = vec![
        ("negative_stock".to_owned(), "batch-neg".to_owned(), None),
        (
            "paid_out_of_range".to_owned(),
            "pur-negpaid".to_owned(),
            None,
        ),
        (
            "paid_out_of_range".to_owned(),
            "sale-negpaid-id".to_owned(),
            None,
        ),
        (
            "paid_out_of_range".to_owned(),
            "sale-over-id".to_owned(),
            None,
        ),
        (
            "rounded".to_owned(),
            "sale-round-id".to_owned(),
            Some("33.333".to_owned()),
        ),
    ];
    assert_eq!(issues, expected_issues);

    // Stock stayed negative and was kept, with no change from the upgrade.
    let negative_quantity: i64 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = 'batch-neg'",
            [],
            |row| row.get(0),
        )
        .expect("batch-neg quantity");
    assert_eq!(negative_quantity, -2);

    // AC5: after the upgrade a later payment of 10.00 gives 43.333, and the kept sub-cent remainder
    // stays in the stored paid amount.
    common::seed(&connection, |connection| {
        connection.execute(
            "INSERT INTO Payment (id, saleId, purchaseId, amountCents, kind, createdAt, userId, userName)
             VALUES ('payment-later', 'sale-round-id', NULL, 1000, 'payment', '2026-06-20T09:00:00.000+00:00', 'user-ada', 'ada')",
            [],
        )
    })
    .expect("record a later payment");
    let paid: f64 = connection
        .query_row(
            "SELECT paidAmount FROM Sale WHERE id = 'sale-round-id'",
            [],
            |row| row.get(0),
        )
        .expect("paid amount after the later payment");
    assert!(
        (paid - 43.333).abs() < 1e-9,
        "33.333 + 10.00 is 43.333, found {paid}"
    );
    common::assert_ledger_consistent(&connection)
        .expect("ledger invariants after the later payment");

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary directory");
}

/// The app reads text dates only, so an integer (milliseconds) date is not a state a user can reach
/// through the app. The backfill still must not fail on one, and must write the text form.
#[test]
fn upgrade_writes_integer_sale_dates_in_the_text_form() {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("integer-date.db");
    let connection = Connection::open(&path).expect("open a new database");
    common::migrate_to_before_upgrade(&connection).expect("before the upgrade");
    connection
        .execute_batch(
            "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('inv-1', 'Main', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
             INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
             INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
             INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES ('prod-rice', 'Rice', NULL, 0, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
             INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES ('batch-int', 'prod-rice', NULL, NULL, 0, '2026-01-02T03:04:05.000+00:00');             INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES ('sale-int-id', 'user-ada', 'cust-ali', 'inv-1', 0, 1781038800000, 1781038800000, 0, 1781038800000, 1781038800000);
             INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('sale-int-item', 'sale-int-id', 'prod-rice', 'batch-int', 1, 0);",
        )
        .expect("seed an integer-dated sale");
    common::apply_stock_payment_upgrade(&connection).expect("apply the upgrade");

    let expected = Utc
        .timestamp_millis_opt(1_781_038_800_000)
        .single()
        .expect("valid timestamp")
        .format("%Y-%m-%dT%H:%M:%S%.3f+00:00")
        .to_string();
    let created_at: String = connection
        .query_row(
            "SELECT createdAt FROM StockMovement WHERE saleId = 'sale-int-id'",
            [],
            |row| row.get(0),
        )
        .expect("one sale movement for the integer-dated sale");
    assert_eq!(created_at, expected);
    // The batch had 0 and the sale took 1, so the opening balance is 0 + 1 and the stored quantity
    // (0) still equals the sum of the movements.
    let opening: i64 = connection
        .query_row(
            "SELECT change FROM StockMovement WHERE batchId = 'batch-int' AND type = 'opening_balance'",
            [],
            |row| row.get(0),
        )
        .expect("opening balance for batch-int");
    assert_eq!(opening, 1);
    common::assert_ledger_consistent(&connection).expect("ledger invariants");

    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary directory");
}

#[test]
fn upgrade_is_refused_when_the_database_is_already_at_the_upgrade() {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("already-upgraded.db");
    let connection = Connection::open(&path).expect("open a new database");
    common::migrate_to_before_upgrade(&connection).expect("before the upgrade");
    common::apply_stock_payment_upgrade(&connection).expect("first upgrade");
    let second = common::apply_stock_payment_upgrade(&connection);
    assert!(second.is_err(), "nothing is pending after the upgrade");
    let count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM _applied_migrations WHERE name = ?1",
            params![common::STOCK_PAYMENT_MIGRATION],
            |row| row.get(0),
        )
        .expect("count the upgrade record");
    assert_eq!(count, 1, "the upgrade is recorded once");
    drop(connection);
    fs::remove_dir_all(directory).expect("remove temporary directory");
}
