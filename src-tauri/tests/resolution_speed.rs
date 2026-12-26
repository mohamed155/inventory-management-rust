#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// The counter is only in debug builds.
#![cfg(debug_assertions)]

//! Spec 012 T032: how often the log is replayed once conflicts have been settled (research R7).
//! Replays are counted, not timed: `replays::take` gives the whole-log and part-of-the-log replays
//! made on this thread since its last call.

mod common;

use inventory_management::conflicts::effects::{self, Choice, FieldValue};
use inventory_management::sales::{write as sales, SaleInput, SaleLineInput};
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::format::compress;
use inventory_management::sync::replay::{rebuild_all, replays};
use inventory_management::sync::resolve::{self, Mode, Outcome};
use rusqlite::params;
use serde_json::{json, Value};

use common::sync::{
    assert_converged, check_line, converge, db_time, envelope, now_ms, tick, Replica, Resolving,
    World,
};

/// The whole log, and part of it.
type Replays = (usize, usize);

fn count(write: impl FnOnce()) -> Replays {
    replays::take();
    write();
    replays::take()
}

fn open_conflicts(replica: &Replica) -> i64 {
    replica
        .query_row(
            "SELECT COUNT(*) FROM Conflict WHERE state <> 'resolved'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

/// The answer to a `field` conflict of a customer's address: `address`.
fn address_of(replica: &Replica, conflict: &str, customer: &str, address: &str) -> Resolving {
    let mut resolving = Resolving::of(
        replica,
        conflict,
        json!({"kind": "value", "value": address}),
    );
    resolving.ops = vec![json!({"op": "set", "type": "Customer", "id": customer,
        "fields": {"address": {"value": address, "replaces": resolving.side_writes(None)}}})];
    resolving
}

/// Without this, a count of 0 could mean that nothing is counted.
#[test]
fn a_save_that_touches_an_open_shortage_is_counted_as_a_partial_replay() {
    let world = World::new(2);
    let built = world.shortage(0);
    let replica = &world.dbs[0];
    let shop = world.shop(0, 0);

    let made = count(|| replica.buy_batch_of(&built.scope_id, &shop));

    assert_eq!(made, (0, 1));
}

trait Deliver {
    fn buy_batch_of(&self, batch: &str, shop: &common::sync::Shop);
}

impl Deliver for Replica {
    /// Buys 100 units into `batch`, which is the only batch of its product.
    fn buy_batch_of(&self, batch: &str, shop: &common::sync::Shop) {
        let product = self.value::<String>("ProductBatch", batch, "productId");
        let shop = common::sync::Shop {
            product,
            batch: batch.to_owned(),
            ..shop.clone()
        };
        self.buy(&shop, 100);
    }
}

/// Stores a line as a change of this database without replaying, unlike `store_line`, so that many
/// can be stored and replayed once.
fn insert(replica: &Replica, line: &[u8]) {
    let change = envelope(line);
    let local: i64 = replica
        .query_row("SELECT device FROM DeviceSelf", [], |row| row.get(0))
        .unwrap();
    let seq = change["seq"].as_i64().unwrap();
    replica
        .execute(
            "INSERT INTO \"Change\" (device, seq, clockMs, counter, formatVersion, appVersion, userId,
                 userName, recordedAt, status, resolves, payload)
             VALUES (?1, ?2, ?3, 0, 2, '3.1.0', ?4, ?5, ?6, 'ready', 1, ?7)",
            params![
                local,
                seq,
                change["clock"][0].as_i64().unwrap(),
                change["user"]["id"].as_str(),
                change["user"]["name"].as_str(),
                change["at"].as_str(),
                compress(line).unwrap()
            ],
        )
        .unwrap();
    replica
        .execute("UPDATE DeviceSelf SET lastSeq = ?1", [seq])
        .unwrap();
    for touch in change["touches"].as_array().unwrap() {
        replica
            .execute(
                "INSERT INTO ChangeTouch (recordType, recordId, device, seq, role)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    touch[0].as_str(),
                    touch[1].as_str(),
                    local,
                    seq,
                    touch[2].as_str()
                ],
            )
            .unwrap();
    }
}

