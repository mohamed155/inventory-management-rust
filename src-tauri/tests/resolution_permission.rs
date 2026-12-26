#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T063: a decision has an effect only when its user was allowed to make it, as the deciding
//! device knew that user (research R5, FR-030 to FR-034). The validator accepts every decision here:
//! only replay takes the effect away.

mod common;

use inventory_management::conflicts::effects::{
    AlsoInput, Choice, CoverInput, MoneyAnswer, Returned,
};
use inventory_management::conflicts::view;
use inventory_management::error::ErrorCode;
use inventory_management::sales::write as sales;
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::conflicts::{self, FieldChoice, Resolution};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::users::repo as users;
use serde_json::{json, Value};

use common::sync::{converge, envelope, now_ms, tick, Built, Replica, Resolving, Shop, World};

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

/// The `Decision.state` of the change `write`.
fn decision_of(replica: &Replica, write: &(String, i64)) -> String {
    replica
        .query_row(
            "SELECT x.state FROM Decision x JOIN Device d ON d.localId = x.device
             WHERE d.deviceId = ?1 AND x.seq = ?2",
            rusqlite::params![write.0, write.1],
            |row| row.get(0),
        )
        .unwrap()
}

/// The `(device, seq)` of every diagnostic that a decision was not allowed.
fn refused_of(replica: &Replica) -> Vec<(String, i64)> {
    replica
        .prepare(
            "SELECT d.deviceId, s.seq FROM SyncDiagnostic s JOIN Device d ON d.localId = s.device
             WHERE s.code = 'RESOLUTION_NOT_ALLOWED' ORDER BY 1, 2",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// The stock and payment entries that any decision wrote.
fn entries_of_decisions(replica: &Replica) -> i64 {
    replica
        .query_row(
            "SELECT (SELECT COUNT(*) FROM StockMovement WHERE conflictId IS NOT NULL)
                  + (SELECT COUNT(*) FROM Payment WHERE conflictId IS NOT NULL)",
            [],
            |row| row.get(0),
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

// ---- deciding -----------------------------------------------------------------------------------

/// Stores `resolving` on database `database` as `user`, after the validator accepted it, and returns
/// its write. Not exchanged.
fn decide(world: &World, database: usize, user: &str, resolving: &Resolving) -> (String, i64) {
    let replica = &world.dbs[database];
    resolving
        .check(replica, user)
        .expect("the validator does not judge who decides");
    resolving.store(replica, user);
    last_write(replica)
}

/// Writes something of no concern on `database`, so that its next change is later in agreed order
/// than all so far.
fn later(world: &World, database: usize) {
    tick();
    world.dbs[database].customer_at(
        now_ms(),
        &world.admins[0],
        &uuid::Uuid::new_v4().to_string(),
    );
}

/// A product whose price databases 0 and 1 set differently: for admins only.
fn price(world: &World) -> Built {
    let shop = world.product(0);
    for (database, value) in [(0, 3.0), (1, 4.0)] {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[database],
            "Product",
            &shop.product,
            "unitPrice",
            value,
        );
        tick();
    }
    world.merge();
    let id = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'field' AND scopeId = ?1",
            [&shop.product],
            |row| row.get(0),
        )
        .unwrap();
    Built {
        id,
        kind: "field",
        record_type: "Product",
        scope_id: shop.product,
        inventory_id: Some(world.inventories[0].clone()),
    }
}

/// A `value` decision that sets one field of the conflict's record.
fn set_value(replica: &Replica, built: &Built, column: &str, value: Value) -> Resolving {
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "value", "value": value}));
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![
        json!({"op": "set", "type": built.record_type, "id": built.scope_id,
        "fields": {column: {"value": value, "replaces": replaces}}}),
    ];
    resolving
}

fn set_price(replica: &Replica, built: &Built, value: f64) -> Resolving {
    set_value(replica, built, "unitPrice", json!(value))
}

fn price_of(replica: &Replica, built: &Built) -> f64 {
    replica.value("Product", &built.scope_id, "unitPrice")
}

fn demote(world: &World, user: &str) {
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[0],
        "User",
        user,
        "role",
        "assistant",
    );
}

/// After exchanging, the decision `write` changed nothing on any database, and says so.
fn no_effect(world: &World, built: &Built, write: &(String, i64), before: f64) {
    world.merge();
    for replica in &world.dbs {
        assert_eq!(decision_of(replica, write), "not_allowed");
        assert_eq!(state_of(replica, &built.id), "open");
        assert_eq!(price_of(replica, built), before);
        assert_eq!(refused_of(replica), vec![write.clone()]);
    }
}

/// After exchanging, the decision `write` counts on every database.
fn counts(world: &World, built: &Built, write: &(String, i64), value: f64) {
    world.merge();
    for replica in &world.dbs {
        assert_eq!(decision_of(replica, write), "applied");
        assert_eq!(state_of(replica, &built.id), "resolved");
        assert_eq!(price_of(replica, built), value);
        assert_eq!(refused_of(replica), vec![]);
    }
}

