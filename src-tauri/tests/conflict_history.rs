#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T079: the history of decisions and of conflicts that closed by themselves (FR-050 to
//! FR-053). The resolutions are version 2 ones built with `Resolving`, replayed like any other.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::sync::{
    converge, envelope, now_ms, tick, Built, Replica, Resolving, Shop, World, PRICE,
};
use inventory_management::conflicts::effects::{Choice, CoverInput};
use inventory_management::conflicts::history::{details, list, previous, record};
use inventory_management::conflicts::view;
use inventory_management::conflicts::{
    CloseReason, ConflictFilter, DeviceKind, HistoryDetails, HistoryItem, HistoryPage,
    HistorySource, Side, SideValue,
};
use inventory_management::customers::repo as customers;
use inventory_management::error::ErrorCode;
use inventory_management::handover::preferences::CurrencyCode;
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::sales::write as sales;
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::users::repo as users;
use rusqlite::params;
use serde_json::{json, Value};

const AT: &str = "2026-06-10T20:30:00.000Z";

fn admin(world: &World) -> Actor {
    acting_user(&world.dbs[0], &world.admins[0]).unwrap()
}

fn assistant(world: &World) -> Actor {
    acting_user(&world.dbs[0], &world.assistants[0]).unwrap()
}

fn all() -> ConflictFilter {
    ConflictFilter::default()
}

fn history(replica: &Replica, actor: &Actor) -> Vec<HistoryItem> {
    list(replica, actor, 1, 100, &all()).unwrap().items
}

fn entry(replica: &Replica, actor: &Actor, id: &str) -> HistoryDetails {
    details(replica, actor, id).unwrap()
}

fn missing(replica: &Replica, actor: &Actor, id: &str) {
    assert_eq!(
        details(replica, actor, id).unwrap_err().code,
        ErrorCode::NotFound,
        "{id}"
    );
}

fn text(value: &str) -> SideValue {
    SideValue::Text {
        value: Some(value.to_owned()),
    }
}

// ---- building resolutions ------------------------------------------------------------------------

fn resolve(world: &World, database: usize, resolving: &Resolving) {
    let user = &world.admins[database];
    resolving
        .check(&world.dbs[database], user)
        .expect("a valid resolution");
    resolving.store(&world.dbs[database], user);
    tick();
}

fn keep(replica: &Replica, built: &Built) -> Resolving {
    Resolving::of(replica, &built.id, json!({"kind": "keep"}))
}

fn set(record_type: &str, id: &str, column: &str, value: Value, replaces: Vec<Value>) -> Value {
    json!({"op": "set", "type": record_type, "id": id,
           "fields": {column: {"value": value, "replaces": replaces}}})
}

fn part(resolving: &Resolving, role: &str) -> (Value, String) {
    let parts = resolving.sides["parts"].as_array().unwrap();
    let part = parts.iter().find(|part| part[2] == role).unwrap();
    (
        json!([part[0], part[1]]),
        part[4].as_str().unwrap().to_owned(),
    )
}

/// The customer's address is `address`.
fn address(replica: &Replica, built: &Built, address: &str) -> Resolving {
    let choice = json!({"kind": "value", "value": address});
    let mut resolving = Resolving::of(replica, &built.id, choice);
    resolving.ops = vec![set(
        "Customer",
        &built.scope_id,
        "address",
        json!(address),
        resolving.side_writes(None),
    )];
    resolving
}

/// The side that doesn't apply now applies.
fn keep_side(replica: &Replica, built: &Built) -> Resolving {
    let mut resolving = keep(replica, built);
    let (write, _) = part(&resolving, "held");
    let field: String = replica
        .query_row(
            "SELECT field FROM Conflict WHERE id = ?1",
            [&built.id],
            |row| row.get(0),
        )
        .unwrap();
    resolving.choice = json!({"kind": "keep_side", "write": write});
    resolving.ops = vec![
        json!({"op": "pick", "type": built.record_type, "id": built.scope_id,
                                "field": field, "write": write}),
    ];
    resolving
}

fn assign(replica: &Replica, built: &Built, column: &str, value: Value) -> Resolving {
    let mut resolving = keep(replica, built);
    let (_, keeper) = part(&resolving, "applied");
    let (_, other) = part(&resolving, "held");
    resolving.choice =
        json!({"kind": "assign", "keeper": keeper, "others": {other.clone(): value}});
    resolving.ops = vec![set(
        built.record_type,
        &other,
        column,
        value,
        resolving.side_writes(Some(&other)),
    )];
    resolving
}

fn returned(replica: &Replica, built: &Built) -> Resolving {
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "returned"}));
    resolving.ops = vec![json!({"op": "payment", "id": "", "saleId": built.scope_id,
        "cents": -300, "kind": "correction", "createdAt": AT, "purpose": "returned"})];
    resolving
}

fn handed_over(replica: &Replica, built: &Built) -> Resolving {
    let choice = json!({"kind": "cover", "parts": [
        {"how": "handed_over", "batchId": built.scope_id, "units": 20}]});
    let mut resolving = Resolving::of(replica, &built.id, choice);
    resolving.covers = json!({ built.scope_id.clone(): 20 });
    resolving.ops = vec![
        json!({"op": "movement", "id": "", "batchId": built.scope_id,
        "change": 20, "kind": "stock_correction", "purpose": "handed_over", "createdAt": AT,
        "beforeUpgrade": false}),
    ];
    resolving
}

/// `shown` with names by record ID and these changes.
fn show(resolving: &mut Resolving, names: &[(&str, &str)], changes: Value) {
    let names: serde_json::Map<String, Value> = names
        .iter()
        .map(|(id, name)| ((*id).to_owned(), json!(name)))
        .collect();
    resolving.shown = json!({"names": names, "changes": changes, "deletes": [], "cut": 0});
}

fn address_change(customer: &str, before: &str, after: &str) -> Value {
    json!({"recordType": "Customer", "recordId": customer, "field": "address",
           "before": {"kind": "text", "value": before},
           "after": {"kind": "text", "value": after}})
}

/// A field conflict of a customer in `inventory`, resolved with names and one change shown.
fn resolved_field(world: &World, inventory: usize) -> Built {
    let built = world.field(inventory);
    let mut resolving = address(&world.dbs[0], &built, "Third St");
    let place = &world.inventories[inventory];
    show(
        &mut resolving,
        &[(&built.scope_id, "Ann Test"), (place, "Shop name then")],
        json!([address_change(&built.scope_id, "Port Rd", "Third St")]),
    );
    resolve(world, 0, &resolving);
    built
}

fn types(items: &[HistoryItem]) -> BTreeSet<&str> {
    items
        .iter()
        .filter_map(|item| item.conflict_type.as_deref())
        .collect()
}

/// Each side in a few words: whether it deleted, and its value.
fn brief(found: &HistoryDetails) -> Vec<String> {
    found
        .sides
        .iter()
        .map(|side| {
            let value = match &side.value {
                None => "-".to_owned(),
                Some(SideValue::Text { value }) => value.clone().unwrap_or_default(),
                Some(SideValue::Number { value }) => value.to_string(),
                Some(SideValue::Hidden) => "hidden".to_owned(),
                Some(SideValue::Lines { lines, .. }) => {
                    let units: i32 = lines.iter().map(|line| line.quantity).sum();
                    format!("lines of {units}")
                }
            };
            if side.deleted {
                format!("deleted {value}")
            } else {
                value
            }
        })
        .collect()
}

/// What the sides of each builder of `World` gave, in the order they were made. A count and a
/// corrected paid amount are the differences the log holds.
fn check_sides(found: &HistoryDetails, kind: &str) {
    let sides = brief(found);
    let expected: &[&str] = match kind {
        "edit_delete" => &["deleted -", "Port Rd"],
        "items" => &["lines of 1", "lines of 2"],
        "count_correction" => &["-10", "-20"],
        "paid_correction" => &["2", "4"],
        "combined_rule" => &["lines of 1", "5"],
        "payment_range" => &["1", "4"],
        "add_delete" => &["deleted -", "-"],
        "shortage" => &["60", "60"],
        "last_admin" => &["assistant", "assistant"],
        "last_inventory" => &["deleted -", "deleted -"],
        // Their values are random; the two differ.
        "duplicate_phone" | "duplicate_username" => {
            assert!(
                sides.len() == 2 && sides[0] == sides[1] && sides[0] != "-",
                "{sides:?}"
            );
            return;
        }
        _ => return,
    };
    assert_eq!(sides, expected, "{kind}");
}

