#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T037 to T039 and T041: how a version 2 resolution is replayed. Stock and money choices as
//! a whole are tested in `resolution_stock.rs` and `resolution_money.rs`.

mod common;

use inventory_management::conflicts::effects::{Choice, FieldValue, LineInput};
use inventory_management::conflicts::{history, view, HistorySource};
use inventory_management::customers::repo as customers;
use inventory_management::inventories::repo as inventories;
use inventory_management::products::repo as products;
use inventory_management::products::ProductBatchInput;
use inventory_management::sales::{write as sales, SaleInput, SaleLineInput};
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::users::repo as users;
use serde_json::{json, Value};

use common::sync::{
    assert_converged, assert_invariants, converge, envelope, exchange, now_ms, tick, Built,
    Replica, Resolving, Shop, World, PRICE, STOCK,
};

const AT: &str = "2026-06-10T20:30:00.000Z";

/// A `[device, seq]`: the latest change of `replica`'s own.
fn last_write(replica: &Replica) -> Value {
    let (device, seq): (String, i64) = replica
        .query_row(
            "SELECT d.deviceId, c.seq FROM \"Change\" c JOIN Device d ON d.localId = c.device
             JOIN DeviceSelf s ON s.device = c.device ORDER BY c.seq DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    json!([device, seq])
}

/// The one of `replica`'s writes among the sides.
fn side_of(replica: &Replica, resolving: &Resolving) -> Value {
    let device = replica.device_id();
    resolving
        .side_writes(None)
        .into_iter()
        .rfind(|write| write[0] == device.as_str())
        .expect("a side of this device")
}

fn count_stock(replica: &Replica, shop: &Shop, user: &str, quantity: i32) {
    let input = ProductBatchInput {
        id: Some(shop.batch.clone()),
        product_id: Some(shop.product.clone()),
        name: None,
        description: None,
        unit_price: Some(PRICE),
        is_expirable: Some(false),
        quantity,
        production_date: None,
        expiration_date: None,
        user_id: user.to_owned(),
        note: None,
    };
    products::update(replica, &shop.batch, &input).unwrap();
}

fn pick(record_type: &str, id: &str, field: &str, write: &Value) -> Value {
    json!({"op": "pick", "type": record_type, "id": id, "field": field, "write": write})
}

fn keep_side(
    replica: &Replica,
    conflict: &str,
    record_type: &str,
    id: &str,
    side: &Value,
) -> Resolving {
    let mut resolving = Resolving::of(
        replica,
        conflict,
        json!({"kind": "keep_side", "write": side}),
    );
    let field: String = replica
        .query_row(
            "SELECT field FROM Conflict WHERE id = ?1",
            [conflict],
            |row| row.get(0),
        )
        .unwrap();
    resolving.ops = vec![pick(record_type, id, &field, side)];
    resolving
}

fn resolve(world: &World, database: usize, resolving: &Resolving) {
    let admin = &world.admins[database];
    resolving
        .check(&world.dbs[database], admin)
        .expect("a valid resolution");
    resolving.store(&world.dbs[database], admin);
}

fn state_of(replica: &Replica, conflict: &str) -> String {
    replica
        .query_row(
            "SELECT state FROM Conflict WHERE id = ?1",
            [conflict],
            |row| row.get(0),
        )
        .unwrap()
}

fn open_of(replica: &Replica, kind: &str) -> i64 {
    replica
        .query_row(
            "SELECT COUNT(*) FROM Conflict WHERE type = ?1 AND state = 'open'",
            [kind],
            |row| row.get(0),
        )
        .unwrap()
}

fn quantity(replica: &Replica, batch: &str) -> i64 {
    replica.value("ProductBatch", batch, "quantity")
}

/// The `(state, choice, round)` of every decision about `conflict`, in agreed order.
fn decisions(replica: &Replica, conflict: &str) -> Vec<(String, String, i64)> {
    replica
        .prepare(
            "SELECT x.state, x.choice, x.round FROM Decision x
             JOIN \"Change\" c ON c.device = x.device AND c.seq = x.seq
             JOIN Device d ON d.localId = c.device
             WHERE x.conflictId = ?1 ORDER BY c.clockMs, c.counter, d.deviceId",
        )
        .unwrap()
        .query_map([conflict], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn decided(state: &str, choice: &str) -> (String, String, i64) {
    (state.to_owned(), choice.to_owned(), 1)
}

/// The `set` that gives a customer `address`, replacing every side.
fn address_resolution(
    replica: &Replica,
    conflict: &str,
    customer: &str,
    address: &str,
) -> Resolving {
    let mut resolving = Resolving::of(
        replica,
        conflict,
        json!({"kind": "value", "value": address}),
    );
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![json!({"op": "set", "type": "Customer", "id": customer,
        "fields": {"address": {"value": address, "replaces": replaces}}})];
    resolving
}

/// Writes something of no concern on `database`, so that its next change is later in agreed order
/// than all so far.
fn later(world: &World, database: usize) {
    tick();
    world.dbs[database].customer_at(
        now_ms(),
        &world.admins[database],
        &uuid::Uuid::new_v4().to_string(),
    );
}

// ---- Decision -----------------------------------------------------------------------------------

#[test]
fn a_decision_is_listed_with_what_it_is_about_on_every_database() {
    let world = World::new(2);
    let built = world.field(0);
    let replica = &world.dbs[0];
    let resolving = address_resolution(replica, &built.id, &built.scope_id, "Nile St");
    let key = resolving.key();

    resolve(&world, 0, &resolving);
    let write = last_write(replica);
    world.merge();

    for replica in &world.dbs {
        type Row = (
            (String, i64),
            (i64, String, String, String, String, String),
            (Option<String>, String, String),
        );
        let row: Row = replica
            .query_row(
                "SELECT d.deviceId, x.seq, x.round, x.decisionKey, x.type, x.field, x.recordType,
                     x.recordId, x.inventoryId, x.choice, x.state
                 FROM Decision x JOIN Device d ON d.localId = x.device WHERE x.conflictId = ?1",
                [&built.id],
                |row| {
                    Ok((
                        (row.get(0)?, row.get(1)?),
                        (
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                            row.get(7)?,
                        ),
                        (row.get(8)?, row.get(9)?, row.get(10)?),
                    ))
                },
            )
            .unwrap();
        assert_eq!(json!([row.0 .0, row.0 .1]), write);
        assert_eq!(
            row.1,
            (
                1,
                key.clone(),
                "field".to_owned(),
                "address".to_owned(),
                "Customer".to_owned(),
                built.scope_id.clone(),
            )
        );
        assert_eq!(
            row.2,
            (
                built.inventory_id.clone(),
                "value".to_owned(),
                "applied".to_owned()
            )
        );
        assert_eq!(state_of(replica, &built.id), "resolved");
        assert_eq!(
            replica.value::<String>("Customer", &built.scope_id, "address"),
            "Nile St"
        );
    }
}

#[test]
fn the_same_decision_made_twice_counts_once() {
    let world = World::new(2);
    let built = world.field(0);
    for database in [0, 1] {
        let resolving =
            address_resolution(&world.dbs[database], &built.id, &built.scope_id, "Nile St");
        resolve(&world, database, &resolving);
        later(&world, 1);
    }
    world.merge();

    assert_eq!(
        decisions(&world.dbs[0], &built.id),
        vec![decided("applied", "value"), decided("same", "value")]
    );
    assert_eq!(state_of(&world.dbs[0], &built.id), "resolved");
    assert_eq!(open_of(&world.dbs[0], "resolution"), 0);
}

#[test]
fn a_different_decision_made_at_the_same_time_is_held() {
    let world = World::new(2);
    let built = world.field(0);
    for (database, address) in [(0, "Nile St"), (1, "Port Rd")] {
        let resolving =
            address_resolution(&world.dbs[database], &built.id, &built.scope_id, address);
        resolve(&world, database, &resolving);
        later(&world, 1);
    }
    world.merge();

    let replica = &world.dbs[0];
    assert_eq!(
        decisions(replica, &built.id),
        vec![decided("applied", "value"), decided("held", "value")]
    );
    assert_eq!(
        replica.value::<String>("Customer", &built.scope_id, "address"),
        "Nile St"
    );
    assert_eq!(open_of(replica, "resolution"), 1);
}

#[test]
fn a_version_1_resolution_is_listed_as_legacy() {
    let world = World::new(2);
    let built = world.field(0);

    world.resolve(0, &built.id, "Nile St");
    world.merge();

    assert_eq!(
        decisions(&world.dbs[0], &built.id),
        vec![decided("applied", "legacy")]
    );
}

// ---- pick and count corrections -----------------------------------------------------------------

/// The stock count of database 1, which does not apply, is chosen.
#[test]
fn the_other_count_applies_when_it_is_picked() {
    let world = World::new(2);
    let built = world.count_correction(0);
    let replica = &world.dbs[0];
    assert_eq!(quantity(replica, &built.scope_id), 90);
    let other = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let side = side_of(&world.dbs[1], &other);

    resolve(
        &world,
        0,
        &keep_side(replica, &built.id, "ProductBatch", &built.scope_id, &side),
    );
    world.merge();

    assert_eq!(quantity(replica, &built.scope_id), 80);
    assert_eq!(state_of(replica, &built.id), "resolved");
    assert_eq!(open_of(replica, "count_correction"), 0);
}

#[test]
fn a_later_pick_replaces_an_earlier_one_once_a_new_count_arrived() {
    let world = World::new(3);
    let shop = world.product(0);
    let batch = shop.batch.clone();
    for (database, counted) in [(0, 90), (1, 80), (2, 70)] {
        count_stock(
            &world.dbs[database],
            &shop,
            &world.admins[database],
            counted,
        );
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let replica = &world.dbs[0];
    let conflict: String = replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'count_correction' AND scopeId = ?1",
            [&batch],
            |row| row.get(0),
        )
        .unwrap();
    let probe = Resolving::of(replica, &conflict, json!({"kind": "keep"}));
    let side = side_of(&world.dbs[1], &probe);
    resolve(
        &world,
        0,
        &keep_side(replica, &conflict, "ProductBatch", &batch, &side),
    );
    tick();

    world.merge();
    // The count it had not seen is held, and the picked one still applies.
    assert_eq!(quantity(replica, &batch), 80);
    assert_eq!(state_of(replica, &conflict), "open");

    let probe = Resolving::of(replica, &conflict, json!({"kind": "keep"}));
    let side = side_of(&world.dbs[2], &probe);
    let mut again = keep_side(replica, &conflict, "ProductBatch", &batch, &side);
    again.round = 2;
    resolve(&world, 0, &again);
    world.merge();

    assert_eq!(quantity(replica, &batch), 70);
    assert_eq!(state_of(replica, &conflict), "resolved");
    assert_eq!(
        decisions(replica, &conflict)
            .into_iter()
            .map(|(state, _, round)| (state, round))
            .collect::<Vec<_>>(),
        vec![("applied".to_owned(), 1), ("applied".to_owned(), 2)]
    );
}

/// Three concurrent counts, of which database 0 first holds two: 90 (its own, which applies) and 80.
struct ThreeCounts {
    world: World,
    batch: String,
    conflict: String,
    /// The count of each database.
    writes: [Value; 3],
}

impl ThreeCounts {
    fn new() -> Self {
        let world = World::new(3);
        let shop = world.product(0);
        let batch = shop.batch.clone();
        let writes = [(0, 90), (1, 80), (2, 70)].map(|(database, counted)| {
            let admin = &world.admins[database];
            count_stock(&world.dbs[database], &shop, admin, counted);
            tick();
            last_write(&world.dbs[database])
        });
        converge(&[&world.dbs[0], &world.dbs[1]]);
        let conflict = world.dbs[0]
            .query_row(
                "SELECT id FROM Conflict WHERE type = 'count_correction' AND scopeId = ?1",
                [&batch],
                |row| row.get(0),
            )
            .unwrap();
        Self {
            world,
            batch,
            conflict,
            writes,
        }
    }

    fn pick(&self, side: usize, round: u64) {
        let replica = &self.world.dbs[0];
        let mut resolving = keep_side(
            replica,
            &self.conflict,
            "ProductBatch",
            &self.batch,
            &self.writes[side],
        );
        resolving.round = round;
        resolve(&self.world, 0, &resolving);
    }

    /// Enters `count`, `change` more than what applies.
    fn recount(&self, count: i64, change: i64, round: u64) {
        let replica = &self.world.dbs[0];
        let choice = json!({"kind": "count", "count": count});
        let mut resolving = Resolving::of(replica, &self.conflict, choice);
        resolving.round = round;
        let replaces = resolving.side_writes(None);
        resolving.ops = vec![json!({"op": "movement", "id": "", "batchId": self.batch,
            "change": change, "kind": "stock_correction", "createdAt": AT,
            "beforeUpgrade": false, "purpose": "recount", "replaces": replaces})];
        resolve(&self.world, 0, &resolving);
    }
}

#[test]
fn a_side_picked_after_a_count_was_entered_applies_without_it() {
    let counts = ThreeCounts::new();
    let replica = &counts.world.dbs[0];
    counts.recount(85, -5, 1);
    counts.world.merge();
    assert_eq!(quantity(replica, &counts.batch), 85);

    counts.pick(0, 2);
    counts.world.merge();

    assert_eq!(quantity(replica, &counts.batch), 90);
    assert_eq!(state_of(replica, &counts.conflict), "resolved");
}

#[test]
fn a_count_entered_after_a_pick_is_what_the_conflict_lists_as_applied() {
    let counts = ThreeCounts::new();
    let replica = &counts.world.dbs[0];
    counts.pick(1, 1);
    counts.world.merge();

    counts.recount(75, -5, 2);
    let entered = last_write(replica);
    counts.world.merge();

    assert_eq!(quantity(replica, &counts.batch), 75);
    let applied: (String, i64) = replica
        .query_row(
            "SELECT d.deviceId, p.seq FROM ConflictPart p JOIN Device d ON d.localId = p.device
             WHERE p.conflictId = ?1 AND p.role = 'applied'",
            [&counts.conflict],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(json!([applied.0, applied.1]), entered);
}

#[test]
fn a_count_entered_while_resolving_applies_and_is_marked_as_one() {
    let world = World::new(2);
    let built = world.count_correction(0);
    let batch = built.scope_id.clone();
    let replica = &world.dbs[0];
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "count", "count": 85}));
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![
        json!({"op": "movement", "id": "", "batchId": batch, "change": -5,
        "kind": "stock_correction", "createdAt": AT, "beforeUpgrade": false,
        "purpose": "recount", "replaces": replaces}),
    ];

    resolve(&world, 0, &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(quantity(replica, &batch), 85);
        assert_eq!(state_of(replica, &built.id), "resolved");
        let marks: (i64, Option<String>, Option<String>) = replica
            .query_row(
                "SELECT change, purpose, conflictId FROM StockMovement
                 WHERE batchId = ?1 AND conflictId IS NOT NULL",
                [&batch],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            marks,
            (-5, Some("recount".to_owned()), Some(built.id.clone()))
        );
    }
    // A second rebuild finds the marked rows as the log holds them.
    rebuild_all(replica).unwrap();
    rebuild_all(replica).unwrap();

    // A later count is no new conflict.
    let shop = world.shop(0, 1);
    let shop = Shop {
        user: shop.user,
        customer: shop.customer,
        provider: shop.provider,
        product: replica.value("ProductBatch", &batch, "productId"),
        batch: batch.clone(),
    };
    count_stock(&world.dbs[1], &shop, &world.admins[1], 60);
    world.merge();
    assert_eq!(quantity(replica, &batch), 60);
    assert_eq!(state_of(replica, &built.id), "resolved");
}

#[test]
fn the_other_items_apply_with_their_stock_when_picked() {
    let world = World::new(2);
    let built = world.items(0);
    let sale = built.scope_id.clone();
    let replica = &world.dbs[0];
    let lines = |replica: &Replica| -> (i64, String) {
        replica
            .query_row(
                "SELECT quantity, batchId FROM SaleItem WHERE saleId = ?1",
                [&sale],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    let (sold, batch) = lines(replica);
    assert_eq!((sold, quantity(replica, &batch)), (1, 99));
    let probe = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let side = side_of(&world.dbs[1], &probe);

    resolve(
        &world,
        0,
        &keep_side(replica, &built.id, "Sale", &sale, &side),
    );
    world.merge();

    for replica in &world.dbs {
        assert_eq!(lines(replica).0, 2);
        assert_eq!(quantity(replica, &batch), 98);
        assert_eq!(state_of(replica, &built.id), "resolved");
    }
}

/// Both databases changed the lines and the paid amount at once: the picked lines bring their payment.
#[test]
fn picked_items_apply_with_the_payment_their_edit_made() {
    let world = World::new(2);
    let shop = world.product(0);
    let place = world.inventories[0].clone();
    let input = |quantity: i32, paid: f64, user: &str| SaleInput {
        user_id: user.to_owned(),
        paid_amount: paid,
        discount: None,
        date: AT.to_owned(),
        pay_due_date: AT.to_owned(),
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
    };
    let sale = sales::create(&world.dbs[0], &place, &input(5, 0.0, &world.admins[0]))
        .unwrap()
        .id;
    world.merge();
    for (database, quantity, paid) in [(0, 3, 1.0), (1, 4, 2.0)] {
        let edit = input(quantity, paid, &world.admins[database]);
        sales::update_with_items(&world.dbs[database], &place, &sale, &edit).unwrap();
        later(&world, 1);
    }
    world.merge();
    let replica = &world.dbs[0];
    let conflict: String = replica
        .query_row("SELECT id FROM Conflict WHERE type = 'items'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let held = |replica: &Replica| -> (f64, i64) {
        (
            replica.value("Sale", &sale, "paidAmount"),
            replica
                .query_row(
                    "SELECT quantity FROM SaleItem WHERE saleId = ?1",
                    [&sale],
                    |row| row.get(0),
                )
                .unwrap(),
        )
    };
    assert_eq!(held(replica), (1.0, 3));
    let probe = Resolving::of(replica, &conflict, json!({"kind": "keep"}));
    let side = side_of(&world.dbs[1], &probe);

    resolve(
        &world,
        0,
        &keep_side(replica, &conflict, "Sale", &sale, &side),
    );
    world.merge();

    assert_eq!(held(replica), (2.0, 4));
    assert_eq!(quantity(replica, &shop.batch), 96);
    assert_eq!(state_of(replica, &conflict), "resolved");
}

#[test]
fn the_other_paid_amount_applies_when_it_is_picked() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    let replica = &world.dbs[0];
    let paid = |replica: &Replica| replica.value::<f64>("Sale", &built.scope_id, "paidAmount");
    assert_eq!(paid(replica), 3.0);
    let probe = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let side = side_of(&world.dbs[1], &probe);

    resolve(
        &world,
        0,
        &keep_side(replica, &built.id, "Sale", &built.scope_id, &side),
    );
    world.merge();

    assert_eq!(paid(replica), 5.0);
    assert_eq!(state_of(replica, &built.id), "resolved");
}

#[test]
fn an_amount_entered_while_resolving_applies() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    let replica = &world.dbs[0];
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "amount", "cents": 400}));
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![json!({"op": "payment", "id": "", "saleId": built.scope_id,
        "cents": 100, "kind": "correction", "createdAt": AT, "replaces": replaces})];

    resolve(&world, 0, &resolving);
    world.merge();

    assert_eq!(
        replica.value::<f64>("Sale", &built.scope_id, "paidAmount"),
        4.0
    );
    assert_eq!(state_of(replica, &built.id), "resolved");
}