// ---- assistants ---------------------------------------------------------------------------------

#[test]
fn an_assistant_deciding_a_price_changes_nothing_on_any_database() {
    let world = World::new(2);
    let built = price(&world);
    let before = price_of(&world.dbs[0], &built);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &world.assistants[1], &resolving);

    // Received, not rejected: the change is stored and passed on.
    let line = world.dbs[1].own_lines().pop().unwrap();
    let report = world.dbs[0].receive_lines(&world.dbs[1], &[line]);
    assert_eq!((report.applied, report.rejected), (1, 0));
    no_effect(&world, &built, &write, before);

    // Noted once, with nothing but the change's device and number.
    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        rebuild_all(replica).unwrap();
        assert_eq!(refused_of(replica), vec![write.clone()]);
    }
}

#[test]
fn an_assistant_may_decide_the_text_of_a_customer() {
    let world = World::new(2);
    let built = world.field(0);
    let resolving = set_value(&world.dbs[1], &built, "address", json!("Third St"));
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "applied");
        assert_eq!(state_of(replica, &built.id), "resolved");
        assert_eq!(
            replica.value::<String>("Customer", &built.scope_id, "address"),
            "Third St"
        );
        assert_eq!(refused_of(replica), vec![]);
    }
}

#[test]
fn an_assistant_keeping_a_deleted_customer_leaves_the_conflict_open() {
    let world = World::new(2);
    let built = world.edit_delete(0);
    let resolving = Resolving::of(&world.dbs[1], &built.id, json!({"kind": "keep"}));
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &built.id), "open");
    }
}

#[test]
fn an_assistant_entering_a_count_writes_no_stock_entry() {
    let world = World::new(2);
    let built = world.count_correction(0);
    let batch = built.scope_id.clone();
    let mut resolving = Resolving::of(
        &world.dbs[1],
        &built.id,
        json!({"kind": "count", "count": 85}),
    );
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![
        json!({"op": "movement", "id": "", "batchId": batch, "change": -5,
        "kind": "stock_correction", "createdAt": AT, "beforeUpgrade": false,
        "purpose": "recount", "replaces": replaces}),
    ];
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &built.id), "open");
        assert_eq!(replica.value::<i64>("ProductBatch", &batch, "quantity"), 90);
        assert_eq!(entries_of_decisions(replica), 0);
    }
}

#[test]
fn an_assistant_entering_an_amount_writes_no_payment() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    let sale = built.scope_id.clone();
    let mut resolving = Resolving::of(
        &world.dbs[1],
        &built.id,
        json!({"kind": "amount", "cents": 400}),
    );
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![json!({"op": "payment", "id": "", "saleId": sale,
        "cents": 100, "kind": "correction", "createdAt": AT, "replaces": replaces})];
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &built.id), "open");
        assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 3.0);
        assert_eq!(entries_of_decisions(replica), 0);
    }
}

#[test]
fn an_assistant_can_not_give_users_other_names() {
    let world = World::new(2);
    let built = world.duplicate_username();
    let mut resolving = Resolving::of(&world.dbs[1], &built.id, json!({"kind": "keep"}));
    let sides = resolving.sides["parts"].as_array().unwrap().clone();
    let keeper = sides[0][4].as_str().unwrap().to_owned();
    let other = sides[1][4].as_str().unwrap().to_owned();
    assert_ne!(keeper, other);
    resolving.choice = json!({"kind": "assign", "keeper": keeper,
                              "others": {other.clone(): "renamed"}});
    let replaces = resolving.side_writes(Some(&other));
    resolving.ops = vec![json!({"op": "set", "type": "User", "id": other,
        "fields": {"username": {"value": "renamed", "replaces": replaces}}})];
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &built.id), "open");
        assert_ne!(
            replica.value::<String>("User", &other, "username"),
            "renamed"
        );
    }
}

/// A decision that is not allowed holds no delete made without seeing it (the format contract,
/// Replay 2).
#[test]
fn a_decision_that_is_not_allowed_holds_no_delete() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    let sale = built.scope_id.clone();
    let mut resolving = Resolving::of(
        &world.dbs[1],
        &built.id,
        json!({"kind": "amount", "cents": 400}),
    );
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![json!({"op": "payment", "id": "", "saleId": sale,
        "cents": 100, "kind": "correction", "createdAt": AT, "replaces": replaces})];
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    tick();
    sales::delete(&world.dbs[0], &sale, &world.admins[0]).unwrap();
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(open_of(replica, "edit_delete"), 0);
        assert!(replica
            .query_row("SELECT 1 FROM Sale WHERE id = ?1", [&sale], |_| Ok(()))
            .is_err());
    }
}

// ---- the role the deciding device knew ----------------------------------------------------------

