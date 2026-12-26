#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T029: what each way of covering a shortage does to stock and sales (research R4,
//! FR-040 to FR-042). Every resolution is one this app would accept: it is checked, stored on
//! database 0 and exchanged, which also compares the databases and rebuilds each one.
//!
//! T071: a settled shortage that turns out not to have been one, and checking it again (FR-047,
//! FR-047a).

mod common;

use inventory_management::products::repo as products;
use inventory_management::products::ProductBatchInput;
use serde_json::{json, Value};

use common::sync::{
    assert_converged, converge, envelope, now_ms, tick, Replica, Resolving, Shop, World, PRICE,
};

const AT: &str = "2026-06-10T20:30:00.000Z";

// ---- operations ---------------------------------------------------------------------------------

fn movement(batch: &str, change: i64, kind: &str) -> Value {
    json!({"id": "", "batchId": batch, "change": change, "kind": kind,
           "createdAt": AT, "beforeUpgrade": false})
}

fn correction(batch: &str, change: i64, purpose: &str) -> Value {
    let mut op = movement(batch, change, "stock_correction");
    op["op"] = "movement".into();
    op["purpose"] = purpose.into();
    op
}

/// The `[device, seq]` of the change that created a record.
fn creation(replica: &Replica, id: &str) -> Value {
    replica
        .lines()
        .iter()
        .map(|line| envelope(line))
        .find(|change| {
            change["body"]["ops"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["op"] == "create" && op["id"] == id)
        })
        .map(|change| json!([change["device"], change["seq"]]))
        .expect("a creating change")
}

/// The new lines of a sale, as `(batch, quantity)`, and the stock that moving to them moves.
fn items(
    replica: &Replica,
    shop: &Shop,
    sale: &str,
    lines: &[(&str, i64)],
    movements: &[(&str, i64)],
) -> Value {
    let lines: Vec<Value> = lines
        .iter()
        .map(|(batch, quantity)| {
            json!({"id": "", "productId": shop.product, "batchId": batch, "quantity": quantity,
                   "unitPrice": PRICE})
        })
        .collect();
    let movements: Vec<Value> = movements
        .iter()
        .map(|(batch, change)| {
            let mut moved = movement(batch, *change, "sale_edited");
            moved["saleId"] = sale.into();
            moved
        })
        .collect();
    json!({"op": "items", "type": "Sale", "id": sale, "lines": lines, "movements": movements,
           "replaces": [creation(replica, sale)]})
}

/// The delete of a sale that returns `units` to `batch`.
fn cancel(sale: &str, batch: &str, units: i64) -> Value {
    let mut returned = movement(batch, units, "sale_deleted");
    returned["saleId"] = sale.into();
    json!({"op": "delete", "type": "Sale", "id": sale, "movements": [returned]})
}

fn handed_over(batch: &str, units: i64) -> Value {
    json!({"how": "handed_over", "batchId": batch, "units": units})
}

fn other_batch(batch: &str, other: &str, units: i64) -> Value {
    json!({"how": "other_batch", "batchId": batch, "otherBatchId": other, "units": units})
}

fn reduce(sale: &str, batch: &str, units: i64) -> Value {
    json!({"how": "reduce", "saleId": sale, "batchId": batch, "units": units})
}

/// A `cover` of the conflict `replica` holds, which saw `units` missing from `batch`.
fn cover(
    replica: &Replica,
    conflict: &str,
    batch: &str,
    units: i64,
    parts: Vec<Value>,
    ops: Vec<Value>,
) -> Resolving {
    let mut resolving = Resolving::of(replica, conflict, json!({"kind": "cover", "parts": parts}));
    resolving.covers = json!({ batch: units });
    resolving.ops = ops;
    resolving
}

// ---- what is held afterwards --------------------------------------------------------------------

/// The `(batch, quantity)` lines of a sale, sorted, or `None` once it is gone.
type Lines = Option<Vec<(String, i64)>>;