const SETTLED: usize = 500;

#[test]
fn an_ordinary_sale_needs_no_replay_after_500_settled_conflicts() {
    let world = World::new(2);
    let admin = world.admins[0].clone();
    let customers: Vec<String> = (0..SETTLED)
        .map(|_| uuid::Uuid::new_v4().to_string())
        .collect();
    world.dbs[0].write_at(now_ms(), &admin, |transaction, _| {
        for id in &customers {
            transaction
                .execute(
                    "INSERT INTO Customer (id, firstname, lastname, inventoryId, createdAt, updatedAt)
                     VALUES (?1, 'Ann', 'Test', 'default', ?2, ?2)",
                    params![id, db_time(now_ms())],
                )
                .unwrap();
        }
    });
    world.merge();
    // One change on each database, so 500 conflicts from two changes.
    for (database, address) in [(0, "Nile St"), (1, "Port Rd")] {
        let at = now_ms();
        world.dbs[database].write_at(at, &world.admins[database], |transaction, _| {
            for id in &customers {
                transaction
                    .execute(
                        "UPDATE Customer SET address = ?1, updatedAt = ?2 WHERE id = ?3",
                        params![address, db_time(at), id],
                    )
                    .unwrap();
            }
        });
        tick();
    }
    world.merge();
    let replica = &world.dbs[0];
    assert_eq!(open_conflicts(replica), SETTLED as i64);

    // The answers differ only in their record, so the helper builds the first one and the others are
    // copies of it: building each would read the whole log every time.
    let first = &customers[0];
    let conflict_of = |customer: &str| -> String {
        replica
            .query_row(
                "SELECT id FROM Conflict WHERE type = 'field' AND scopeId = ?1",
                [customer],
                |row| row.get(0),
            )
            .unwrap()
    };
    let template = String::from_utf8(
        address_of(replica, &conflict_of(first), first, "Port Rd").line(replica, &admin),
    )
    .unwrap();
    for (index, customer) in customers.iter().enumerate() {
        let mut change: Value =
            serde_json::from_str(&template.replace(first.as_str(), customer)).unwrap();
        let offset = index as i64;
        change["seq"] = json!(change["seq"].as_i64().unwrap() + offset);
        let clock = change["clock"][0].as_i64().unwrap() + offset;
        change["clock"] = json!([clock, 0]);
        change["at"] = json!(db_time(clock));
        let line = change.to_string().into_bytes();
        // Checking all of them takes too long, and they are alike.
        if index < 2 || index == SETTLED - 1 {
            check_line(replica, &line).expect("a valid resolution");
        }
        insert(replica, &line);
    }
    rebuild_all(replica).expect("rebuild");
    let shop = world.product(0);
    // A sale to a customer whose conflict is settled.
    let customer = &customers[SETTLED / 2];

    let made = count(|| {
        replica.sell_in(&world.inventories[0], &shop, customer, 1);
    });

    assert_eq!((made, open_conflicts(replica)), ((0, 0), 0));
}

#[test]
fn a_sale_of_a_batch_that_had_a_shortage_needs_one_partial_replay() {
    let world = World::new(2);
    // Two databases sold 60 of 100 units each.
    let built = world.shortage(0);
    let replica = &world.dbs[0];
    let admin = &world.admins[0];
    let batch = built.scope_id.clone();
    let mut resolving = Resolving::of(
        replica,
        &built.id,
        json!({"kind": "cover", "parts": [
            {"how": "handed_over", "batchId": batch, "units": 20}]}),
    );
    resolving.covers = json!({ batch.clone(): 20 });
    resolving.ops = vec![
        json!({"op": "movement", "id": "", "batchId": batch, "change": 20,
        "kind": "stock_correction", "purpose": "handed_over",
        "createdAt": "2026-06-10T20:30:00.000Z", "beforeUpgrade": false}),
    ];
    resolving.check(replica, admin).expect("a valid resolution");
    resolving.store(replica, admin);
    let shop = world.shop(0, 0);
    replica.buy_batch_of(&batch, &shop);
    let product = replica.value::<String>("ProductBatch", &batch, "productId");
    let shop = common::sync::Shop { product, ..shop };

    let made = count(|| {
        replica.sell(&shop, 1);
    });

    assert_eq!((made, open_conflicts(replica)), ((0, 1), 0));
}