#[test]
fn an_admin_demoted_without_knowing_it_still_decides() {
    let world = World::new(2);
    let built = price(&world);
    demote(&world, &world.admins[1]);
    // Later in agreed order than the demotion, which database 1 has not seen.
    later(&world, 1);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &world.admins[1], &resolving);

    counts(&world, &built, &write, 7.0);
}

#[test]
fn an_admin_who_has_seen_their_demotion_does_not_decide() {
    let world = World::new(2);
    let built = price(&world);
    let before = price_of(&world.dbs[0], &built);
    demote(&world, &world.admins[1]);
    world.merge();
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &world.admins[1], &resolving);

    no_effect(&world, &built, &write, before);
}

#[test]
fn an_assistant_who_has_seen_their_promotion_decides() {
    let world = World::new(2);
    let built = price(&world);
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[0],
        "User",
        &world.assistants[1],
        "role",
        "admin",
    );
    world.merge();
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &world.assistants[1], &resolving);

    counts(&world, &built, &write, 7.0);
}

#[test]
fn a_promotion_not_yet_seen_gives_no_right() {
    let world = World::new(2);
    let built = price(&world);
    let before = price_of(&world.dbs[0], &built);
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[0],
        "User",
        &world.assistants[1],
        "role",
        "admin",
    );
    later(&world, 1);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &world.assistants[1], &resolving);

    no_effect(&world, &built, &write, before);
}

/// The admins demote each other, so the last-admin rule holds one demotion. Returns the price
/// conflict made before, the admin who stays one and the user who was demoted.
fn held_demotion(world: &World) -> (Built, String, String) {
    let built = price(world);
    world.last_admin();
    let role = |id: &str| world.dbs[0].value::<String>("User", id, "role");
    assert_eq!(role(&world.admins[0]), "admin");
    assert_eq!(role(&world.admins[1]), "assistant");
    (built, world.admins[0].clone(), world.admins[1].clone())
}

#[test]
fn an_admin_whose_demotion_is_held_still_decides() {
    let world = World::new(2);
    let (built, admin, _) = held_demotion(&world);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &admin, &resolving);

    counts(&world, &built, &write, 7.0);
}

#[test]
fn an_admin_whose_demotion_applied_does_not_decide() {
    let world = World::new(2);
    let (built, _, demoted) = held_demotion(&world);
    let before = price_of(&world.dbs[0], &built);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &demoted, &resolving);

    no_effect(&world, &built, &write, before);
}

/// A third admin, known to both databases.
fn third_admin(world: &World) -> String {
    let id = world.dbs[0].user_at(now_ms(), &world.admins[0], "third", "admin");
    world.merge();
    id
}

#[test]
fn a_user_deleted_elsewhere_keeps_the_right_they_had() {
    let world = World::new(2);
    let built = price(&world);
    let third = third_admin(&world);
    users::delete(&world.dbs[0], &third, &world.admins[0]).unwrap();
    later(&world, 1);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &third, &resolving);

    counts(&world, &built, &write, 7.0);
}

#[test]
fn a_user_deleted_elsewhere_keeps_the_role_they_were_demoted_to() {
    let world = World::new(2);
    let built = price(&world);
    let before = price_of(&world.dbs[0], &built);
    let third = third_admin(&world);
    demote(&world, &third);
    world.merge();
    users::delete(&world.dbs[0], &third, &world.admins[0]).unwrap();
    later(&world, 1);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &third, &resolving);

    world.merge();
    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &built.id), "open");
        assert_eq!(price_of(replica, &built), before);
    }
}

// ---- a decision to be checked again --------------------------------------------------------------

/// A shortage settled as handed over, which a purchase that arrived later shows never existed: what
/// is to be checked has the class of the shortage (FR-032).
#[test]
fn an_assistant_checking_a_shortage_again_changes_nothing() {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 3);
    world.merge();
    world.dbs[2].buy(&shop, 10);
    tick();
    for database in [0, 1] {
        let shop = shop.as_user(&world.admins[database]);
        world.dbs[database].sell_in(&place, &shop, &shop.customer, 3);
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let batch = shop.batch.clone();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
            [&batch],
            |row| row.get(0),
        )
        .unwrap();
    let mut handed = Resolving::of(
        &world.dbs[0],
        &id,
        json!({"kind": "cover", "parts": [
            {"how": "handed_over", "batchId": batch, "units": 3}]}),
    );
    handed.covers = json!({ batch.clone(): 3 });
    handed.ops = vec![
        json!({"op": "movement", "id": "", "batchId": batch, "change": 3,
        "kind": "stock_correction", "createdAt": AT, "beforeUpgrade": false,
        "purpose": "handed_over"}),
    ];
    decide(&world, 0, &world.admins[0], &handed);
    world.merge();
    assert_eq!(state_of(&world.dbs[1], &id), "needs_review");

    let choice = json!({"kind": "confirm", "counts": {batch.clone(): 7}});
    let mut confirm = Resolving::of(&world.dbs[1], &id, choice);
    confirm.round = 2;
    let mut replaces = vec![creation(&world.dbs[1], &batch)];
    replaces.extend(confirm.side_writes(Some(&batch)));
    confirm.ops = vec![
        json!({"op": "movement", "id": "", "batchId": batch, "change": -3,
        "kind": "stock_correction", "createdAt": AT, "beforeUpgrade": false,
        "purpose": "recount", "replaces": replaces}),
    ];
    let write = decide(&world, 1, &world.assistants[1], &confirm);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &id), "needs_review");
        assert_eq!(replica.value::<i64>("ProductBatch", &batch, "quantity"), 10);
        let recounts: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM StockMovement WHERE purpose = 'recount'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(recounts, 0);
    }
}

