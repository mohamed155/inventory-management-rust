#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010, story 4 (startup check, tasks T041, research R9): stored totals that disagree with their
//! movements or payments get one open `mismatch` issue each. The check is idempotent and changes no data.

mod common;

use std::fs;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

use common::sync::{converge, now_ms, Replica, Shop};

use inventory_management::ledger::check;
use inventory_management::ledger::issues::acknowledge_data_issue;
use inventory_management::ledger::movements::{record_movement, MovementLink};
use inventory_management::ledger::payments::{self, PaymentTarget};
use inventory_management::ledger::{MovementType, PaymentKind};
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::purchases::{write as purchase_write, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::{write as sale_write, SaleInput, SaleLineInput};
use inventory_management::startup::migrate;
use inventory_management::sync::replay::rebuild_all;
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
            id: Some("ba7c0000-0000-4000-8000-000000000001".to_owned()),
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
            "UPDATE ProductBatch SET quantity = 13 WHERE id = 'ba7c0000-0000-4000-8000-000000000001'",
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
        vec![(
            Some("ba7c0000-0000-4000-8000-000000000001".to_owned()),
            None,
            None
        )]
    );
    let quantity: i64 = connection
        .query_row(
            "SELECT quantity FROM ProductBatch WHERE id = 'ba7c0000-0000-4000-8000-000000000001'",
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
            "UPDATE ProductBatch SET quantity = 13 WHERE id = 'ba7c0000-0000-4000-8000-000000000001'",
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
            "UPDATE ProductBatch SET quantity = 14 WHERE id = 'ba7c0000-0000-4000-8000-000000000001'",
            [],
        )
    })
    .expect("change the stored copy again");
    check::run(&connection).expect("changed values");
    assert_eq!(open_mismatches(&connection), 1);
}

/// Spec 011 T046 (research R6, R7): what applies in part counts with its applied amount.
#[test]
fn partly_applied_movements_and_payments_are_no_mismatch() {
    let replicas: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open_with_stock(&replicas[0], "owner", 5);
    let [a, b] = &replicas;
    b.pull(a);
    sleep(Duration::from_millis(3));
    a.sell(&shop, 3);
    sleep(Duration::from_millis(3));
    let short = b.sell(&shop, 4);
    converge(&[a, b]);

    assert_eq!(check::run(a).expect("check"), 0, "a partly short sale");

    b.delete_sale(&shop, &short);
    assert_eq!(check::run(b).expect("check"), 0, "its return");

    // A held payment: stored, and counted as nothing.
    let sale = b.sell(&shop, 1);
    common::seed(b, |connection| {
        connection.execute(
            "INSERT INTO AppliedAmount (recordId, applied, held) VALUES ('5eed0000-0000-4000-8000-000000000005', 0, 1)",
            [],
        )?;
        connection.execute(
            "INSERT INTO Payment (id, saleId, amountCents, kind, createdAt) VALUES ('5eed0000-0000-4000-8000-000000000005', ?1, 100, 'payment', ?2)",
            params![sale, NOW],
        )
    })
    .expect("held payment");
    assert_eq!(check::run(b).expect("check"), 0, "a held payment");
}

// ---- what a received starting change needs attention for (spec 011 T048, research R7) ------------