fn lines(replica: &Replica, sale: &str) -> Lines {
    if replica
        .query_row("SELECT 1 FROM Sale WHERE id = ?1", [sale], |_| Ok(()))
        .is_err()
    {
        return None;
    }
    let mut lines: Vec<(String, i64)> = replica
        .prepare("SELECT batchId, quantity FROM SaleItem WHERE saleId = ?1")
        .unwrap()
        .query_map([sale], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    lines.sort();
    Some(lines)
}

fn sold(lines: &[(&str, i64)]) -> Lines {
    let mut lines: Vec<(String, i64)> = lines
        .iter()
        .map(|&(batch, quantity)| (batch.to_owned(), quantity))
        .collect();
    lines.sort();
    Some(lines)
}

fn quantity(replica: &Replica, batch: &str) -> i64 {
    replica.value("ProductBatch", batch, "quantity")
}

/// Every conflict as `(type, state)`.
fn conflicts(replica: &Replica) -> Vec<(String, String)> {
    replica
        .prepare("SELECT type, state FROM Conflict ORDER BY type, state")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn resolved() -> Vec<(String, String)> {
    vec![("shortage".to_owned(), "resolved".to_owned())]
}

#[derive(Debug, PartialEq)]
struct Outcome {
    conflicts: Vec<(String, String)>,
    /// The quantity of each batch asked about.
    stock: Vec<i64>,
    /// The lines of each sale asked about.
    sales: Vec<Lines>,
}

fn outcome(replica: &Replica, batches: &[&str], sales: &[&str]) -> Outcome {
    Outcome {
        conflicts: conflicts(replica),
        stock: batches
            .iter()
            .map(|batch| quantity(replica, batch))
            .collect(),
        sales: sales.iter().map(|sale| lines(replica, sale)).collect(),
    }
}

// ---- a shortage ---------------------------------------------------------------------------------

/// A batch that two databases sold from at once. `sales[1]` is the later one, which is short.
struct Short {
    world: World,
    shop: Shop,
    batch: String,
    sales: [String; 2],
    conflict: String,
    units: i64,
}

fn shortage_of(replica: &Replica, batch: &str) -> (String, i64) {
    replica
        .query_row(
            "SELECT id, units FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
            [batch],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

impl Short {
    fn new(stock: i32, quantities: [i32; 2]) -> Self {
        let world = World::new(2);
        let place = world.inventories[0].clone();
        let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", stock);
        world.merge();
        let sales = [0, 1].map(|database| {
            let shop = shop.as_user(&world.admins[database]);
            let sale =
                world.dbs[database].sell_in(&place, &shop, &shop.customer, quantities[database]);
            tick();
            sale
        });
        world.merge();
        let batch = shop.batch.clone();
        let (conflict, units) = shortage_of(&world.dbs[0], &batch);
        Self {
            world,
            shop,
            batch,
            sales,
            conflict,
            units,
        }
    }

    fn db(&self) -> &Replica {
        &self.world.dbs[0]
    }

    /// A second batch of the product with `quantity` units, known to both databases.
    fn second_batch(&self, quantity: i32) -> String {
        let id = products::create(
            self.db(),
            &self.world.inventories[0],
            &ProductBatchInput {
                id: None,
                product_id: Some(self.shop.product.clone()),
                name: None,
                description: None,
                unit_price: Some(PRICE),
                is_expirable: Some(false),
                quantity,
                production_date: None,
                expiration_date: None,
                user_id: self.world.admins[0].clone(),
                note: None,
            },
        )
        .unwrap()
        .id;
        assert_ne!(id, self.batch);
        self.world.merge();
        id
    }

    fn cover(&self, parts: Vec<Value>, ops: Vec<Value>) -> Resolving {
        cover(
            self.db(),
            &self.conflict,
            &self.batch,
            self.units,
            parts,
            ops,
        )
    }

    fn items(&self, sale: usize, lines: &[(&str, i64)], movements: &[(&str, i64)]) -> Value {
        items(self.db(), &self.shop, &self.sales[sale], lines, movements)
    }

    /// Saves `resolving` on database 0 and brings database 1 up to date.
    fn resolve(&self, resolving: &Resolving) {
        let admin = &self.world.admins[0];
        resolving
            .check(self.db(), admin)
            .expect("a valid resolution");
        resolving.store(self.db(), admin);
        self.world.merge();
    }

    fn outcome(&self, batches: &[&str]) -> Outcome {
        outcome(self.db(), batches, &[&self.sales[0], &self.sales[1]])
    }
}

// ---- handed over --------------------------------------------------------------------------------

#[test]
fn goods_handed_over_leave_the_batch_at_0_and_both_sales_as_they_were() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();

    short.resolve(&short.cover(
        vec![handed_over(&batch, 3)],
        vec![correction(&batch, 3, "handed_over")],
    ));

    assert_eq!(
        short.outcome(&[&batch]),
        Outcome {
            conflicts: resolved(),
            stock: vec![0],
            sales: vec![sold(&[(&batch, 3)]), sold(&[(&batch, 3)])],
        }
    );
    // The entry is kept in the history, marked, and changes nothing (data-model.md "Rules" 2).
    let entry: (String, String, i64, i64) = short
        .db()
        .query_row(
            "SELECT m.purpose, m.conflictId, m.change, a.applied FROM StockMovement m
             JOIN AppliedAmount a ON a.recordId = m.id WHERE m.batchId = ?1 AND m.change = 3",
            [&batch],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        entry,
        ("handed_over".to_owned(), short.conflict.clone(), 3, 0)
    );
}

#[test]
fn goods_handed_over_after_a_delivery_leave_the_delivery_in_stock() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    short.db().buy(&short.shop, 10);
    short.world.merge();
    assert_eq!(quantity(short.db(), &batch), 10);

    short.resolve(&short.cover(
        vec![handed_over(&batch, 3)],
        vec![correction(&batch, 3, "handed_over")],
    ));

    assert_eq!(
        short.outcome(&[&batch]),
        Outcome {
            conflicts: resolved(),
            stock: vec![10],
            sales: vec![sold(&[(&batch, 3)]), sold(&[(&batch, 3)])],
        }
    );
}

// ---- cancelling and reducing --------------------------------------------------------------------

/// FR-041: whichever sale is cancelled, the other stays and the shortage is closed.
fn cancelling(cancelled: usize) {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let sale = short.sales[cancelled].clone();

    short.resolve(&short.cover(
        vec![json!({"how": "cancel", "saleId": sale})],
        vec![cancel(&sale, &batch, 3)],
    ));

    let mut sales = vec![sold(&[(&batch, 3)]), sold(&[(&batch, 3)])];
    sales[cancelled] = None;
    assert_eq!(
        short.outcome(&[&batch]),
        Outcome {
            conflicts: resolved(),
            stock: vec![0],
            sales,
        }
    );
}

#[test]
fn cancelling_the_sale_that_was_not_short_covers_the_shortage() {
    cancelling(0);
}

#[test]
fn cancelling_the_sale_that_was_short_covers_the_shortage() {
    cancelling(1);
}

#[test]
fn a_reduced_sale_may_return_more_than_is_missing_and_the_rest_is_stock() {
    // 5 then 2 of 5 units: 2 are missing.
    let short = Short::new(5, [5, 2]);
    let batch = short.batch.clone();
    assert_eq!(short.units, 2);

    short.resolve(&short.cover(
        vec![reduce(&short.sales[0], &batch, 4)],
        vec![short.items(0, &[(&batch, 1)], &[(&batch, 4)])],
    ));

    assert_eq!(
        short.outcome(&[&batch]),
        Outcome {
            conflicts: resolved(),
            stock: vec![2],
            sales: vec![sold(&[(&batch, 1)]), sold(&[(&batch, 2)])],
        }
    );
}

// ---- another batch ------------------------------------------------------------------------------

#[test]
fn another_batch_takes_over_the_lines_of_the_short_sale() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let second = short.second_batch(5);

    short.resolve(&short.cover(
        vec![other_batch(&batch, &second, 3)],
        vec![short.items(1, &[(&second, 3)], &[(&batch, 3), (&second, -3)])],
    ));

    assert_eq!(
        short.outcome(&[&batch, &second]),
        Outcome {
            conflicts: resolved(),
            stock: vec![0, 2],
            sales: vec![sold(&[(&batch, 3)]), sold(&[(&second, 3)])],
        }
    );
    // Only the batch changes (FR-042).
    let total: f64 = short
        .db()
        .query_row(
            "SELECT SUM(quantity * unitPrice) FROM SaleItem WHERE saleId = ?1",
            [&short.sales[1]],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(total, 3.0 * PRICE);
}

#[test]
fn another_batch_without_a_sale_takes_a_pair_of_corrections() {
    // Database 0 sells 60 of 100 and database 1 then counts 10, which took 90 of the 100 it saw.
    let world = World::new(2);
    let shop = world.product(0);
    let batch = shop.batch.clone();
    let sale = world.dbs[0].sell_in(
        &world.inventories[0],
        &shop.as_user(&world.admins[0]),
        &shop.customer,
        60,
    );
    tick();
    products::update(
        &world.dbs[1],
        &batch,
        &ProductBatchInput {
            id: Some(batch.clone()),
            product_id: Some(shop.product.clone()),
            name: None,
            description: None,
            unit_price: Some(PRICE),
            is_expirable: Some(false),
            quantity: 10,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[1].clone(),
            note: None,
        },
    )
    .unwrap();
    world.merge();
    let second = products::create(
        &world.dbs[0],
        &world.inventories[0],
        &ProductBatchInput {
            id: None,
            product_id: Some(shop.product.clone()),
            name: None,
            description: None,
            unit_price: Some(PRICE),
            is_expirable: Some(false),
            quantity: 60,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .unwrap()
    .id;
    world.merge();
    let replica = &world.dbs[0];
    let (conflict, units) = shortage_of(replica, &batch);
    assert_eq!(units, 50);

    let resolving = cover(
        replica,
        &conflict,
        &batch,
        units,
        vec![other_batch(&batch, &second, units)],
        vec![
            correction(&second, -units, "other_batch"),
            correction(&batch, units, "other_batch"),
        ],
    );
    resolving
        .check(replica, &world.admins[0])
        .expect("a valid resolution");
    resolving.store(replica, &world.admins[0]);
    world.merge();

    assert_eq!(
        outcome(replica, &[&batch, &second], &[&sale]),
        Outcome {
            conflicts: resolved(),
            stock: vec![0, 10],
            sales: vec![sold(&[(&batch, 60)])],
        }
    );
}

// ---- split lines and mixes ----------------------------------------------------------------------

#[test]
fn a_line_is_split_when_only_some_of_its_units_move() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let second = short.second_batch(5);

    short.resolve(&short.cover(
        vec![other_batch(&batch, &second, 2), handed_over(&batch, 1)],
        vec![
            short.items(
                1,
                &[(&batch, 1), (&second, 2)],
                &[(&batch, 2), (&second, -2)],
            ),
            correction(&batch, 1, "handed_over"),
        ],
    ));

    assert_eq!(
        short.outcome(&[&batch, &second]),
        Outcome {
            conflicts: resolved(),
            stock: vec![0, 3],
            sales: vec![sold(&[(&batch, 3)]), sold(&[(&batch, 1), (&second, 2)])],
        }
    );
}

#[test]
fn every_way_of_covering_can_be_mixed() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let second = short.second_batch(5);

    short.resolve(&short.cover(
        vec![
            reduce(&short.sales[0], &batch, 1),
            other_batch(&batch, &second, 1),
            handed_over(&batch, 1),
        ],
        vec![
            short.items(0, &[(&batch, 2)], &[(&batch, 1)]),
            short.items(
                1,
                &[(&batch, 2), (&second, 1)],
                &[(&batch, 1), (&second, -1)],
            ),
            correction(&batch, 1, "handed_over"),
        ],
    ));

    assert_eq!(
        short.outcome(&[&batch, &second]),
        Outcome {
            conflicts: resolved(),
            stock: vec![0, 4],
            sales: vec![sold(&[(&batch, 2)]), sold(&[(&batch, 2), (&second, 1)])],
        }
    );
}

// ---- no more than is missing --------------------------------------------------------------------

/// Refused before it is saved on this device, and by the validator of a device that receives it.
fn refused(short: &Short, resolving: &Resolving) {
    let admin = &short.world.admins[0];
    let error = resolving
        .check(short.db(), admin)
        .expect_err("accepted on the device");
    let detail = error.internal_detail().unwrap_or_default();
    assert!(detail.contains("missing"), "refused for `{detail}`");

    let line = resolving.line(short.db(), admin);
    let report = short.world.dbs[1].receive_lines(short.db(), &[line]);
    assert_eq!((report.applied, report.rejected), (0, 1));
}

#[test]
fn goods_handed_over_cover_no_more_than_is_missing() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let handed = |units| {
        short.cover(
            vec![handed_over(&batch, units)],
            vec![correction(&batch, units, "handed_over")],
        )
    };
    handed(3)
        .check(short.db(), &short.world.admins[0])
        .expect("the units that are missing");

    refused(&short, &handed(4));
}

#[test]
fn another_batch_covers_no_more_than_is_missing() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let second = short.second_batch(5);

    // 4 units from the other batch, for 3 that are missing.
    let moved = short.cover(
        vec![other_batch(&batch, &second, 4)],
        vec![
            short.items(
                0,
                &[(&batch, 2), (&second, 1)],
                &[(&batch, 1), (&second, -1)],
            ),
            short.items(1, &[(&second, 3)], &[(&batch, 3), (&second, -3)]),
        ],
    );
    refused(&short, &moved);
}