/// The address of a customer depends only on the writes of it, so it never needs the whole log,
/// also after it was in a conflict.
#[test]
fn a_contacts_address_needs_no_full_replay() {
    let world = World::new(2);
    let built = world.field(0);
    let replica = &world.dbs[0];
    let admin = &world.admins[0];
    let customer = built.scope_id.clone();
    let resolving = address_of(replica, &built.id, &customer, "Port Rd");
    resolving.check(replica, admin).expect("a valid resolution");
    resolving.store(replica, admin);

    let (full, _) = count(|| {
        replica.edit_at(
            now_ms(),
            admin,
            "Customer",
            &customer,
            "address",
            "Canal St",
        );
    });

    assert_eq!(
        (
            full,
            replica.value::<String>("Customer", &customer, "address")
        ),
        (0, "Canal St".to_owned())
    );
}

/// How many answers `ReviewCheck` holds, and how many of them say the conflict exists.
fn review_checks(replica: &Replica) -> (i64, i64) {
    replica
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(stillExists), 0) FROM ReviewCheck",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

/// A payment above the total that is settled by returning the extra, so that the log no longer
/// shows it. `beside`: database 1 changes the sale without having seen that.
fn checked(beside: bool) {
    let world = World::new(2);
    let built = world.payment_range(0);
    let replica = &world.dbs[0];
    let admin = &world.admins[0];
    let sale = built.scope_id.clone();
    let extra: i64 = replica
        .query_row(
            "SELECT CAST(ROUND((s.paidAmount + COALESCE(s.discount, 0) -
                 (SELECT SUM(quantity * unitPrice) FROM SaleItem i WHERE i.saleId = s.id)) * 100)
                 AS INTEGER) FROM Sale s WHERE s.id = ?1",
            [&sale],
            |row| row.get(0),
        )
        .unwrap();
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "returned"}));
    resolving.ops = vec![
        json!({"op": "payment", "id": "", "saleId": sale, "cents": -extra,
        "kind": "correction", "createdAt": "2026-06-10T20:30:00.000Z", "purpose": "returned"}),
    ];
    resolving.check(replica, admin).expect("a valid resolution");
    resolving.store(replica, admin);
    if beside {
        world.dbs[1].edit_at(
            now_ms(),
            &world.admins[1],
            "Sale",
            &sale,
            "payDueDate",
            "2027-03-01T00:00:00.000Z",
        );
    }
    world.merge();

    let kept = if beside { (1, 1) } else { (0, 0) };
    for replica in &world.dbs {
        assert_eq!((review_checks(replica), open_conflicts(replica)), (kept, 0));
        // The answer is kept: nothing but the rebuild itself replays.
        assert_eq!(count(|| rebuild_all(replica).expect("rebuild")), (1, 0));
    }
}

#[test]
fn a_decision_needs_no_check_without_a_change_beside_it() {
    checked(false);
}

#[test]
fn the_check_of_a_decision_is_made_once_for_the_same_changes() {
    checked(true);
}