// ---- removed payments ---------------------------------------------------------------------------

fn payment_of(replica: &Replica, sale: &str, cents: i64) -> String {
    replica
        .query_row(
            "SELECT id FROM Payment WHERE saleId = ?1 AND amountCents = ?2",
            rusqlite::params![sale, cents],
            |row| row.get(0),
        )
        .unwrap()
}

fn removal(world: &World, database: usize, conflict: &str, sale: &str, payment: &str) -> Resolving {
    let mut resolving = Resolving::of(
        &world.dbs[database],
        conflict,
        json!({"kind": "remove", "payments": [payment]}),
    );
    resolving.ops = vec![
        json!({"op": "payment", "id": "", "saleId": sale, "cents": -400,
        "kind": "correction", "createdAt": AT, "purpose": "removed", "removes": payment}),
    ];
    resolving
}

#[test]
fn a_removed_payment_leaves_the_conflict_listed_with_its_sides_and_marked_entry() {
    let world = World::new(2);
    let built = world.payment_range(0);
    let sale = built.scope_id.clone();
    let replica = &world.dbs[0];
    let payment = payment_of(replica, &sale, 400);

    resolve(&world, 0, &removal(&world, 0, &built.id, &sale, &payment));
    world.merge();

    for replica in &world.dbs {
        assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 1.0);
        assert_eq!(state_of(replica, &built.id), "resolved");
        let marks: (String, String, String) = replica
            .query_row(
                "SELECT purpose, conflictId, removesId FROM Payment
                 WHERE saleId = ?1 AND amountCents = -400",
                [&sale],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            marks,
            ("removed".to_owned(), built.id.clone(), payment.clone())
        );
    }
}

/// The validator refuses a second removal, but two made at once elsewhere can still arrive: a payment
/// is taken back once (data-model.md "Rules" 3).
#[test]
fn a_second_removal_of_a_payment_is_not_counted() {
    let world = World::new(2);
    let built = world.payment_range(0);
    let sale = built.scope_id.clone();
    let replica = &world.dbs[0];
    let payment = payment_of(replica, &sale, 400);
    let mut second = removal(&world, 0, &built.id, &sale, &payment);
    resolve(&world, 0, &second);
    tick();

    // Not exchanged: the other database would refuse it.
    second.round = 2;
    second.store(replica, &world.admins[0]);

    assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 1.0);
}

/// A payment that does not count has nothing to take back.
#[test]
fn the_removal_of_a_held_payment_is_not_counted() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    let sale = built.scope_id.clone();
    let replica = &world.dbs[0];
    assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 3.0);
    // The correction of database 1, from 1.00 to 5.00, is held.
    let held = payment_of(replica, &sale, 400);
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    resolving.ops = vec![
        json!({"op": "payment", "id": "", "saleId": sale, "cents": -400,
        "kind": "correction", "createdAt": AT, "purpose": "removed", "removes": held}),
    ];

    // Not exchanged: the other database would refuse it.
    resolving.store(replica, &world.admins[0]);

    assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 3.0);
}

// ---- restore (T042) -----------------------------------------------------------------------------