// ---- every type ----------------------------------------------------------------------------------

#[test]
fn every_type_has_an_entry_with_its_sides_and_choice() {
    let world = World::new(2);
    type Case = (
        Built,
        Box<dyn Fn(&Replica, &Built) -> Resolving>,
        &'static str,
    );
    let cases: Vec<Case> = vec![
        (
            world.field(0),
            Box::new(|r, b| address(r, b, "Third St")),
            "value",
        ),
        (world.edit_delete(0), Box::new(keep), "keep"),
        (world.items(0), Box::new(keep_side), "keep_side"),
        (world.count_correction(0), Box::new(keep_side), "keep_side"),
        (world.paid_correction(0), Box::new(keep_side), "keep_side"),
        (world.combined_rule(0), Box::new(keep), "keep"),
        (
            world.duplicate_phone(0),
            Box::new(|r, b| assign(r, b, "phone", Value::Null)),
            "assign",
        ),
        (
            world.duplicate_username(),
            Box::new(|r, b| assign(r, b, "username", json!("someone-else"))),
            "assign",
        ),
        (world.payment_range(0), Box::new(returned), "returned"),
        (world.add_delete(0), Box::new(keep), "keep"),
        (world.shortage(0), Box::new(handed_over), "cover"),
    ];
    // These two change what the others rely on, so each has a world of its own.
    let admins = World::new(2);
    let inventory = World::new(2);
    let lonely: Vec<(&World, Case)> = vec![
        (&admins, (admins.last_admin(), Box::new(keep), "keep")),
        (
            &inventory,
            (inventory.last_inventory(), Box::new(keep), "keep"),
        ),
    ];

    for (world, (built, make, choice)) in cases.into_iter().map(|c| (&world, c)).chain(lonely) {
        let replica = &world.dbs[0];
        resolve(world, 0, &make(replica, &built));
        let kind = built.kind;
        let found = entry(replica, &admin(world), &built.id);
        assert_eq!(found.item.conflict_type.as_deref(), Some(kind));
        assert_eq!(found.item.choice.as_deref(), Some(choice), "{kind}");
        assert_eq!(found.item.source, HistorySource::Decision, "{kind}");
        assert!(found.item.used, "{kind}");
        assert_eq!(found.item.device.kind, DeviceKind::This, "{kind}");
        assert!(found.item.user_name.is_some(), "{kind}");
        assert!(!found.item.at.is_empty(), "{kind}");
        assert!(!found.item.title.is_empty(), "{kind}");
        assert!(!found.sides.is_empty(), "{kind}");
        assert!(
            found.sides.iter().all(|side| !side.key.is_empty()),
            "{kind}"
        );
        assert_eq!(found.reason, None, "{kind}");
        check_sides(&found, kind);
        // The entry ID gives the same entry as the conflict ID.
        assert_eq!(entry(replica, &admin(world), &found.item.id), found);
    }

    let listed = history(&world.dbs[0], &admin(&world));
    assert_eq!(listed.len(), 11);
    assert_eq!(types(&listed).len(), 11);
}

/// The addresses that the version 1 decisions among the sides of a dispute chose, in the agreed order.
fn built_values(replica: &Replica, conflict: &str) -> Vec<String> {
    let parts = Resolving::of(replica, conflict, json!({"kind": "keep"}));
    let lines: Vec<Value> = replica.lines().iter().map(|line| envelope(line)).collect();
    let mut found: Vec<(i64, String, String)> = parts
        .side_writes(None)
        .iter()
        .map(|write| {
            let change = lines
                .iter()
                .find(|change| change["device"] == write[0] && change["seq"] == write[1])
                .expect("the change of a side");
            let set = &change["body"]["ops"][0]["ops"][0];
            (
                change["clock"][0].as_i64().unwrap(),
                change["device"].as_str().unwrap().to_owned(),
                set["fields"]["address"]["value"]
                    .as_str()
                    .expect("an address")
                    .to_owned(),
            )
        })
        .collect();
    found.sort();
    found.into_iter().map(|(.., value)| value).collect()
}

#[test]
fn a_dispute_is_listed_under_the_type_of_its_original() {
    let world = World::new(2);
    let original = world.field(0);
    let built = world.resolution(&original);
    let replica = &world.dbs[0];
    let mut value = address(replica, &original, "Third St");
    value.about = Resolving::of(replica, &built.id, json!({"kind": "keep"})).about;
    value.sides = Resolving::of(replica, &built.id, json!({"kind": "keep"})).sides;
    value.ops[0]["fields"]["address"]["replaces"] = json!(value.side_writes(None));
    resolve(&world, 0, &value);

    let found = entry(replica, &admin(&world), &built.id);
    assert_eq!(found.item.conflict_type.as_deref(), Some("field"));
    assert_eq!(found.item.choice.as_deref(), Some("value"));
    // The sides are the two decisions, each with the address it chose.
    let chosen: Vec<String> = built_values(replica, &built.id);
    assert_eq!(chosen.len(), 2);
    assert_eq!(brief(&found), chosen);
}

#[test]
fn an_entry_shows_the_sides_the_choice_and_what_changed() {
    let world = World::new(2);
    let built = resolved_field(&world, 0);
    let replica = &world.dbs[0];

    let found = entry(replica, &admin(&world), &built.id);
    assert_eq!(found.item.title, "Ann Test");
    assert_eq!(found.item.inventory_name.as_deref(), Some("Shop name then"));
    let values: Vec<Option<SideValue>> = found.sides.iter().map(|s| s.value.clone()).collect();
    assert_eq!(values, [Some(text("Nile St")), Some(text("Port Rd"))]);
    let applied: Vec<bool> = found.sides.iter().map(|side| side.applied).collect();
    assert_eq!(applied.iter().filter(|applied| **applied).count(), 1);
    for side in &found.sides {
        assert_eq!(side.differs, ["value"]);
        assert!(!side.deleted);
    }
    let keys: BTreeSet<&str> = found.sides.iter().map(|side| side.key.as_str()).collect();
    assert_eq!(keys.len(), 2);
    assert_eq!(found.values.len(), 1);
    assert_eq!(found.values[0].field, "address");
    assert_eq!(found.values[0].value, text("Third St"));
    assert_eq!(found.changes.len(), 1);
    let change = &found.changes[0];
    assert_eq!(change.record_id, built.scope_id);
    assert_eq!(change.title, "Ann Test");
    assert_eq!(change.field, "address");
    assert_eq!(change.before, Some(text("Port Rd")));
    assert_eq!(change.after, Some(text("Third St")));
    assert_eq!(found.cut, 0);
    assert!(found.deletes.is_empty());
    assert!(found.also_by.is_empty());
}

#[test]
fn what_can_not_be_read_of_shown_is_counted_as_left_out() {
    let world = World::new(2);
    let built = world.field(0);
    let replica = &world.dbs[0];
    let mut resolving = address(replica, &built, "Third St");
    resolving.shown = json!({"names": {}, "deletes": [{"recordType": "Sale", "count": 3}],
        "changes": [{"something": 1}], "cut": 4});
    resolve(&world, 0, &resolving);

    let found = entry(replica, &admin(&world), &built.id);
    assert!(found.changes.is_empty());
    assert_eq!(found.cut, 5);
    assert_eq!(found.deletes.len(), 1);
    assert_eq!(found.deletes[0].count, 3);
    // Without a name in `shown` the current one is used.
    assert_eq!(found.item.title, "Ann Test");
}

