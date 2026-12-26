#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T030: what a resolution does to money (FR-043, FR-044, data-model.md "Rules" 3 and 4).
//! Every resolution is one this app would accept: it is checked, stored on database 0 and
//! exchanged, which also compares the databases and rebuilds each one.

mod common;

use inventory_management::sales::{write as sales, SaleInput, SaleLineInput, SalePaymentInput};
use serde_json::{json, Value};

use common::sync::{
    assert_converged, converge, envelope, tick, Built, Replica, Resolving, Shop, World, PRICE,
};

const AT: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

fn sale_input(shop: &Shop, quantity: i32, paid: f64) -> SaleInput {
    SaleInput {
        user_id: shop.user.clone(),
        paid_amount: paid,
        discount: None,
        date: AT.to_owned(),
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

fn pay(replica: &Replica, user: &str, sale: &str, amount: f64) {
    let payment = SalePaymentInput {
        user_id: user.to_owned(),
        amount,
        pay_due_date: DUE_DATE.to_owned(),
    };
    sales::update_payment(replica, sale, &payment).unwrap();
}

// ---- operations ---------------------------------------------------------------------------------

/// A payment entry that takes back `payment`.
fn removal(sale: &str, payment: &str, cents: i64) -> Value {
    json!({"op": "payment", "id": "", "saleId": sale, "cents": -cents, "kind": "correction",
           "createdAt": AT, "purpose": "removed", "removes": payment})
}

fn returned(sale: &str, cents: i64) -> Value {
    json!({"op": "payment", "id": "", "saleId": sale, "cents": -cents, "kind": "correction",
           "createdAt": AT, "purpose": "returned"})
}

fn movement(batch: &str, change: i64, kind: &str, sale: &str) -> Value {
    json!({"id": "", "batchId": batch, "change": change, "kind": kind, "saleId": sale,
           "createdAt": AT, "beforeUpgrade": false})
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

// ---- what is held afterwards --------------------------------------------------------------------

/// The one payment of `sale` with this amount.
fn payment_of(replica: &Replica, sale: &str, cents: i64) -> String {
    replica
        .query_row(
            "SELECT id FROM Payment WHERE saleId = ?1 AND amountCents = ?2",
            rusqlite::params![sale, cents],
            |row| row.get(0),
        )
        .unwrap()
}

/// An entry of the payment history: cents, purpose, the conflict and the payment it takes back.
type Entry = (i64, Option<String>, Option<String>, Option<String>);

/// The entries of `sale`, sorted by amount.
fn entries(replica: &Replica, sale: &str) -> Vec<Entry> {
    replica
        .prepare(
            "SELECT amountCents, purpose, conflictId, removesId FROM Payment WHERE saleId = ?1
             ORDER BY amountCents, purpose",
        )
        .unwrap()
        .query_map([sale], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn plain(cents: i64) -> Entry {
    (cents, None, None, None)
}

fn conflicts(replica: &Replica) -> Vec<(String, String)> {
    replica
        .prepare("SELECT type, state FROM Conflict ORDER BY type, state")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn resolved(kind: &str) -> (String, String) {
    (kind.to_owned(), "resolved".to_owned())
}

fn paid(replica: &Replica, sale: &str) -> f64 {
    replica.value("Sale", sale, "paidAmount")
}

#[derive(Debug, PartialEq)]
struct Outcome {
    conflicts: Vec<(String, String)>,
    paid: f64,
    entries: Vec<Entry>,
}

fn outcome(replica: &Replica, sale: &str) -> Outcome {
    Outcome {
        conflicts: conflicts(replica),
        paid: paid(replica, sale),
        entries: entries(replica, sale),
    }
}

fn resolve(world: &World, resolving: &Resolving) {
    let admin = &world.admins[0];
    resolving
        .check(&world.dbs[0], admin)
        .expect("a valid resolution");
    resolving.store(&world.dbs[0], admin);
    world.merge();
}

fn refused(replica: &Replica, user: &str, resolving: &Resolving, reason: &str) {
    let error = resolving.check(replica, user).expect_err("accepted");
    let detail = error.internal_detail().unwrap_or_default();
    assert!(detail.contains(reason), "refused for `{detail}`");
}

// ---- paid more than the total -------------------------------------------------------------------

/// A sale of one unit (2.00) that holds payments of 1.00 and 4.00.
fn above_total() -> (World, Built) {
    let world = World::new(2);
    let built = world.payment_range(0);
    assert_eq!(paid(&world.dbs[0], &built.scope_id), 5.0);
    (world, built)
}

fn remove_choice(world: &World, built: &Built, payments: &[(&str, i64)]) -> Resolving {
    let ids: Vec<&str> = payments.iter().map(|(id, _)| *id).collect();
    let mut resolving = Resolving::of(
        &world.dbs[0],
        &built.id,
        json!({"kind": "remove", "payments": ids}),
    );
    resolving.ops = payments
        .iter()
        .map(|(id, cents)| removal(&built.scope_id, id, *cents))
        .collect();
    resolving
}

#[test]
fn a_removed_payment_stays_in_the_history_beside_its_opposite_entry() {
    let (world, built) = above_total();
    let sale = built.scope_id.clone();
    let twice = payment_of(&world.dbs[0], &sale, 400);

    resolve(&world, &remove_choice(&world, &built, &[(&twice, 400)]));

    assert_eq!(
        outcome(&world.dbs[0], &sale),
        Outcome {
            conflicts: vec![resolved("payment_range")],
            paid: 1.0,
            entries: vec![
                (
                    -400,
                    Some("removed".to_owned()),
                    Some(built.id.clone()),
                    Some(twice),
                ),
                plain(100),
                plain(400),
            ],
        }
    );
}

#[test]
fn a_payment_is_removed_once_only() {
    let (world, built) = above_total();
    let replica = &world.dbs[0];
    let admin = &world.admins[0];
    let twice = payment_of(replica, &built.scope_id, 400);

    // Twice in one choice.
    refused(
        replica,
        admin,
        &remove_choice(&world, &built, &[(&twice, 400), (&twice, 400)]),
        "a payment removed twice",
    );

    // And again by a later decision.
    let mut again = remove_choice(&world, &built, &[(&twice, 400)]);
    again.check(replica, admin).expect("the first removal");
    again.store(replica, admin);
    again.round = 2;
    refused(replica, admin, &again, "a payment removed already");
}

#[test]
fn money_returned_is_an_entry_of_its_own() {
    let (world, built) = above_total();
    let sale = built.scope_id.clone();
    let mut resolving = Resolving::of(&world.dbs[0], &built.id, json!({"kind": "returned"}));
    resolving.ops = vec![returned(&sale, 300)];

    resolve(&world, &resolving);

    assert_eq!(
        outcome(&world.dbs[0], &sale),
        Outcome {
            conflicts: vec![resolved("payment_range")],
            paid: 2.0,
            entries: vec![
                (
                    -300,
                    Some("returned".to_owned()),
                    Some(built.id.clone()),
                    None,
                ),
                plain(100),
                plain(400),
            ],
        }
    );
}

// ---- paid less than zero ------------------------------------------------------------------------

/// Database 0 (A) and database 2 (C) hold a sale paid -1.00: A set the paid amount from 1.00 to 0,
/// and a payment change of database 1 was altered to an old payment of -1.00, as
/// `row_payments_below_zero` of `sync_conflicts.rs` does. Database 1 is never used again.
struct Below {
    world: World,
    sale: String,
    conflict: String,
}

impl Below {
    fn new() -> Self {
        let world = World::new(3);
        let place = world.inventories[0].clone();
        let shop = world.product(0);
        let sale = sales::create(&world.dbs[0], &place, &sale_input(&shop, 3, 1.0))
            .unwrap()
            .id;
        world.merge();
        let [a, b, c] = [&world.dbs[0], &world.dbs[1], &world.dbs[2]];
        sales::update_with_items(a, &place, &sale, &sale_input(&shop, 3, 0.0)).unwrap();
        tick();
        let before = b.lines();
        pay(b, &world.admins[1], &sale, 1.0);
        let altered: Vec<Vec<u8>> = b
            .lines()
            .into_iter()
            .filter(|line| !before.contains(line))
            .map(|line| {
                let mut change = envelope(&line);
                let payment = change["body"]["ops"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|op| op["op"] == "payment")
                    .unwrap();
                payment["cents"] = json!(-100);
                payment["kind"] = json!("before_upgrade");
                serde_json::to_vec(&change).unwrap()
            })
            .collect();
        assert_eq!(a.receive_lines(b, &altered).applied, 1);
        converge(&[a, c]);
        assert_converged(&[a, c]);
        tick();
        assert_eq!(paid(a, &sale), -1.0);
        let conflict = a
            .query_row(
                "SELECT id FROM Conflict WHERE type = 'payment_range' AND scopeId = ?1",
                [&sale],
                |row| row.get(0),
            )
            .unwrap();
        Self {
            world,
            sale,
            conflict,
        }
    }

    fn resolve(&self, resolving: &Resolving) {
        let [a, c] = [&self.world.dbs[0], &self.world.dbs[2]];
        let admin = &self.world.admins[0];
        resolving.check(a, admin).expect("a valid resolution");
        resolving.store(a, admin);
        converge(&[a, c]);
        assert_converged(&[a, c]);
    }
}

#[test]
fn a_correction_recorded_twice_is_removed_from_a_paid_amount_below_0() {
    let below = Below::new();
    let replica = &below.world.dbs[0];
    let wrong = payment_of(replica, &below.sale, -100);
    let mut before = entries(replica, &below.sale);
    let mut resolving = Resolving::of(
        replica,
        &below.conflict,
        json!({"kind": "remove", "payments": [wrong]}),
    );
    // The correction of -1.00 by the other device is the one altered in: two are equal.
    resolving.ops = vec![removal(&below.sale, &wrong, -100)];

    below.resolve(&resolving);

    before.push((
        100,
        Some("removed".to_owned()),
        Some(below.conflict.clone()),
        Some(wrong),
    ));
    before.sort();
    assert_eq!(
        outcome(&below.world.dbs[0], &below.sale),
        Outcome {
            conflicts: vec![resolved("payment_range")],
            paid: 0.0,
            entries: before,
        }
    );
}

#[test]
fn the_right_amount_is_entered_for_a_paid_amount_below_0() {
    let below = Below::new();
    let replica = &below.world.dbs[0];
    let mut resolving = Resolving::of(
        replica,
        &below.conflict,
        json!({"kind": "amount", "cents": 50}),
    );
    // Database 1's altered payment is no correction of the paid amount, so it is not replaced.
    let altered = below.world.dbs[1].device_id();
    let mut replaces = resolving.side_writes(None);
    replaces.retain(|write| write[0] != altered.as_str());
    let created = creation(replica, &below.sale);
    if !replaces.contains(&created) {
        replaces.push(created);
    }
    resolving.ops = vec![json!({
        "op": "payment", "id": "", "saleId": below.sale, "cents": 150, "kind": "correction",
        "createdAt": AT, "replaces": replaces,
    })];

    below.resolve(&resolving);

    let replica = &below.world.dbs[0];
    assert_eq!(
        (conflicts(replica), paid(replica, &below.sale)),
        (vec![resolved("payment_range")], 0.5)
    );
}

/// A `returned` entry only takes money off, so it can't raise a paid amount that is below 0. That
/// none is recorded there at all (data-model.md "Rules" 4) is for the device to check.
#[test]
fn a_returned_entry_cannot_raise_a_paid_amount_below_0() {
    let below = Below::new();
    let replica = &below.world.dbs[0];
    let mut resolving = Resolving::of(replica, &below.conflict, json!({"kind": "returned"}));
    resolving.ops = vec![returned(&below.sale, -100)];
    refused(
        replica,
        &below.world.admins[0],
        &resolving,
        "a payment returned must be below 0",
    );
}

// ---- a paid sale in a shortage ------------------------------------------------------------------

/// A batch of 4 that two databases sold 3 units of at once, each sale paid in full (6.00): 2 units
/// are missing.
struct PaidShortage {
    world: World,
    shop: Shop,
    sales: [String; 2],
    conflict: String,
}

impl PaidShortage {
    fn new() -> Self {
        let world = World::new(2);
        let place = world.inventories[0].clone();
        let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 4);
        world.merge();
        let sales = [0, 1].map(|database| {
            let input = sale_input(&shop.as_user(&world.admins[database]), 3, 6.0);
            let sale = sales::create(&world.dbs[database], &place, &input)
                .unwrap()
                .id;
            tick();
            sale
        });
        world.merge();
        let conflict = world.dbs[0]
            .query_row(
                "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
                [&shop.batch],
                |row| row.get(0),
            )
            .unwrap();
        Self {
            world,
            shop,
            sales,
            conflict,
        }
    }

    fn cover(&self, parts: Vec<Value>, money: Option<Value>) -> Resolving {
        let mut choice = json!({"kind": "cover", "parts": parts});
        if let Some(money) = money {
            choice["also"] = json!({"money": money});
        }
        let mut resolving = Resolving::of(&self.world.dbs[0], &self.conflict, choice);
        resolving.covers = json!({ self.shop.batch.clone(): 2 });
        resolving
    }

    fn quantity(&self) -> i64 {
        self.world.dbs[0].value("ProductBatch", &self.shop.batch, "quantity")
    }
}

#[test]
fn a_paid_sale_that_is_reduced_has_the_extra_money_returned() {
    let short = PaidShortage::new();
    let [other, sale] = short.sales.clone();
    let batch = short.shop.batch.clone();
    let replica = &short.world.dbs[0];
    let mut resolving = short.cover(
        vec![json!({"how": "reduce", "saleId": sale, "batchId": batch, "units": 2})],
        Some(json!({ sale.clone(): "returned" })),
    );
    resolving.ops = vec![
        json!({"op": "items", "type": "Sale", "id": sale,
            "lines": [{"id": "", "productId": short.shop.product, "batchId": batch,
                       "quantity": 1, "unitPrice": PRICE}],
            "movements": [movement(&batch, 2, "sale_edited", &sale)],
            "replaces": [creation(replica, &sale)]}),
        returned(&sale, 400),
    ];

    resolve(&short.world, &resolving);

    let replica = &short.world.dbs[0];
    assert_eq!(
        (
            conflicts(replica),
            short.quantity(),
            paid(replica, &sale),
            entries(replica, &sale),
            paid(replica, &other),
        ),
        (
            vec![resolved("shortage")],
            0,
            2.0,
            vec![
                (
                    -400,
                    Some("returned".to_owned()),
                    Some(short.conflict.clone()),
                    None,
                ),
                plain(600),
            ],
            6.0,
        )
    );
}

/// FR-043: a cancelled sale's payments are treated as those of a sale deleted in normal work.
#[test]
fn a_cancelled_paid_sale_takes_its_payments_with_it_as_a_delete_does() {
    let short = PaidShortage::new();
    let [other, sale] = short.sales.clone();
    let batch = short.shop.batch.clone();
    // What a normal delete leaves, on a copy that is thrown away.
    let twin = short.world.dbs[0].copy();
    sales::delete(&twin, &sale, &short.shop.user).unwrap();
    let deleted = (entries(&twin, &sale), entries(&twin, &other));
    let mut resolving = short.cover(vec![json!({"how": "cancel", "saleId": sale})], None);
    resolving.ops = vec![json!({"op": "delete", "type": "Sale", "id": sale,
        "movements": [movement(&batch, 3, "sale_deleted", &sale)]})];

    resolve(&short.world, &resolving);

    let replica = &short.world.dbs[0];
    let gone = replica
        .query_row("SELECT 1 FROM Sale WHERE id = ?1", [&sale], |_| Ok(()))
        .is_err();
    assert_eq!(
        (
            conflicts(replica),
            gone,
            short.quantity(),
            (entries(replica, &sale), entries(replica, &other)),
        ),
        // 3 units come back for 2 that were missing.
        (vec![resolved("shortage")], true, 1, deleted)
    );
}