// ---- what `about` claims ------------------------------------------------------------------------

/// The class can't be forged by naming another record type (research R5): the validator refuses it.
#[test]
fn a_price_conflict_claimed_to_be_about_a_customer_is_rejected() {
    let world = World::new(2);
    let built = price(&world);
    let mut resolving = set_price(&world.dbs[1], &built, 7.0);
    resolving.about["recordType"] = "Customer".into();

    let error = resolving
        .check(&world.dbs[1], &world.assistants[1])
        .expect_err("a product claimed to be a customer");
    let detail = error.internal_detail().unwrap_or_default();
    assert!(detail.contains("record"), "refused for `{detail}`");
}

/// Two admins decided a price differently: a dispute whose original is for admins only.
fn price_dispute(world: &World) -> (Built, Built) {
    let original = price(world);
    for (database, value) in [(0, 7.0), (1, 9.0)] {
        let resolving = set_price(&world.dbs[database], &original, value);
        decide(world, database, &world.admins[database], &resolving);
        later(world, 1);
    }
    world.merge();
    let id = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let dispute = Built {
        id,
        kind: "resolution",
        ..original.clone()
    };
    (original, dispute)
}

#[test]
fn a_dispute_over_a_price_is_not_for_assistants() {
    let world = World::new(2);
    let (original, dispute) = price_dispute(&world);
    let resolving = set_price(&world.dbs[1], &dispute, 11.0);
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &dispute.id), "open");
        assert_eq!(price_of(replica, &original), 7.0);
    }
}

/// The original claimed to be about the product's name, which assistants decide, under the ID of the
/// dispute about its price (the format contract, Replay 1).
#[test]
fn a_dispute_with_a_forged_original_has_no_effect() {
    let world = World::new(2);
    let (original, dispute) = price_dispute(&world);
    let name: String = world.dbs[0].value("Product", &original.scope_id, "name");
    let mut resolving = set_value(&world.dbs[1], &dispute, "name", json!("Forged"));
    resolving.about["original"]["field"] = "name".into();
    // A `set` of the name has to replace a change that wrote the name.
    resolving.ops[0]["fields"]["name"]["replaces"] =
        json!([creation(&world.dbs[1], &original.scope_id)]);
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &dispute.id), "open");
        assert_eq!(
            replica.value::<String>("Product", &original.scope_id, "name"),
            name
        );
    }
}

// ---- version 1 resolutions ----------------------------------------------------------------------

/// A version 1 resolution of `user` on database 1, and its write. Without a column, it keeps what
/// applies and has no operations.
fn legacy(world: &World, user: &str, built: &Built, write: Option<(&str, Value)>) -> (String, i64) {
    let replica = &world.dbs[1];
    let actor = acting_user(replica, user).unwrap();
    let resolution = Resolution {
        writes: write
            .into_iter()
            .map(|(column, value)| FieldChoice {
                record_type: built.record_type.to_owned(),
                id: built.scope_id.clone(),
                column: column.to_owned(),
                value,
            })
            .collect(),
    };
    conflicts::resolve(replica, &actor, &built.id, &resolution).unwrap();
    let write = last_write(replica);
    let line = replica.own_lines().pop().unwrap();
    assert_eq!(envelope(&line)["v"], 1);
    write
}

#[test]
fn a_version_1_resolution_of_an_assistant_that_sets_text_counts() {
    let world = World::new(2);
    let built = world.field(0);
    let write = legacy(
        &world,
        &world.assistants[1],
        &built,
        Some(("address", json!("Third St"))),
    );
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "applied");
        assert_eq!(state_of(replica, &built.id), "resolved");
    }
}

#[test]
fn a_version_1_resolution_of_an_assistant_that_sets_a_price_has_no_effect() {
    let world = World::new(2);
    let built = price(&world);
    let before = price_of(&world.dbs[0], &built);
    let write = legacy(
        &world,
        &world.assistants[1],
        &built,
        Some(("unitPrice", json!(7.0))),
    );

    no_effect(&world, &built, &write, before);
}

/// It names no type, and it has no operation that everyone may make (research R1).
#[test]
fn a_version_1_resolution_of_an_assistant_without_operations_has_no_effect() {
    let world = World::new(2);
    let built = world.items(0);
    let write = legacy(&world, &world.assistants[1], &built, None);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &built.id), "open");
        assert_eq!(refused_of(replica), vec![write.clone()]);
    }
}