#[test]
fn an_entry_stays_complete_after_its_record_and_inventory_are_gone() {
    let world = World::new(2);
    let built = resolved_field(&world, 1);
    let replica = &world.dbs[0];
    let actor = admin(&world);
    let before = entry(replica, &actor, &built.id);
    let listed = history(replica, &actor);

    customers::delete(replica, &built.scope_id, &world.admins[0]).unwrap();
    assert_eq!(entry(replica, &actor, &built.id), before);
    inventories::delete(replica, &world.inventories[1], &world.admins[0]).unwrap();
    assert_eq!(entry(replica, &actor, &built.id), before);
    assert_eq!(history(replica, &actor), listed);

    rebuild_all(replica).unwrap();
    assert_eq!(entry(replica, &actor, &built.id), before);
    let filter = ConflictFilter {
        conflict_type: None,
        inventory_id: Some(world.inventories[1].clone()),
    };
    assert_eq!(list(replica, &actor, 1, 10, &filter).unwrap().total, 1);
}

// ---- passwords -----------------------------------------------------------------------------------

/// A conflict of two passwords of one user.
fn password_conflict(world: &World) -> (Built, String) {
    let user = world.dbs[0].user_at(now_ms(), &world.admins[0], "pat", "assistant");
    world.merge();
    for (database, hash) in [(0, "hash-of-first"), (1, "hash-of-second")] {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[database],
            "User",
            &user,
            "password",
            hash,
        );
        tick();
    }
    world.merge();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE scopeId = ?1 AND field = 'password'",
            [&user],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built {
        id,
        kind: "field",
        record_type: "User",
        scope_id: user.clone(),
        inventory_id: None,
    };
    (built, user)
}

fn password_value(replica: &Replica, built: &Built, hash: &str) -> Resolving {
    let choice = json!({"kind": "value", "value": hash});
    let mut resolving = Resolving::of(replica, &built.id, choice);
    resolving.ops = vec![set(
        "User",
        &built.scope_id,
        "password",
        json!(hash),
        resolving.side_writes(None),
    )];
    resolving
}

fn assert_no_password(replica: &Replica, actor: &Actor, built: &Built) {
    let shown = [
        serde_json::to_string(&entry(replica, actor, &built.id)).unwrap(),
        serde_json::to_string(&history(replica, actor)).unwrap(),
        serde_json::to_string(&record(replica, actor, "User", &built.scope_id).unwrap()).unwrap(),
    ];
    for json in shown {
        for hash in ["hash-of", "not-a-hash", "$argon", "$2b$"] {
            assert!(!json.contains(hash), "{hash} in {json}");
        }
    }
}

#[test]
fn no_password_is_in_an_entry_in_any_form() {
    // A new one.
    let world = World::new(2);
    let (built, _) = password_conflict(&world);
    let replica = &world.dbs[0];
    let mut resolving = password_value(replica, &built, "hash-of-third");
    show(
        &mut resolving,
        &[],
        json!([{"recordType": "User", "recordId": built.scope_id, "field": "password",
                "before": null, "after": null}]),
    );
    resolve(&world, 0, &resolving);
    let found = entry(replica, &admin(&world), &built.id);
    let values: Vec<Option<SideValue>> = found.sides.iter().map(|s| s.value.clone()).collect();
    assert_eq!(values, [Some(SideValue::Hidden), Some(SideValue::Hidden)]);
    assert!(found
        .values
        .iter()
        .all(|one| one.value == SideValue::Hidden));
    assert_eq!(found.changes[0].after, Some(SideValue::Hidden));
    assert_no_password(replica, &admin(&world), &built);

    // The one a named change set.
    let world = World::new(2);
    let (built, _) = password_conflict(&world);
    let replica = &world.dbs[0];
    let mut resolving = password_value(replica, &built, "hash-of-first");
    let (write, _) = part(&resolving, "held");
    resolving.choice = json!({"kind": "value", "write": write});
    resolving.ops[0]["fields"]["password"]["value"] = json!("hash-of-second");
    resolving.store(replica, &world.admins[0]);
    assert_no_password(replica, &admin(&world), &built);

    // A version 1 resolution.
    let world = World::new(2);
    let (built, _) = password_conflict(&world);
    world.resolve(0, &built.id, "hash-of-third");
    let replica = &world.dbs[0];
    let found = entry(replica, &admin(&world), &built.id);
    assert_eq!(found.item.choice.as_deref(), Some("legacy"));
    assert_eq!(found.sides.len(), 2);
    assert_no_password(replica, &admin(&world), &built);

    // Users added as sides.
    let world = World::new(2);
    let built = world.duplicate_username();
    let replica = &world.dbs[0];
    let resolving = assign(replica, &built, "username", json!("someone-else"));
    resolve(&world, 0, &resolving);
    assert_no_password(replica, &admin(&world), &built);
}

// ---- which decisions are listed ------------------------------------------------------------------