#[test]
fn another_batch_and_goods_handed_over_together_cover_no_more_than_is_missing() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let second = short.second_batch(5);

    let both = short.cover(
        vec![other_batch(&batch, &second, 2), handed_over(&batch, 2)],
        vec![
            short.items(
                1,
                &[(&batch, 1), (&second, 2)],
                &[(&batch, 2), (&second, -2)],
            ),
            correction(&batch, 2, "handed_over"),
        ],
    );
    refused(&short, &both);
}

// ---- a batch that was negative before spec 010 --------------------------------------------------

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

#[test]
fn a_batch_negative_before_the_upgrade_is_covered_without_being_lowered() {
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
    let count = |replica: &Replica, quantity| {
        products::update(
            replica,
            &shop.batch,
            &ProductBatchInput {
                id: Some(shop.batch.clone()),
                product_id: Some(shop.product.clone()),
                name: None,
                description: None,
                unit_price: Some(PRICE),
                is_expirable: Some(false),
                quantity,
                production_date: None,
                expiration_date: None,
                user_id: shop.user.clone(),
                note: None,
            },
        )
        .unwrap();
    };
    // B's later count is held, so the units it sold from that count were never there.
    count(&a, -1);
    tick();
    count(&b, 5);
    let sale = b.sell(&shop, 3);
    converge(&[&a, &b]);
    let (conflict, units) = shortage_of(&a, &shop.batch);
    assert_eq!((quantity(&a, &shop.batch), units), (-1, 3));

    let resolving = cover(
        &a,
        &conflict,
        &shop.batch,
        units,
        vec![handed_over(&shop.batch, units)],
        vec![correction(&shop.batch, units, "handed_over")],
    );
    resolving.check(&a, &shop.user).expect("a valid resolution");
    resolving.store(&a, &shop.user);
    converge(&[&a, &b]);
    assert_converged(&[&a, &b]);

    let state: String = a
        .query_row(
            "SELECT state FROM Conflict WHERE id = ?1",
            [&conflict],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        (state.as_str(), quantity(&a, &shop.batch), lines(&a, &sale)),
        ("resolved", -1, sold(&[(&shop.batch, 3)]))
    );
}