// ---- later edits --------------------------------------------------------------------------------

/// An edit made on top of a decision that is not allowed is held with it, and listed, so that it does
/// not disappear (the format contract, Replay 2). The device that made the decision never offers it
/// such an edit, so one is altered to name it.
#[test]
fn an_edit_on_top_of_a_decision_that_is_not_allowed_is_held_and_listed() {
    let world = World::new(2);
    let built = price(&world);
    let before = price_of(&world.dbs[0], &built);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let decision = decide(&world, 1, &world.assistants[1], &resolving);
    let decision_line = world.dbs[1].own_lines().pop().unwrap();
    tick();
    world.dbs[1].edit_at(
        now_ms(),
        &world.admins[1],
        "Product",
        &built.scope_id,
        "unitPrice",
        12.0,
    );
    let edit = last_write(&world.dbs[1]);
    let mut altered = envelope(&world.dbs[1].own_lines().pop().unwrap());
    altered["body"]["ops"][0]["fields"]["unitPrice"]["replaces"] = json!([decision.0, decision.1]);

    let report = world.dbs[0].receive_lines(
        &world.dbs[1],
        &[decision_line, altered.to_string().into_bytes()],
    );
    assert_eq!((report.applied, report.rejected), (2, 0));

    let replica = &world.dbs[0];
    assert_eq!(decision_of(replica, &decision), "not_allowed");
    assert_eq!(state_of(replica, &built.id), "open");
    assert_eq!(price_of(replica, &built), before);
    let role: String = replica
        .query_row(
            "SELECT p.role FROM ConflictPart p JOIN Device d ON d.localId = p.device
             WHERE p.conflictId = ?1 AND d.deviceId = ?2 AND p.seq = ?3",
            rusqlite::params![built.id, edit.0, edit.1],
            |row| row.get(0),
        )
        .expect("the edit is listed");
    assert_eq!(role, "held");
}

/// An ordinary edit made after it is not lost either.
#[test]
fn an_edit_made_after_a_decision_that_is_not_allowed_is_kept() {
    let world = World::new(2);
    let built = price(&world);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    decide(&world, 1, &world.assistants[1], &resolving);
    tick();
    world.dbs[1].edit_at(
        now_ms(),
        &world.admins[1],
        "Product",
        &built.scope_id,
        "unitPrice",
        12.0,
    );
    let edit = last_write(&world.dbs[1]);
    converge(&[&world.dbs[0], &world.dbs[1]]);

    // Applied, or a side of an open conflict.
    for replica in &world.dbs {
        let listed: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM ConflictPart p JOIN Device d ON d.localId = p.device
                 JOIN Conflict c ON c.id = p.conflictId
                 WHERE c.state = 'open' AND d.deviceId = ?1 AND p.seq = ?2",
                rusqlite::params![edit.0, edit.1],
                |row| row.get(0),
            )
            .unwrap();
        assert!(price_of(replica, &built) == 12.0 || listed > 0);
    }
}

// ---- attempts around the rule -------------------------------------------------------------------

/// The role is judged from user changes that were allowed themselves: a decision that makes its own
/// user an admin gives no right.
#[test]
fn an_assistant_can_not_promote_themselves_by_deciding() {
    let world = World::new(2);
    let built = price(&world);
    let before = price_of(&world.dbs[0], &built);
    let users = world.duplicate_username();
    let own = Built {
        record_type: "User",
        scope_id: world.assistants[1].clone(),
        ..users
    };
    legacy(
        &world,
        &world.assistants[1],
        &own,
        Some(("role", json!("admin"))),
    );
    tick();
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(price_of(replica, &built), before);
        assert_eq!(
            replica.value::<String>("User", &world.assistants[1], "role"),
            "assistant"
        );
    }
}

#[test]
fn an_assistant_adopting_a_price_holds_nothing_of_the_admins() {
    let world = World::new(2);
    let (original, dispute) = price_dispute(&world);
    let held: (String, i64) = world.dbs[1]
        .query_row(
            "SELECT d.deviceId, p.seq FROM ConflictPart p JOIN Device d ON d.localId = p.device
             WHERE p.conflictId = ?1 AND p.role = 'held'",
            [&dispute.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let mut resolving = Resolving::of(
        &world.dbs[1],
        &dispute.id,
        json!({"kind": "adopt", "write": [held.0, held.1]}),
    );
    resolving.ops = vec![json!({"op": "adopt", "write": [held.0, held.1]})];
    let write = decide(&world, 1, &world.assistants[1], &resolving);
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "not_allowed");
        assert_eq!(state_of(replica, &dispute.id), "open");
        assert_eq!(price_of(replica, &original), 7.0);
    }
}