/// Databases 0 and 1 decide one field conflict without seeing each other, then exchange.
fn decided_twice(first: &str, second: &str) -> (World, Built) {
    let world = World::new(2);
    let built = world.field(0);
    for (database, value) in [(0, first), (1, second)] {
        let replica = &world.dbs[database];
        // Database 1 writes something first, so that its decision comes second in the agreed order.
        if database == 1 {
            replica.customer_in(&world.inventories[0], now_ms(), &world.admins[1], None);
        }
        resolve(&world, database, &address(replica, &built, value));
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    (world, built)
}

#[test]
fn an_equal_decision_is_named_in_the_entry_that_counts() {
    let (world, built) = decided_twice("Third St", "Third St");
    let replica = &world.dbs[0];
    let listed = history(replica, &admin(&world));
    assert_eq!(listed.len(), 1);
    let found = entry(replica, &admin(&world), &listed[0].id);
    assert_eq!(found.also_by.len(), 1);
    assert_eq!(found.also_by[0].device.kind, DeviceKind::Other);
    assert!(found.also_by[0].user_name.is_some());
    // The equal one has no entry of its own.
    let key: String = replica
        .query_row(
            "SELECT d.deviceId || ':' || x.seq FROM Decision x JOIN Device d ON d.localId = x.device
             WHERE x.state = 'same'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    missing(replica, &admin(&world), &key);
    assert_eq!(
        record(replica, &admin(&world), "Customer", &built.scope_id)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_decision_that_lost_is_listed_as_not_used() {
    let (world, built) = decided_twice("Third St", "Fourth St");
    let replica = &world.dbs[0];
    let listed = history(replica, &admin(&world));
    let used: Vec<bool> = listed.iter().map(|item| item.used).collect();
    // Newest first: the second one is held.
    assert_eq!(used, [false, true]);
    assert_eq!(
        entry(replica, &admin(&world), &listed[0].id).item,
        listed[0]
    );
    // The conflict's ID names the one that counts.
    assert_eq!(entry(replica, &admin(&world), &built.id).item, listed[1]);
}

#[test]
fn a_decision_that_was_not_allowed_is_never_listed() {
    let world = World::new(2);
    let built = resolved_field(&world, 0);
    let replica = &world.dbs[0];
    let key = history(replica, &admin(&world)).remove(0).id;
    // Replay gives this state from T063 on, so it is set here. Nothing rebuilds afterwards.
    replica
        .execute("UPDATE Decision SET state = 'not_allowed'", [])
        .unwrap();
    assert!(history(replica, &admin(&world)).is_empty());
    missing(replica, &admin(&world), &key);
    missing(replica, &admin(&world), &built.id);
    assert!(record(replica, &admin(&world), "Customer", &built.scope_id)
        .unwrap()
        .is_empty());
}

// ---- closed by itself ----------------------------------------------------------------------------

/// A note as `conflicts::store` saves it, with every column.
fn note(replica: &Replica, id: &str, kind: &str, inventory: &str, reason: &str, at: &str) {
    replica
        .execute(
            "INSERT INTO ConflictNote (conflictId, note, createdAt, type, field, recordType, recordId,
                 inventoryId, label, inventoryName, reason)
             VALUES (?1, 'closed_automatically', ?2, ?3, 'address', 'Customer', 'gone', ?4,
                 'Old Name', 'Old Branch', ?5)",
            params![id, at, kind, inventory, reason],
        )
        .unwrap();
}

#[test]
fn a_conflict_that_closed_by_itself_has_its_type_names_time_and_reason() {
    let world = World::new(2);
    let replica = &world.dbs[0];
    let reasons = [
        ("record_deleted", CloseReason::RecordDeleted),
        ("changed_here", CloseReason::ChangedHere),
        ("changes_received", CloseReason::ChangesReceived),
    ];
    for (index, (reason, _)) in reasons.iter().enumerate() {
        let at = format!("2026-06-1{index}T10:00:00.000+00:00");
        note(replica, reason, "field", "branch", reason, &at);
    }
    for (reason, expected) in reasons {
        let found = entry(replica, &admin(&world), reason);
        assert_eq!(found.item.source, HistorySource::ClosedByItself);
        assert_eq!(found.item.conflict_type.as_deref(), Some("field"));
        assert_eq!(found.item.title, "Old Name");
        assert_eq!(found.item.inventory_name.as_deref(), Some("Old Branch"));
        assert_eq!(found.item.choice, None);
        assert_eq!(found.item.user_name, None);
        assert_eq!(found.item.device.kind, DeviceKind::This);
        assert!(found.item.used);
        assert_eq!(found.reason, Some(expected));
        assert!(found.sides.is_empty() && found.changes.is_empty());
        assert_eq!(entry(replica, &admin(&world), &found.item.id), found);
    }
    assert_eq!(history(replica, &assistant(&world)).len(), 3);
}

#[test]
fn a_note_from_before_this_version_is_listed_for_admins_without_names() {
    let world = World::new(2);
    let replica = &world.dbs[0];
    replica
        .execute(
            "INSERT INTO ConflictNote (conflictId, note, createdAt)
             VALUES ('old', 'closed_automatically', '2026-06-10T10:00:00.000+00:00')",
            [],
        )
        .unwrap();
    let found = entry(replica, &admin(&world), "old");
    assert_eq!(found.item.conflict_type, None);
    assert_eq!(found.item.title, "");
    assert_eq!(found.reason, None);
    assert!(history(replica, &assistant(&world)).is_empty());
    missing(replica, &assistant(&world), "old");
}

/// The one note of the database, as an entry.
fn closed_entry(world: &World) -> HistoryDetails {
    let listed = history(&world.dbs[0], &admin(world));
    assert_eq!(listed.len(), 1);
    entry(&world.dbs[0], &admin(world), &listed[0].id)
}

#[test]
fn a_conflict_closed_by_a_delete_still_has_its_names() {
    let world = World::new(2);
    let built = world.field(1);
    let replica = &world.dbs[0];
    customers::delete(replica, &built.scope_id, &world.admins[0]).unwrap();
    let found = closed_entry(&world);
    assert_eq!(found.item.title, "Ann Test");
    assert_eq!(found.item.inventory_name.as_deref(), Some("Branch"));
    assert_eq!(found.reason, Some(CloseReason::RecordDeleted));

    let world = World::new(2);
    world.field(1);
    inventories::delete(&world.dbs[0], &world.inventories[1], &world.admins[0]).unwrap();
    let found = closed_entry(&world);
    assert_eq!(found.item.title, "Ann Test");
    assert_eq!(found.item.inventory_name.as_deref(), Some("Branch"));
    assert_eq!(found.reason, Some(CloseReason::RecordDeleted));
}

#[test]
fn a_dispute_that_closed_by_itself_is_seen_by_who_may_see_its_original() {
    for text in [true, false] {
        let world = World::new(2);
        // A dispute about a customer's address is seen as the address conflict is, and one about a
        // user is not for assistants.
        let original = if text {
            world.field(1)
        } else {
            let user = world.dbs[0].user_at(now_ms(), &world.admins[0], "pat", "assistant");
            world.merge();
            for database in [0, 1] {
                let replica = &world.dbs[database];
                let (admin, name) = (&world.admins[database], format!("Name {database}"));
                replica.edit_at(now_ms(), admin, "User", &user, "firstname", name);
                tick();
            }
            world.merge();
            let id = world.dbs[0]
                .query_row(
                    "SELECT id FROM Conflict WHERE type = 'field' AND scopeId = ?1",
                    [&user],
                    |row| row.get(0),
                )
                .unwrap();
            Built {
                id,
                kind: "field",
                record_type: "User",
                scope_id: user,
                inventory_id: None,
            }
        };
        world.resolution(&original);
        let replica = &world.dbs[0];
        // Deleting what it is about leaves a note of the dispute that was open: it closes, or one
        // with other sides takes its place.
        if text {
            inventories::delete(replica, &world.inventories[1], &world.admins[0]).unwrap();
        } else {
            users::delete(replica, &original.scope_id, &world.admins[0]).unwrap();
        }
        let disputes = |actor: &Actor| {
            history(replica, actor)
                .into_iter()
                .filter(|item| item.source == HistorySource::ClosedByItself)
                .collect::<Vec<_>>()
        };
        let found = disputes(&admin(&world));
        assert_eq!(found.len(), 1, "{found:?}");
        // Named by the original, as the decisions on a dispute are.
        assert_eq!(found[0].conflict_type.as_deref(), Some(original.kind));
        assert_eq!(disputes(&assistant(&world)).len(), usize::from(text));
    }
}

#[test]
fn a_conflict_closed_here_or_by_received_changes_says_which() {
    let world = World::new(2);
    let built = world.shortage(0);
    let replica = &world.dbs[0];
    let sale: String = replica
        .query_row(
            "SELECT recordId FROM ConflictPart WHERE conflictId = ?1 AND role = 'held'",
            [&built.id],
            |row| row.get(0),
        )
        .unwrap();
    sales::delete(&world.dbs[1], &sale, &world.admins[1]).unwrap();
    world.merge();
    assert_eq!(
        closed_entry(&world).reason,
        Some(CloseReason::ChangesReceived)
    );
    let there = history(&world.dbs[1], &admin(&world));
    assert_eq!(
        entry(&world.dbs[1], &admin(&world), &there[0].id).reason,
        Some(CloseReason::ChangedHere)
    );
}

// ---- paging, order, filters and roles ------------------------------------------------------------

#[test]
fn pages_are_newest_first_with_decisions_and_notes_together() {
    let world = World::new(2);
    let first = resolved_field(&world, 0);
    let second = resolved_field(&world, 1);
    let replica = &world.dbs[0];
    note(
        replica,
        "oldest",
        "field",
        "x",
        "changed_here",
        "2020-01-01T00:00:00.000+00:00",
    );
    note(
        replica,
        "newest",
        "items",
        "x",
        "changed_here",
        "2099-01-01T00:00:00.000+00:00",
    );
    let actor = admin(&world);
    let ids = |page: &HistoryPage| -> Vec<String> {
        page.items.iter().map(|item| item.id.clone()).collect()
    };

    let whole = list(replica, &actor, 1, 100, &all()).unwrap();
    assert_eq!(whole.total, 4);
    let expected = [
        entry(replica, &actor, "newest").item.id,
        entry(replica, &actor, &second.id).item.id,
        entry(replica, &actor, &first.id).item.id,
        entry(replica, &actor, "oldest").item.id,
    ];
    assert_eq!(ids(&whole), expected);
    let one = list(replica, &actor, 1, 3, &all()).unwrap();
    let two = list(replica, &actor, 2, 3, &all()).unwrap();
    assert_eq!((one.total, two.total), (4, 4));
    assert_eq!([ids(&one), ids(&two)].concat(), expected);
    assert!(list(replica, &actor, 3, 3, &all())
        .unwrap()
        .items
        .is_empty());
    assert!(list(replica, &actor, 0, 3, &all()).is_err());
    // A page holds at least one and at most 100 entries.
    assert_eq!(list(replica, &actor, 1, 0, &all()).unwrap().items.len(), 1);

    let items = ConflictFilter {
        conflict_type: Some("items".to_owned()),
        inventory_id: None,
    };
    assert_eq!(list(replica, &actor, 1, 10, &items).unwrap().total, 1);
    let branch = ConflictFilter {
        conflict_type: Some("field".to_owned()),
        inventory_id: Some(world.inventories[1].clone()),
    };
    let found = list(replica, &actor, 1, 10, &branch).unwrap();
    assert_eq!(ids(&found), [expected[1].clone()]);
}

#[test]
fn assistants_see_no_decision_about_a_user() {
    let world = World::new(2);
    let (password, user) = password_conflict(&world);
    let replica = &world.dbs[0];
    resolve(
        &world,
        0,
        &password_value(replica, &password, "hash-of-third"),
    );
    let field = resolved_field(&world, 0);

    assert_eq!(history(replica, &admin(&world)).len(), 2);
    let seen = history(replica, &assistant(&world));
    assert_eq!(seen.len(), 1);
    assert_eq!(
        list(replica, &assistant(&world), 1, 10, &all())
            .unwrap()
            .total,
        1
    );
    let hidden = entry(replica, &admin(&world), &password.id).item.id;
    missing(replica, &assistant(&world), &hidden);
    missing(replica, &assistant(&world), &password.id);
    assert!(record(replica, &assistant(&world), "User", &user)
        .unwrap()
        .is_empty());
    assert_eq!(entry(replica, &assistant(&world), &field.id).item, seen[0]);
}

#[test]
fn an_unknown_entry_is_not_found() {
    let world = World::new(2);
    for id in ["", "nothing", "note:7", "note:x", "device:1", "a:b:c"] {
        missing(&world.dbs[0], &admin(&world), id);
    }
}

// ---- what a figure is about ----------------------------------------------------------------------

/// The names of the figures' fields with their values as words.
fn figures(found: &HistoryDetails) -> Vec<(&str, String)> {
    found
        .values
        .iter()
        .map(|figure| {
            let value = match &figure.value {
                SideValue::Text { value } => value.clone().unwrap_or_default(),
                SideValue::Number { value } => value.to_string(),
                other => format!("{other:?}"),
            };
            (figure.field.as_str(), value)
        })
        .collect()
}

fn one_text(replica: &Replica, sql: &str, id: &str) -> String {
    replica.query_row(sql, [id], |row| row.get(0)).unwrap()
}

/// Previews and saves `choice` as the first admin of the first database.
fn decide(world: &World, conflict: &str, choice: &Choice) {
    let (replica, actor) = (&world.dbs[0], admin(world));
    let token = view::details(replica, &actor, conflict).unwrap().token;
    let shown = view::preview(replica, &actor, conflict, &token, choice)
        .unwrap_or_else(|error| panic!("preview: {:?}", error.internal_detail()));
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    view::save(replica, &actor, conflict, &shown.token, choice)
        .unwrap_or_else(|error| panic!("save: {:?}", error.internal_detail()));
    tick();
}

#[test]
fn the_figures_of_a_cover_name_their_batches_and_sales() {
    let world = World::new(2);
    let built = world.shortage(1);
    let replica = &world.dbs[0];
    let batch = built.scope_id.as_str();
    let product = one_text(
        replica,
        "SELECT productId FROM ProductBatch WHERE id = ?1",
        batch,
    );
    let name = one_text(replica, "SELECT name FROM Product WHERE id = ?1", &product);
    let spare = products::create(
        replica,
        &world.inventories[1],
        &ProductBatchInput {
            id: None,
            product_id: Some(product.clone()),
            name: None,
            description: None,
            unit_price: Some(PRICE),
            is_expirable: Some(true),
            quantity: 30,
            production_date: None,
            expiration_date: Some(AT.to_owned()),
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .unwrap()
    .id;
    let sales: Vec<String> = replica
        .prepare(
            "SELECT DISTINCT saleId FROM StockMovement
             WHERE batchId = ?1 AND saleId IS NOT NULL ORDER BY saleId",
        )
        .unwrap()
        .query_map([batch], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let buyer = |sale: &str| {
        one_text(
            replica,
            "SELECT c.firstname || ' ' || c.lastname FROM Sale s
             JOIN Customer c ON c.id = s.customerId WHERE s.id = ?1",
            sale,
        )
    };
    let first = buyer(&sales[0]);

    decide(
        &world,
        &built.id,
        &Choice::Cover {
            parts: vec![
                CoverInput::HandedOver {
                    batch_id: batch.to_owned(),
                    units: 5,
                },
                CoverInput::OtherBatch {
                    batch_id: batch.to_owned(),
                    other_batch_id: spare,
                    units: 6,
                },
                CoverInput::Reduce {
                    sale_id: sales[0].clone(),
                    batch_id: batch.to_owned(),
                    units: 9,
                },
            ],
            also: None,
        },
    );

    let found = entry(replica, &admin(&world), &built.id);
    let shown = figures(&found);
    let expiry = shown
        .iter()
        .find(|(field, _)| *field == "expirationDate")
        .map(|(_, value)| value.clone())
        .expect("the date that tells the two batches apart");
    assert!(expiry.starts_with("2026-06-1"), "{expiry}");
    let pair = |field: &'static str, value: &str| (field, value.to_owned());
    // As the resolution stores the parts: what sales give back comes first.
    assert_eq!(
        shown,
        [
            pair("sale", &first),
            pair("batch", &name),
            pair("reduce", "9"),
            pair("batch", &name),
            pair("handed_over", "5"),
            pair("batch", &name),
            pair("from_batch", &name),
            pair("expirationDate", &expiry),
            pair("other_batch", "6"),
        ]
    );

    // A later rename changes no entry (FR-050).
    for (table, record, field) in [
        ("Product", product.as_str(), "name"),
        (
            "Customer",
            one_text(
                replica,
                "SELECT customerId FROM Sale WHERE id = ?1",
                &sales[0],
            )
            .as_str(),
            "firstname",
        ),
        ("Inventory", world.inventories[1].as_str(), "name"),
    ] {
        tick();
        replica.edit_at(now_ms(), &world.admins[0], table, record, field, "Renamed");
    }
    assert_eq!(entry(replica, &admin(&world), &built.id), found);

    // The names and the date come from the log once the records are gone (FR-050).
    inventories::delete(replica, &world.inventories[1], &world.admins[0]).unwrap();
    assert_eq!(entry(replica, &admin(&world), &built.id), found);
}

#[test]
fn the_figures_of_a_confirm_name_their_batches() {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = world.product(0);
    // The purchase that the third database had made explains the shortage, so it is checked again.
    world.dbs[2].buy(&shop, 50);
    tick();
    for database in [0, 1] {
        let shop = shop.as_user(&world.admins[database]);
        world.dbs[database].sell_in(&place, &shop, &shop.customer, 60);
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let replica = &world.dbs[0];
    let batch = shop.batch.clone();
    let conflict = one_text(
        replica,
        "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
        &batch,
    );
    let name = one_text(
        replica,
        "SELECT p.name FROM ProductBatch b JOIN Product p ON p.id = b.productId WHERE b.id = ?1",
        &batch,
    );
    decide(
        &world,
        &conflict,
        &Choice::Cover {
            parts: vec![CoverInput::HandedOver {
                batch_id: batch.clone(),
                units: 20,
            }],
            also: None,
        },
    );
    world.merge();
    decide(
        &world,
        &conflict,
        &Choice::Confirm {
            counts: BTreeMap::from([(batch, 4)]),
        },
    );

    let found = entry(replica, &admin(&world), &conflict);
    assert_eq!(found.item.choice.as_deref(), Some("confirm"));
    assert_eq!(
        figures(&found),
        [("batch", name), ("quantity", "4".to_owned())]
    );
}

#[test]
fn the_figure_of_a_cancelled_sale_names_its_customer() {
    let world = World::new(2);
    let built = world.shortage(0);
    let replica = &world.dbs[0];
    let sale = one_text(
        replica,
        "SELECT saleId FROM StockMovement WHERE batchId = ?1 AND saleId IS NOT NULL LIMIT 1",
        &built.scope_id,
    );
    let customer = one_text(
        replica,
        "SELECT c.firstname || ' ' || c.lastname FROM Sale s
         JOIN Customer c ON c.id = s.customerId WHERE s.id = ?1",
        &sale,
    );
    decide(
        &world,
        &built.id,
        &Choice::Cover {
            parts: vec![CoverInput::Cancel { sale_id: sale }],
            also: None,
        },
    );
    let found = entry(replica, &admin(&world), &built.id);
    assert_eq!(figures(&found), [("cancel", customer)]);
}

#[test]
fn the_figures_of_an_assign_name_the_other_record() {
    let world = World::new(2);
    let built = world.duplicate_phone(0);
    let replica = &world.dbs[0];
    let resolving = assign(replica, &built, "phone", Value::Null);
    let customer = |id: &str| {
        one_text(
            replica,
            "SELECT firstname || ' ' || lastname FROM Customer WHERE id = ?1",
            id,
        )
    };
    let keeper = customer(resolving.choice["keeper"].as_str().unwrap());
    let others = resolving.choice["others"].as_object().unwrap();
    let other_id = others.keys().next().unwrap().clone();
    let other = customer(&other_id);
    resolve(&world, 0, &resolving);

    let found = entry(replica, &admin(&world), &built.id);
    assert_eq!(
        figures(&found),
        [
            ("keeper", keeper),
            ("record", other),
            ("other", String::new())
        ]
    );
    customers::delete(replica, &other_id, &world.admins[0]).unwrap();
    assert_eq!(
        entry(replica, &admin(&world), &built.id).values,
        found.values
    );
}

// ---- links and what was before -------------------------------------------------------------------

#[test]
fn a_sale_and_a_batch_link_to_the_decisions_about_them() {
    let world = World::new(2);
    let items = world.items(0);
    let shortage = world.shortage(0);
    let replica = &world.dbs[0];
    let actor = admin(&world);
    resolve(&world, 0, &keep_side(replica, &items));
    resolve(&world, 0, &handed_over(replica, &shortage));

    let of = |record_type: &str, id: &str| record(replica, &actor, record_type, id).unwrap();
    let sale = of("Sale", &items.scope_id);
    assert_eq!(sale.len(), 1);
    assert_eq!(sale[0], entry(replica, &actor, &items.id).item);
    let batch = of("ProductBatch", &shortage.scope_id);
    assert_eq!(batch, [entry(replica, &actor, &shortage.id).item]);
    let Shop { customer, .. } = &world.shops[0];
    assert!(of("Customer", customer).is_empty());
    assert!(of("Sale", "no-such-sale").is_empty());
}

#[test]
fn what_was_decided_before_is_shown_for_a_dispute_and_a_decision_to_check() {
    let world = World::new(2);
    let original = world.field(0);
    let replica = &world.dbs[0];
    assert_eq!(
        previous(replica, &admin(&world), &original.id).unwrap(),
        None
    );
    let built = world.resolution(&original);
    let before = previous(replica, &admin(&world), &built.id)
        .unwrap()
        .expect("the decision that applies");
    assert!(before.item.used);
    assert_eq!(before, entry(replica, &admin(&world), &original.id));
    // Replay gives this state from T044 on, so it is set here. Nothing rebuilds afterwards.
    replica
        .execute(
            "UPDATE Conflict SET state = 'needs_review' WHERE id = ?1",
            [&original.id],
        )
        .unwrap();
    assert_eq!(
        previous(replica, &admin(&world), &original.id).unwrap(),
        Some(before)
    );
}

// ---- no way to change an entry -------------------------------------------------------------------

#[test]
fn an_entry_can_not_be_changed_or_deleted() {
    let world = World::new(2);
    let built = resolved_field(&world, 0);
    let replica = &world.dbs[0];
    let actor = admin(&world);
    let before = common::dump(&replica.path()).unwrap();
    let found = entry(replica, &actor, &built.id);
    history(replica, &actor);
    record(replica, &actor, "Customer", &built.scope_id).unwrap();
    previous(replica, &actor, &built.id).unwrap();
    assert_eq!(common::dump(&replica.path()).unwrap(), before);

    for sql in [
        "UPDATE \"Change\" SET payload = x'00' WHERE resolves = 1",
        "DELETE FROM \"Change\" WHERE resolves = 1",
    ] {
        assert!(replica.execute(sql, []).is_err(), "{sql}");
    }
    // The row is only what replay made of the log.
    replica.execute("DELETE FROM Decision", []).unwrap();
    rebuild_all(replica).unwrap();
    assert_eq!(entry(replica, &actor, &built.id), found);
    // Nothing here writes.
    let commands = include_str!("../src/conflicts/history.rs");
    for word in ["INSERT ", "UPDATE ", "DELETE "] {
        assert!(!commands.contains(word), "history.rs writes: {word}");
    }
}

#[test]
fn a_side_that_deleted_is_marked() {
    let world = World::new(2);
    let built = world.edit_delete(0);
    let replica = &world.dbs[0];
    resolve(&world, 0, &keep(replica, &built));
    let found = entry(replica, &admin(&world), &built.id);
    let sides: &[Side] = &found.sides;
    let deleted: Vec<bool> = sides.iter().map(|side| side.deleted).collect();
    assert_eq!(deleted, [true, false]);
    assert!(sides
        .iter()
        .all(|side| side.differs.contains(&"deleted".to_owned())));
    assert_eq!(sides[1].value, Some(text("Port Rd")));
    // The values of the sides' lines and prices.
    let items = world.items(0);
    resolve(&world, 0, &keep_side(replica, &items));
    let found = entry(replica, &admin(&world), &items.id);
    let quantities: Vec<i32> = found
        .sides
        .iter()
        .map(|side| match &side.value {
            Some(SideValue::Lines { lines, .. }) => {
                assert!(lines
                    .iter()
                    .all(|line| line.unit_price == PRICE && line.product_name.ends_with("-rice")));
                lines.iter().map(|line| line.quantity).sum()
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(quantities, [1, 2]);
}

// ---- names, the field and the currency (w19) -----------------------------------------------------

/// A customer or provider of an inventory with a name of its own.
fn counterpart(world: &World, inventory: usize, table: &str, name: &str) -> String {
    let (replica, user) = (&world.dbs[0], &world.admins[0]);
    let id = uuid::Uuid::new_v4().to_string();
    let columns = if table == "Customer" {
        "firstname, lastname"
    } else {
        "name"
    };
    let last = if table == "Customer" { ", 'Test'" } else { "" };
    replica.write_at(now_ms(), user, |transaction, _| {
        transaction
            .execute(
                &format!(
                    "INSERT INTO {table} (id, {columns}, inventoryId, createdAt, updatedAt)
                     VALUES (?1, ?2{last}, ?3, ?4, ?4)"
                ),
                params![id, name, world.inventories[inventory], AT],
            )
            .unwrap();
    });
    id
}

/// The two databases give one record two different values of `field`. Returns the conflict's ID.
fn two_values(world: &World, table: &str, id: &str, field: &str, values: [&str; 2]) -> String {
    for (database, value) in values.into_iter().enumerate() {
        world.dbs[database].edit_at(now_ms(), &world.admins[database], table, id, field, value);
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE scopeId = ?1 AND field = ?2 AND state = 'open'",
            params![id, field],
            |row| row.get(0),
        )
        .unwrap()
}

/// A sale (in the second inventory) or purchase (in the first) whose two databases chose different counterparts,
/// decided for the first of them. Returns the conflict and the two counterparts.
fn two_counterparts(world: &World, table: &str, names: [&str; 2]) -> (String, [String; 2]) {
    // The harness buys in the first inventory only.
    let (other, column, inventory) = match table {
        "Sale" => ("Customer", "customerId", 1),
        _ => ("Provider", "providerId", 0),
    };
    let shop = world.product(inventory);
    let chosen = names.map(|name| counterpart(world, inventory, other, name));
    let place = &world.inventories[inventory];
    let record = if table == "Sale" {
        world.dbs[0].sell_in(place, &shop, &shop.customer, 1)
    } else {
        world.dbs[0].buy(&shop, 1)
    };
    world.merge();
    let conflict = two_values(world, table, &record, column, [&chosen[0], &chosen[1]]);
    let replica = &world.dbs[0];
    let choice = json!({"kind": "value", "value": chosen[0]});
    let mut resolving = Resolving::of(replica, &conflict, choice);
    resolving.ops = vec![set(
        table,
        &record,
        column,
        json!(chosen[0]),
        resolving.side_writes(None),
    )];
    // What changed holds IDs, and `shown` names neither of the two.
    let raw = |id: &str| json!({"kind": "text", "value": id});
    show(
        &mut resolving,
        &[],
        json!([{"recordType": table, "recordId": record, "field": column,
                "before": raw(&chosen[1]), "after": raw(&chosen[0])}]),
    );
    resolve(world, 0, &resolving);
    (conflict, chosen)
}

fn side_values(found: &HistoryDetails) -> Vec<Option<SideValue>> {
    found.sides.iter().map(|side| side.value.clone()).collect()
}

fn side_fields(found: &HistoryDetails) -> Vec<Option<&str>> {
    found
        .sides
        .iter()
        .map(|side| side.field.as_deref())
        .collect()
}

#[test]
fn an_entry_names_the_customer_or_provider_that_each_side_chose() {
    for (table, column) in [("Sale", "customerId"), ("Purchase", "providerId")] {
        let world = World::new(2);
        let (conflict, _) = two_counterparts(&world, table, ["Mona", "Omar"]);
        let replica = &world.dbs[0];
        let actor = admin(&world);

        let found = entry(replica, &actor, &conflict);
        assert_eq!(found.field.as_deref(), Some(column));
        assert_eq!(side_fields(&found), [Some(column), Some(column)]);
        let names = side_values(&found);
        let of = |name: &str| {
            let full = if table == "Sale" {
                format!("{name} Test")
            } else {
                name.to_owned()
            };
            Some(text(&full))
        };
        assert_eq!(names, [of("Mona"), of("Omar")], "{table}");
        assert_eq!(Some(found.values[0].value.clone()), of("Mona"));
        assert_eq!(found.changes.len(), 1, "{table}");
        assert_eq!(found.changes[0].before, of("Omar"), "{table}");
        assert_eq!(found.changes[0].after, of("Mona"), "{table}");
    }
}

#[test]
fn names_outlast_the_records_and_the_inventory() {
    let world = World::new(2);
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[0],
        "Inventory",
        &world.inventories[1],
        "currency",
        "USD",
    );
    let (conflict, chosen) = two_counterparts(&world, "Sale", ["Mona", "Omar"]);
    let replica = &world.dbs[0];
    let actor = admin(&world);
    let before = entry(replica, &actor, &conflict);
    assert_eq!(before.currency, Some(CurrencyCode::Usd));
    let name = before.item.inventory_name.clone();
    assert!(name.is_some());

    // Nothing but the log holds the name of the customer that lost.
    customers::delete(replica, &chosen[1], &world.admins[0]).unwrap();
    assert_eq!(entry(replica, &actor, &conflict), before);
    inventories::delete(replica, &world.inventories[1], &world.admins[0]).unwrap();
    assert_eq!(entry(replica, &actor, &conflict), before);
    rebuild_all(replica).unwrap();
    assert_eq!(entry(replica, &actor, &conflict), before);
}

#[test]
fn sides_of_two_customers_with_one_name_still_differ() {
    let world = World::new(2);
    let (conflict, _) = two_counterparts(&world, "Sale", ["Sam", "Sam"]);
    let found = entry(&world.dbs[0], &admin(&world), &conflict);
    assert_eq!(
        side_values(&found),
        [Some(text("Sam Test")), Some(text("Sam Test"))]
    );
    for side in &found.sides {
        assert_eq!(side.differs, ["value"]);
    }
}

#[test]
fn an_entry_says_its_field_and_the_currency_of_its_inventory() {
    let world = World::new(2);
    let shop = world.product(1);
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[0],
        "Inventory",
        &world.inventories[1],
        "currency",
        "SAR",
    );
    world.merge();
    let conflict = two_values(
        &world,
        "Product",
        &shop.product,
        "unitPrice",
        ["12.5", "13"],
    );
    let replica = &world.dbs[0];
    let mut resolving = Resolving::of(replica, &conflict, json!({"kind": "value", "value": 12.5}));
    resolving.ops = vec![set(
        "Product",
        &shop.product,
        "unitPrice",
        json!(12.5),
        resolving.side_writes(None),
    )];
    resolve(&world, 0, &resolving);

    let found = entry(replica, &admin(&world), &conflict);
    assert_eq!(found.field.as_deref(), Some("unitPrice"));
    assert_eq!(found.currency, Some(CurrencyCode::Sar));
    assert_eq!(side_fields(&found), [Some("unitPrice"), Some("unitPrice")]);
}

#[test]
fn a_side_says_which_field_its_value_is() {
    let world = World::new(2);
    let built = world.edit_delete(0);
    let replica = &world.dbs[0];
    resolve(&world, 0, &keep(replica, &built));
    let found = entry(replica, &admin(&world), &built.id);
    assert_eq!(found.field, None);
    assert_eq!(side_fields(&found), [None, Some("address")]);
}

#[test]
fn a_note_keeps_its_field() {
    let world = World::new(2);
    let replica = &world.dbs[0];
    note(
        replica,
        "n",
        "field",
        "branch",
        "changed_here",
        "2026-06-10T10:00:00.000+00:00",
    );
    let found = entry(replica, &admin(&world), "n");
    assert_eq!(found.field.as_deref(), Some("address"));
    assert_eq!(found.currency, None);
}

// ---- which side applies now (T134) --------------------------------------------------------------

/// Whether each side of the open conflict is marked as applying, on database 0.
fn applying(world: &World, conflict: &str) -> Vec<bool> {
    view::details(&world.dbs[0], &admin(world), conflict)
        .unwrap()
        .sides
        .iter()
        .map(|side| side.applied)
        .collect()
}

fn one_applies(world: &World, conflict: &str) -> bool {
    applying(world, conflict).iter().filter(|one| **one).count() == 1
}

#[test]
fn no_side_applies_after_a_later_edit_of_the_field() {
    let world = World::new(2);
    let built = world.field(0);
    world.merge();
    assert!(one_applies(&world, &built.id));

    // Another field of the record leaves the side as it is.
    tick();
    let admin_id = &world.admins[0];
    world.dbs[0].edit_at(
        now_ms(),
        admin_id,
        "Customer",
        &built.scope_id,
        "firstname",
        "Renamed",
    );
    assert!(one_applies(&world, &built.id));

    tick();
    world.dbs[1].edit_at(
        now_ms(),
        &world.admins[1],
        "Customer",
        &built.scope_id,
        "address",
        "Third St",
    );
    world.merge();
    assert_eq!(applying(&world, &built.id), [false, false]);
}

#[test]
fn no_side_applies_after_a_later_edit_of_the_items() {
    let world = World::new(2);
    let built = world.items(0);
    world.merge();
    assert!(one_applies(&world, &built.id));

    tick();
    let replica = &world.dbs[0];
    let column = |sql: &str| {
        replica
            .query_row(sql, [&built.scope_id], |row| row.get::<_, String>(0))
            .unwrap()
    };
    let shop = Shop {
        user: world.admins[0].clone(),
        customer: column("SELECT customerId FROM Sale WHERE id = ?1"),
        provider: String::new(),
        product: column(
            "SELECT b.productId FROM SaleItem i JOIN ProductBatch b ON b.id = i.batchId
             WHERE i.saleId = ?1",
        ),
        batch: column("SELECT batchId FROM SaleItem WHERE saleId = ?1"),
    };
    let input = common::sync::sale_of(&shop, &shop.customer, 7);
    sales::update_with_items(
        replica,
        built.inventory_id.as_deref().unwrap(),
        &built.scope_id,
        &input,
    )
    .unwrap();
    assert_eq!(applying(&world, &built.id), [false, false]);
}

/// A sale takes stock from the batch, but is no edit of its count.
#[test]
fn a_sale_after_two_counts_leaves_the_applying_count_marked() {
    let world = World::new(2);
    let built = world.count_correction(0);
    world.merge();
    assert!(one_applies(&world, &built.id));
    tick();
    let replica = &world.dbs[0];
    let product = replica
        .query_row(
            "SELECT productId FROM ProductBatch WHERE id = ?1",
            [&built.scope_id],
            |row| row.get::<_, String>(0),
        )
        .unwrap();
    let mut shop = Shop::open(replica, "seller");
    shop.product = product;
    replica.sell(&shop, 1);
    assert!(one_applies(&world, &built.id));

    // A later count is an edit.
    tick();
    let input = ProductBatchInput {
        id: Some(built.scope_id.clone()),
        product_id: Some(shop.product.clone()),
        name: None,
        description: None,
        unit_price: Some(PRICE),
        is_expirable: Some(false),
        quantity: 33,
        production_date: None,
        expiration_date: None,
        user_id: world.admins[0].clone(),
        note: None,
    };
    products::update(replica, &built.scope_id, &input).unwrap();
    assert_eq!(applying(&world, &built.id), [false, false]);
}

/// The screen words a shortage by which sides were deleted and which applied, so there the mark stays
/// (`shortageCause` in `src/services/conflicts.ts`).
#[test]
fn a_shortage_keeps_its_marks_after_a_later_edit_of_its_sales() {
    let world = World::new(2);
    let built = world.shortage(0);
    world.merge();
    let before = applying(&world, &built.id);
    assert!(before.contains(&true));

    tick();
    let replica = &world.dbs[0];
    let sales: Vec<String> = replica
        .prepare("SELECT id FROM Sale")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    for sale in sales {
        replica.edit_at(now_ms(), &world.admins[0], "Sale", &sale, "discount", 1.0);
    }
    assert_eq!(applying(&world, &built.id), before);
}

#[test]
fn only_an_edit_of_the_phone_unmarks_the_holder_of_a_duplicate_phone() {
    let world = World::new(2);
    let built = world.duplicate_phone(0);
    world.merge();
    assert!(one_applies(&world, &built.id));
    let holder: String = world.dbs[0]
        .query_row(
            "SELECT recordId FROM ConflictPart WHERE conflictId = ?1 AND role = 'applied'",
            [&built.id],
            |row| row.get(0),
        )
        .unwrap();
    let edit = |column: &str, value: &str| {
        tick();
        let admin_id = &world.admins[0];
        world.dbs[0].edit_at(now_ms(), admin_id, "Customer", &holder, column, value);
    };

    edit("address", "Third St");
    assert!(one_applies(&world, &built.id));

    edit("phone", "0100777");
    assert_eq!(applying(&world, &built.id), [false, false]);
}

#[test]
fn no_side_applies_after_a_later_correction_of_the_paid_amount() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    world.merge();
    assert!(one_applies(&world, &built.id));

    tick();
    let replica = &world.dbs[0];
    let column = |sql: &str| {
        replica
            .query_row(sql, [&built.scope_id], |row| row.get::<_, String>(0))
            .unwrap()
    };
    let shop = Shop {
        user: world.admins[0].clone(),
        customer: column("SELECT customerId FROM Sale WHERE id = ?1"),
        provider: String::new(),
        product: column(
            "SELECT b.productId FROM SaleItem i JOIN ProductBatch b ON b.id = i.batchId
             WHERE i.saleId = ?1",
        ),
        batch: column("SELECT batchId FROM SaleItem WHERE saleId = ?1"),
    };
    let update = |quantity: i32, paid_amount: f64| {
        let mut input = common::sync::sale_of(&shop, &shop.customer, quantity);
        input.paid_amount = paid_amount;
        sales::update_with_items(
            replica,
            built.inventory_id.as_deref().unwrap(),
            &built.scope_id,
            &input,
        )
        .unwrap();
    };
    // New lines are no correction of the paid amount.
    let paid: f64 = replica.value("Sale", &built.scope_id, "paidAmount");
    update(5, paid);
    assert!(one_applies(&world, &built.id));
    // Changed together with the lines, the correction is logged inside the items.
    tick();
    update(4, 2.0);
    assert_eq!(applying(&world, &built.id), [false, false]);
}

/// A decision that was not allowed is stored, but changes nothing.
#[test]
fn a_refused_decision_leaves_the_applying_side_marked() {
    let world = World::new(2);
    let shop = world.product(0);
    for (database, price) in [(0, 3.0), (1, 4.0)] {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[database],
            "Product",
            &shop.product,
            "unitPrice",
            price,
        );
        tick();
    }
    world.merge();
    let conflict: String = world.dbs[0]
        .query_row("SELECT id FROM Conflict WHERE type = 'field'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert!(one_applies(&world, &conflict));

    tick();
    let replica = &world.dbs[1];
    let mut resolving = Resolving::of(replica, &conflict, json!({"kind": "value", "value": 9.0}));
    let replaces = resolving.side_writes(None);
    resolving.ops = vec![json!({"op": "set", "type": "Product", "id": shop.product,
        "fields": {"unitPrice": {"value": 9.0, "replaces": replaces}}})];
    resolving.store(replica, &world.assistants[1]);
    world.merge();
    assert!(one_applies(&world, &conflict));
}

/// Keeping the side that applied before a later edit: the entry shows the sides as they were decided
/// between, and what the decision changed goes from the later edit's value to the kept one (FR-021).
#[test]
fn a_kept_side_edited_later_is_shown_with_its_own_value() {
    let world = World::new(2);
    let built = world.items(0);
    world.merge();
    let replica = &world.dbs[0];
    let column = |sql: &str| {
        replica
            .query_row(sql, [&built.scope_id], |row| row.get::<_, String>(0))
            .unwrap()
    };
    let shop = Shop {
        user: world.admins[0].clone(),
        customer: column("SELECT customerId FROM Sale WHERE id = ?1"),
        provider: String::new(),
        product: column(
            "SELECT b.productId FROM SaleItem i JOIN ProductBatch b ON b.id = i.batchId
             WHERE i.saleId = ?1",
        ),
        batch: column("SELECT batchId FROM SaleItem WHERE saleId = ?1"),
    };
    tick();
    let input = common::sync::sale_of(&shop, &shop.customer, 7);
    sales::update_with_items(
        replica,
        built.inventory_id.as_deref().unwrap(),
        &built.scope_id,
        &input,
    )
    .unwrap();
    tick();

    let actor = admin(&world);
    let shown = view::details(replica, &actor, &built.id).unwrap();
    let choice = Choice::KeepSide {
        side: shown.sides[0].key.clone(),
        also: None,
    };
    let preview = view::preview(replica, &actor, &built.id, &shown.token, &choice).unwrap();
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);
    view::save(replica, &actor, &built.id, &preview.token, &choice).unwrap();
    converge(&[&world.dbs[0], &world.dbs[1]]);

    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        let actor = acting_user(replica, &world.admins[0]).unwrap();
        let items = history(replica, &actor);
        let found = entry(replica, &actor, &items[0].id);
        assert_eq!(found.item.choice.as_deref(), Some("keep_side"));
        assert_eq!(brief(&found), ["lines of 1", "lines of 2"]);
        let lines = found
            .changes
            .iter()
            .find(|change| matches!(change.after, Some(SideValue::Lines { .. })))
            .expect("the change of the lines");
        let units = |value: &Option<SideValue>| match value {
            Some(SideValue::Lines { lines, .. }) => lines.iter().map(|line| line.quantity).sum(),
            _ => 0,
        };
        assert_eq!((units(&lines.before), units(&lines.after)), (7, 1));
    }
}
