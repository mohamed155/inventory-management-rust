#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T070: one conflict decided twice, on databases that had not seen each other's decision
//! (research R3, FR-045, FR-046, SC-003). Equal decisions count once; different ones are a dispute.
//!
//! `admins[0]` makes every decision, on both databases: they are an admin in all that either had seen.

mod common;

use std::collections::BTreeMap;

use inventory_management::conflicts::effects::{AlsoInput, Choice, MoneyAnswer};
use inventory_management::conflicts::view::{details, preview, save};
use inventory_management::products::repo as products;
use inventory_management::products::ProductBatchInput;
use inventory_management::sales::{write as sales, SaleInput, SaleLineInput, SalePaymentInput};
use inventory_management::sync::actor::acting_user;
use serde_json::{json, Value};

use common::sync::{
    assert_converged, converge, envelope, exchange, now_ms, snapshot, tick, Built, Replica,
    Resolving, World, PRICE,
};

const AT: &str = "2026-06-10T20:30:00.000Z";

// ---- reading ------------------------------------------------------------------------------------

/// A `[device, seq]`: the latest change of `replica`'s own.
fn last_write(replica: &Replica) -> (String, i64) {
    replica
        .query_row(
            "SELECT d.deviceId, c.seq FROM \"Change\" c JOIN Device d ON d.localId = c.device
             JOIN DeviceSelf s ON s.device = c.device ORDER BY c.seq DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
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

fn text(replica: &Replica, sql: &str, id: &str) -> String {
    replica.query_row(sql, [id], |row| row.get(0)).unwrap()
}

fn number(replica: &Replica, sql: &str, id: &str) -> i64 {
    replica.query_row(sql, [id], |row| row.get(0)).unwrap()
}

fn state_of(replica: &Replica, conflict: &str) -> String {
    text(
        replica,
        "SELECT state FROM Conflict WHERE id = ?1",
        conflict,
    )
}

/// The types of the open conflicts.
fn open(replica: &Replica) -> Vec<String> {
    replica
        .prepare("SELECT type FROM Conflict WHERE state = 'open' ORDER BY type")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Whether an open conflict lists the change `write` with `role`.
fn listed(replica: &Replica, write: &(String, i64), role: &str) -> bool {
    replica
        .query_row(
            "SELECT COUNT(*) FROM ConflictPart p JOIN Device d ON d.localId = p.device
             JOIN Conflict c ON c.id = p.conflictId
             WHERE c.state = 'open' AND d.deviceId = ?1 AND p.seq = ?2 AND p.role = ?3",
            rusqlite::params![write.0, write.1, role],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
        > 0
}

/// The `(state, round)` of every decision about `conflict`, in agreed order.
fn decisions(replica: &Replica, conflict: &str) -> Vec<(String, i64)> {
    replica
        .prepare(
            "SELECT x.state, x.round FROM Decision x
             JOIN \"Change\" c ON c.device = x.device AND c.seq = x.seq
             JOIN Device d ON d.localId = x.device
             WHERE x.conflictId = ?1 ORDER BY c.clockMs, c.counter, d.deviceId",
        )
        .unwrap()
        .query_map([conflict], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn states(all: &[(&str, i64)]) -> Vec<(String, i64)> {
    all.iter()
        .map(|&(state, round)| (state.to_owned(), round))
        .collect()
}

/// The business rows, without those that hold one of `left_out`.
fn business(replica: &Replica, left_out: &[String]) -> Vec<String> {
    const TABLES: [&str; 13] = [
        "User ",
        "Inventory ",
        "Customer ",
        "Provider ",
        "Product ",
        "ProductBatch ",
        "Purchase ",
        "PurchaseItem ",
        "Sale ",
        "SaleItem ",
        "StockMovement ",
        "Payment ",
        "AppliedAmount ",
    ];
    snapshot(replica)
        .into_iter()
        .filter(|row| TABLES.iter().any(|table| row.starts_with(table)))
        .filter(|row| !left_out.iter().any(|id| row.contains(id.as_str())))
        .collect()
}

// ---- deciding -----------------------------------------------------------------------------------

/// Writes something of no concern on `database`, so that its next change is later in agreed order
/// than all so far. Returns the ID of what it wrote.
fn later(world: &World, database: usize) -> String {
    tick();
    // A user, since a test may leave no inventory.
    world.dbs[database].user_at(
        now_ms(),
        &world.admins[0],
        &uuid::Uuid::new_v4().to_string(),
        "assistant",
    )
}

/// Stores `resolving` on database `database`, after it was accepted, and returns its write.
fn decide(world: &World, database: usize, resolving: &Resolving) -> (String, i64) {
    let replica = &world.dbs[database];
    let admin = &world.admins[0];
    resolving.check(replica, admin).expect("a valid resolution");
    resolving.store(replica, admin);
    last_write(replica)
}

/// Databases 0 and 1 make the decision `make` builds, database 1 later, and exchange. It closes the
/// conflict once, and the data is what database 0 alone made it.
fn equal(world: &World, built: &Built, make: impl Fn(&World, &Replica) -> Resolving) {
    let [first, second] = [0, 1].map(|database| make(world, &world.dbs[database]));
    assert_eq!(first.key(), second.key(), "one decision");
    decide(world, 0, &first);
    assert_eq!(state_of(&world.dbs[0], &built.id), "resolved", "after one");
    let once = business(&world.dbs[0], &[]);
    let added = later(world, 1);
    decide(world, 1, &second);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(
            decisions(replica, &built.id),
            states(&[("applied", 1), ("same", 1)])
        );
        assert_eq!(state_of(replica, &built.id), "resolved");
        assert_eq!(open(replica), Vec::<String>::new());
        assert_eq!(business(replica, std::slice::from_ref(&added)), once);
    }
}

fn with_ops(replica: &Replica, built: &Built, choice: Value, ops: Vec<Value>) -> Resolving {
    let mut resolving = Resolving::of(replica, &built.id, choice);
    resolving.ops = ops;
    resolving
}

fn address(replica: &Replica, built: &Built, value: &str) -> Resolving {
    let choice = json!({"kind": "value", "value": value});
    let mut resolving = Resolving::of(replica, &built.id, choice);
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![
        json!({"op": "set", "type": "Customer", "id": built.scope_id,
        "fields": {"address": {"value": value, "replaces": replaces}}}),
    ];
    resolving
}

fn address_of(replica: &Replica, built: &Built) -> String {
    replica.value("Customer", &built.scope_id, "address")
}

/// The record of a side with `role`.
fn side_record(resolving: &Resolving, role: &str) -> String {
    let parts = resolving.sides["parts"].as_array().unwrap();
    let part = parts.iter().find(|part| part[2] == role).unwrap();
    part[4].as_str().unwrap().to_owned()
}

/// The write of a side that database 1 made.
fn side_of_second(world: &World, resolving: &Resolving) -> Value {
    let device = world.dbs[1].device_id();
    resolving
        .side_writes(None)
        .into_iter()
        .rfind(|write| write[0] == device.as_str())
        .expect("a side of database 1")
}

fn keep_side(world: &World, replica: &Replica, built: &Built, field: &str) -> Resolving {
    let probe = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let write = side_of_second(world, &probe);
    with_ops(
        replica,
        built,
        json!({"kind": "keep_side", "write": write}),
        vec![
            json!({"op": "pick", "type": built.record_type, "id": built.scope_id,
                    "field": field, "write": write}),
        ],
    )
}

/// One line of `quantity` units in place of the sale's line.
fn edited_items(replica: &Replica, built: &Built, quantity: i64) -> Resolving {
    let sale = &built.scope_id;
    let line = |column: &str| {
        text(
            replica,
            &format!("SELECT {column} FROM SaleItem WHERE saleId = ?1"),
            sale,
        )
    };
    let (product, batch) = (line("productId"), line("batchId"));
    let now = number(
        replica,
        "SELECT quantity FROM SaleItem WHERE saleId = ?1",
        sale,
    );
    let chosen = json!({"productId": product, "batchId": batch, "quantity": quantity,
                        "unitPrice": PRICE});
    let mut resolving = Resolving::of(
        replica,
        &built.id,
        json!({"kind": "edit", "lines": [chosen], "discount": 0.0}),
    );
    let mut new = chosen.clone();
    new["id"] = "".into();
    resolving.ops = vec![json!({
        "op": "items", "type": "Sale", "id": sale, "lines": [new],
        "movements": [{"id": "", "batchId": batch, "change": now - quantity,
            "kind": "sale_edited", "createdAt": AT, "beforeUpgrade": false, "saleId": sale}],
        "replaces": resolving.side_writes(None),
    })];
    resolving
}

fn payment(sale: &str, cents: i64) -> Value {
    json!({"op": "payment", "id": "", "saleId": sale, "cents": cents, "kind": "correction",
           "createdAt": AT})
}

fn amount(replica: &Replica, built: &Built, cents: i64) -> Resolving {
    let now: i64 = replica
        .query_row(
            "SELECT CAST(ROUND(paidAmount * 100) AS INTEGER) FROM Sale WHERE id = ?1",
            [&built.scope_id],
            |row| row.get(0),
        )
        .unwrap();
    let choice = json!({"kind": "amount", "cents": cents});
    let mut resolving = Resolving::of(replica, &built.id, choice);
    let mut entry = payment(&built.scope_id, cents - now);
    entry["replaces"] = json!(resolving.side_writes(None));
    resolving.ops = vec![entry];
    resolving
}

fn paid(replica: &Replica, built: &Built) -> f64 {
    replica.value("Sale", &built.scope_id, "paidAmount")
}

// ---- equal decisions, one test per kind ---------------------------------------------------------

#[test]
fn the_same_value_counts_once() {
    let world = World::new(2);
    let built = world.field(0);
    equal(&world, &built, |_, replica| {
        address(replica, &built, "Third St")
    });
}

#[test]
fn keeping_an_edited_record_twice_counts_once() {
    let world = World::new(2);
    let built = world.edit_delete(0);
    equal(&world, &built, |_, replica| {
        with_ops(replica, &built, json!({"kind": "keep"}), vec![])
    });
}

#[test]
fn the_same_delete_counts_once() {
    let world = World::new(2);
    let built = world.edit_delete(0);
    equal(&world, &built, |_, replica| {
        with_ops(
            replica,
            &built,
            json!({"kind": "delete"}),
            vec![
                json!({"op": "delete", "type": "Customer", "id": built.scope_id,
                        "movements": []}),
            ],
        )
    });
}

#[test]
fn picking_the_same_items_counts_once() {
    let world = World::new(2);
    let built = world.items(0);
    equal(&world, &built, |world, replica| {
        keep_side(world, replica, &built, "items")
    });
}

#[test]
fn the_same_new_items_count_once() {
    let world = World::new(2);
    let built = world.items(0);
    equal(&world, &built, |_, replica| {
        edited_items(replica, &built, 3)
    });
}

#[test]
fn the_same_stock_count_counts_once() {
    let world = World::new(2);
    let built = world.count_correction(0);
    let batch = &built.scope_id;
    equal(&world, &built, |_, replica| {
        let mut resolving =
            Resolving::of(replica, &built.id, json!({"kind": "count", "count": 85}));
        let replaces = resolving.side_writes(None);
        resolving.ops = vec![
            json!({"op": "movement", "id": "", "batchId": batch, "change": -5,
            "kind": "stock_correction", "createdAt": AT, "beforeUpgrade": false,
            "purpose": "recount", "replaces": replaces}),
        ];
        resolving
    });
}

#[test]
fn the_same_paid_amount_counts_once() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    equal(&world, &built, |_, replica| amount(replica, &built, 400));
}

#[test]
fn keeping_a_discount_above_the_total_twice_counts_once() {
    let world = World::new(2);
    let built = world.combined_rule(0);
    equal(&world, &built, |_, replica| {
        with_ops(replica, &built, json!({"kind": "keep"}), vec![])
    });
}

/// Gives the held record of a duplicate another value.
fn assign(replica: &Replica, built: &Built, column: &str, value: Value) -> Resolving {
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let keeper = side_record(&resolving, "applied");
    let other = side_record(&resolving, "held");
    resolving.choice =
        json!({"kind": "assign", "keeper": keeper, "others": {other.clone(): value}});
    let replaces = resolving.side_writes(Some(&other));
    resolving.ops = vec![json!({"op": "set", "type": built.record_type, "id": other,
        "fields": {column: {"value": value, "replaces": replaces}}})];
    resolving
}

#[test]
fn the_same_phones_count_once() {
    let world = World::new(2);
    let built = world.duplicate_phone(0);
    equal(&world, &built, |_, replica| {
        assign(replica, &built, "phone", Value::Null)
    });
}

#[test]
fn the_same_usernames_count_once() {
    let world = World::new(2);
    let built = world.duplicate_username();
    equal(&world, &built, |_, replica| {
        assign(replica, &built, "username", json!("someone-else"))
    });
}

#[test]
fn keeping_the_last_admin_twice_counts_once() {
    let world = World::new(2);
    let built = world.last_admin();
    equal(&world, &built, |_, replica| {
        with_ops(replica, &built, json!({"kind": "keep"}), vec![])
    });
}

#[test]
fn the_same_new_admin_counts_once() {
    let world = World::new(2);
    let built = world.last_admin();
    let assistant = &world.assistants[0];
    equal(&world, &built, |_, replica| {
        let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
        let held = side_record(&resolving, "held");
        resolving.choice = json!({"kind": "promote", "admin": assistant, "user": held});
        let replaces = resolving.side_writes(Some(&held));
        resolving.ops = vec![
            json!({"op": "set", "type": "User", "id": assistant,
                "fields": {"role": {"value": "admin",
                    "replaces": [creation(replica, assistant)]}}}),
            json!({"op": "set", "type": "User", "id": held,
                "fields": {"role": {"value": "assistant", "replaces": replaces}}}),
        ];
        resolving
    });
}

/// The inventory that was kept, and the other one.
fn inventories_of(world: &World, replica: &Replica, built: &Built) -> (String, String) {
    let probe = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let kept = side_record(&probe, "held");
    let gone = world
        .inventories
        .iter()
        .find(|inventory| **inventory != kept)
        .unwrap()
        .clone();
    (kept, gone)
}

fn delete_of_inventory(id: &str) -> Value {
    json!({"op": "delete", "type": "Inventory", "id": id, "movements": []})
}

/// The change that deleted a record.
fn deletion(replica: &Replica, id: &str) -> Value {
    replica
        .lines()
        .iter()
        .map(|line| envelope(line))
        .find(|change| {
            change["body"]["ops"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["op"] == "delete" && op["id"] == id)
        })
        .map(|change| json!([change["device"], change["seq"]]))
        .expect("a deleting change")
}

#[test]
fn bringing_back_the_same_inventory_counts_once() {
    let world = World::new(2);
    let built = world.last_inventory();
    equal(&world, &built, |world, replica| {
        let (kept, gone) = inventories_of(world, replica, &built);
        with_ops(
            replica,
            &built,
            json!({"kind": "swap", "inventory": gone}),
            vec![
                json!({"op": "restore", "type": "Inventory", "id": gone,
                       "deletes": [deletion(replica, &gone)]}),
                delete_of_inventory(&kept),
            ],
        )
    });
    let (kept, gone) = (&world.inventories[1], &world.inventories[0]);
    for replica in &world.dbs {
        let exists = |id: &str| {
            replica
                .query_row("SELECT 1 FROM Inventory WHERE id = ?1", [id], |_| Ok(()))
                .is_ok()
        };
        assert_eq!((exists(gone), exists(kept)), (true, false), "swapped");
    }
}

#[test]
fn moving_the_records_to_the_same_customer_counts_once() {
    let world = World::new(2);
    let built = world.add_delete(0);
    let taker = &world.shops[0].customer;
    equal(&world, &built, |_, replica| {
        let sale = text(
            replica,
            "SELECT id FROM Sale WHERE customerId = ?1",
            &built.scope_id,
        );
        with_ops(
            replica,
            &built,
            json!({"kind": "move", "to": taker}),
            vec![
                json!({"op": "set", "type": "Sale", "id": sale, "fields": {"customerId":
                    {"value": taker, "replaces": [creation(replica, &sale)]}}}),
                json!({"op": "delete", "type": "Customer", "id": built.scope_id,
                       "movements": []}),
            ],
        )
    });
}

/// The largest payment of the sale.
fn largest_payment(replica: &Replica, sale: &str) -> (String, i64) {
    replica
        .query_row(
            "SELECT id, amountCents FROM Payment WHERE saleId = ?1
             ORDER BY amountCents DESC LIMIT 1",
            [sale],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

#[test]
fn removing_the_same_payment_counts_once() {
    let world = World::new(2);
    let built = world.payment_range(0);
    equal(&world, &built, |_, replica| {
        let (id, cents) = largest_payment(replica, &built.scope_id);
        let mut entry = payment(&built.scope_id, -cents);
        entry["purpose"] = "removed".into();
        entry["removes"] = id.clone().into();
        with_ops(
            replica,
            &built,
            json!({"kind": "remove", "payments": [id]}),
            vec![entry],
        )
    });
}

#[test]
fn returning_the_extra_money_twice_counts_once() {
    let world = World::new(2);
    let built = world.payment_range(0);
    equal(&world, &built, |_, replica| {
        // 5.00 paid for a total of 2.00.
        let mut entry = payment(&built.scope_id, -300);
        entry["purpose"] = "returned".into();
        with_ops(replica, &built, json!({"kind": "returned"}), vec![entry])
    });
}

/// A shortage of 20: the sale that is short and a second batch of its product with 50 units.
fn shortage(world: &World) -> (Built, String, String) {
    let built = world.shortage(0);
    let replica = &world.dbs[0];
    let product = text(
        replica,
        "SELECT productId FROM ProductBatch WHERE id = ?1",
        &built.scope_id,
    );
    let second = products::create(
        replica,
        &world.inventories[0],
        &ProductBatchInput {
            id: None,
            product_id: Some(product),
            name: None,
            description: None,
            unit_price: Some(PRICE),
            is_expirable: Some(false),
            quantity: 50,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .unwrap()
    .id;
    world.merge();
    let probe = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let sale = side_record(&probe, "held");
    (built, sale, second)
}

fn cover(replica: &Replica, built: &Built, part: Value, ops: Vec<Value>) -> Resolving {
    let mut resolving = with_ops(
        replica,
        built,
        json!({"kind": "cover", "parts": [part]}),
        ops,
    );
    resolving.covers = json!({ built.scope_id.clone(): 20 });
    resolving
}

/// The `items` of the short sale with these `(batch, quantity)` lines, and the stock it moves.
fn lines_of_sale(
    replica: &Replica,
    sale: &str,
    lines: &[(&str, i64)],
    movements: &[(&str, i64)],
) -> Value {
    let product = text(
        replica,
        "SELECT productId FROM SaleItem WHERE saleId = ?1",
        sale,
    );
    let lines: Vec<Value> = lines
        .iter()
        .map(|(batch, quantity)| {
            json!({"id": "", "productId": product, "batchId": batch, "quantity": quantity,
                   "unitPrice": PRICE})
        })
        .collect();
    let movements: Vec<Value> = movements
        .iter()
        .map(|(batch, change)| {
            json!({"id": "", "batchId": batch, "change": change, "kind": "sale_edited",
                   "createdAt": AT, "beforeUpgrade": false, "saleId": sale})
        })
        .collect();
    json!({"op": "items", "type": "Sale", "id": sale, "lines": lines, "movements": movements,
           "replaces": [creation(replica, sale)]})
}

#[test]
fn handing_the_goods_over_twice_counts_once() {
    let world = World::new(2);
    let (built, _, _) = shortage(&world);
    let batch = &built.scope_id;
    equal(&world, &built, |_, replica| {
        cover(
            replica,
            &built,
            json!({"how": "handed_over", "batchId": batch, "units": 20}),
            vec![
                json!({"op": "movement", "id": "", "batchId": batch, "change": 20,
                "kind": "stock_correction", "createdAt": AT, "beforeUpgrade": false,
                "purpose": "handed_over"}),
            ],
        )
    });
}

#[test]
fn the_same_cancel_counts_once() {
    let world = World::new(2);
    let (built, sale, _) = shortage(&world);
    let batch = &built.scope_id;
    equal(&world, &built, |_, replica| {
        cover(
            replica,
            &built,
            json!({"how": "cancel", "saleId": sale}),
            vec![
                json!({"op": "delete", "type": "Sale", "id": sale, "movements": [
                {"id": "", "batchId": batch, "change": 60, "kind": "sale_deleted",
                 "createdAt": AT, "beforeUpgrade": false, "saleId": sale}]}),
            ],
        )
    });
}

#[test]
fn the_same_reduced_sale_counts_once() {
    let world = World::new(2);
    let (built, sale, _) = shortage(&world);
    let batch = &built.scope_id;
    equal(&world, &built, |_, replica| {
        cover(
            replica,
            &built,
            json!({"how": "reduce", "saleId": sale, "batchId": batch, "units": 20}),
            vec![lines_of_sale(
                replica,
                &sale,
                &[(batch, 40)],
                &[(batch, 20)],
            )],
        )
    });
}

#[test]
fn moving_to_the_same_batch_counts_once() {
    let world = World::new(2);
    let (built, sale, second) = shortage(&world);
    let batch = &built.scope_id;
    equal(&world, &built, |_, replica| {
        cover(
            replica,
            &built,
            json!({"how": "other_batch", "batchId": batch, "otherBatchId": second, "units": 20}),
            vec![lines_of_sale(
                replica,
                &sale,
                &[(batch, 40), (&second, 20)],
                &[(batch, 20), (&second, -20)],
            )],
        )
    });
}

// ---- disputes -----------------------------------------------------------------------------------

/// Databases 0 and 1 give one address two different values, database 1 later. `edit` runs on a
/// database right after its decision. Returns the original and the two decisions.
struct Dispute {
    world: World,
    original: Built,
    decisions: [(String, i64); 2],
    edit: Option<(String, i64)>,
}

fn dispute(edit: Option<(usize, &str)>) -> Dispute {
    let world = World::new(2);
    let original = world.field(0);
    let mut edited = None;
    let decisions = [(0, "Nile St"), (1, "Port Rd")].map(|(database, value)| {
        let resolving = address(&world.dbs[database], &original, value);
        let decision = decide(&world, database, &resolving);
        if let Some((_, value)) = edit.filter(|edit| edit.0 == database) {
            tick();
            world.dbs[database].edit_at(
                now_ms(),
                &world.admins[0],
                "Customer",
                &original.scope_id,
                "address",
                value,
            );
            edited = Some(last_write(&world.dbs[database]));
        }
        later(&world, 1);
        decision
    });
    world.merge();
    Dispute {
        world,
        original,
        decisions,
        edit: edited,
    }
}

impl Dispute {
    /// The open `resolution` conflict.
    fn built(&self) -> Built {
        let id = self.world.dbs[0]
            .query_row(
                "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        Built {
            id,
            kind: "resolution",
            ..self.original.clone()
        }
    }

    /// Database `database` takes the decision that was held.
    fn adopt(&self, database: usize, dispute: &Built) -> Resolving {
        let write = json!([self.decisions[1].0, self.decisions[1].1]);
        with_ops(
            &self.world.dbs[database],
            dispute,
            json!({"kind": "adopt", "write": write}),
            vec![json!({"op": "adopt", "write": write})],
        )
    }

    /// Everything about this conflict is settled and the address is `value`, everywhere.
    fn settled(&self, dispute: &Built, value: &str) {
        for replica in &self.world.dbs {
            assert_eq!(state_of(replica, &dispute.id), "resolved");
            assert_eq!(state_of(replica, &self.original.id), "resolved");
            assert_eq!(open(replica), Vec::<String>::new());
            assert_eq!(address_of(replica, &self.original), value);
        }
    }
}

#[test]
fn different_values_are_a_dispute_that_names_both_decisions() {
    let dispute = dispute(None);
    let built = dispute.built();

    for replica in &dispute.world.dbs {
        assert_eq!(address_of(replica, &dispute.original), "Nile St");
        assert_eq!(open(replica), vec!["resolution".to_owned()]);
        assert!(listed(replica, &dispute.decisions[0], "applied"));
        assert!(listed(replica, &dispute.decisions[1], "held"));
        assert_eq!(
            decisions(replica, &dispute.original.id),
            states(&[("applied", 1), ("held", 1)])
        );
    }
    assert_eq!(built.kind, "resolution");
}

#[test]
fn different_amounts_apply_only_one_of_them() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    let [first, second] =
        [(0, 400), (1, 200)].map(|(database, cents)| amount(&world.dbs[database], &built, cents));
    decide(&world, 0, &first);
    later(&world, 1);
    decide(&world, 1, &second);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(paid(replica, &built), 4.0);
        assert_eq!(open(replica), vec!["resolution".to_owned()]);
    }
}

#[test]
fn different_ways_of_covering_apply_only_one_of_them() {
    let world = World::new(2);
    let (built, sale, _) = shortage(&world);
    let batch = built.scope_id.clone();
    let handed = cover(
        &world.dbs[0],
        &built,
        json!({"how": "handed_over", "batchId": batch, "units": 20}),
        vec![
            json!({"op": "movement", "id": "", "batchId": batch, "change": 20,
            "kind": "stock_correction", "createdAt": AT, "beforeUpgrade": false,
            "purpose": "handed_over"}),
        ],
    );
    let cancelled = cover(
        &world.dbs[1],
        &built,
        json!({"how": "cancel", "saleId": sale}),
        vec![
            json!({"op": "delete", "type": "Sale", "id": sale, "movements": [
            {"id": "", "batchId": batch, "change": 60, "kind": "sale_deleted",
             "createdAt": AT, "beforeUpgrade": false, "saleId": sale}]}),
        ],
    );
    decide(&world, 0, &handed);
    later(&world, 1);
    decide(&world, 1, &cancelled);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(replica.value::<i64>("ProductBatch", &batch, "quantity"), 0);
        assert_eq!(
            number(
                replica,
                "SELECT quantity FROM SaleItem WHERE saleId = ?1",
                &sale
            ),
            60,
            "the cancel is not applied"
        );
        assert_eq!(open(replica), vec!["resolution".to_owned()]);
    }
}

#[test]
fn adopting_the_held_decision_applies_it() {
    let dispute = dispute(None);
    let built = dispute.built();

    decide(&dispute.world, 0, &dispute.adopt(0, &built));
    dispute.world.merge();

    dispute.settled(&built, "Port Rd");
}

#[test]
fn the_same_adopt_counts_once() {
    let dispute = dispute(None);
    let built = dispute.built();
    let [first, second] = [0, 1].map(|database| dispute.adopt(database, &built));
    assert_eq!(first.key(), second.key(), "one decision");

    decide(&dispute.world, 0, &first);
    later(&dispute.world, 1);
    decide(&dispute.world, 1, &second);
    dispute.world.merge();

    for replica in &dispute.world.dbs {
        assert_eq!(
            decisions(replica, &built.id),
            states(&[("applied", 1), ("same", 1)])
        );
    }
    dispute.settled(&built, "Port Rd");
}

/// An edit made on top of the decision that counted does not reopen the conflict after `adopt` (the
/// format contract, Replay 2).
#[test]
fn an_edit_made_before_adopt_does_not_reopen_the_conflict() {
    let dispute = dispute(Some((0, "Sea Rd")));
    let built = dispute.built();

    decide(&dispute.world, 0, &dispute.adopt(0, &built));
    dispute.world.merge();

    dispute.settled(&built, "Port Rd");
}

#[test]
fn an_edit_on_the_held_decision_is_held_with_it() {
    let dispute = dispute(Some((1, "Sea Rd")));
    let edit = dispute.edit.clone().unwrap();

    for replica in &dispute.world.dbs {
        assert_eq!(address_of(replica, &dispute.original), "Nile St");
        assert!(listed(replica, &edit, "held"), "the edit is listed");
    }
}

/// Adopting the decision applies what was made on top of it.
#[test]
fn adopting_a_decision_brings_the_edit_made_on_it() {
    let dispute = dispute(Some((1, "Sea Rd")));
    let built = dispute.built();

    decide(&dispute.world, 0, &dispute.adopt(0, &built));
    dispute.world.merge();

    dispute.settled(&built, "Sea Rd");
}

#[test]
fn a_new_decision_replaces_both_disputed_ones() {
    let dispute = dispute(None);
    let built = dispute.built();
    let resolving = address(&dispute.world.dbs[0], &built, "Third St");

    decide(&dispute.world, 0, &resolving);
    dispute.world.merge();

    dispute.settled(&built, "Third St");
}

#[test]
fn a_new_amount_replaces_both_disputed_ones() {
    let world = World::new(2);
    let original = world.paid_correction(0);
    for (database, cents) in [(0, 400), (1, 200)] {
        let resolving = amount(&world.dbs[database], &original, cents);
        decide(&world, database, &resolving);
        later(&world, 1);
    }
    world.merge();
    let id = text(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE type = ?1 AND state = 'open'",
        "resolution",
    );
    let built = Built {
        id,
        kind: "resolution",
        ..original.clone()
    };

    // Through the dialog's commands: the payment it records is counted from the data without the
    // disputed decisions, which a hand-built change would not know.
    let replica = &world.dbs[0];
    let actor = acting_user(replica, &world.admins[0]).unwrap();
    let token = details(replica, &actor, &built.id).unwrap().token;
    let choice = Choice::Amount { amount: 5.0 };
    let shown = preview(replica, &actor, &built.id, &token, &choice).unwrap();
    save(replica, &actor, &built.id, &shown.token, &choice).unwrap();
    world.merge();

    for replica in &world.dbs {
        assert_eq!(paid(replica, &original), 5.0);
        assert_eq!(open(replica), Vec::<String>::new());
    }
}

// ---- a third database ---------------------------------------------------------------------------

/// It saw only the later of two equal decisions: what it then writes is no new conflict.
#[test]
fn an_edit_after_seeing_one_of_two_equal_decisions_is_an_ordinary_edit() {
    let world = World::new(3);
    let built = world.field(0);
    let [first, second] = [0, 1].map(|database| address(&world.dbs[database], &built, "Third St"));
    decide(&world, 0, &first);
    later(&world, 1);
    decide(&world, 1, &second);
    world.dbs[2].pull(&world.dbs[1]);
    tick();
    world.dbs[2].edit_at(
        now_ms(),
        &world.admins[0],
        "Customer",
        &built.scope_id,
        "address",
        "Sea Rd",
    );
    world.merge();

    for replica in &world.dbs {
        assert_eq!(address_of(replica, &built), "Sea Rd");
        assert_eq!(state_of(replica, &built.id), "resolved");
        assert_eq!(open(replica), Vec::<String>::new());
    }
}

/// Three databases that edit one address, of which the first two know each other's edit.
fn three_sides() -> (World, Built) {
    let world = World::new(3);
    let id = world.dbs[0].customer_in(&world.inventories[0], now_ms(), &world.admins[0], None);
    world.merge();
    for (database, value) in [(0, "Nile St"), (1, "Port Rd"), (2, "Hill St")] {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[0],
            "Customer",
            &id,
            "address",
            value,
        );
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let conflict = text(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE type = 'field' AND scopeId = ?1",
        &id,
    );
    let built = Built {
        id: conflict,
        kind: "field",
        record_type: "Customer",
        scope_id: id,
        inventory_id: Some(world.inventories[0].clone()),
    };
    (world, built)
}

#[test]
fn a_side_that_only_one_of_two_equal_decisions_saw_is_settled() {
    let (world, built) = three_sides();
    let first = address(&world.dbs[0], &built, "Third St");
    decide(&world, 0, &first);
    world.dbs[1].pull(&world.dbs[2]);
    later(&world, 1);
    let second = address(&world.dbs[1], &built, "Third St");
    assert_eq!(first.key(), second.key(), "one decision");
    decide(&world, 1, &second);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(address_of(replica, &built), "Third St");
        assert_eq!(state_of(replica, &built.id), "resolved");
        assert_eq!(open(replica), Vec::<String>::new());
    }
}

/// Database 0 sees both first decisions and database 1 only its own: their next, equal choice has
/// one round and one key.
#[test]
fn equal_again_after_the_conflict_reopened_counts_once() {
    let (world, built) = three_sides();
    let [first, second] = [0, 1].map(|database| address(&world.dbs[database], &built, "Third St"));
    decide(&world, 0, &first);
    later(&world, 1);
    decide(&world, 1, &second);
    world.dbs[0].pull(&world.dbs[1]);
    for database in [0, 1] {
        world.dbs[database].pull(&world.dbs[2]);
        assert_eq!(state_of(&world.dbs[database], &built.id), "open");
    }

    let again = |database: usize| {
        let mut resolving = address(&world.dbs[database], &built, "Fourth St");
        resolving.round = 2;
        resolving
    };
    let [first, second] = [0, 1].map(again);
    assert_eq!(first.key(), second.key(), "one decision");
    tick();
    decide(&world, 0, &first);
    later(&world, 1);
    decide(&world, 1, &second);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(address_of(replica, &built), "Fourth St");
        assert_eq!(state_of(replica, &built.id), "resolved");
        assert_eq!(open(replica), Vec::<String>::new());
        assert_eq!(
            decisions(replica, &built.id),
            states(&[("applied", 1), ("same", 1), ("applied", 2), ("same", 2)])
        );
    }
}

// ---- two conflicts, one payment (spec 012 T115) --------------------------------------------------

/// The one open conflict of `kind` about `record` on `replica`.
fn conflict_of(replica: &Replica, kind: &str, record: &str) -> String {
    replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = ?1 AND scopeId = ?2 AND state = 'open'",
            [kind, record],
            |row| row.get::<_, String>(0),
        )
        .unwrap_or_else(|_| panic!("no {kind} conflict: {:?}", open(replica)))
}

/// Previews and saves `choice` on database `database`.
fn save_on(world: &World, database: usize, conflict: &str, choice: &Choice) {
    let replica = &world.dbs[database];
    let actor = acting_user(replica, &world.admins[0]).unwrap();
    let token = details(replica, &actor, conflict).unwrap().token;
    let shown = preview(replica, &actor, conflict, &token, choice)
        .unwrap_or_else(|error| panic!("preview: {:?} {:?}", error.code, error.internal_detail()));
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    save(replica, &actor, conflict, &shown.token, choice)
        .unwrap_or_else(|error| panic!("save: {:?} {:?}", error.code, error.internal_detail()));
}

/// One payment of 4 is too much for a sale of 1 unit. Database 0 finds that as `payment_range`.
/// Database 1, which also has an edit to 4 units, finds it only when it settles the two edits of the
/// items. Both remove the payment.
#[test]
fn two_conflicts_removing_the_same_payment_take_it_off_once() {
    let world = World::new(3);
    let shop = world.product(0);
    let place = &world.inventories[0];
    let input = |quantity: i32| SaleInput {
        user_id: world.admins[0].clone(),
        paid_amount: 1.0,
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
    let [zero, one, two] = [&world.dbs[0], &world.dbs[1], &world.dbs[2]];
    let sale = sales::create(zero, place, &input(3)).unwrap().id;
    world.merge();
    // The edit to 4 units is the earlier one, so it applies where both are known.
    sales::update_with_items(two, place, &sale, &input(4)).unwrap();
    tick();
    sales::update_with_items(zero, place, &sale, &input(1)).unwrap();
    tick();
    let payment = SalePaymentInput {
        user_id: world.admins[1].clone(),
        amount: 4.0,
        pay_due_date: AT.to_owned(),
    };
    sales::update_payment(one, &sale, &payment).unwrap();
    exchange(zero, one);
    one.pull(two);
    tick();

    let paid = |replica: &Replica| -> f64 { replica.value("Sale", &sale, "paidAmount") };
    assert_eq!((paid(zero), paid(one)), (5.0, 5.0));
    let range = conflict_of(zero, "payment_range", &sale);
    let items = conflict_of(one, "items", &sale);
    let (removed, _) = largest_payment(zero, &sale);
    let of_zero = zero.device_id();
    let actor = acting_user(one, &world.admins[0]).unwrap();
    let side = details(one, &actor, &items)
        .unwrap()
        .sides
        .into_iter()
        .map(|side| side.key)
        .find(|key| key.starts_with(&of_zero))
        .expect("the edit to 1 unit");

    let remove = Choice::Remove {
        payments: vec![removed.clone()],
    };
    save_on(&world, 0, &range, &remove);
    tick();
    let keep = Choice::KeepSide {
        side,
        also: Some(AlsoInput {
            money: BTreeMap::from([(sale.clone(), MoneyAnswer::Removed(vec![removed]))]),
            cover: Vec::new(),
        }),
    };
    save_on(&world, 1, &items, &keep);
    assert_eq!((paid(zero), paid(one)), (1.0, 1.0));

    let pairs = [(0, 1), (0, 2), (1, 2)];
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut first: Option<Vec<String>> = None;
    for order in orders {
        let copies: Vec<Replica> = world.dbs.iter().map(Replica::copy).collect();
        for at in order {
            let (from, to) = pairs[at];
            exchange(&copies[from], &copies[to]);
        }
        let all: Vec<&Replica> = copies.iter().collect();
        converge(&all);
        assert_converged(&all);
        for replica in &copies {
            assert_eq!(paid(replica), 1.0, "exchange order {order:?}");
            assert_eq!(open(replica), Vec::<String>::new());
        }
        let found = snapshot(&copies[0]);
        match &first {
            Some(first) => assert!(*first == found, "exchange order {order:?}"),
            None => first = Some(found),
        }
    }
}