/// Written with the pre-spec-010 schema: a batch at -2, a sale of 3 paid 10, a purchase paid below
/// zero and a sale paid with a part of a cent.
const OLD_DATA: &str = "
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('prov-nile', 'Nile Supplies', NULL, NULL, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('prod-rice', 'Rice', NULL, 1, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-neg', 'prod-rice', NULL, NULL, -2, '2026-01-02T03:04:05.000+00:00'),
    ('batch-ok', 'prod-rice', NULL, NULL, 20, '2026-01-02T03:04:05.000+00:00');
INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, date, payDueDate, createdAt, updatedAt, discount) VALUES
    ('pur-below', 'user-ada', 'prov-nile', 'default', -1, '2026-05-01T10:00:00.000+00:00', '2026-05-01T10:00:00.000+00:00', '2026-05-01T10:00:00.000+00:00', '2026-05-01T10:00:00.000+00:00', 0);
INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES
    ('pur-below-item', 'pur-below', 'prod-rice', 'batch-ok', 5, 1);
INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES
    ('sale-over', 'user-ada', 'cust-ali', 'default', 10, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00'),
    ('sale-part', 'user-ada', 'cust-ali', 'default', 33.333, '2026-03-02T10:00:00.000+00:00', '2026-03-02T10:00:00.000+00:00', 0, '2026-03-02T10:00:00.000+00:00', '2026-03-02T10:00:00.000+00:00');
INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES
    ('sale-over-item', 'sale-over', 'prod-rice', 'batch-ok', 3, 1),
    ('sale-part-item', 'sale-part', 'prod-rice', 'batch-ok', 1, 43.333);
";

/// Every issue as `(kind, record, detail, resolved)`.
fn issues(connection: &Connection) -> Vec<(String, String, Option<String>, bool)> {
    connection
        .prepare(
            "SELECT kind, COALESCE(batchId, saleId, purchaseId), detail, resolvedAt IS NOT NULL
             FROM DataIssue ORDER BY 1, 2",
        )
        .expect("prepare")
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

#[test]
fn received_starting_data_lists_what_the_upgrade_listed_and_keeps_acknowledgements() {
    let a = Replica::upgraded(OLD_DATA);
    let listed = issues(&a);
    assert_eq!(listed.len(), 4, "{listed:?}");
    let b = Replica::new_install();
    b.pull(&a);
    assert_eq!(issues(&b), listed);
    rebuild_all(&b).expect("rebuild");
    rebuild_all(&a).expect("rebuild");
    assert_eq!(issues(&a), listed, "the upgraded device has them already");
    assert_eq!(issues(&b), listed);

    let rounded: String = b
        .query_row(
            "SELECT id FROM DataIssue WHERE kind = 'rounded'",
            [],
            |row| row.get(0),
        )
        .expect("issue");
    acknowledge_data_issue(&b, &rounded, "user-ada").expect("acknowledge");
    let acknowledged = issues(&b);
    a.add_customer(&ada(), "Later", None);
    b.pull(&a);
    rebuild_all(&b).expect("rebuild");
    assert_eq!(issues(&b), acknowledged);
    assert!(
        issues(&a).iter().all(|issue| !issue.3),
        "acknowledgements stay local"
    );
}

/// Once in range, an amount that leaves it again is a payment conflict, not an item here (FR-046).
#[test]
fn a_record_brought_back_in_range_before_it_arrives_is_not_listed() {
    let a = Replica::upgraded(OLD_DATA);
    a.write_at(now_ms(), "user-ada", |transaction, actor| {
        payments::record_payment(
            transaction,
            actor,
            PaymentTarget::Purchase("pur-below"),
            200,
            PaymentKind::Payment,
        )
        .expect("payment");
    });
    let b = Replica::new_install();
    b.pull(&a);

    let listed = issues(&b);
    assert!(
        !listed.iter().any(|issue| issue.1 == "pur-below"),
        "{listed:?}"
    );
    assert_eq!(listed.len(), 3, "{listed:?}");
}

fn ada() -> Shop {
    Shop {
        user: "user-ada".to_owned(),
        customer: "cust-ali".to_owned(),
        provider: "prov-nile".to_owned(),
        product: "prod-rice".to_owned(),
        batch: "batch-ok".to_owned(),
    }
}

/// A fix that arrives after the item was listed closes it: the record is right, and these two kinds
/// cannot be acknowledged.
#[test]
fn a_fix_that_arrives_later_closes_the_item() {
    let a = Replica::upgraded(OLD_DATA);
    let b = Replica::new_install();
    b.pull(&a);
    let open = |replica: &Replica| {
        issues(replica)
            .into_iter()
            .filter(|issue| !issue.3)
            .map(|issue| (issue.0, issue.1))
            .collect::<Vec<_>>()
    };
    let before = open(&b);

    a.write_at(now_ms(), "user-ada", |transaction, actor| {
        payments::record_payment(
            transaction,
            actor,
            PaymentTarget::Purchase("pur-below"),
            200,
            PaymentKind::Payment,
        )
        .expect("payment");
        record_movement(
            transaction,
            actor,
            "batch-neg",
            2,
            MovementType::StockCorrection,
            None,
            MovementLink::None,
        )
        .expect("correction");
    });
    b.pull(&a);

    let fixed = ["pur-below", "batch-neg"];
    let expected: Vec<_> = before
        .into_iter()
        .filter(|issue| !fixed.contains(&issue.1.as_str()))
        .collect();
    assert_eq!(expected.len(), 2);
    assert_eq!(open(&b), expected);
    // The device that made the fix drops them too, once it replays.
    rebuild_all(&a).expect("rebuild");
    assert_eq!(open(&a), expected);
}

// ---- invariant 3: no batch below zero, except down to its negative baseline (spec 011, T095) --------

/// Sets a batch's stored quantity past every guard, as only damage could.
fn damage_quantity(connection: &Connection, batch: &str, quantity: i64) {
    common::seed(connection, |connection| {
        connection.execute("DROP TRIGGER product_batch_not_negative_update", [])?;
        connection.execute(
            "UPDATE ProductBatch SET quantity = ?1 WHERE id = ?2",
            params![quantity, batch],
        )
    })
    .expect("damage the stored quantity");
}

fn open_negative(connection: &Connection) -> Vec<String> {
    connection
        .prepare(
            "SELECT batchId FROM DataIssue WHERE kind = 'negative_stock' AND resolvedAt IS NULL",
        )
        .expect("prepare")
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

#[test]
fn a_batch_below_zero_without_a_negative_baseline_is_listed_once() {
    let (_guard, connection) = database();
    let batch = "ba7c0000-0000-4000-8000-000000000001";
    damage_quantity(&connection, batch, -3);

    assert_eq!(check::run(&connection).expect("first run"), 1);
    assert_eq!(check::run(&connection).expect("second run"), 1);

    assert_eq!(open_negative(&connection), [batch]);
}

#[test]
fn a_batch_upgraded_below_zero_is_only_wrong_once_it_is_below_that() {
    let replica = Replica::upgraded(OLD_DATA);
    assert_eq!(check::run(&replica).expect("check"), 0, "as upgraded");

    damage_quantity(&replica, "batch-neg", -5);
    // The stored copy now also differs from the movements, and is still one record.
    assert_eq!(check::run(&replica).expect("check"), 1);
    assert_eq!(open_negative(&replica), ["batch-neg"]);
}

/// Old rows of an inventory that does not exist, beside one good batch. The upgrade leaves them out,
/// so the negative batch has no baseline.
const MISSING_INVENTORY: &str = "
PRAGMA foreign_keys = OFF;
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('prod-good', 'Rice', NULL, 1, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00'),
    ('prod-lost', 'Lost', NULL, 1, 'gone', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-good', 'prod-good', NULL, NULL, 10, '2026-01-02T03:04:05.000+00:00'),
    ('batch-lost', 'prod-lost', NULL, NULL, -2, '2026-01-02T03:04:05.000+00:00');
INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES
    ('sale-lost', 'user-lost', 'cust-lost', 'gone', 1, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00');
INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES
    ('purchase-lost', 'user-lost', 'prov-lost', 'gone', 1, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00');
";

/// Spec 011 T102: an issue cannot name a missing inventory. Such a record is not listed, and the rest
/// of the check still is.
#[test]
fn records_of_a_missing_inventory_do_not_stop_the_check() {
    let replica = Replica::upgraded(MISSING_INVENTORY);
    let corrupt_good = "UPDATE ProductBatch SET quantity = 13 WHERE id = 'batch-good'";
    common::seed(&replica, |connection| connection.execute(corrupt_good, [])).expect("corrupt");

    assert_eq!(check::run(&replica).expect("a negative batch"), 1);

    for corrupt in [
        "UPDATE ProductBatch SET quantity = 7 WHERE id = 'batch-lost'",
        "UPDATE Sale SET paidAmount = 5 WHERE id = 'sale-lost'",
        "UPDATE Purchase SET paidAmount = 5 WHERE id = 'purchase-lost'",
    ] {
        common::seed(&replica, |connection| connection.execute(corrupt, [])).expect(corrupt);
        assert_eq!(check::run(&replica).expect(corrupt), 1, "{corrupt}");
    }
    assert_eq!(
        mismatch_targets(&replica),
        vec![(Some("batch-good".to_owned()), None, None)]
    );
    assert_eq!(count_rows(&replica, "DataIssue"), 1);
}