/// As `an_edit_on_top_of_a_decision_that_is_not_allowed_is_held_and_listed`, where the price had
/// been edited before the two sides diverged, so that the value it was created with is not theirs.
#[test]
fn an_edit_on_top_of_a_refused_decision_is_held_on_a_price_with_a_history() {
    let world = World::new(2);
    let shop = world.product(0);
    let edit_price = |database: usize, value: f64| {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[database],
            "Product",
            &shop.product,
            "unitPrice",
            value,
        );
        tick();
    };
    edit_price(0, 2.0);
    world.merge();
    edit_price(0, 3.0);
    edit_price(1, 4.0);
    world.merge();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'field' AND scopeId = ?1",
            [&shop.product],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built {
        id,
        kind: "field",
        record_type: "Product",
        scope_id: shop.product.clone(),
        inventory_id: Some(world.inventories[0].clone()),
    };
    let before = price_of(&world.dbs[0], &built);
    let resolving = set_price(&world.dbs[1], &built, 7.0);
    let decision = decide(&world, 1, &world.assistants[1], &resolving);
    let decision_line = world.dbs[1].own_lines().pop().unwrap();
    tick();
    edit_price(1, 12.0);
    let edit = last_write(&world.dbs[1]);
    let mut altered = envelope(&world.dbs[1].own_lines().pop().unwrap());
    altered["body"]["ops"][0]["fields"]["unitPrice"]["replaces"] = json!([decision.0, decision.1]);
    world.dbs[0].receive_lines(
        &world.dbs[1],
        &[decision_line, altered.to_string().into_bytes()],
    );

    let replica = &world.dbs[0];
    assert_eq!(state_of(replica, &built.id), "open");
    assert_eq!(price_of(replica, &built), before);
    let role: String = replica
        .query_row(
            "SELECT p.role FROM ConflictPart p JOIN Device d ON d.localId = p.device
             WHERE p.conflictId = ?1 AND d.deviceId = ?2 AND p.seq = ?3",
            rusqlite::params![built.id, edit.0, edit.1],
            |row| row.get(0),
        )
        .expect("the edit is listed");
    assert_eq!(role, "held");
}

// ---- a text decision answers nothing (T130) -----------------------------------------------------

/// The dispute that two decisions of `original` leave, and the write of the one held back.
fn text_dispute(world: &World, original: &Built, decide_on: [Resolving; 2]) -> (Built, Value) {
    let mut writes = Vec::new();
    for (database, resolving) in decide_on.into_iter().enumerate() {
        writes.push(decide(world, database, &world.admins[database], &resolving));
        later(world, 1);
    }
    world.merge();
    let id = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let dispute = Built {
        id,
        kind: "resolution",
        ..original.clone()
    };
    (dispute, json!([writes[1].0, writes[1].1]))
}

fn address_dispute(world: &World) -> (Built, Value) {
    let original = world.field(0);
    let decisions = [(0, "Nile St"), (1, "Port Rd")].map(|(database, value)| {
        set_value(&world.dbs[database], &original, "address", json!(value))
    });
    text_dispute(world, &original, decisions)
}

