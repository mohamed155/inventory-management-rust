#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012: decisions made through the dialog's commands on a dispute, and what later changes do to
//! them (the format contract, "Every type and choice" and "Replay").

mod common;

use inventory_management::conflicts::effects::{Choice, CoverInput, FieldValue};
use inventory_management::conflicts::view::{details, preview, save, uncovered_units};
use inventory_management::sync::actor::acting_user;

use common::sync::{converge, exchange, now_ms, tick, Replica, World};

fn decide(world: &World, database: usize, conflict: &str, choice: &Choice) {
    let replica = &world.dbs[database];
    let actor = acting_user(replica, &world.admins[database]).unwrap();
    let token = details(replica, &actor, conflict).unwrap().token;
    let shown = preview(replica, &actor, conflict, &token, choice)
        .unwrap_or_else(|error| panic!("preview: {:?} {:?}", error.code, error.internal_detail()));
    save(replica, &actor, conflict, &shown.token, choice)
        .unwrap_or_else(|error| panic!("save: {:?} {:?}", error.code, error.internal_detail()));
    tick();
}

/// Something of no concern, so that the next change of `database` is later in agreed order.
fn later(world: &World, database: usize) {
    tick();
    let name = uuid::Uuid::new_v4().to_string();
    world.dbs[database].user_at(now_ms(), &world.admins[database], &name, "assistant");
    tick();
}

/// Databases 0 and 1 decide `conflict` differently and exchange with each other. Returns the dispute.
fn dispute(world: &World, conflict: &str, choices: [Choice; 2]) -> String {
    for (database, choice) in choices.iter().enumerate() {
        decide(world, database, conflict, choice);
        later(world, database);
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn state_of(replica: &Replica, conflict: &str) -> String {
    replica.value("Conflict", conflict, "state")
}

fn address(value: &str) -> Choice {
    Choice::Value {
        value: Some(FieldValue::Text(value.to_owned())),
        side: None,
        password: None,
    }
}

fn cover(part: CoverInput) -> Choice {
    Choice::Cover {
        parts: vec![part],
        also: None,
    }
}

fn short_sales(replica: &Replica, batch: &str) -> Vec<String> {
    replica
        .prepare("SELECT saleId FROM SaleItem WHERE batchId = ?1 ORDER BY saleId")
        .unwrap()
        .query_map([batch], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// A new decision replaces the disputed ones, not those made after seeing it, which keep the usual
/// rules when they dispute in turn.
#[test]
fn a_new_decision_replaces_nothing_that_was_decided_after_it() {
    let world = World::new(3);
    let built = world.field(0);
    let customer = built.scope_id.clone();
    tick();
    world.dbs[2].edit_at(
        now_ms(),
        &world.admins[2],
        "Customer",
        &customer,
        "address",
        "Sea Rd",
    );
    tick();
    let disputed = dispute(&world, &built.id, [address("A"), address("B")]);
    decide(&world, 0, &disputed, &address("N"));
    converge(&[&world.dbs[0], &world.dbs[1]]);
    // The third side opens the conflict again, and two who had seen it all decide differently.
    converge(&[&world.dbs[0], &world.dbs[1], &world.dbs[2]]);
    assert_eq!(state_of(&world.dbs[0], &built.id), "open");
    for (database, value) in [(0, "C1"), (1, "C2")] {
        decide(&world, database, &built.id, &address(value));
        later(&world, database);
    }
    world.merge();

    for replica in &world.dbs {
        assert_eq!(
            replica.value::<String>("Customer", &customer, "address"),
            "C1"
        );
    }
}

/// A shortage, covered differently by databases 0 and 1, while database 2 has bought stock that
/// neither knows of. Returns the conflict, the dispute and the batch.
fn disputed_shortage(world: &World) -> (String, String, String) {
    let shop = world.product(0);
    let place = world.inventories[0].clone();
    world.dbs[2].buy(&shop, 50);
    tick();
    for database in [0, 1] {
        let shop = shop.as_user(&world.admins[database]);
        world.dbs[database].sell_in(&place, &shop, &shop.customer, 60);
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let batch = shop.batch.clone();
    let conflict: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
            [&batch],
            |row| row.get(0),
        )
        .unwrap();
    let handed_over = cover(CoverInput::HandedOver {
        batch_id: batch.clone(),
        units: 20,
    });
    let reduce = cover(CoverInput::Reduce {
        sale_id: short_sales(&world.dbs[0], &batch).remove(0),
        batch_id: batch.clone(),
        units: 20,
    });
    let disputed = dispute(world, &conflict, [handed_over, reduce]);
    (conflict, disputed, batch)
}

#[test]
fn an_adopted_cover_that_turns_out_too_large_is_checked_again() {
    let world = World::new(3);
    let (conflict, disputed, _) = disputed_shortage(&world);
    let handed_over: String = world.dbs[0]
        .query_row(
            "SELECT d.deviceId || ':' || p.seq FROM ConflictPart p
             JOIN Device d ON d.localId = p.device
             WHERE p.conflictId = ?1 AND p.role = 'applied'",
            [&disputed],
            |row| row.get(0),
        )
        .unwrap();
    decide(
        &world,
        0,
        &disputed,
        &Choice::Adopt {
            side: handed_over,
            also: None,
        },
    );
    world.merge();

    for replica in &world.dbs {
        assert_eq!(state_of(replica, &conflict), "needs_review");
        assert_eq!(state_of(replica, &disputed), "resolved");
    }
}

#[test]
fn a_new_cover_that_turns_out_too_large_is_checked_again_once() {
    let world = World::new(3);
    let (conflict, disputed, batch) = disputed_shortage(&world);
    decide(
        &world,
        0,
        &disputed,
        &cover(CoverInput::HandedOver {
            batch_id: batch,
            units: 20,
        }),
    );
    world.merge();

    for replica in &world.dbs {
        assert_eq!(state_of(replica, &conflict), "needs_review");
        assert_eq!(state_of(replica, &disputed), "resolved");
    }
}

/// The units left to cover are counted on the data without the disputed decisions, where a sale that
/// one of them cancelled is there again.
#[test]
fn the_units_left_on_a_dispute_are_counted_without_the_disputed_decisions() {
    let world = World::new(2);
    let built = world.shortage(0);
    let batch = built.scope_id.clone();
    let sale = short_sales(&world.dbs[0], &batch).remove(0);
    let cancel = cover(CoverInput::Cancel {
        sale_id: sale.clone(),
    });
    let handed_over = cover(CoverInput::HandedOver {
        batch_id: batch,
        units: 20,
    });
    let disputed = dispute(&world, &built.id, [cancel.clone(), handed_over]);
    exchange(&world.dbs[0], &world.dbs[1]);
    let replica = &world.dbs[0];
    let actor = acting_user(replica, &world.admins[0]).unwrap();

    let left = uncovered_units(replica, &actor, &disputed, &cancel).unwrap();

    assert_eq!(left, 0);
}