// ---- a later cancel -----------------------------------------------------------------------------

/// After the short sale was covered by something else, cancelling it returns all of its units. The
/// fast path for missing units still counts them against that sale, so the replay must correct it
/// before the cancel is committed (research R4).
fn cancel_the_short_sale_later(short: &Short, resolving: &Resolving, expected: i64) {
    short.resolve(resolving);
    assert_eq!(quantity(short.db(), &short.batch), 0);

    short.db().delete_sale(&short.shop, &short.sales[1]);

    assert_eq!(quantity(short.db(), &short.batch), expected);
    short.world.merge();
    assert_eq!(quantity(short.db(), &short.batch), expected);
    assert_eq!(lines(short.db(), &short.sales[1]), None);
}

#[test]
fn a_later_cancel_after_goods_handed_over_returns_every_unit() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let resolving = short.cover(
        vec![handed_over(&batch, 3)],
        vec![correction(&batch, 3, "handed_over")],
    );
    cancel_the_short_sale_later(&short, &resolving, 3);
}

#[test]
fn a_later_cancel_after_a_cover_across_sales_returns_every_unit() {
    let short = Short::new(3, [3, 3]);
    let batch = short.batch.clone();
    let sale = short.sales[0].clone();
    let resolving = short.cover(
        vec![json!({"how": "cancel", "saleId": sale})],
        vec![cancel(&sale, &batch, 3)],
    );
    cancel_the_short_sale_later(&short, &resolving, 3);
}

