#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T043: story 3, stock is never negative (research R5 to R7).
//!
//! "First" and "later" mean the agreed order. Writes made by the app's functions use the system clock,
//! so [`tick`] separates two writes whose order matters. Local saves are checked before anything
//! rebuilds the database, so a wrong local save is not repaired before it is seen.

mod common;

use std::collections::BTreeSet;
use std::thread::sleep;
use std::time::Duration;

use common::sync::{
    assert_converged, assert_invariants, converge, now_ms, Replica, Shop, INVENTORY, PRICE,
};
use inventory_management::error::{AppError, ErrorCode};
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::purchases::write as purchase_write;
use inventory_management::sales::{write as sale_write, SaleInput, SaleLineInput};
use serde_json::json;

const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

/// The next write, on any database, gets a later clock than the last one.
fn tick() {
    sleep(Duration::from_millis(3));
}

/// Databases that share a shop with `stock` units.
fn shared<const N: usize>(stock: i32) -> ([Replica; N], Shop) {
    let replicas: [Replica; N] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open_with_stock(&replicas[0], "owner", stock);
    for other in &replicas[1..] {
        other.pull(&replicas[0]);
    }
    tick();
    (replicas, shop)
}

fn sale_input(shop: &Shop, quantity: i32) -> SaleInput {
    SaleInput {
        user_id: shop.user.clone(),
        paid_amount: 1.0,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        customer_id: Some(shop.customer.clone()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: shop.product.clone(),
            quantity,
            unit_price: PRICE,
        }],
    }
}

fn try_sell(replica: &Replica, shop: &Shop, quantity: i32) -> Result<(), AppError> {
    sale_write::create(replica, INVENTORY, &sale_input(shop, quantity)).map(|_| ())
}

fn edit_sale(replica: &Replica, shop: &Shop, sale: &str, quantity: i32) {
    sale_write::update_with_items(replica, INVENTORY, sale, &sale_input(shop, quantity)).unwrap();
}

fn delete_purchase(replica: &Replica, shop: &Shop, purchase: &str) {
    purchase_write::delete(replica, purchase, &shop.user).unwrap();
}

/// A stock count: sets the batch to `quantity`, as the product form does.
fn correct(replica: &Replica, shop: &Shop, quantity: i32) {
    products::update(
        replica,
        &shop.batch,
        &ProductBatchInput {
            id: Some(shop.batch.clone()),
            product_id: Some(shop.product.clone()),
            name: None,
            description: None,
            unit_price: Some(replica.value("Product", &shop.product, "unitPrice")),
            is_expirable: Some(false),
            quantity,
            production_date: None,
            expiration_date: None,
            user_id: shop.user.clone(),
            note: None,
        },
    )
    .unwrap();
}

fn quantity(replica: &Replica, shop: &Shop) -> i64 {
    replica.value("ProductBatch", &shop.batch, "quantity")
}