/// The money returned turns out not to have been too much: database 1 had raised the sale. The
/// third database receives the two changes in the order `first`, then the other.
fn a_return_that_was_not_needed(first: [usize; 2]) {
    let world = World::new(3);
    let built = world.payment_range(0);
    let admin = &world.admins[0];
    let sale = built.scope_id.clone();
    let mut resolving = Resolving::of(&world.dbs[0], &built.id, json!({"kind": "returned"}));
    resolving.ops = vec![
        json!({"op": "payment", "id": "", "saleId": sale, "cents": -300,
        "kind": "correction", "createdAt": "2026-06-10T20:30:00.000Z", "purpose": "returned"}),
    ];
    resolving
        .check(&world.dbs[0], admin)
        .expect("a valid resolution");
    resolving.store(&world.dbs[0], admin);
    let (product, price): (String, f64) = world.dbs[1]
        .query_row(
            "SELECT productId, unitPrice FROM SaleItem WHERE saleId = ?1",
            [&sale],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let input = SaleInput {
        user_id: world.admins[1].clone(),
        paid_amount: world.dbs[1].value("Sale", &sale, "paidAmount"),
        discount: None,
        date: world.dbs[1].value("Sale", &sale, "date"),
        pay_due_date: world.dbs[1].value("Sale", &sale, "payDueDate"),
        customer_id: Some(world.dbs[1].value("Sale", &sale, "customerId")),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: product,
            quantity: 3,
            unit_price: price,
        }],
    };
    sales::update_with_items(&world.dbs[1], &world.inventories[0], &sale, &input).unwrap();

    for from in first {
        world.dbs[2].pull(&world.dbs[from]);
    }
    let all: Vec<&Replica> = world.dbs.iter().collect();
    converge(&all);
    assert_converged(&all);

    for replica in all {
        let state: String = replica
            .query_row(
                "SELECT state FROM Conflict WHERE id = ?1",
                [&built.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            (state.as_str(), review_checks(replica)),
            ("needs_review", (1, 0))
        );
    }
}

#[test]
fn a_decision_that_was_not_needed_is_to_be_checked_again() {
    a_return_that_was_not_needed([0, 1]);
}

#[test]
fn it_is_so_whichever_change_arrives_first() {
    a_return_that_was_not_needed([1, 0]);
}

/// Previews or saves a new value for `conflict` as the admin of database `database`.
fn decide(
    world: &World,
    database: usize,
    conflict: &str,
    value: &str,
    token: &str,
    mode: Mode,
) -> Outcome {
    let replica = &world.dbs[database];
    let admin = acting_user(replica, &world.admins[database]).unwrap();
    let choice = Choice::Value {
        value: Some(FieldValue::Text(value.to_owned())),
        side: None,
        password: None,
    };
    resolve::run(replica, &admin, conflict, token, mode, |context| {
        effects::apply(context, &choice)
    })
    .unwrap()
}

fn token(world: &World, database: usize, conflict: &str) -> String {
    let replica = &world.dbs[database];
    let admin = acting_user(replica, &world.admins[database]).unwrap();
    resolve::token(replica, &admin, conflict).unwrap()
}

#[test]
fn a_new_decision_on_a_dispute_sets_the_disputed_ones_aside_once() {
    let world = World::new(2);
    let built = world.field(0);
    for (database, value) in [(0, "Port Rd"), (1, "Mill Ln")] {
        let shown = decide(
            &world,
            database,
            &built.id,
            value,
            &token(&world, database, &built.id),
            Mode::Preview,
        );
        decide(&world, database, &built.id, value, &shown.token, Mode::Save);
        tick();
    }
    world.merge();
    let dispute: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let seen = token(&world, 0, &dispute);

    let mut shown = None;
    // One to set the disputed decisions aside, one for the new one.
    let (full, partial) = count(|| {
        shown = Some(decide(&world, 0, &dispute, "Quay St", &seen, Mode::Preview));
    });
    assert_eq!(full + partial, 2);

    let (full, partial) = count(|| {
        decide(
            &world,
            0,
            &dispute,
            "Quay St",
            &shown.unwrap().token,
            Mode::Save,
        );
    });
    assert_eq!(full + partial, 2);
}