fn exists(replica: &Replica, table: &str, id: &str) -> bool {
    replica
        .query_row(
            &format!("SELECT COUNT(*) FROM \"{table}\" WHERE id = ?1"),
            [id],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
        == 1
}

/// Brings inventory `gone` back and deletes `kept` instead.
fn swap(replica: &Replica, conflict: &str, gone: &str, kept: &str) -> Resolving {
    let mut resolving = Resolving::of(
        replica,
        conflict,
        json!({"kind": "swap", "inventory": gone}),
    );
    let deletes = resolving.side_writes(Some(gone));
    resolving.ops = vec![
        json!({"op": "restore", "type": "Inventory", "id": gone, "deletes": deletes}),
        json!({"op": "delete", "type": "Inventory", "id": kept, "movements": []}),
    ];
    resolving
}

/// R8: the restore is seen before the delete, so the rule for the last inventory allows it.
#[test]
fn a_swap_brings_the_other_inventory_back_with_its_contents() {
    let world = World::new(2);
    let [gone, kept] = [0, 1].map(|at| world.inventories[at].clone());
    let customer = world.dbs[0].customer_in(&gone, now_ms(), &world.admins[0], None);
    world.merge();
    let built = world.last_inventory();
    let replica = &world.dbs[0];
    assert!(!exists(replica, "Inventory", &gone));

    resolve(&world, 0, &swap(replica, &built.id, &gone, &kept));
    world.merge();

    for replica in &world.dbs {
        assert_eq!(
            (
                exists(replica, "Inventory", &gone),
                exists(replica, "Customer", &customer),
                exists(replica, "Inventory", &kept),
            ),
            (true, true, false)
        );
        assert_eq!(state_of(replica, &built.id), "resolved");
        assert_eq!(
            (
                open_of(replica, "edit_delete"),
                open_of(replica, "add_delete")
            ),
            (0, 0)
        );
    }
}

/// A delete the restore had not seen still counts, as a new delete conflict or by applying.
#[test]
fn a_delete_the_restore_had_not_seen_still_conflicts() {
    let world = World::new(3);
    let [gone, kept] = [0, 1].map(|at| world.inventories[at].clone());
    // Database 2 deletes the same inventory as database 0, and only database 2 knows of it.
    inventories::delete(&world.dbs[2], &gone, &world.admins[2]).unwrap();
    tick();
    for database in [0, 1] {
        inventories::delete(
            &world.dbs[database],
            &world.inventories[database],
            &world.admins[database],
        )
        .unwrap();
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let replica = &world.dbs[0];
    let conflict: String = replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'last_inventory'",
            [],
            |row| row.get(0),
        )
        .unwrap();

    resolve(&world, 0, &swap(replica, &conflict, &gone, &kept));
    world.merge();

    for replica in &world.dbs {
        // Held: the restore had not seen it.
        assert!(exists(replica, "Inventory", &gone));
        assert_eq!(open_of(replica, "edit_delete"), 1);
    }
}

// ---- assign (T043) ------------------------------------------------------------------------------

/// Gives the value to the record whose claim `keeper` names, and `other` to the other one.
fn assign(
    replica: &Replica,
    conflict: &str,
    column: &str,
    keeper: &str,
    others: &str,
    value: Value,
) -> Resolving {
    let (table, held): (String, String) = replica
        .query_row(
            "SELECT recordType, recordId FROM ConflictPart WHERE conflictId = ?1 AND role = 'held'",
            [conflict],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let applied: String = replica
        .query_row(
            "SELECT recordId FROM ConflictPart WHERE conflictId = ?1 AND role = 'applied'",
            [conflict],
            |row| row.get(0),
        )
        .unwrap();
    let (keeper, other) = if keeper == "held" {
        (held.clone(), applied.clone())
    } else {
        (applied.clone(), held.clone())
    };
    let mut resolving = Resolving::of(
        replica,
        conflict,
        json!({"kind": "assign", "keeper": keeper, "others": {other.clone(): value}}),
    );
    let set = |id: &str, value: &Value| {
        json!({"op": "set", "type": table, "id": id,
            "fields": {column: {"value": value, "replaces": resolving.side_writes(Some(id))}}})
    };
    let mut ops = vec![set(&other, &value)];
    if keeper == held {
        ops.push(set(&keeper, &json!(others)));
    }
    resolving.ops = ops;
    resolving
}

fn value_of(replica: &Replica, table: &str, id: &str, column: &str) -> Option<String> {
    replica.value(table, id, column)
}

fn assigns(built: fn(&World) -> common::sync::Built, table: &str, column: &str, keeper: &str) {
    let world = World::new(2);
    let built = built(&world);
    let replica = &world.dbs[0];
    // The value both claimed is what the applied record holds.
    let applied: String = replica
        .query_row(
            "SELECT recordId FROM ConflictPart WHERE conflictId = ?1 AND role = 'applied'",
            [&built.id],
            |row| row.get(0),
        )
        .unwrap();
    let claimed = value_of(replica, table, &applied, column).expect("the claimed value");
    let other_value = json!(format!("{claimed}-2"));
    let resolving = assign(replica, &built.id, column, keeper, &claimed, other_value);
    let keeper_id = resolving.choice["keeper"].as_str().unwrap().to_owned();

    resolve(&world, 0, &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(
            value_of(replica, table, &keeper_id, column),
            Some(claimed.clone())
        );
        assert_eq!(state_of(replica, &built.id), "resolved");
        let open: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM Conflict WHERE state <> 'resolved'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let blocked: i64 = replica
            .query_row("SELECT COUNT(*) FROM SignInBlock", [], |row| row.get(0))
            .unwrap();
        assert_eq!((open, blocked), (0, 0));
    }
}

#[test]
fn a_phone_is_assigned_to_the_record_that_was_held() {
    assigns(
        |world| world.duplicate_phone(0),
        "Customer",
        "phone",
        "held",
    );
}

#[test]
fn a_phone_stays_with_the_record_that_had_it() {
    assigns(
        |world| world.duplicate_phone(0),
        "Customer",
        "phone",
        "applied",
    );
}

#[test]
fn a_username_is_assigned_to_the_user_that_was_held() {
    assigns(World::duplicate_username, "User", "username", "held");
}

#[test]
fn a_username_stays_with_the_user_that_had_it() {
    assigns(World::duplicate_username, "User", "username", "applied");
}

#[test]
fn a_swap_that_lost_brings_nothing_back() {
    let world = World::new(2);
    let [gone, kept] = [0, 1].map(|at| world.inventories[at].clone());
    let built = world.last_inventory();
    let mut keep = Resolving::of(&world.dbs[1], &built.id, json!({"kind": "keep"}));
    keep.ops = Vec::new();

    resolve(&world, 1, &keep);
    tick();
    // So that database 0 writes later in agreed order than database 1 did.
    world.dbs[0].user_at(now_ms(), &world.admins[0], "later", "assistant");
    resolve(&world, 0, &swap(&world.dbs[0], &built.id, &gone, &kept));
    world.merge();
    for replica in &world.dbs {
        assert_eq!(
            (
                exists(replica, "Inventory", &gone),
                exists(replica, "Inventory", &kept)
            ),
            (false, true)
        );
        assert_eq!(open_of(replica, "resolution"), 1);
    }
}

/// The record of a `resolution` conflict is the same everywhere, also when the decision writes none
/// and each database numbers the devices in its own way.
#[test]
fn a_dispute_about_a_shortage_is_listed_the_same_everywhere() {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 6);
    world.merge();
    // Databases 1 and 2 each sell before hearing of the other, so each numbers itself first.
    let sell = |database: usize, quantity: i32| {
        let shop = shop.as_user(&world.admins[database]);
        let sale = world.dbs[database].sell_in(&place, &shop, &shop.customer, quantity);
        tick();
        sale
    };
    let first = sell(1, 6);
    let second = sell(2, 3);
    world.dbs[0].pull(&world.dbs[1]);
    world.dbs[0].pull(&world.dbs[2]);
    world.dbs[1].pull(&world.dbs[0]);
    // Unseen by those who decide, so the batch stays short.
    sell(2, 3);
    let batch = shop.batch.clone();
    let conflict: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let cover = |database: usize, part: Value, op: Value| {
        let choice = json!({"kind": "cover", "parts": [part]});
        let mut resolving = Resolving::of(&world.dbs[database], &conflict, choice);
        resolving.covers = json!({ batch.clone(): 3 });
        resolving.ops = vec![op];
        resolving
    };
    let handed = cover(
        0,
        json!({"how": "handed_over", "batchId": batch, "units": 3}),
        json!({"op": "movement", "id": "", "batchId": batch, "change": 3,
            "kind": "stock_correction", "purpose": "handed_over", "createdAt": AT,
            "beforeUpgrade": false}),
    );
    let cancelled = cover(
        1,
        json!({"how": "cancel", "saleId": second}),
        json!({"op": "delete", "type": "Sale", "id": second, "movements": [
            {"id": "", "batchId": batch, "change": 3, "kind": "sale_deleted",
             "saleId": second, "createdAt": AT, "beforeUpgrade": false}]}),
    );

    resolve(&world, 0, &handed);
    tick();
    world.dbs[1].user_at(now_ms(), &world.admins[1], "later", "assistant");
    resolve(&world, 1, &cancelled);
    assert_ne!(first, second);

    let all: Vec<&Replica> = world.dbs.iter().collect();
    converge(&all);
    assert_converged(&all);
    assert_eq!(open_of(&world.dbs[0], "resolution"), 1);
}

/// Its scope is the original's, also when the decisions together leave no shortage behind. A scope
/// that changed would change the conflict's ID, and leave the old row in one database.
#[test]
fn a_dispute_keeps_its_scope_when_the_shortage_is_gone() {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 6);
    world.merge();
    let sales = [0, 1, 2].map(|database| {
        let shop = shop.as_user(&world.admins[database]);
        let sale = world.dbs[database].sell_in(&place, &shop, &shop.customer, 3);
        tick();
        sale
    });
    world.merge();
    let batch = shop.batch.clone();
    let conflict: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let cancel = |database: usize| {
        let sale = &sales[database + 1];
        let part = json!({"how": "cancel", "saleId": sale});
        let choice = json!({"kind": "cover", "parts": [part]});
        let mut resolving = Resolving::of(&world.dbs[database], &conflict, choice);
        resolving.covers = json!({ batch.clone(): 3 });
        resolving.ops = vec![
            json!({"op": "delete", "type": "Sale", "id": sale, "movements": [
            {"id": "", "batchId": batch, "change": 3, "kind": "sale_deleted",
             "saleId": sale, "createdAt": AT, "beforeUpgrade": false}]}),
        ];
        resolving
    };
    let (mine, theirs) = (cancel(0), cancel(1));

    resolve(&world, 0, &mine);
    tick();
    world.dbs[1].user_at(now_ms(), &world.admins[1], "later", "assistant");
    resolve(&world, 1, &theirs);
    world.merge();

    let all: Vec<&Replica> = world.dbs.iter().collect();
    assert_converged(&all);
    let scope: String = world.dbs[0]
        .query_row(
            "SELECT scopeId FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(scope, batch);
}

/// The input the property test found (spec 012 T045): two different decisions about one shortage,
/// then a count and sales. Every save must leave what a full rebuild would.
#[test]
fn a_dispute_between_a_cancel_and_another_batch_replays_the_same_in_part() {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = world.product(0);
    let second = products::create(
        &world.dbs[0],
        &place,
        &ProductBatchInput {
            id: None,
            product_id: Some(shop.product.clone()),
            name: None,
            description: None,
            unit_price: Some(PRICE),
            is_expirable: Some(false),
            quantity: STOCK,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .unwrap()
    .id;
    world.merge();
    let batch = shop.batch.clone();
    world.dbs[2].edit_at(
        now_ms(),
        &world.admins[2],
        "Customer",
        &shop.customer,
        "address",
        "First St",
    );
    let sell = |database: usize, quantity: i32| {
        if quantity_of(&world, database, &batch) >= i64::from(quantity) {
            let shop = shop.as_user(&world.admins[database]);
            world.dbs[database].sell_in(&place, &shop, &shop.customer, quantity);
            assert_invariants(&world.dbs[database]);
            tick();
        }
    };
    sell(0, STOCK);
    sell(1, STOCK);
    world.merge();

    let conflict: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let units: i64 = i64::from(STOCK);
    let short_sale = |database: usize| -> String {
        let resolving = Resolving::of(&world.dbs[database], &conflict, json!({"kind": "keep"}));
        let parts = resolving.sides["parts"].as_array().unwrap().clone();
        parts
            .iter()
            .find(|part| part[3] == "Sale" && part[2] == "held")
            .and_then(|part| part[4].as_str())
            .unwrap()
            .to_owned()
    };

    // Database 0 cancels the short sale.
    let sale = short_sale(0);
    let choice = json!({"kind": "cover", "parts": [{"how": "cancel", "saleId": sale}]});
    let mut cancelled = Resolving::of(&world.dbs[0], &conflict, choice);
    cancelled.covers = json!({ batch.clone(): units });
    cancelled.ops = vec![
        json!({"op": "delete", "type": "Sale", "id": sale, "movements": [
        {"id": "", "batchId": batch, "change": units, "kind": "sale_deleted",
         "saleId": sale, "createdAt": AT, "beforeUpgrade": false}]}),
    ];
    resolve(&world, 0, &cancelled);
    assert_invariants(&world.dbs[0]);
    tick();

    // Database 1 moves it to the other batch.
    let sale = short_sale(1);
    let creation = world.dbs[1]
        .lines()
        .iter()
        .map(|line| envelope(line))
        .find(|change| {
            change["body"]["ops"].as_array().is_some_and(|ops| {
                ops.iter()
                    .any(|op| op["op"] == "create" && op["id"] == sale.as_str())
            })
        })
        .map(|change| json!([change["device"], change["seq"]]))
        .unwrap();
    let choice = json!({"kind": "cover", "parts": [{"how": "other_batch",
        "batchId": batch, "otherBatchId": second, "units": units}]});
    let mut moved = Resolving::of(&world.dbs[1], &conflict, choice);
    moved.covers = json!({ batch.clone(): units });
    moved.ops = vec![json!({"op": "items", "type": "Sale", "id": sale,
        "lines": [{"id": "", "productId": shop.product, "batchId": second,
            "quantity": units, "unitPrice": PRICE}],
        "movements": [
            {"id": "", "batchId": batch, "change": units, "kind": "sale_edited",
             "saleId": sale, "createdAt": AT, "beforeUpgrade": false},
            {"id": "", "batchId": second, "change": -units, "kind": "sale_edited",
             "saleId": sale, "createdAt": AT, "beforeUpgrade": false}],
        "replaces": [creation]})];
    resolve(&world, 1, &moved);
    assert_invariants(&world.dbs[1]);
    tick();

    count_stock(&world.dbs[0], &shop, &world.admins[0], 60);
    assert_invariants(&world.dbs[0]);
    tick();
    world.dbs[1].pull(&world.dbs[0]);
    assert_invariants(&world.dbs[1]);
    tick();
    for (database, quantity) in [(0, 5), (1, 56), (0, 1), (0, 1), (0, 1), (0, 1)] {
        sell(database, quantity);
    }

    let all: Vec<&Replica> = world.dbs.iter().collect();
    converge(&all);
    assert_converged(&all);
}

fn quantity_of(world: &World, database: usize, batch: &str) -> i64 {
    quantity(&world.dbs[database], batch)
}

/// A decision that stops counting once an earlier one arrives: what it wrote is undone by the same
/// partial replay, also for a record that nothing which arrives touches (found by the property test,
/// T045).
#[test]
fn a_decision_that_becomes_held_gives_back_the_sale_it_cancelled() {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 6);
    world.merge();
    let sales = [0, 1, 2].map(|database| {
        let shop = shop.as_user(&world.admins[database]);
        let sale = world.dbs[database].sell_in(&place, &shop, &shop.customer, 6);
        tick();
        sale
    });
    // Database 0 hears of the second sale, database 1 of the third: neither of both.
    world.dbs[0].pull(&world.dbs[1]);
    world.dbs[1].pull(&world.dbs[2]);
    let batch = shop.batch.clone();
    for (database, sale) in [(0, &sales[0]), (1, &sales[2])] {
        let conflict: String = world.dbs[database]
            .query_row(
                "SELECT id FROM Conflict WHERE type = 'shortage'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let part = json!({"how": "cancel", "saleId": sale});
        let choice = json!({"kind": "cover", "parts": [part]});
        let mut resolving = Resolving::of(&world.dbs[database], &conflict, choice);
        resolving.covers = json!({ batch.clone(): 6 });
        resolving.ops = vec![
            json!({"op": "delete", "type": "Sale", "id": sale, "movements": [
            {"id": "", "batchId": batch, "change": 6, "kind": "sale_deleted",
             "saleId": sale, "createdAt": AT, "beforeUpgrade": false}]}),
        ];
        resolve(&world, database, &resolving);
        // A later time for database 1, so that its decision is the second one.
        tick();
        world.dbs[1].edit_at(
            now_ms(),
            &world.admins[1],
            "Customer",
            &shop.customer,
            "address",
            format!("Street {database}"),
        );
    }
    assert!(!exists(&world.dbs[1], "Sale", &sales[2]));

    world.dbs[1].pull(&world.dbs[0]);

    assert!(exists(&world.dbs[1], "Sale", &sales[2]));
    assert_invariants(&world.dbs[1]);
}

// ---- the decisions that count as one (T073) -----------------------------------------------------

fn resolution_of(replica: &Replica) -> String {
    replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn adopting(replica: &Replica, write: &Value) -> Resolving {
    let choice = json!({"kind": "adopt", "write": write});
    let mut resolving = Resolving::of(replica, &resolution_of(replica), choice);
    resolving.ops = vec![json!({"op": "adopt", "write": write})];
    resolving
}

/// `adopt` chooses among the decisions that did not see each other. One that they had all seen is of
/// an earlier round, and still counts (data model, rule 5).
#[test]
fn adopt_leaves_the_decision_of_an_earlier_round_counting() {
    let world = World::new(3);
    let customer =
        world.dbs[0].customer_in(&world.inventories[0], now_ms(), &world.admins[0], None);
    world.merge();
    for (database, value) in [(0, "Nile St"), (1, "Port Rd"), (2, "Hill St")] {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[database],
            "Customer",
            &customer,
            "address",
            value,
        );
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let conflict: String = world.dbs[0]
        .query_row("SELECT id FROM Conflict WHERE type = 'field'", [], |row| {
            row.get(0)
        })
        .unwrap();
    resolve(
        &world,
        0,
        &address_resolution(&world.dbs[0], &conflict, &customer, "Third St"),
    );
    world.dbs[1].pull(&world.dbs[0]);
    for database in [0, 1] {
        world.dbs[database].pull(&world.dbs[2]);
        assert_eq!(state_of(&world.dbs[database], &conflict), "open");
    }
    let mut second = Vec::new();
    for (database, value) in [(0, "Fourth St"), (1, "Fifth St")] {
        later(&world, 1);
        let mut resolving = address_resolution(&world.dbs[database], &conflict, &customer, value);
        resolving.round = 2;
        resolve(&world, database, &resolving);
        second.push(last_write(&world.dbs[database]));
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);

    resolve(&world, 0, &adopting(&world.dbs[0], &second[1]));
    let all: Vec<&Replica> = world.dbs.iter().collect();
    converge(&all);
    assert_converged(&all);

    for replica in &world.dbs {
        let states: Vec<(String, i64)> = decisions(replica, &conflict)
            .into_iter()
            .map(|decision| (decision.0, decision.2))
            .collect();
        let expected = [("applied", 1), ("held", 2), ("applied", 2)];
        assert_eq!(
            states,
            expected.map(|(state, round)| (state.to_owned(), round))
        );
        assert_eq!(
            value_of(replica, "Customer", &customer, "address").as_deref(),
            Some("Fifth St")
        );
    }
}

fn delete_customer(replica: &Replica, conflict: &str, customer: &str) -> Resolving {
    let mut resolving = Resolving::of(replica, conflict, json!({"kind": "delete"}));
    resolving.ops =
        vec![json!({"op": "delete", "type": "Customer", "id": customer, "movements": []})];
    resolving
}

fn edit_address(world: &World, database: usize, customer: &str, value: &str) {
    tick();
    world.dbs[database].edit_at(
        now_ms(),
        &world.admins[database],
        "Customer",
        customer,
        "address",
        value,
    );
}

/// What either of two equal decisions had seen, the delete they make had seen.
#[test]
fn an_edit_only_the_later_of_two_equal_deletes_saw_does_not_hold_it() {
    let world = World::new(3);
    let built = world.edit_delete(0);
    let customer = built.scope_id.clone();
    edit_address(&world, 2, &customer, "Hill St");
    resolve(
        &world,
        0,
        &delete_customer(&world.dbs[0], &built.id, &customer),
    );
    world.dbs[1].pull(&world.dbs[2]);
    later(&world, 1);
    resolve(
        &world,
        1,
        &delete_customer(&world.dbs[1], &built.id, &customer),
    );

    let all: Vec<&Replica> = world.dbs.iter().collect();
    converge(&all);
    assert_converged(&all);

    for replica in &world.dbs {
        assert!(!exists(replica, "Customer", &customer));
        assert_eq!(state_of(replica, &built.id), "resolved");
    }
}

/// What the `adopt` had seen, the delete it takes had seen.
#[test]
fn an_adopted_delete_applies_over_an_edit_that_the_adopter_had_seen() {
    let world = World::new(2);
    let built = world.edit_delete(0);
    let customer = built.scope_id.clone();
    let keep = Resolving::of(&world.dbs[0], &built.id, json!({"kind": "keep"}));
    resolve(&world, 0, &keep);
    later(&world, 1);
    resolve(
        &world,
        1,
        &delete_customer(&world.dbs[1], &built.id, &customer),
    );
    let delete = last_write(&world.dbs[1]);
    edit_address(&world, 0, &customer, "Sea Rd");
    world.merge();

    resolve(&world, 0, &adopting(&world.dbs[0], &delete));
    world.merge();

    let all: Vec<&Replica> = world.dbs.iter().collect();
    assert_converged(&all);
    for replica in &world.dbs {
        assert!(!exists(replica, "Customer", &customer));
        assert_eq!(open_of(replica, "resolution"), 0);
        assert_eq!(open_of(replica, "edit_delete"), 0);
    }
}

fn attention(replica: &Replica) -> i64 {
    replica
        .query_row(
            "SELECT count(*) FROM Conflict WHERE state IN ('open', 'needs_review')",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

/// Spec 011 FR-044 and edge cases: once another inventory exists, the held one can be deleted.
#[test]
fn a_held_last_inventory_is_deleted_later_once_another_exists() {
    for kept_by_decision in [false, true] {
        let world = World::new(2);
        let [gone, kept] = [0, 1].map(|at| world.inventories[at].clone());
        let built = world.last_inventory();
        if kept_by_decision {
            let keep = Resolving::of(&world.dbs[0], &built.id, json!({"kind": "keep"}));
            resolve(&world, 0, &keep);
            world.merge();
        }
        let replica = &world.dbs[0];
        inventories::create(replica, "Later", None, &world.admins[0]).unwrap();
        tick();

        inventories::delete(replica, &kept, &world.admins[0]).unwrap();

        assert!(!exists(replica, "Inventory", &kept), "{kept_by_decision}");
        rebuild_all(replica).unwrap();
        assert!(!exists(replica, "Inventory", &kept), "{kept_by_decision}");
        world.merge();
        for replica in &world.dbs {
            assert!(!exists(replica, "Inventory", &kept), "{kept_by_decision}");
            assert!(!exists(replica, "Inventory", &gone), "{kept_by_decision}");
            assert_eq!(attention(replica), 0, "{kept_by_decision}");
        }
    }
}

/// The held one stays held for as long as it is the last: here another device deletes the only
/// other inventory while this one deletes the held one again.
#[test]
fn a_held_inventory_deleted_again_while_still_the_last_is_held_again() {
    for (kept_by_decision, first) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let case = format!("decided {kept_by_decision}, database {first} first");
        let world = World::new(2);
        let kept = world.inventories[1].clone();
        let built = world.last_inventory();
        if kept_by_decision {
            let keep = Resolving::of(&world.dbs[0], &built.id, json!({"kind": "keep"}));
            resolve(&world, 0, &keep);
            world.merge();
        }
        let later = inventories::create(&world.dbs[0], "Later", None, &world.admins[0])
            .unwrap()
            .id;
        world.merge();

        for database in [first, 1 - first] {
            let target = if database == 0 { &kept } else { &later };
            inventories::delete(&world.dbs[database], target, &world.admins[database]).unwrap();
            tick();
        }
        world.merge();

        for replica in &world.dbs {
            for rebuilt in [false, true] {
                if rebuilt {
                    rebuild_all(replica).unwrap();
                }
                let count = [&kept, &later]
                    .iter()
                    .filter(|one| exists(replica, "Inventory", one))
                    .count();
                assert_eq!(count, 1, "{case}");
                assert_eq!(attention(replica), 1, "{case}");
            }
        }
    }
}

// ---- a dispute about a deleted record (T132) ----------------------------------------------------

/// The customer is gone with its inventory, or by itself.
#[derive(Clone, Copy, Debug)]
enum Gone {
    Inventory,
    Record,
}

fn admin(world: &World, database: usize) -> Actor {
    acting_user(&world.dbs[database], &world.admins[database]).unwrap()
}

/// Previews and saves `choice` as the admin of `database`.
fn choose(world: &World, database: usize, conflict: &str, choice: &Choice) {
    let (replica, actor) = (&world.dbs[database], admin(world, database));
    let token = view::details(replica, &actor, conflict).unwrap().token;
    let shown = view::preview(replica, &actor, conflict, &token, choice)
        .unwrap_or_else(|error| panic!("preview: {:?}", error.internal_detail()));
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    view::save(replica, &actor, conflict, &shown.token, choice)
        .unwrap_or_else(|error| panic!("save: {:?}", error.internal_detail()));
    tick();
}

/// Two databases decide `built` differently, the first one first: the dispute that makes.
fn dispute(world: &World, built: &Built) -> String {
    match built.kind {
        "count_correction" => {
            for (database, count) in [(0, 70), (1, 60)] {
                if database == 1 {
                    later(world, database);
                }
                choose(world, database, &built.id, &Choice::Count { count });
            }
        }
        _ => {
            for (database, value) in [(0, "First"), (1, "Second")] {
                let replica = &world.dbs[database];
                let mut resolving =
                    Resolving::of(replica, &built.id, json!({"kind": "value", "value": value}));
                let replaces = resolving.side_writes(None);
                let column = if built.record_type == "Product" {
                    "description"
                } else {
                    "address"
                };
                resolving.ops = vec![json!({"op": "set", "type": built.record_type,
                    "id": built.scope_id,
                    "fields": {column: {"value": value, "replaces": replaces}}})];
                if database == 1 {
                    later(world, database);
                }
                resolve(world, database, &resolving);
                tick();
            }
        }
    }
    world.merge();
    open_dispute(&world.dbs[0]).expect("a dispute")
}

fn open_dispute(replica: &Replica) -> Option<String> {
    replica
        .query_row(
            "SELECT max(id) FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

/// Two descriptions of one product.
fn descriptions(world: &World, inventory: usize) -> Built {
    let product = world.product(inventory).product;
    for (database, value) in [(0, "Red"), (1, "Blue")] {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[database],
            "Product",
            &product,
            "description",
            value,
        );
        tick();
    }
    world.merge();
    let id = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'field' AND scopeId = ?1",
            [&product],
            |row| row.get(0),
        )
        .unwrap();
    Built {
        id,
        kind: "field",
        record_type: "Product",
        scope_id: product,
        inventory_id: Some(world.inventories[inventory].clone()),
    }
}

fn delete_it(world: &World, database: usize, built: &Built, gone: Gone) {
    let replica = &world.dbs[database];
    let user = &world.admins[database];
    let inventory = &world.inventories[1];
    match (gone, built.record_type) {
        (Gone::Inventory, _) => {
            inventories::delete(replica, inventory, user).unwrap();
        }
        (Gone::Record, "Customer") => {
            customers::delete(replica, &built.scope_id, user).unwrap();
        }
        (Gone::Record, _) => {
            products::delete(replica, &built.scope_id, user).unwrap();
        }
    }
    tick();
}

/// The dispute notes of this database: `(type, inventory name, reason)`.
fn notes(replica: &Replica, dispute: &str) -> Vec<(String, String, String)> {
    replica
        .prepare("SELECT type, inventoryName, reason FROM ConflictNote WHERE conflictId = ?1")
        .unwrap()
        .query_map([dispute], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

type Builder = fn(&World) -> Built;

const DISPUTED: [Builder; 3] = [
    |world| world.field(1),
    |world| world.count_correction(1),
    |world| descriptions(world, 1),
];

/// Spec 011 FR-044 and spec 012's edge cases: it closes and stays in the history.
#[test]
fn a_dispute_closes_when_what_it_is_about_is_deleted() {
    for built_by in DISPUTED {
        for gone in [Gone::Inventory, Gone::Record] {
            let world = World::new(2);
            let built = built_by(&world);
            // A product has no delete of its own in the app.
            if matches!(gone, Gone::Record) && built.record_type == "Product" {
                continue;
            }
            let found = dispute(&world, &built);
            let case = format!("{} on {}, {gone:?}", built.kind, built.record_type);

            delete_it(&world, 0, &built, gone);
            let noted = vec![(
                built.kind.to_owned(),
                "Branch".to_owned(),
                "record_deleted".to_owned(),
            )];
            assert_eq!(open_dispute(&world.dbs[0]), None, "{case}");
            assert_eq!(notes(&world.dbs[0], &found), noted, "{case}");
            world.merge();

            for (database, replica) in world.dbs.iter().enumerate() {
                for rebuilt in [false, true] {
                    if rebuilt {
                        rebuild_all(replica).unwrap();
                    }
                    assert_eq!(attention(replica), 0, "{case}");
                    assert_eq!(notes(replica, &found), noted, "{case}");
                    let closed: Vec<_> = history::list(
                        replica,
                        &admin(&world, database),
                        1,
                        100,
                        &Default::default(),
                    )
                    .unwrap()
                    .items
                    .into_iter()
                    .filter(|item| item.source == HistorySource::ClosedByItself)
                    .collect();
                    assert_eq!(closed.len(), 1, "{case}");
                    assert_eq!(
                        closed[0].inventory_name.as_deref(),
                        Some("Branch"),
                        "{case}"
                    );
                    assert_eq!(
                        closed[0].conflict_type.as_deref(),
                        Some(built.kind),
                        "{case}"
                    );
                    assert!(!closed[0].title.is_empty(), "{case}");
                }
            }
        }
    }
}

/// Spec 012 FR-046: the delete that one of two decisions makes does not close their dispute.
#[test]
fn a_dispute_where_one_decision_is_the_delete_stays() {
    for delete_first in [true, false] {
        let world = World::new(2);
        let built = world.edit_delete(1);
        let customer = built.scope_id.clone();
        for database in [0, 1] {
            let replica = &world.dbs[database];
            let resolving = if (database == 0) == delete_first {
                delete_customer(replica, &built.id, &customer)
            } else {
                Resolving::of(replica, &built.id, json!({"kind": "keep"}))
            };
            if database == 1 {
                later(&world, database);
            }
            resolve(&world, database, &resolving);
            tick();
        }
        world.merge();

        for replica in &world.dbs {
            for rebuilt in [false, true] {
                if rebuilt {
                    rebuild_all(replica).unwrap();
                }
                assert_eq!(open_of(replica, "resolution"), 1, "{delete_first}");
                assert_eq!(
                    exists(replica, "Customer", &customer),
                    !delete_first,
                    "{delete_first}"
                );
            }
        }
    }
}

/// A dispute that was decided stays in the history as decided, with no note of its own.
#[test]
fn a_decided_dispute_stays_resolved_when_its_record_is_deleted() {
    let world = World::new(2);
    let built = world.field(1);
    let found = dispute(&world, &built);
    let actor = admin(&world, 0);
    let side = view::details(&world.dbs[0], &actor, &found).unwrap().sides[0]
        .key
        .clone();
    choose(&world, 0, &found, &Choice::Adopt { side, also: None });
    world.merge();

    delete_it(&world, 0, &built, Gone::Inventory);
    world.merge();

    for replica in &world.dbs {
        for rebuilt in [false, true] {
            if rebuilt {
                rebuild_all(replica).unwrap();
            }
            assert_eq!(state_of(replica, &found), "resolved");
            assert_eq!(attention(replica), 0);
            assert!(notes(replica, &found).is_empty());
        }
    }
}

/// The deleter did not have the losing decision, so the dispute stays (FR-044), and the inventory is
/// gone. Every choice closes it. Adopting the losing decision makes it count, and the delete never
/// had it: the inventory comes back, with its delete held.
#[test]
fn a_dispute_made_beside_the_delete_is_closed_by_choosing_a_side() {
    for count in [false, true] {
        for delete_first in [true, false] {
            for (kind, side) in [
                ("adopt", 0),
                ("adopt", 1),
                ("keep_side", 0),
                ("keep_side", 1),
            ] {
                // A dispute about an address offers no `keep_side`.
                if kind == "keep_side" && !count {
                    continue;
                }
                let case = format!("count {count}, delete first {delete_first}, {kind} {side}");
                beside(count, delete_first, kind, side, &case);
            }
        }
    }
}

fn beside(count: bool, delete_first: bool, kind: &str, side: usize, case: &str) {
    let world = World::new(2);
    let built = if count {
        world.count_correction(1)
    } else {
        world.field(1)
    };
    let inventory = &world.inventories[1];
    let decide = |database: usize| {
        if count {
            let count = [70, 60][database];
            choose(&world, database, &built.id, &Choice::Count { count });
        } else {
            let value = ["First", "Second"][database];
            let replica = &world.dbs[database];
            let resolving = address_resolution(replica, &built.id, &built.scope_id, value);
            resolve(&world, database, &resolving);
            tick();
        }
    };
    decide(0);
    if delete_first {
        delete_it(&world, 0, &built, Gone::Inventory);
        later(&world, 1);
        decide(1);
    } else {
        later(&world, 1);
        decide(1);
        delete_it(&world, 0, &built, Gone::Inventory);
    }
    world.merge();
    let found = open_dispute(&world.dbs[0]).expect(case);
    assert!(!exists(&world.dbs[0], "Inventory", inventory), "{case}");

    let details = view::details(&world.dbs[0], &admin(&world, 0), &found).unwrap();
    let chosen = details
        .choices
        .iter()
        .find(|choice| choice.kind == kind)
        .expect(case)
        .options[side]
        .id
        .clone();
    let losing = details
        .sides
        .iter()
        .any(|one| one.key == chosen && !one.applied);
    let choice = if kind == "adopt" {
        Choice::Adopt {
            side: chosen,
            also: None,
        }
    } else {
        Choice::KeepSide {
            side: chosen,
            also: None,
        }
    };
    choose(&world, 0, &found, &choice);
    world.merge();

    let back = kind == "adopt" && losing;
    for replica in &world.dbs {
        for rebuilt in [false, true] {
            if rebuilt {
                rebuild_all(replica).unwrap();
            }
            assert_eq!(open_of(replica, "resolution"), 0, "{case}");
            assert_eq!(exists(replica, "Inventory", inventory), back, "{case}");
            assert_eq!(open_of(replica, "edit_delete"), i64::from(back), "{case}");
            assert_eq!(attention(replica), i64::from(back), "{case}");
        }
    }
}

// ---- deleted again after a held delete decision (T138) ------------------------------------------

/// Runs `test` on a thread of its own, and fails if it has not ended in time: a replay that never ends
/// must not hang the run.
fn within_time(test: impl FnOnce() + Send + 'static) {
    let (done, ended) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        test();
        let _ = done.send(());
    });
    let limit = std::time::Duration::from_secs(120);
    if ended.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
        panic!("the replay did not end in {limit:?}");
    }
    if let Err(failure) = thread.join() {
        std::panic::resume_unwind(failure);
    }
}

fn open_id(replica: &Replica, kind: &str) -> String {
    replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = ?1 AND state = 'open'",
            [kind],
            |row| row.get(0),
        )
        .unwrap()
}

fn choose_as(world: &World, database: usize, user: &str, conflict: &str, choice: &Choice) {
    let replica = &world.dbs[database];
    let actor = acting_user(replica, user).unwrap();
    let token = view::details(replica, &actor, conflict).unwrap().token;
    let shown = view::preview(replica, &actor, conflict, &token, choice)
        .unwrap_or_else(|error| panic!("preview: {:?}", error.internal_detail()));
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    view::save(replica, &actor, conflict, &shown.token, choice)
        .unwrap_or_else(|error| panic!("save: {:?}", error.internal_detail()));
    tick();
}

/// The role of `user`, or `None` once deleted.
fn role_of(replica: &Replica, user: &str) -> Option<String> {
    exists(replica, "User", user).then(|| replica.value("User", user, "role"))
}

/// Every database agrees, as received and as rebuilt, and so does one that receives it all at once.
fn assert_settled(world: &World, check: impl Fn(&Replica)) {
    let late = Replica::new_install();
    late.pull(&world.dbs[0]);
    for replica in world.dbs.iter().chain([&late]) {
        check(replica);
        rebuild_all(replica).unwrap();
        check(replica);
    }
    assert_converged(&[&world.dbs[0], &world.dbs[1], &late]);
}

/// The second admin is edited here and deleted there, and then demotes the first one. The first one,
/// not knowing, decides to delete them: by then they are the last admin, so that delete is held.
fn a_held_user_delete_decision() -> World {
    let world = World::new(2);
    let (first, second) = (world.admins[0].clone(), world.admins[1].clone());
    world.dbs[1].edit_at(now_ms(), &second, "User", &second, "username", "renamed");
    tick();
    users::delete(&world.dbs[0], &second, &first).unwrap();
    tick();
    world.merge();
    let conflict = open_id(&world.dbs[0], "edit_delete");
    world.dbs[1].edit_at(now_ms(), &second, "User", &first, "role", "assistant");
    tick();
    choose(&world, 0, &conflict, &Choice::Delete {});
    world.merge();
    assert_eq!(role_of(&world.dbs[0], &second).as_deref(), Some("admin"));
    assert_eq!(open_of(&world.dbs[0], "last_admin"), 1);
    world
}

/// Spec 012 "Last admin removed or demoted": the offered choice of another admin previews and saves
/// after a delete decision about the same user was held.
#[test]
fn a_user_deleted_again_by_a_decision_after_a_held_delete_decision_is_deleted() {
    within_time(|| {
        let world = a_held_user_delete_decision();
        let second = world.admins[1].clone();
        let (decider, other) = (world.assistants[0].clone(), world.assistants[1].clone());
        world.dbs[1].edit_at(now_ms(), &second, "User", &decider, "role", "admin");
        tick();
        world.merge();

        let conflict = open_id(&world.dbs[1], "last_admin");
        let choice = Choice::Promote {
            admin: other.clone(),
            user: second.clone(),
        };
        choose_as(&world, 1, &decider, &conflict, &choice);
        world.merge();

        assert_settled(&world, |replica| {
            assert_eq!(role_of(replica, &second), None);
            assert_eq!(role_of(replica, &other).as_deref(), Some("admin"));
            assert_eq!(attention(replica), 0);
            // The held decision is still listed as held by the conflict the later one settled.
            let held: i64 = replica
                .query_row(
                    "SELECT count(*) FROM ConflictPart p JOIN Conflict c ON c.id = p.conflictId
                     WHERE c.type = 'last_admin' AND p.role = 'held'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(held, 1);
        });
    });
}

/// The same choice while the other database removes an admin without knowing: whatever the order,
/// the replay ends with an admin.
#[test]
fn a_user_deleted_again_while_an_admin_is_removed_elsewhere_ends_with_an_admin() {
    within_time(|| {
        for removal_first in [true, false] {
            for demotes in [true, false] {
                let case = format!("removal first {removal_first}, demotes {demotes}");
                let world = a_held_user_delete_decision();
                let second = world.admins[1].clone();
                let (decider, other) = (world.assistants[0].clone(), world.assistants[1].clone());
                world.dbs[1].edit_at(now_ms(), &second, "User", &decider, "role", "admin");
                tick();
                world.merge();
                let conflict = open_id(&world.dbs[1], "last_admin");

                let removal = || {
                    if demotes {
                        world.dbs[0].edit_at(
                            now_ms(),
                            &second,
                            "User",
                            &decider,
                            "role",
                            "assistant",
                        );
                    } else {
                        users::delete(&world.dbs[0], &decider, &second).unwrap();
                    }
                    tick();
                };
                let decision = || {
                    let choice = Choice::Promote {
                        admin: other.clone(),
                        user: second.clone(),
                    };
                    choose_as(&world, 1, &decider, &conflict, &choice);
                };
                if removal_first {
                    removal();
                    decision();
                } else {
                    decision();
                    removal();
                }
                world.merge();

                assert_settled(&world, |replica| {
                    let role = |user: &str| role_of(replica, user);
                    assert_eq!(role(&second), None, "{case}");
                    assert_eq!(role(&other).as_deref(), Some("admin"), "{case}");
                    assert_eq!(
                        role(&decider).as_deref(),
                        demotes.then_some("assistant"),
                        "{case}"
                    );
                    assert_eq!(
                        role(&world.admins[0]).as_deref(),
                        Some("assistant"),
                        "{case}"
                    );
                    assert_eq!(attention(replica), 0, "{case}");
                });
            }
        }
    });
}

/// The branch is edited here and deleted there, and then the other inventory is deleted. The decision
/// to delete the branch, made not knowing that, is held: it is the last.
fn a_held_inventory_delete_decision() -> World {
    let world = World::new(2);
    let [other, branch] = [0, 1].map(|at| world.inventories[at].clone());
    world.dbs[1].edit_at(
        now_ms(),
        &world.admins[1],
        "Inventory",
        &branch,
        "name",
        "Renamed",
    );
    tick();
    inventories::delete(&world.dbs[0], &branch, &world.admins[0]).unwrap();
    tick();
    world.merge();
    let conflict = open_id(&world.dbs[0], "edit_delete");
    inventories::delete(&world.dbs[1], &other, &world.admins[1]).unwrap();
    tick();
    choose(&world, 0, &conflict, &Choice::Delete {});
    world.merge();
    assert!(exists(&world.dbs[0], "Inventory", &branch));
    assert_eq!(open_of(&world.dbs[0], "last_inventory"), 1);
    world
}

/// A later decision deletes the held inventory, while the only other one is deleted elsewhere. It is
/// judged at its own place: before that delete it applies, and after it the branch is still the last.
#[test]
fn an_inventory_deleted_again_by_a_decision_is_judged_at_that_decision() {
    within_time(|| {
        for removal_first in [true, false] {
            let case = format!("removal first {removal_first}");
            let world = a_held_inventory_delete_decision();
            let branch = world.inventories[1].clone();
            let later = inventories::create(&world.dbs[0], "Later", None, &world.admins[0])
                .unwrap()
                .id;
            world.merge();
            let conflict = open_id(&world.dbs[0], "last_inventory");

            let removal = || {
                inventories::delete(&world.dbs[1], &later, &world.admins[1]).unwrap();
                tick();
            };
            if removal_first {
                removal();
                choose(&world, 0, &conflict, &Choice::Delete {});
            } else {
                choose(&world, 0, &conflict, &Choice::Delete {});
                removal();
            }
            world.merge();

            assert_settled(&world, |replica| {
                assert_eq!(
                    exists(replica, "Inventory", &branch),
                    removal_first,
                    "{case}"
                );
                assert_eq!(
                    exists(replica, "Inventory", &later),
                    !removal_first,
                    "{case}"
                );
                // One of the two deletes is held either way, the decision or the removal.
                assert_eq!(attention(replica), 1, "{case}");
                assert_eq!(open_of(replica, "last_inventory"), 1, "{case}");
            });
        }
    });
}

/// The change that created a record, as a resolution names it.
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

/// Spec 011 FR-044, spec 012 "Last inventory removed": a decision that the rule itself holds does
/// not close the conflict it was made for. It is asked again, and answering it closes it.
#[test]
fn a_held_decision_for_the_last_inventory_leaves_it_to_be_decided() {
    let world = World::new(2);
    let branch = world.inventories[1].clone();
    let built = world.last_inventory();
    let later = inventories::create(&world.dbs[0], "Later", None, &world.admins[0])
        .unwrap()
        .id;
    world.merge();
    inventories::delete(&world.dbs[1], &later, &world.admins[1]).unwrap();
    tick();
    choose(&world, 0, &built.id, &Choice::Delete {});
    world.merge();

    assert_settled(&world, |replica| {
        assert!(exists(replica, "Inventory", &branch));
        assert_eq!(open_of(replica, "last_inventory"), 1);
        assert_eq!(attention(replica), 1);
    });

    let again = open_id(&world.dbs[0], "last_inventory");
    choose(&world, 0, &again, &Choice::Keep {});
    world.merge();
    assert_settled(&world, |replica| {
        assert!(exists(replica, "Inventory", &branch));
        assert_eq!(attention(replica), 0);
    });
}

/// The same held decision made on two devices counts once, and the conflict is asked once.
#[test]
fn the_same_held_decision_made_twice_is_asked_once() {
    let world = World::new(3);
    let branch = world.inventories[1].clone();
    let built = world.last_inventory();
    let later = inventories::create(&world.dbs[0], "Later", None, &world.admins[0])
        .unwrap()
        .id;
    world.merge();
    inventories::delete(&world.dbs[2], &later, &world.admins[2]).unwrap();
    tick();
    choose(&world, 0, &built.id, &Choice::Delete {});
    choose(&world, 1, &built.id, &Choice::Delete {});
    world.merge();

    let all: Vec<&Replica> = world.dbs.iter().collect();
    assert_converged(&all);
    for replica in &world.dbs {
        for rebuilt in [false, true] {
            if rebuilt {
                rebuild_all(replica).unwrap();
            }
            assert!(exists(replica, "Inventory", &branch), "{rebuilt}");
            assert_eq!(open_of(replica, "last_inventory"), 1, "{rebuilt}");
            assert_eq!(attention(replica), 1, "{rebuilt}");
        }
    }
}

/// Adopting a decision that the rule then holds, not knowing that it will, closes nothing either.
#[test]
fn an_adopted_decision_that_is_held_leaves_it_to_be_decided() {
    for delete_first in [true, false] {
        let case = format!("delete first {delete_first}");
        let world = World::new(3);
        let branch = world.inventories[1].clone();
        let built = world.last_inventory();
        let later = inventories::create(&world.dbs[0], "Later", None, &world.admins[0])
            .unwrap()
            .id;
        world.merge();
        inventories::delete(&world.dbs[2], &later, &world.admins[2]).unwrap();
        tick();
        let keep = || choose(&world, 1, &built.id, &Choice::Keep {});
        if !delete_first {
            keep();
        }
        choose(&world, 0, &built.id, &Choice::Delete {});
        let delete = last_write(&world.dbs[0]);
        if delete_first {
            keep();
        }
        world.dbs[0].pull(&world.dbs[1]);
        resolve(&world, 0, &adopting(&world.dbs[0], &delete));
        tick();
        world.merge();

        let all: Vec<&Replica> = world.dbs.iter().collect();
        assert_converged(&all);
        for replica in &world.dbs {
            for rebuilt in [false, true] {
                if rebuilt {
                    rebuild_all(replica).unwrap();
                }
                assert!(exists(replica, "Inventory", &branch), "{case} {rebuilt}");
                assert_eq!(open_of(replica, "last_inventory"), 1, "{case} {rebuilt}");
                assert_eq!(attention(replica), 1, "{case} {rebuilt}");
            }
        }
    }
}

/// The same for the last admin. The app only offers users that are there as the new admin, so this
/// resolution is built by hand: the user it makes an admin was deleted before, so nobody becomes one.
#[test]
fn a_held_decision_for_the_last_admin_leaves_it_to_be_decided() {
    let world = World::new(2);
    let [chosen, other] = [0, 1].map(|at| world.assistants[at].clone());
    let built = world.last_admin();
    let replica = &world.dbs[0];
    let created = creation(replica, &chosen);
    users::delete(replica, &chosen, &world.admins[0]).unwrap();
    tick();
    let mut demoting = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let kept = demoting.sides["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part[2] == "held")
        .map(|part| part[4].as_str().unwrap().to_owned())
        .unwrap();
    let held = demoting.side_writes(Some(&kept));
    demoting.choice = json!({"kind": "promote", "admin": chosen, "user": kept});
    demoting.ops = vec![
        json!({"op": "set", "type": "User", "id": chosen,
            "fields": {"role": {"value": "admin", "replaces": [created]}}}),
        json!({"op": "set", "type": "User", "id": kept,
            "fields": {"role": {"value": "assistant", "replaces": held}}}),
    ];
    resolve(&world, 0, &demoting);
    tick();
    world.merge();

    assert_settled(&world, |replica| {
        assert_eq!(role_of(replica, &chosen), None);
        assert_eq!(role_of(replica, &kept).as_deref(), Some("admin"));
        assert_eq!(open_of(replica, "last_admin"), 1);
    });

    let again = open_id(&world.dbs[0], "last_admin");
    let choice = Choice::Promote {
        admin: other.clone(),
        user: kept.clone(),
    };
    choose(&world, 0, &again, &choice);
    world.merge();
    assert_settled(&world, |replica| {
        assert_eq!(role_of(replica, &kept).as_deref(), Some("assistant"));
        assert_eq!(role_of(replica, &other).as_deref(), Some("admin"));
        assert_eq!(open_of(replica, "last_admin"), 0);
    });
}

/// The held decision is made again by one that settles another conflict, here a dispute over it: the
/// user is gone, so nothing about the last admin is left to decide.
#[test]
fn a_held_delete_decision_made_again_in_a_dispute_leaves_nothing_open() {
    within_time(|| {
        let world = World::new(2);
        let (first, second) = (world.admins[0].clone(), world.admins[1].clone());
        let decider = world.assistants[0].clone();
        world.dbs[1].edit_at(now_ms(), &second, "User", &second, "username", "renamed");
        tick();
        users::delete(&world.dbs[0], &second, &first).unwrap();
        tick();
        world.merge();
        let conflict = open_id(&world.dbs[0], "edit_delete");
        world.dbs[1].edit_at(now_ms(), &second, "User", &first, "role", "assistant");
        tick();
        choose(&world, 0, &conflict, &Choice::Delete {});
        choose(&world, 1, &conflict, &Choice::Keep {});
        world.merge();
        world.dbs[1].edit_at(now_ms(), &second, "User", &decider, "role", "admin");
        tick();
        world.merge();

        let found = open_dispute(&world.dbs[1]).expect("a dispute");
        choose_as(&world, 1, &decider, &found, &Choice::Delete {});
        world.merge();

        assert_settled(&world, |replica| {
            assert_eq!(role_of(replica, &second), None);
            let left: Vec<String> = replica
                .prepare("SELECT type||' '||state FROM Conflict WHERE state <> 'resolved'")
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert!(left.is_empty(), "{left:?}");
        });
    });
}

// ---- decisions on the side the total rule holds (T145, T146) ------------------------------------

/// A sale of 3 units of 2 each, out of a batch of 50.
struct Total {
    world: World,
    shop: Shop,
    place: String,
    sale: String,
}

impl Total {
    fn new(databases: usize) -> Self {
        let world = World::new(databases);
        let place = world.inventories[0].clone();
        let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "total", 50);
        let sale = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
        world.merge();
        Self {
            world,
            shop,
            place,
            sale,
        }
    }

    /// A normal edit of the sale on `database`.
    fn save(&self, database: usize, quantity: i32, discount: f64) {
        let input = self.input(database, quantity, discount);
        let replica = &self.world.dbs[database];
        sales::update_with_items(replica, &self.place, &self.sale, &input).unwrap();
        tick();
    }

    fn input(&self, database: usize, quantity: i32, discount: f64) -> SaleInput {
        SaleInput {
            user_id: self.world.admins[database].clone(),
            paid_amount: 1.0,
            discount: Some(discount),
            date: AT.to_owned(),
            pay_due_date: "2026-12-31T00:00:00.000Z".to_owned(),
            customer_id: Some(self.shop.customer.clone()),
            customer_firstname: None,
            customer_lastname: None,
            customer_phone: None,
            customer_address: None,
            products: vec![SaleLineInput {
                id: self.shop.product.clone(),
                quantity,
                unit_price: PRICE,
            }],
        }
    }

    /// The choice to save the sale with `quantity` units and `discount`.
    fn edit(&self, quantity: i32, discount: f64) -> Choice {
        Choice::Edit {
            lines: vec![LineInput {
                product_id: self.shop.product.clone(),
                name: None,
                quantity,
                unit_price: PRICE,
                is_expirable: None,
                production_date: None,
                expiration_date: None,
            }],
            discount,
            also: None,
        }
    }

    /// The units, discount and batch stock.
    fn assert_sale(&self, replica: &Replica, quantity: i64, discount: f64, case: &str) {
        let units: i64 = replica
            .query_row(
                "SELECT sum(quantity) FROM SaleItem WHERE saleId = ?1",
                [&self.sale],
                |row| row.get(0),
            )
            .unwrap();
        let found: f64 = replica.value("Sale", &self.sale, "discount");
        assert_eq!((units, found), (quantity, discount), "{case}");
        assert_eq!(self.stock(replica), 50 - quantity, "the stock, {case}");
    }

    fn stock(&self, replica: &Replica) -> i64 {
        quantity(replica, &self.shop.batch)
    }
}

fn opened(replica: &Replica) -> Vec<String> {
    replica
        .prepare("SELECT type FROM Conflict WHERE state <> 'resolved' ORDER BY type")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// The 2 units of database 0 and the discount of 5 of database 1 take the total of 6 below 0, so
/// the later of the two is held.
fn combined(items_first: bool) -> Total {
    let total = Total::new(2);
    if items_first {
        total.save(0, 2, 0.0);
        total.save(1, 3, 5.0);
    } else {
        total.save(1, 3, 5.0);
        total.save(0, 2, 0.0);
    }
    total.world.merge();
    total
}

/// What the edit form saves is what applies, whichever side the rule holds (spec 012 FR-023).
#[test]
fn an_edit_of_a_combined_rule_applies_what_was_saved_on_either_held_side() {
    let asked = [
        (2, 3.0),
        (3, 5.0),
        (4, 2.0),
        (3, 0.0),
        (2, 0.0),
        (1, 0.0),
        (3, 1.0),
        (4, 5.0),
        (1, 1.0),
    ];
    for items_first in [true, false] {
        for (units, discount) in asked {
            let case = format!("items first {items_first}, asked ({units}, {discount})");
            let total = combined(items_first);
            let conflict = open_id(&total.world.dbs[0], "combined_rule");

            choose(&total.world, 0, &conflict, &total.edit(units, discount));
            total.world.merge();

            assert_settled(&total.world, |replica| {
                total.assert_sale(replica, i64::from(units), discount, &case);
                assert_eq!(state_of(replica, &conflict), "resolved", "{case}");
                assert_eq!(opened(replica), Vec::<String>::new(), "{case}");
            });
        }
    }
}

#[test]
fn keeping_a_combined_rule_closes_it_with_what_applies() {
    for items_first in [true, false] {
        let total = combined(items_first);
        let conflict = open_id(&total.world.dbs[0], "combined_rule");

        choose(&total.world, 0, &conflict, &Choice::Keep {});
        total.world.merge();

        let (units, discount) = if items_first { (2, 0.0) } else { (3, 5.0) };
        assert_settled(&total.world, |replica| {
            total.assert_sale(replica, units, discount, "kept");
            assert_eq!(opened(replica), Vec::<String>::new());
        });
    }
}

/// The held side was edited twice, the second time without having seen the other side.
#[test]
fn an_edit_applies_over_a_held_side_that_was_edited_twice() {
    for items_first in [true, false] {
        let total = Total::new(2);
        if items_first {
            total.save(0, 2, 0.0);
            total.save(1, 3, 4.5);
            total.save(1, 3, 5.0);
        } else {
            total.save(1, 3, 5.0);
            total.save(0, 2, 0.0);
            total.save(0, 1, 0.0);
        }
        total.world.merge();
        let conflict = open_id(&total.world.dbs[0], "combined_rule");

        choose(&total.world, 0, &conflict, &total.edit(4, 3.0));
        total.world.merge();

        let case = format!("items first {items_first}");
        assert_settled(&total.world, |replica| {
            total.assert_sale(replica, 4, 3.0, &case);
            assert_eq!(state_of(replica, &conflict), "resolved", "{case}");
            assert_eq!(opened(replica), Vec::<String>::new(), "{case}");
        });
    }
}

/// A discount chosen on a database that had not received the items edit, while the rule holds what
/// the chosen one replaces.
#[test]
fn a_discount_chosen_beside_an_items_edit_applies_where_it_fits() {
    let total = Total::new(3);
    total.save(0, 1, 0.0);
    total.save(1, 3, 3.0);
    total.save(2, 3, 4.0);
    exchange(&total.world.dbs[1], &total.world.dbs[2]);
    let conflict = open_id(&total.world.dbs[2], "field");
    let choice = Choice::Value {
        value: Some(FieldValue::Number(1.0)),
        side: None,
        password: None,
    };

    choose(&total.world, 2, &conflict, &choice);
    total.world.merge();

    assert_settled(&total.world, |replica| {
        total.assert_sale(replica, 1, 1.0, "chosen");
        // The rule holds the discount of 3, so the values no longer differ in the log and the field
        // conflict is one to check again.
        assert_eq!(opened(replica), ["combined_rule", "field"]);
        assert_eq!(state_of(replica, &conflict), "needs_review");
    });
}

/// Spec 011 FR-044 (T146): a decision whose own write the rule holds leaves the conflict to be
/// decided, and the next decision closes it, whether it says the same or not.
#[test]
fn a_decision_that_the_total_rule_holds_leaves_the_conflict_open() {
    for again in [(2, 3.0), (2, 1.0)] {
        let case = format!("again {again:?}");
        let total = combined(true);
        let conflict = open_id(&total.world.dbs[0], "combined_rule");
        // Database 1 takes the items down to 1 unit, not knowing that database 0 then decides.
        total.save(1, 1, 0.0);
        choose(&total.world, 0, &conflict, &total.edit(2, 3.0));
        total.world.merge();

        assert_settled(&total.world, |replica| {
            total.assert_sale(replica, 1, 0.0, &case);
            assert_eq!(opened(replica), ["combined_rule"], "{case}");
        });

        let open = open_id(&total.world.dbs[0], "combined_rule");
        choose(&total.world, 0, &open, &total.edit(again.0, again.1));
        total.world.merge();

        assert_settled(&total.world, |replica| {
            total.assert_sale(replica, i64::from(again.0), again.1, &case);
            assert_eq!(opened(replica), Vec::<String>::new(), "{case}");
        });
    }
}

/// The held items edit also lost its paid correction to another one, so the paid rule holds it too.
#[test]
fn an_edit_applies_over_items_whose_paid_correction_lost() {
    for items_first in [true, false] {
        let total = Total::new(3);
        let save = |database: usize, quantity: i32, discount: f64, paid: f64| {
            let mut input = total.input(database, quantity, discount);
            input.paid_amount = paid;
            let replica = &total.world.dbs[database];
            sales::update_with_items(replica, &total.place, &total.sale, &input).unwrap();
            tick();
        };
        // Database 2 corrects the paid amount first, so the correction of database 0 loses.
        save(2, 3, 0.0, 0.5);
        if items_first {
            save(0, 2, 0.0, 0.75);
            save(1, 3, 5.0, 1.0);
        } else {
            save(1, 3, 5.0, 1.0);
            save(0, 2, 0.0, 0.75);
        }
        total.world.merge();
        let conflict = open_id(&total.world.dbs[0], "combined_rule");

        choose(&total.world, 0, &conflict, &total.edit(4, 3.0));
        total.world.merge();

        let case = format!("items first {items_first}");
        assert_settled(&total.world, |replica| {
            total.assert_sale(replica, 4, 3.0, &case);
            assert_eq!(state_of(replica, &conflict), "resolved", "{case}");
        });
    }
}

/// A discount chosen with everything seen, while the rule holds another discount.
#[test]
fn a_discount_chosen_beside_a_held_one_applies() {
    let total = Total::new(3);
    total.save(0, 1, 0.0);
    total.save(1, 3, 5.0);
    total.save(2, 3, 1.0);
    total.save(0, 1, 0.5);
    total.world.merge();
    let conflict = open_id(&total.world.dbs[0], "field");
    assert_eq!(opened(&total.world.dbs[0]), ["combined_rule", "field"]);
    let choice = Choice::Value {
        value: Some(FieldValue::Number(0.7)),
        side: None,
        password: None,
    };

    choose(&total.world, 0, &conflict, &choice);
    total.world.merge();

    assert_settled(&total.world, |replica| {
        total.assert_sale(replica, 1, 0.7, "chosen");
        assert_eq!(state_of(replica, &conflict), "resolved");
        assert_eq!(opened(replica), ["combined_rule"]);
    });
}

/// The held demotion was followed, on the same side, by more edits of the role. What the decision
/// writes still applies: it is judged at its own place, where another admin exists.
#[test]
fn a_promotion_applies_over_a_held_role_that_was_edited_again() {
    for edits in [&["admin"][..], &["admin", "assistant"]] {
        let world = World::new(2);
        let [first, second] = [world.admins[0].clone(), world.admins[1].clone()];
        let other = world.assistants[0].clone();
        let demote = |database: usize, user: &str, role: &str| {
            let by = &world.admins[database];
            world.dbs[database].edit_at(now_ms(), by, "User", user, "role", role);
            tick();
        };
        demote(0, &second, "assistant");
        demote(1, &first, "assistant");
        for role in edits {
            demote(1, &first, role);
        }
        world.merge();
        assert_eq!(role_of(&world.dbs[0], &first).as_deref(), Some("admin"));

        let conflict = open_id(&world.dbs[0], "last_admin");
        let choice = Choice::Promote {
            admin: other.clone(),
            user: first.clone(),
        };
        choose(&world, 0, &conflict, &choice);
        world.merge();

        assert_settled(&world, |replica| {
            assert_eq!(role_of(replica, &other).as_deref(), Some("admin"));
            assert_eq!(
                role_of(replica, &first).as_deref(),
                Some("assistant"),
                "{edits:?}"
            );
            assert_eq!(open_of(replica, "last_admin"), 0, "{edits:?}");
        });
    }
}

// ---- a side picked beside the total rule (T147) -------------------------------------------------

/// The choice to keep the side of `conflict` that database 1 made, as `database` lists it.
fn keep_held_side(total: &Total, database: usize, conflict: &str) -> Choice {
    keep_side_of(total, database, conflict, 1)
}

/// The choice to keep the side of `conflict` that database `maker` made, as `database` lists it.
fn keep_side_of(total: &Total, database: usize, conflict: &str, maker: usize) -> Choice {
    let world = &total.world;
    let details = view::details(&world.dbs[database], &admin(world, database), conflict).unwrap();
    let device = world.dbs[maker].device_id();
    let held = details
        .sides
        .iter()
        .find(|side| side.key.starts_with(&device))
        .unwrap();
    Choice::KeepSide {
        side: held.key.clone(),
        also: None,
    }
}

/// A discount of 3, then 2 units on database 0 and `held` on database 1, one after the other, so
/// database 0's apply and database 1's are the other side of an `items` conflict.
fn discounted_beside_two_edits(held: &[i32]) -> (Total, String) {
    let total = Total::new(3);
    total.save(2, 3, 3.0);
    total.save(0, 2, 0.0);
    for &quantity in held {
        total.save(1, quantity, 0.0);
    }
    total.world.merge();
    let conflict = open_id(&total.world.dbs[0], "items");
    (total, conflict)
}

/// Spec 012 FR-025 and FR-026: the pick is judged where it is made, so a held side that is valid
/// now is kept, also when its own edit was judged beside a discount that is gone.
#[test]
fn a_held_side_that_is_valid_by_now_can_be_kept() {
    for held in [&[1][..], &[4, 1]] {
        let case = format!("held {held:?}");
        let (total, conflict) = discounted_beside_two_edits(held);
        total.save(0, 2, 0.0);
        total.world.merge();
        let choice = keep_held_side(&total, 0, &conflict);

        choose(&total.world, 0, &conflict, &choice);
        total.world.merge();

        assert_settled(&total.world, |replica| {
            total.assert_sale(replica, 1, 0.0, &case);
            assert_eq!(state_of(replica, &conflict), "resolved", "{case}");
            assert_eq!(opened(replica), Vec::<String>::new(), "{case}");
        });
    }
}

#[test]
fn a_held_side_whose_total_would_be_below_zero_cannot_be_kept() {
    let (total, conflict) = discounted_beside_two_edits(&[1]);
    let (replica, actor) = (&total.world.dbs[0], admin(&total.world, 0));
    let choice = keep_held_side(&total, 0, &conflict);
    let token = view::details(replica, &actor, &conflict).unwrap().token;
    let before = last_write(replica);

    let refused = view::preview(replica, &actor, &conflict, &token, &choice);
    assert!(refused.is_err(), "the total would be below 0");
    assert!(view::save(replica, &actor, &conflict, &token, &choice).is_err());

    assert_eq!(last_write(replica), before, "nothing is written");
    total.assert_sale(replica, 2, 3.0, "refused");
    assert_eq!(state_of(replica, &conflict), "open");
}

/// An edit that had received the pick applies on top of the kept side. One that had not replaced
/// the other side, and is held with it (FR-021).
#[test]
fn only_an_edit_that_received_the_pick_applies_on_the_kept_side() {
    for received in [true, false] {
        let case = format!("received {received}");
        let (total, conflict) = discounted_beside_two_edits(&[1]);
        total.save(0, 2, 0.0);
        total.world.merge();
        let choice = keep_held_side(&total, 0, &conflict);
        choose(&total.world, 0, &conflict, &choice);
        if received {
            total.world.merge();
        }
        total.save(1, 5, 0.0);
        total.world.merge();

        assert_settled(&total.world, |replica| {
            let units = if received { 5 } else { 1 };
            total.assert_sale(replica, units, 0.0, &case);
            if received {
                assert_eq!(opened(replica), Vec::<String>::new(), "{case}");
            }
        });
    }
}

/// A discount saved on a database that had not received the pick, which takes the total below 0
/// with the kept side: after the pick in agreed order it is held. Before it, its database had
/// received the side's write, so the discount stands and the pick is held.
#[test]
fn an_unseen_discount_and_a_pick_that_break_the_total_hold_one_of_them() {
    for discount_first in [true, false] {
        let case = format!("discount first {discount_first}");
        let (total, conflict) = discounted_beside_two_edits(&[1]);
        total.save(0, 2, 0.0);
        total.world.merge();
        let choice = keep_held_side(&total, 0, &conflict);
        if discount_first {
            total.save(2, 2, 3.0);
            choose(&total.world, 0, &conflict, &choice);
        } else {
            choose(&total.world, 0, &conflict, &choice);
            later(&total.world, 2);
            total.save(2, 2, 3.0);
        }
        total.world.merge();

        assert_settled(&total.world, |replica| {
            if discount_first {
                total.assert_sale(replica, 2, 3.0, &case);
            } else {
                total.assert_sale(replica, 1, 0.0, &case);
            }
            assert_eq!(open_of(replica, "combined_rule"), 1, "{case}");
        });
    }
}

/// A discount that the rule holds beside the side picked stays held: writes before the pick are
/// judged as before it.
#[test]
fn a_pick_is_not_refused_for_a_discount_already_held_beside_that_side() {
    let total = Total::new(3);
    total.save(0, 2, 0.0);
    total.save(1, 1, 0.0);
    total.save(2, 3, 5.0);
    total.world.merge();
    let conflict = open_id(&total.world.dbs[0], "items");
    let choice = keep_held_side(&total, 0, &conflict);

    choose(&total.world, 0, &conflict, &choice);
    total.world.merge();

    assert_settled(&total.world, |replica| {
        total.assert_sale(replica, 1, 0.0, "kept");
        assert_eq!(state_of(replica, &conflict), "resolved");
    });
}

/// The pick sets aside the later edit, but not the discount saved with it, which the kept side
/// cannot bear.
#[test]
fn a_side_cannot_be_kept_below_a_discount_saved_over_it() {
    let total = Total::new(2);
    total.save(0, 1, 0.0);
    total.save(1, 2, 0.0);
    total.world.merge();
    total.save(0, 4, 6.0);
    total.world.merge();
    let conflict = open_id(&total.world.dbs[0], "items");
    let (replica, actor) = (&total.world.dbs[0], admin(&total.world, 0));
    let choice = keep_side_of(&total, 0, &conflict, 0);
    let token = view::details(replica, &actor, &conflict).unwrap().token;
    let before = last_write(replica);

    let refused = view::preview(replica, &actor, &conflict, &token, &choice);
    assert!(refused.is_err(), "the total would be below 0: {refused:?}");
    assert!(view::save(replica, &actor, &conflict, &token, &choice).is_err());

    assert_eq!(last_write(replica), before, "nothing is written");
    total.assert_sale(replica, 4, 6.0, "refused");
}

/// The refusal also holds while the rule already lists the sale for a discount it holds.
#[test]
fn a_side_below_zero_is_refused_beside_an_open_combined_rule() {
    let total = Total::new(3);
    total.save(2, 3, 3.0);
    total.save(0, 2, 0.0);
    total.save(1, 1, 0.0);
    total.save(2, 3, 5.0);
    total.world.merge();
    let conflict = open_id(&total.world.dbs[0], "items");
    assert_eq!(open_of(&total.world.dbs[0], "combined_rule"), 1);
    let (replica, actor) = (&total.world.dbs[0], admin(&total.world, 0));
    let choice = keep_held_side(&total, 0, &conflict);
    let token = view::details(replica, &actor, &conflict).unwrap().token;
    let before = last_write(replica);

    let refused = view::preview(replica, &actor, &conflict, &token, &choice);
    assert!(refused.is_err(), "the total would be below 0: {refused:?}");
    assert!(view::save(replica, &actor, &conflict, &token, &choice).is_err());
    assert_eq!(last_write(replica), before, "nothing is written");
}

/// Checks that every side `keep_side` lists as unavailable is one the preview refuses, and no other,
/// and returns how many are listed as unavailable.
fn unavailable_sides(total: &Total, conflict: &str, case: &str) -> usize {
    let (replica, actor) = (&total.world.dbs[0], admin(&total.world, 0));
    let details = view::details(replica, &actor, conflict).unwrap();
    let option = details
        .choices
        .iter()
        .find(|one| one.kind == "keep_side")
        .unwrap();
    for target in &option.options {
        let choice = Choice::KeepSide {
            side: target.id.clone(),
            also: None,
        };
        let preview = view::preview(replica, &actor, conflict, &details.token, &choice);
        assert_eq!(
            target.reason.is_some(),
            preview.is_err(),
            "{case}: {target:?} {preview:?}"
        );
    }
    let listed = option.options.iter().filter(|one| one.reason.is_some());
    let listed = listed.count();
    assert_eq!(option.available, listed < option.options.len(), "{case}");
    listed
}

/// Spec 012 FR-025: a side whose total would be below 0 is listed as unavailable, with the reason.
#[test]
fn a_side_that_would_total_below_zero_is_listed_as_unavailable() {
    let (total, conflict) = discounted_beside_two_edits(&[1]);
    assert_eq!(unavailable_sides(&total, &conflict, "held"), 1);

    for held in [&[1][..], &[4, 1]] {
        let (total, conflict) = discounted_beside_two_edits(held);
        total.save(0, 2, 0.0);
        total.world.merge();
        assert_eq!(unavailable_sides(&total, &conflict, "discount gone"), 0);
    }

    // The applying side was edited again, with a discount the other side cannot bear.
    let total = Total::new(2);
    total.save(0, 1, 0.0);
    total.save(1, 2, 0.0);
    total.world.merge();
    total.save(0, 4, 6.0);
    total.world.merge();
    let conflict = open_id(&total.world.dbs[0], "items");
    unavailable_sides(&total, &conflict, "discount over the applying side");

    // A discount the rule holds already.
    let total = Total::new(3);
    total.save(0, 2, 0.0);
    total.save(1, 1, 0.0);
    total.save(2, 3, 5.0);
    total.world.merge();
    let conflict = open_id(&total.world.dbs[0], "items");
    unavailable_sides(&total, &conflict, "discount held");
}

/// The same for a dispute over an `items` conflict, whose decisions are set aside before a side is
/// picked again.
#[test]
fn a_dispute_lists_a_side_below_zero_as_unavailable() {
    for discount in [0.0, 3.0] {
        let case = format!("discount {discount}");
        let (total, conflict) = discounted_beside_two_edits(&[1]);
        total.save(0, 2, 0.0);
        total.world.merge();
        choose(
            &total.world,
            0,
            &conflict,
            &keep_side_of(&total, 0, &conflict, 0),
        );
        choose(
            &total.world,
            1,
            &conflict,
            &keep_side_of(&total, 1, &conflict, 1),
        );
        total.world.merge();
        if discount > 0.0 {
            total.save(2, 2, discount);
            total.world.merge();
        }
        let dispute = open_id(&total.world.dbs[0], "resolution");
        let listed = unavailable_sides(&total, &dispute, &case);
        assert_eq!(listed, usize::from(discount > 0.0), "{case}");
    }
}

/// The discount a disputed `edit` wrote is set aside with it, for the list as for the preview.
#[test]
fn a_disputed_discount_does_not_count_against_a_side() {
    // (the discount before the decisions, the one the applied edit saves)
    for (before, decided) in [(0.0, 3.0), (3.0, 0.0)] {
        let case = format!("before {before}, decided {decided}");
        let (total, conflict) = discounted_beside_two_edits(&[1]);
        total.save(0, 2, before);
        total.world.merge();
        choose(&total.world, 0, &conflict, &total.edit(2, decided));
        later(&total.world, 1);
        choose(
            &total.world,
            1,
            &conflict,
            &keep_side_of(&total, 1, &conflict, 0),
        );
        total.world.merge();

        let dispute = open_id(&total.world.dbs[0], "resolution");
        let stored: f64 = total.world.dbs[0].value("Sale", &total.sale, "discount");
        assert_eq!(stored, decided, "the edit applies, {case}");
        let listed = unavailable_sides(&total, &dispute, &case);
        assert_eq!(listed, usize::from(before > 0.0), "{case}");
    }
}