/// The id, state and units of every shortage.
fn shortages(replica: &Replica) -> Vec<(String, String, i64)> {
    replica
        .prepare("SELECT id, state, units FROM Conflict WHERE type = 'shortage' ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// The records a conflict links.
fn linked(replica: &Replica, conflict: &str) -> BTreeSet<String> {
    replica
        .prepare("SELECT recordId FROM ConflictPart WHERE conflictId = ?1")
        .unwrap()
        .query_map([conflict], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Exactly one open shortage of `units`, linking at least `records`. Returns its id.
fn assert_shortage(replica: &Replica, units: i64, records: &[&str]) -> String {
    let found = shortages(replica);
    assert_eq!(found.len(), 1, "expected one shortage: {found:?}");
    let (id, state, short) = found[0].clone();
    assert_eq!((state.as_str(), short), ("open", units));
    let linked = linked(replica, &id);
    for record in records {
        assert!(
            linked.contains(*record),
            "{record} is not linked: {linked:?}"
        );
    }
    id
}

fn assert_no_shortage(replica: &Replica) {
    assert_eq!(shortages(replica), Vec::new());
}

/// How many units of the batch the movements of a sale took, after what is not applied.
fn taken_by(replica: &Replica, sale: &str) -> i64 {
    replica
        .query_row(
            "SELECT -COALESCE(SUM(COALESCE(a.applied, m.change)), 0) FROM StockMovement m
             LEFT JOIN AppliedAmount a ON a.recordId = m.id WHERE m.saleId = ?1",
            [sale],
            |row| row.get(0),
        )
        .unwrap()
}

/// Lines, total, payments and paid amount of a sale.
fn sale_record(replica: &Replica, sale: &str) -> (i64, f64, i64, f64) {
    replica
        .query_row(
            "SELECT (SELECT SUM(quantity) FROM SaleItem WHERE saleId = s.id),
                    (SELECT SUM(quantity * unitPrice) FROM SaleItem WHERE saleId = s.id) - s.discount,
                    (SELECT SUM(amountCents) FROM Payment WHERE saleId = s.id),
                    s.paidAmount
             FROM Sale s WHERE s.id = ?1",
            [sale],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap()
}

/// Two databases that each sold all 3 units offline, merged. A's sale is first.
fn both_sold_three() -> ([Replica; 2], Shop, String, String) {
    let (replicas, shop) = shared::<2>(3);
    let first = replicas[0].sell(&shop, 3);
    tick();
    let later = replicas[1].sell(&shop, 3);
    tick();
    converge(&[&replicas[0], &replicas[1]]);
    (replicas, shop, first, later)
}

// ---- story 3, scenarios 1 to 6 ------------------------------------------------------------------

#[test]
fn two_sales_of_the_last_units_leave_one_shortage_and_both_sales() {
    let ([a, b], shop, first, later) = both_sold_three();
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 0);
        for sale in [&first, &later] {
            assert_eq!(sale_record(replica, sale), (3, 6.0, 100, 1.0));
        }
        assert_shortage(replica, 3, &[&first, &later]);
        assert_eq!(taken_by(replica, &first), 3);
        assert_eq!(taken_by(replica, &later), 0);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn an_earlier_purchase_that_arrives_later_closes_the_shortage_with_a_note() {
    let ([a, b, c], shop) = shared::<3>(3);
    c.buy(&shop, 3);
    tick();
    let first = a.sell(&shop, 3);
    tick();
    let later = b.sell(&shop, 3);

    converge(&[&a, &b]);
    let conflict = assert_shortage(&a, 3, &[&first, &later]);
    assert_eq!(assert_shortage(&b, 3, &[&first, &later]), conflict);

    // D gets the purchase before either sale.
    let d = Replica::new_install();
    d.pull(&c);

    converge(&[&a, &b, &c]);
    for replica in [&a, &b, &c] {
        assert_eq!(quantity(replica, &shop), 0);
        assert_no_shortage(replica);
        assert_eq!(taken_by(replica, &later), 3);
    }
    let notes = |replica: &Replica| -> i64 {
        replica
            .query_row(
                "SELECT COUNT(*) FROM ConflictNote WHERE conflictId = ?1",
                [&conflict],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(notes(&a), 1);
    assert_eq!(notes(&b), 1);

    // It never had the shortage.
    d.pull(&a);
    assert_no_shortage(&d);
    assert_eq!(notes(&d), 0);
    assert_converged(&[&a, &b, &c, &d]);
}

#[test]
fn stock_received_later_does_not_hide_the_shortage() {
    let ([a, b], shop, first, later) = both_sold_three();
    a.buy(&shop, 10);
    assert_eq!(quantity(&a, &shop), 10);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 10);
        assert_shortage(replica, 3, &[&first, &later]);
    }
    assert_converged(&[&a, &b]);
}

/// A resolution of `conflict` by a third device that had seen everything `replica` holds. The app has
/// no command for it, so the change is written as contracts/change-format.md says.
fn resolution(replica: &Replica, shop: &Shop, conflict: &str, sales: &[&str]) -> Vec<u8> {
    let seen: serde_json::Map<String, serde_json::Value> = replica
        .prepare(
            "SELECT d.deviceId, MAX(c.seq) FROM \"Change\" c JOIN Device d ON d.localId = c.device
             GROUP BY d.deviceId",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, json!(row.get::<_, i64>(1)?)))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let settles: Vec<serde_json::Value> = sales
        .iter()
        .map(|sale| {
            replica
                .query_row(
                    "SELECT d.deviceId, t.seq FROM ChangeTouch t JOIN Device d ON d.localId = t.device
                     WHERE t.recordType = 'Sale' AND t.recordId = ?1 AND t.role = 'write'",
                    [sale],
                    |row| Ok(json!([row.get::<_, String>(0)?, row.get::<_, i64>(1)?])),
                )
                .unwrap()
        })
        .collect();
    json!({
        "v": 1,
        "app": "3.0.0",
        "device": uuid::Uuid::new_v4().to_string(),
        "seq": 1,
        "clock": [now_ms() + 1, 0],
        "at": "2026-12-23T00:00:00.000+00:00",
        "user": {"id": shop.user, "name": "owner"},
        "seen": seen,
        "unapplied": [],
        "touches": [],
        "start": false,
        "proof": null,
        "body": {"ops": [{"op": "resolve", "conflictId": conflict, "settles": settles, "ops": []}]},
    })
    .to_string()
    .into_bytes()
}

#[test]
fn a_resolved_shortage_that_disappears_is_flagged_for_review() {
    let ([a, b, c], shop) = shared::<3>(3);
    c.buy(&shop, 3);
    tick();
    let first = a.sell(&shop, 3);
    tick();
    let later = b.sell(&shop, 3);
    converge(&[&a, &b]);
    let conflict = assert_shortage(&a, 3, &[&first, &later]);
    tick();

    let line = resolution(&a, &shop, &conflict, &[&first, &later]);
    for replica in [&a, &b] {
        let report = replica.receive_lines(&a, std::slice::from_ref(&line));
        assert_eq!(
            (report.applied, report.rejected, report.not_stored),
            (1, 0, 0)
        );
        assert_eq!(
            shortages(replica),
            [(conflict.clone(), "resolved".to_owned(), 3)]
        );
    }

    converge(&[&a, &b, &c]);
    for replica in [&a, &b, &c] {
        let found = shortages(replica);
        assert_eq!(found.len(), 1, "the resolution was dropped: {found:?}");
        assert_eq!(
            (found[0].0.as_str(), found[0].1.as_str()),
            (conflict.as_str(), "needs_review")
        );
        assert_eq!(quantity(replica, &shop), 0);
    }
    assert_converged(&[&a, &b, &c]);
}

#[test]
fn deleting_the_short_sale_closes_the_shortage_and_returns_nothing() {
    let ([a, b], shop, first, later) = both_sold_three();
    b.delete_sale(&shop, &later);
    assert_eq!(quantity(&b, &shop), 0, "the short sale returned units");
    assert_no_shortage(&b);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 0);
        assert_no_shortage(replica);
        assert_eq!(sale_record(replica, &first), (3, 6.0, 100, 1.0));
        assert_eq!(replica.count("Sale"), 1);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn a_local_sale_above_the_known_stock_is_rejected_with_todays_message() {
    let ([a], shop) = shared::<1>(3);
    let before = a.lines();
    let error = try_sell(&a, &shop, 4).unwrap_err();
    assert_eq!(error.code, ErrorCode::InsufficientStock);
    assert_eq!(error.detail, Some(format!("{}:3", shop.product)));
    assert_eq!(a.lines(), before, "a refused sale was logged");
    assert_eq!((a.count("Sale"), quantity(&a, &shop)), (0, 3));
    assert_invariants(&a);
}

// ---- deletes ------------------------------------------------------------------------------------

/// A buys 5 units that both have. Then A deletes the purchase while B sells 4 of them.
fn a_purchase_deleted_while_its_stock_is_sold(delete_first: bool) {
    let ([a, b], shop) = shared::<2>(0);
    let purchase = a.buy(&shop, 5);
    b.pull(&a);
    tick();
    let sale = if delete_first {
        delete_purchase(&a, &shop, &purchase);
        tick();
        b.sell(&shop, 4)
    } else {
        let sale = b.sell(&shop, 4);
        tick();
        delete_purchase(&a, &shop, &purchase);
        sale
    };
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 0);
        assert_eq!(replica.count("Purchase"), 0, "the delete did not apply");
        assert_eq!(sale_record(replica, &sale), (4, 8.0, 100, 1.0));
        assert_shortage(replica, 4, &[&sale, &purchase]);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn a_purchase_deleted_before_its_stock_is_sold_elsewhere_leaves_a_shortage() {
    a_purchase_deleted_while_its_stock_is_sold(true);
}

#[test]
fn a_purchase_deleted_after_its_stock_is_sold_elsewhere_leaves_a_shortage() {
    a_purchase_deleted_while_its_stock_is_sold(false);
}

#[test]
fn a_supplied_sale_deleted_on_two_devices_returns_its_stock_once() {
    let ([a, b], shop, first, later) = both_sold_three();
    a.delete_sale(&shop, &first);
    tick();
    b.delete_sale(&shop, &first);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        // The units are new stock, so the other sale stays short.
        assert_eq!(quantity(replica, &shop), 3);
        assert_shortage(replica, 3, &[&later]);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn a_short_sale_deleted_on_two_devices_returns_nothing() {
    let ([a, b], shop, _, later) = both_sold_three();
    a.delete_sale(&shop, &later);
    tick();
    b.delete_sale(&shop, &later);
    assert_eq!(quantity(&a, &shop), 0);
    assert_eq!(quantity(&b, &shop), 0);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 0);
        assert_no_shortage(replica);
    }
    assert_converged(&[&a, &b]);
}

// ---- a partly short sale ------------------------------------------------------------------------

/// Stock 5, sales of 3 and then 4: the sale of 4 takes 2 and is 2 short. `save` changes it on B.
/// `expected` is the quantity and the units still short.
fn a_partly_short_sale(save: impl FnOnce(&Replica, &Shop, &str), expected: (i64, i64)) {
    let ([a, b], shop) = shared::<2>(5);
    let first = a.sell(&shop, 3);
    tick();
    let later = b.sell(&shop, 4);
    tick();
    converge(&[&a, &b]);
    assert_eq!(quantity(&b, &shop), 0);
    assert_shortage(&b, 2, &[&first, &later]);
    assert_eq!(taken_by(&b, &later), 2);

    save(&b, &shop, &later);
    let check = |replica: &Replica| {
        assert_eq!(quantity(replica, &shop), expected.0);
        match expected.1 {
            0 => assert_no_shortage(replica),
            units => {
                assert_shortage(replica, units, &[&later]);
            }
        }
    };
    check(&b);
    assert_invariants(&b);
    converge(&[&a, &b]);
    check(&a);
    check(&b);
    assert_converged(&[&a, &b]);
}

#[test]
fn reducing_a_partly_short_sale_by_less_than_its_shortage_returns_nothing() {
    a_partly_short_sale(|b, shop, sale| edit_sale(b, shop, sale, 3), (0, 1));
}

#[test]
fn reducing_a_partly_short_sale_below_what_it_took_returns_the_rest() {
    a_partly_short_sale(|b, shop, sale| edit_sale(b, shop, sale, 1), (1, 0));
}

#[test]
fn deleting_a_partly_short_sale_returns_only_what_it_took() {
    a_partly_short_sale(|b, shop, sale| b.delete_sale(shop, sale), (2, 0));
}

// ---- a negative baseline ------------------------------------------------------------------------

/// Written with the pre-spec-010 schema: a batch that is at -2.
const NEGATIVE: &str = "
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('prov-nile', 'Nile Supplies', NULL, NULL, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('prod-sugar', 'Sugar', NULL, 2.0, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-neg', 'prod-sugar', NULL, NULL, -2, '2026-01-02T03:04:05.000+00:00');
";

/// An upgraded database with a batch at -2, and a new install that received it.
fn negative_batch() -> (Replica, Replica, Shop) {
    let a = Replica::upgraded(NEGATIVE);
    let b = Replica::new_install();
    b.pull(&a);
    tick();
    let shop = Shop {
        user: "user-ada".to_owned(),
        customer: "cust-ali".to_owned(),
        provider: "prov-nile".to_owned(),
        product: "prod-sugar".to_owned(),
        batch: "batch-neg".to_owned(),
    };
    (a, b, shop)
}

#[test]
fn a_negative_batch_arrives_as_it_is() {
    let (a, b, shop) = negative_batch();
    assert_eq!(quantity(&a, &shop), -2);
    assert_eq!(quantity(&b, &shop), -2);
    assert_no_shortage(&b);
    assert_converged(&[&a, &b]);
}

#[test]
fn a_formerly_negative_batch_stops_at_zero() {
    let (a, b, shop) = negative_batch();
    a.buy(&shop, 5);
    b.pull(&a);
    assert_eq!(quantity(&b, &shop), 3);
    tick();
    let first = a.sell(&shop, 3);
    tick();
    let later = b.sell(&shop, 3);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 0);
        assert_shortage(replica, 3, &[&first, &later]);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn a_batch_still_negative_is_never_lowered() {
    let (a, b, shop) = negative_batch();
    correct(&a, &shop, -1);
    tick();
    // B's later count is held, so the units it sold from that count were never there.
    correct(&b, &shop, 5);
    let sale = b.sell(&shop, 3);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), -1);
        assert_shortage(replica, 3, &[&sale]);
        assert_eq!(taken_by(replica, &sale), 0);
    }
    assert_converged(&[&a, &b]);
}

// ---- correction chains --------------------------------------------------------------------------

/// Counts 7 as 5 and then as 4.
fn count_five_then_four(replica: &Replica, shop: &Shop) {
    correct(replica, shop, 5);
    tick();
    correct(replica, shop, 4);
}

#[test]
fn a_chain_of_corrections_applies_every_step() {
    let ([a, b], shop) = shared::<2>(7);
    count_five_then_four(&a, &shop);
    converge(&[&a, &b]);
    assert_eq!(quantity(&b, &shop), 4);
    assert_converged(&[&a, &b]);
}

#[test]
fn an_earlier_chain_of_corrections_wins_whole() {
    let ([a, b], shop) = shared::<2>(7);
    count_five_then_four(&a, &shop);
    tick();
    correct(&b, &shop, 6);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 4);
        assert_no_shortage(replica);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn a_later_chain_of_corrections_is_held_whole() {
    let ([a, b], shop) = shared::<2>(7);
    correct(&b, &shop, 6);
    tick();
    count_five_then_four(&a, &shop);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 6);
        assert_no_shortage(replica);
    }
    assert_converged(&[&a, &b]);
}

/// A count made while an earlier one is short (research R6: the batch's corrections are one source,
/// T091): counting up first cancels what is short, so only the rest is added to the stock.
#[test]
fn a_count_after_a_short_count_reduces_the_shortage_first() {
    let ([a, b], shop) = shared::<2>(7);
    b.sell(&shop, 4);
    tick();
    correct(&a, &shop, 2);
    converge(&[&a, &b]);
    assert_eq!(quantity(&a, &shop), 0);
    assert_eq!(shortages(&a)[0].2, 2);
    tick();

    correct(&a, &shop, 3);

    // +3 from 0: 2 cancel the shortage, 1 is added.
    assert_eq!(quantity(&a, &shop), 1);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(quantity(replica, &shop), 1);
        assert_eq!(
            shortages(replica)
                .iter()
                .filter(|shortage| shortage.1 == "open")
                .count(),
            0
        );
    }
    assert_converged(&[&a, &b]);
}