fn phone_dispute(world: &World) -> (Built, Value) {
    let original = world.duplicate_phone(0);
    let decisions = [(0, json!(null)), (1, json!("0100999"))].map(|(database, phone)| {
        let replica = &world.dbs[database];
        let mut resolving = Resolving::of(replica, &original.id, json!({"kind": "keep"}));
        let side = |role: &str| {
            resolving.sides["parts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|part| part[2] == role)
                .map(|part| part[4].as_str().unwrap().to_owned())
                .unwrap()
        };
        let (keeper, other) = (side("applied"), side("held"));
        resolving.choice =
            json!({"kind": "assign", "keeper": keeper, "others": {other.clone(): phone}});
        let replaces = resolving.side_writes(Some(&other));
        resolving.ops = vec![json!({"op": "set", "type": "Customer", "id": other,
            "fields": {"phone": {"value": phone, "replaces": replaces}}})];
        resolving
    });
    text_dispute(world, &original, decisions)
}

/// A received `adopt` of an assistant that also handles money and stock of an unrelated sale is
/// refused, and changes nothing. Without the answers it is theirs to make.
fn a_text_decision_answers_nothing(build: fn(&World) -> (Built, Value)) {
    for also in ["money", "cover", "both"] {
        let world = World::new(2);
        let (dispute, write) = build(&world);
        let shop = world.shop(0, 0);
        let sale = world.dbs[0].sell(&shop, 2);
        world.merge();
        let sender = &world.dbs[1];
        let assistant = &world.assistants[1];
        let batch = shop.batch.clone();
        let figures = |replica: &Replica| {
            (
                replica.value::<i64>("ProductBatch", &batch, "quantity"),
                replica.value::<f64>("Sale", &sale, "paidAmount"),
            )
        };
        let before = figures(&world.dbs[0]);
        let adopt = |answers: Option<Value>| {
            let mut choice = json!({"kind": "adopt", "write": write});
            if let Some(answers) = &answers {
                choice["also"] = answers.clone();
            }
            let mut resolving = Resolving::of(sender, &dispute.id, choice);
            resolving.ops = vec![json!({"op": "adopt", "write": write})];
            resolving
        };
        assert!(adopt(None).check(sender, assistant).is_ok(), "{also}");

        // The same answers from this device's own screen.
        let local = &world.dbs[0];
        let actor = acting_user(local, &world.assistants[0]).unwrap();
        let token = view::details(local, &actor, &dispute.id).unwrap().token;
        let side = format!("{}:{}", write[0].as_str().unwrap(), write[1]);
        let mut input = AlsoInput::default();
        if also != "cover" {
            input
                .money
                .insert(sale.clone(), MoneyAnswer::Returned(Returned::Returned));
        }
        if also != "money" {
            input.cover.push(CoverInput::HandedOver {
                batch_id: batch.clone(),
                units: 500,
            });
        }
        let choice = Choice::Adopt {
            side,
            also: Some(input),
        };
        let refused = view::preview(local, &actor, &dispute.id, &token, &choice);
        assert_eq!(
            refused.map(|_| ()).map_err(|error| error.code),
            Err(ErrorCode::ChoiceNotAvailable),
            "{also}"
        );

        let money = json!({sale.clone(): "returned"});
        let cover = json!([{"how": "handed_over", "batchId": batch, "units": 500}]);
        let answers = match also {
            "money" => json!({"money": money}),
            "cover" => json!({"cover": cover}),
            _ => json!({"money": money, "cover": cover}),
        };
        let mut resolving = adopt(Some(answers));
        if also != "money" {
            resolving.covers = json!({batch.clone(): 500});
            resolving
                .ops
                .push(json!({"op": "movement", "id": "", "batchId": batch,
                "change": 500, "kind": "stock_correction", "purpose": "handed_over",
                "createdAt": AT, "beforeUpgrade": false}));
        }
        if also != "cover" {
            resolving
                .ops
                .push(json!({"op": "payment", "id": "", "saleId": sale,
                "cents": -100, "kind": "correction", "purpose": "returned", "createdAt": AT}));
        }
        let error = resolving
            .check(sender, assistant)
            .expect_err("a text decision that answers money or stock");
        let detail = error.internal_detail().unwrap_or_default().to_owned();
        assert!(
            detail.contains("also: a text decision"),
            "{also}: refused for `{detail}`"
        );

        resolving.store(sender, assistant);
        let line = sender.own_lines().pop().unwrap();
        let report = world.dbs[0].receive_lines(sender, &[line]);
        assert_eq!((report.applied, report.rejected), (0, 1), "{also}");
        assert_eq!(figures(&world.dbs[0]), before, "{also}");
        assert_eq!(state_of(&world.dbs[0], &dispute.id), "open", "{also}");
    }
}

#[test]
fn a_decision_on_an_address_dispute_answers_nothing() {
    a_text_decision_answers_nothing(address_dispute);
}

#[test]
fn a_decision_on_a_duplicate_phone_dispute_answers_nothing() {
    a_text_decision_answers_nothing(phone_dispute);
}

// ---- a version 1 resolution that names another conflict (T139) ----------------------------------

const FORGED_ADDRESS: &str = "Forged St";

/// The line of an assistant's version 1 resolution of the text conflict `text`, altered to name
/// `target`: it sets only an address, which the assistant may do, so only the target tells that it is
/// not allowed. It is made on a copy of database 2, which has seen `target`.
fn forged(world: &World, text: &Built, target: &str) -> (Vec<u8>, (String, i64)) {
    let copy = world.dbs[2].copy();
    let actor = acting_user(&copy, &world.assistants[1]).unwrap();
    let resolution = Resolution {
        writes: vec![FieldChoice {
            record_type: "Customer".to_owned(),
            id: text.scope_id.clone(),
            column: "address".to_owned(),
            value: json!(FORGED_ADDRESS),
        }],
    };
    conflicts::resolve(&copy, &actor, &text.id, &resolution).unwrap();
    let mut line = envelope(&copy.own_lines().pop().unwrap());
    assert_eq!(line["v"], 1);
    line["body"]["ops"][0]["conflictId"] = json!(target);
    let write = (
        line["device"].as_str().unwrap().to_owned(),
        line["seq"].as_i64().unwrap(),
    );
    (line.to_string().into_bytes(), write)
}

/// The admin of database 0 decides `built` with the choice that `choose` makes from its details.
fn admin_decides(world: &World, built: &Built, choose: &dyn Fn(&Value) -> Value) {
    let replica = &world.dbs[0];
    let actor = acting_user(replica, &world.admins[0]).unwrap();
    let details = view::details(replica, &actor, &built.id).unwrap();
    let choice: Choice =
        serde_json::from_value(choose(&serde_json::to_value(&details).unwrap())).unwrap();
    let preview = view::preview(replica, &actor, &built.id, &details.token, &choice).unwrap();
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);
    view::save(replica, &actor, &built.id, &preview.token, &choice).unwrap();
}