// ---- check again --------------------------------------------------------------------------------

impl Short {
    /// [`Short::new`] with 3 units, two sales of 3 and a third database that bought `bought` units
    /// into the batch before those sales, which the other two have not received.
    fn with_unseen_purchase(bought: i32) -> Self {
        let world = World::new(3);
        let place = world.inventories[0].clone();
        let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 3);
        world.merge();
        world.dbs[2].buy(&shop, bought);
        tick();
        let sales = [0, 1].map(|database| {
            let shop = shop.as_user(&world.admins[database]);
            let sale = world.dbs[database].sell_in(&place, &shop, &shop.customer, 3);
            tick();
            sale
        });
        converge(&[&world.dbs[0], &world.dbs[1]]);
        let batch = shop.batch.clone();
        let (conflict, units) = shortage_of(&world.dbs[0], &batch);
        assert_eq!(units, 3);
        Self {
            world,
            shop,
            batch,
            sales,
            conflict,
            units,
        }
    }

    /// Saves `resolving` on database 0 and exchanges with database 1 only.
    fn resolve_apart(&self, resolving: &Resolving) {
        let admin = &self.world.admins[0];
        resolving
            .check(self.db(), admin)
            .expect("a valid resolution");
        resolving.store(self.db(), admin);
        converge(&[&self.world.dbs[0], &self.world.dbs[1]]);
    }

    fn hand_over(&self) -> Resolving {
        self.cover(
            vec![handed_over(&self.batch, 3)],
            vec![correction(&self.batch, 3, "handed_over")],
        )
    }

    /// The shortage was settled as handed over, then the purchase of `bought` units arrived.
    fn settled_then_explained(bought: i32) -> Self {
        let short = Self::with_unseen_purchase(bought);
        short.resolve_apart(&short.hand_over());
        short.world.merge();
        short
    }

    /// The second decision: `count` units are really in the batch.
    fn confirm(&self, database: usize, count: i64) -> Resolving {
        let replica = &self.world.dbs[database];
        let choice = json!({"kind": "confirm", "counts": {self.batch.clone(): count}});
        let mut resolving = Resolving::of(replica, &self.conflict, choice);
        resolving.round = 2;
        let now = quantity(replica, &self.batch);
        if count != now {
            let mut replaces = vec![creation(replica, &self.batch)];
            replaces.extend(resolving.side_writes(Some(&self.batch)));
            let mut recount = correction(&self.batch, count - now, "recount");
            recount["replaces"] = json!(replaces);
            resolving.ops = vec![recount];
        }
        resolving
    }

    /// Stores a decision on database `database`, without exchanging it.
    fn decide(&self, database: usize, resolving: &Resolving) {
        let admin = &self.world.admins[0];
        let replica = &self.world.dbs[database];
        resolving.check(replica, admin).expect("a valid resolution");
        resolving.store(replica, admin);
    }

    /// Both sales as they were made, and the state, stock and entries of recounts, everywhere.
    fn everywhere(&self, state: &str, stock: i64, recounts: &[i64]) {
        for replica in &self.world.dbs {
            let found: String = replica
                .query_row(
                    "SELECT state FROM Conflict WHERE id = ?1",
                    [&self.conflict],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(
                (found.as_str(), quantity(replica, &self.batch)),
                (state, stock)
            );
            for sale in &self.sales {
                assert_eq!(lines(replica, sale), sold(&[(&self.batch, 3)]));
            }
            let entries: Vec<i64> = replica
                .prepare(
                    "SELECT change FROM StockMovement
                     WHERE purpose = 'recount' AND conflictId = ?1 ORDER BY change",
                )
                .unwrap()
                .query_map([&self.conflict], |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert_eq!(entries, recounts);
        }
    }
}

/// The units covered are kept as stock.
#[test]
fn a_shortage_that_never_existed_is_to_be_checked_again() {
    let short = Short::settled_then_explained(10);
    short.everywhere("needs_review", 10, &[]);
}

#[test]
fn a_shortage_smaller_than_what_was_settled_is_to_be_checked_again() {
    // 3 and 2 units for two sales of 3: 1 was missing, not 3.
    let short = Short::settled_then_explained(2);
    short.everywhere("needs_review", 2, &[]);
}

#[test]
fn a_cancel_for_a_shortage_that_never_existed_is_to_be_checked_again() {
    let short = Short::with_unseen_purchase(10);
    let sale = short.sales[1].clone();
    short.resolve_apart(&short.cover(
        vec![json!({"how": "cancel", "saleId": sale})],
        vec![cancel(&sale, &short.batch, 3)],
    ));
    short.world.merge();

    for replica in &short.world.dbs {
        assert_eq!(
            conflicts(replica),
            vec![("shortage".to_owned(), "needs_review".to_owned())]
        );
        // 3 + 10 - 3, and the cancelled sale stays cancelled.
        assert_eq!(quantity(replica, &short.batch), 10);
        assert_eq!(lines(replica, &sale), None);
    }
}

#[test]
fn confirming_the_stock_as_it_is_settles_it_without_an_entry() {
    let short = Short::settled_then_explained(10);

    short.decide(0, &short.confirm(0, 10));
    short.world.merge();

    short.everywhere("resolved", 10, &[]);
}

#[test]
fn a_real_count_corrects_the_stock_and_leaves_the_sales() {
    let short = Short::settled_then_explained(10);

    short.decide(0, &short.confirm(0, 7));
    short.world.merge();

    short.everywhere("resolved", 7, &[-3]);
}

#[test]
fn the_same_real_count_on_two_databases_counts_once() {
    let short = Short::settled_then_explained(10);
    let [first, second] = [0, 1].map(|database| short.confirm(database, 7));
    assert_eq!(first.key(), second.key(), "one decision");

    short.decide(0, &first);
    tick();
    short.decide(1, &second);
    short.world.merge();

    short.everywhere("resolved", 7, &[-3]);
}

#[test]
fn different_real_counts_are_a_dispute() {
    let short = Short::settled_then_explained(10);
    let [first, second] = [(0, 7), (1, 5)].map(|(database, count)| short.confirm(database, count));

    short.decide(0, &first);
    tick();
    // So that database 1 writes later in agreed order than database 0 did.
    short.world.dbs[1].user_at(now_ms(), &short.world.admins[0], "later", "assistant");
    short.decide(1, &second);
    short.world.merge();

    for replica in &short.world.dbs {
        assert_eq!(quantity(replica, &short.batch), 7);
        assert!(conflicts(replica).contains(&("resolution".to_owned(), "open".to_owned())));
    }
}

/// A sale that neither the first decision nor the check had seen.
#[test]
fn a_confirmed_shortage_opens_again_when_stock_runs_short_once_more() {
    let short = Short::settled_then_explained(10);
    // Database 1 sells all 10 while database 0 counts none.
    let shop = short.shop.as_user(&short.world.admins[1]);
    short.world.dbs[1].sell_in(&short.world.inventories[0], &shop, &shop.customer, 10);
    tick();
    short.decide(0, &short.confirm(0, 0));
    let state: String = short
        .db()
        .query_row(
            "SELECT state FROM Conflict WHERE id = ?1",
            [&short.conflict],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state, "resolved", "confirmed before the sale arrives");
    short.world.merge();

    for replica in &short.world.dbs {
        assert_eq!(
            conflicts(replica),
            vec![("shortage".to_owned(), "open".to_owned())]
        );
        assert_eq!(shortage_of(replica, &short.batch).0, short.conflict);
        assert_eq!(quantity(replica, &short.batch), 0);
    }
}

/// Spec 012 story 5, scenario 7: the batch the units moved to was also sold from.
#[test]
fn units_sold_elsewhere_from_the_other_batch_are_a_new_shortage() {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 3);
    world.merge();
    let sales = [0, 1].map(|database| {
        let shop = shop.as_user(&world.admins[database]);
        let sale = world.dbs[database].sell_in(&place, &shop, &shop.customer, 3);
        tick();
        sale
    });
    world.merge();
    let (conflict, units) = shortage_of(&world.dbs[0], &shop.batch);
    let short = Short {
        batch: shop.batch.clone(),
        world,
        shop,
        sales,
        conflict,
        units,
    };
    let second = short.second_batch(5);
    // Database 2 sells 4 of the 5, without the decision that takes 3 of them.
    short.world.dbs[2].sell_in(
        &place,
        &short.shop.as_user(&short.world.admins[0]),
        &short.shop.customer,
        4,
    );
    assert_eq!(quantity(&short.world.dbs[2], &second), 1);
    tick();

    short.resolve_apart(&short.cover(
        vec![other_batch(&short.batch, &second, 3)],
        vec![short.items(1, &[(&second, 3)], &[(&short.batch, 3), (&second, -3)])],
    ));
    short.world.merge();

    for replica in &short.world.dbs {
        assert_eq!(
            (quantity(replica, &short.batch), quantity(replica, &second)),
            (0, 0)
        );
        assert_eq!(
            conflicts(replica),
            vec![
                ("shortage".to_owned(), "open".to_owned()),
                ("shortage".to_owned(), "resolved".to_owned()),
            ]
        );
        assert_eq!(shortage_of(replica, &second).1, 2);
    }
}