/// The business figures that a decision could change.
fn figures(replica: &Replica) -> Vec<String> {
    replica
        .prepare(
            "SELECT 'batch ' || id || ' ' || quantity FROM ProductBatch
             UNION ALL SELECT 'sale ' || id || ' ' || paidAmount FROM Sale
             UNION ALL SELECT 'line ' || saleId || ' ' || quantity FROM SaleItem
             UNION ALL SELECT 'customer ' || id || ' ' || COALESCE(address, '') FROM Customer
             ORDER BY 1",
        )
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn conflict_states(replica: &Replica) -> Vec<String> {
    replica
        .prepare("SELECT type || ' ' || state || ' ' || id FROM Conflict ORDER BY 1")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Admin {
    None,
    /// Decided after the forged change was made, so later in agreed order.
    Later,
    Earlier,
}

fn a_forged_target_counts_for_nothing(
    make: impl Fn(&World) -> Built,
    choose: impl Fn(&Value) -> Value,
) {
    for admin in [Admin::None, Admin::Later, Admin::Earlier] {
        let world = World::new(3);
        let text = world.field(0);
        let target = make(&world);
        world.merge();
        tick();
        if matches!(admin, Admin::Earlier) {
            admin_decides(&world, &target, &choose);
            tick();
        }
        let (line, write) = forged(&world, &text, &target.id);
        if matches!(admin, Admin::Later) {
            tick();
            admin_decides(&world, &target, &choose);
        }
        let expected_figures = figures(&world.dbs[0]);
        let expected_states = conflict_states(&world.dbs[0]);

        let report = world.dbs[0].receive_lines(&world.dbs[2], &[line]);
        assert_eq!((report.applied, report.rejected), (1, 0), "{admin:?}");
        converge(&[&world.dbs[0], &world.dbs[1]]);

        for rebuilt in [false, true] {
            for replica in &world.dbs[..2] {
                if rebuilt {
                    rebuild_all(replica).unwrap();
                }
                let what = format!("{} {admin:?} rebuilt {rebuilt}", target.kind);
                assert_eq!(decision_of(replica, &write), "not_allowed", "{what}");
                assert_eq!(refused_of(replica), vec![write.clone()], "{what}");
                assert_eq!(conflict_states(replica), expected_states, "{what}");
                assert_eq!(figures(replica), expected_figures, "{what}");
            }
        }
    }
}

#[test]
fn a_forged_target_does_not_decide_a_count() {
    a_forged_target_counts_for_nothing(
        |world| world.count_correction(0),
        |_| json!({"kind": "count", "count": 50}),
    );
}

#[test]
fn a_forged_target_does_not_decide_items() {
    a_forged_target_counts_for_nothing(
        |world| world.items(0),
        |details| json!({"kind": "keep_side", "side": details["sides"][1]["key"]}),
    );
}

#[test]
fn a_forged_target_does_not_decide_a_shortage() {
    a_forged_target_counts_for_nothing(
        |world| world.shortage(0),
        |details| {
            json!({"kind": "cover", "parts": [{
                "how": "handed_over",
                "batchId": details["records"][0]["recordId"],
                "units": 20,
            }]})
        },
    );
}

#[test]
fn a_forged_target_does_not_decide_a_delete() {
    a_forged_target_counts_for_nothing(|world| world.edit_delete(0), |_| json!({"kind": "keep"}));
}

#[test]
fn a_forged_target_does_not_decide_about_a_user() {
    a_forged_target_counts_for_nothing(World::last_admin, |_| json!({"kind": "keep"}));
}

/// The class of a dispute is that of the conflict it is about, also where only the conflict ID is
/// named.
#[test]
fn a_version_1_resolution_of_an_assistant_decides_a_dispute_over_a_text_conflict() {
    let world = World::new(2);
    let built = world.field(0);
    for (database, address) in [(0, "A St"), (1, "B St")] {
        let replica = &world.dbs[database];
        let actor = acting_user(replica, &world.admins[database]).unwrap();
        let resolution = Resolution {
            writes: vec![FieldChoice {
                record_type: built.record_type.to_owned(),
                id: built.scope_id.clone(),
                column: "address".to_owned(),
                value: json!(address),
            }],
        };
        tick();
        conflicts::resolve(replica, &actor, &built.id, &resolution).unwrap();
    }
    world.merge();
    let dispute: String = world.dbs[1]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let dispute = Built {
        id: dispute,
        kind: "resolution",
        ..built
    };

    let write = legacy(
        &world,
        &world.assistants[1],
        &dispute,
        Some(("address", json!("C St"))),
    );
    world.merge();

    for replica in &world.dbs {
        assert_eq!(decision_of(replica, &write), "applied");
        assert_eq!(state_of(replica, &dispute.id), "resolved");
    }
}
