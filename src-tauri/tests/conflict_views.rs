#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T013 and T023: what a user sees of the conflicts, the summary, the marks and the list.

mod common;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use common::sync::{now_ms, set_of, tick, Replica, World};
use inventory_management::conflicts::view::{list, marks, summary};
use inventory_management::conflicts::{
    ConflictFilter, ConflictListItem, ConflictState, ConflictSummary, DeviceKind,
};
use inventory_management::sync::actor::{acting_user, Actor};
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::Connection;

fn actor(replica: &Replica, user: &str) -> Actor {
    acting_user(replica, user).unwrap()
}

fn admin(world: &World) -> Actor {
    actor(&world.dbs[0], &world.admins[0])
}

fn assistant(world: &World) -> Actor {
    actor(&world.dbs[0], &world.assistants[0])
}

fn summary_of(replica: &Replica, actor: &Actor) -> ConflictSummary {
    summary(replica, actor).unwrap()
}

fn listed(world: &World, actor: &Actor, filter: &ConflictFilter) -> Vec<ConflictListItem> {
    list(&world.dbs[0], actor, filter).unwrap()
}

fn ids(items: &[ConflictListItem]) -> Vec<&str> {
    items.iter().map(|item| item.id.as_str()).collect()
}

fn set(ids: &[String]) -> BTreeSet<&str> {
    ids.iter().map(String::as_str).collect()
}

/// The conflicts marked on one record.
fn marked(replica: &Replica, actor: &Actor, record_type: &str, id: &str) -> Vec<String> {
    marks(replica, actor)
        .unwrap()
        .into_iter()
        .filter(|mark| mark.record_type == record_type && mark.record_id == id)
        .flat_map(|mark| mark.conflict_ids)
        .collect()
}

/// Database 1 adds a customer in a newer format, which database 0 receives.
fn receive_newer_change(world: &World) {
    let [here, there] = [&world.dbs[0], &world.dbs[1]];
    there.customer_in(&world.inventories[0], now_ms(), &world.admins[1], None);
    let line = there.own_lines().pop().unwrap();
    let mut envelope = common::sync::envelope(&line);
    // Above every version this app reads.
    envelope["v"] = 99.into();
    envelope["body"] = serde_json::json!({ "something": "new" });
    let set = set_of(
        here.dataset_id().as_deref(),
        &[envelope.to_string().into_bytes()],
    );
    assert_eq!(here.receive(&set).needs_update, 1);
    tick();
}

// ---- the summary --------------------------------------------------------------------------------

#[test]
fn counts_every_inventory_and_hides_user_conflicts_from_assistants() {
    let world = World::new(2);
    let text = world.field(0);
    let branch_text = world.field(1);
    let stock = world.shortage(1);
    let user = world.duplicate_username();
    let here = &world.dbs[0];

    let seen = summary_of(here, &admin(&world));
    assert_eq!(seen.unresolved, 4);
    let all = [&text.id, &branch_text.id, &stock.id, &user.id].map(Clone::clone);
    assert_eq!(set(&seen.resolvable_ids), set(&all));
    assert!(seen.ever_had);

    let seen = summary_of(here, &assistant(&world));
    assert_eq!(seen.unresolved, 3);
    let texts = [&text.id, &branch_text.id].map(Clone::clone);
    assert_eq!(set(&seen.resolvable_ids), set(&texts));
    assert!(seen.ever_had);
}

#[test]
fn a_database_that_never_had_a_conflict_shows_nothing() {
    let world = World::new(2);
    for actor in [admin(&world), assistant(&world)] {
        let seen = summary_of(&world.dbs[0], &actor);
        assert_eq!(
            seen,
            ConflictSummary {
                unresolved: 0,
                resolvable_ids: Vec::new(),
                update_needed: 0,
                ever_had: false,
            }
        );
        assert!(marks(&world.dbs[0], &actor).unwrap().is_empty());
    }
}

#[test]
fn the_page_stays_after_the_last_conflict_is_resolved() {
    let world = World::new(2);
    let text = world.field(0);
    world.resolve(0, &text.id, "Hill St");

    for actor in [admin(&world), assistant(&world)] {
        let seen = summary_of(&world.dbs[0], &actor);
        assert_eq!(seen.unresolved, 0);
        assert!(seen.resolvable_ids.is_empty());
        assert!(seen.ever_had);
        assert!(marks(&world.dbs[0], &actor).unwrap().is_empty());
    }
}

/// A conflict that closed by itself leaves only a note.
#[test]
fn the_page_stays_after_a_conflict_closed_by_itself() {
    let world = World::new(2);
    let here = &world.dbs[0];
    here.execute(
        "INSERT INTO ConflictNote (conflictId, note, createdAt) VALUES ('gone', 'closed', 'now')",
        [],
    )
    .unwrap();

    assert!(summary_of(here, &admin(&world)).ever_had);
}

#[test]
fn changes_in_a_newer_format_are_counted_for_every_role() {
    let world = World::new(2);
    receive_newer_change(&world);

    for actor in [admin(&world), assistant(&world)] {
        let seen = summary_of(&world.dbs[0], &actor);
        assert_eq!((seen.update_needed, seen.unresolved), (1, 0));
        assert!(seen.resolvable_ids.is_empty());
        assert!(seen.ever_had);
        // The page shows its own entry for them: they are not conflicts.
        assert!(listed(&world, &actor, &ConflictFilter::default()).is_empty());
    }
}

// ---- the marks ----------------------------------------------------------------------------------

#[test]
fn every_record_of_a_visible_conflict_is_marked() {
    let world = World::new(2);
    let text = world.field(0);
    let stock = world.shortage(1);
    let phone = world.duplicate_phone(1);
    let user = world.duplicate_username();
    let here = &world.dbs[0];
    let column = |sql: &str, id: &str| -> Vec<String> {
        here.prepare(sql)
            .unwrap()
            .query_map([id], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let sales = column(
        "SELECT saleId FROM SaleItem
         WHERE productId = (SELECT productId FROM ProductBatch WHERE id = ?1)",
        &stock.scope_id,
    );
    assert_eq!(sales.len(), 2);
    let customers = column(
        "SELECT recordId FROM ConflictPart WHERE conflictId = ?1 AND recordType = 'Customer'",
        &phone.id,
    );
    let users = column(
        "SELECT recordId FROM ConflictPart WHERE conflictId = ?1 AND recordType = 'User'",
        &user.id,
    );

    let admin = admin(&world);
    assert_eq!(
        marked(here, &admin, "Customer", &text.scope_id),
        std::slice::from_ref(&text.id)
    );
    assert_eq!(
        marked(here, &admin, "ProductBatch", &stock.scope_id),
        std::slice::from_ref(&stock.id)
    );
    for sale in &sales {
        assert_eq!(
            marked(here, &admin, "Sale", sale),
            std::slice::from_ref(&stock.id)
        );
    }
    for customer in &customers {
        assert_eq!(
            marked(here, &admin, "Customer", customer),
            std::slice::from_ref(&phone.id)
        );
    }
    for one in &users {
        assert_eq!(
            marked(here, &admin, "User", one),
            std::slice::from_ref(&user.id)
        );
    }
    // The inventory or table a duplicate is scoped by is not a record in it.
    let all = marks(here, &admin).unwrap();
    assert!(all.iter().all(|mark| mark.record_id != "User"));
    assert!(all
        .iter()
        .all(|mark| !world.inventories.contains(&mark.record_id)));
    let records: BTreeSet<(&str, &str)> = all
        .iter()
        .map(|mark| (mark.record_type.as_str(), mark.record_id.as_str()))
        .collect();
    assert_eq!(records.len(), all.len(), "one mark for each record");

    let seen = marks(here, &assistant(&world)).unwrap();
    assert!(seen.iter().all(|mark| mark.record_type != "User"));
    assert_eq!(
        marked(here, &assistant(&world), "ProductBatch", &stock.scope_id),
        std::slice::from_ref(&stock.id)
    );
}

#[test]
fn the_record_a_conflict_is_about_is_marked_for_every_type() {
    let world = World::new(2);
    let mut built = vec![
        world.field(0),
        world.edit_delete(0),
        world.items(0),
        world.count_correction(0),
        world.paid_correction(0),
        world.payment_range(0),
        world.combined_rule(0),
        world.shortage(0),
        world.add_delete(0),
    ];
    let disputed = world.field(1);
    built.push(world.resolution(&disputed));
    let admin = admin(&world);

    for one in built {
        assert!(
            marked(&world.dbs[0], &admin, one.record_type, &one.scope_id).contains(&one.id),
            "{}",
            one.kind
        );
    }
}

// ---- the list -----------------------------------------------------------------------------------

#[test]
fn lists_stock_and_money_first_and_then_the_oldest() {
    let world = World::new(2);
    let old_text = world.field(0);
    let new_stock = world.shortage(1);
    let new_text = world.duplicate_username();
    let items = world.items(0);

    let found = listed(&world, &admin(&world), &ConflictFilter::default());
    assert_eq!(
        ids(&found),
        [&new_stock.id, &items.id, &old_text.id, &new_text.id]
    );

    let shortage = &found[0];
    assert_eq!(shortage.conflict_type, "shortage");
    assert_eq!(shortage.field, None);
    assert_eq!(shortage.state, ConflictState::Open);
    assert_eq!(shortage.units, Some(20));
    assert_eq!(shortage.inventory_id.as_ref(), Some(&world.inventories[1]));
    assert_eq!(shortage.inventory_name.as_deref(), Some("Branch"));
    assert!(shortage.title.ends_with("-rice"), "{}", shortage.title);
    assert!(shortage.can_resolve);

    let text = &found[2];
    assert_eq!(text.field.as_deref(), Some("address"));
    // Both edits, the earlier first, and since the first one that is held.
    let [first, second] = &text.makers[..] else {
        panic!("two makers, not {:?}", text.makers);
    };
    assert_eq!(first.device.kind, DeviceKind::This);
    assert_eq!(first.user_name.as_deref(), Some("owner"));
    assert_eq!(second.device.kind, DeviceKind::Other);
    assert_eq!(second.device.number, None);
    assert_eq!(second.user_name.as_deref(), Some("admin-1"));
    assert!(first.at < second.at);
    let held_here: Vec<bool> = world.dbs[0]
        .prepare(
            "SELECT device IS (SELECT device FROM DeviceSelf) FROM ConflictPart
             WHERE conflictId = ?1 AND role = 'held'",
        )
        .unwrap()
        .query_map([&old_text.id], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let [held_here] = held_here[..] else {
        panic!("one held edit, not {held_here:?}");
    };
    let held = if held_here { first } else { second };
    assert_eq!(text.since, held.at);
    assert!(text.since.ends_with('Z'), "{}", text.since);

    assert_eq!(found[3].inventory_id, None);
    assert_eq!(found[3].inventory_name, None);
}

#[test]
fn filters_by_type_and_inventory_and_by_role() {
    let world = World::new(2);
    let text = world.field(0);
    let branch_text = world.field(1);
    let stock = world.shortage(1);
    let user = world.duplicate_username();
    let admin = admin(&world);
    let of_type = |kind: &str| ConflictFilter {
        conflict_type: Some(kind.to_owned()),
        inventory_id: None,
    };
    let in_branch = ConflictFilter {
        conflict_type: None,
        inventory_id: Some(world.inventories[1].clone()),
    };

    assert_eq!(
        ids(&listed(&world, &admin, &of_type("field"))),
        [&text.id, &branch_text.id]
    );
    assert_eq!(
        ids(&listed(&world, &admin, &in_branch)),
        [&stock.id, &branch_text.id]
    );
    let both = ConflictFilter {
        conflict_type: Some("field".to_owned()),
        ..in_branch
    };
    assert_eq!(ids(&listed(&world, &admin, &both)), [&branch_text.id]);
    assert!(listed(&world, &admin, &of_type("items")).is_empty());

    let assistant = assistant(&world);
    let found = listed(&world, &assistant, &ConflictFilter::default());
    let seen: Vec<(&str, bool)> = found
        .iter()
        .map(|item| (item.id.as_str(), item.can_resolve))
        .collect();
    assert_eq!(
        seen,
        [
            (stock.id.as_str(), false),
            (text.id.as_str(), true),
            (branch_text.id.as_str(), true)
        ]
    );
    assert!(listed(&world, &assistant, &of_type("duplicate_username")).is_empty());
    assert_eq!(
        ids(&listed(&world, &admin, &of_type("duplicate_username"))),
        [&user.id]
    );
}

#[test]
fn a_conflict_of_a_deleted_inventory_is_still_listed() {
    let world = World::new(2);
    let text = world.field(1);
    world.dbs[0]
        .execute("UPDATE Conflict SET inventoryId = 'gone'", [])
        .unwrap();

    let found = listed(&world, &admin(&world), &ConflictFilter::default());
    assert_eq!(ids(&found), [&text.id]);
    assert_eq!(found[0].inventory_id.as_deref(), Some("gone"));
    assert_eq!(found[0].inventory_name, None);
}

/// Copies the one conflict of `replica` until there are `count`.
fn multiply(replica: &Replica, count: usize) {
    replica.execute_batch("BEGIN").unwrap();
    for copy in 1..count {
        replica
            .execute(
                "INSERT INTO Conflict (id, type, scopeId, field, state, units, recordType,
                     inventoryId, fork, sinceMs)
                 SELECT id || ?1, type, scopeId, field, state, units, recordType, inventoryId, fork,
                        sinceMs FROM Conflict WHERE length(id) = (SELECT min(length(id)) FROM Conflict)",
                [format!("-{copy}")],
            )
            .unwrap();
        replica
            .execute(
                "INSERT INTO ConflictPart (conflictId, device, seq, role, recordType, recordId)
                 SELECT conflictId || ?1, device, seq, role, recordType, recordId FROM ConflictPart
                 WHERE length(conflictId) = (SELECT min(length(id)) FROM Conflict)",
                [format!("-{copy}")],
            )
            .unwrap();
    }
    replica.execute_batch("COMMIT").unwrap();
}

/// Runs `list` on a connection that records its statements, and on which `Change.payload` does not
/// exist: a temporary view takes the table's place without that column.
fn traced_list(replica: &Replica, user: &str) -> (usize, Vec<String>) {
    let mut connection = Connection::open(replica.path()).unwrap();
    connection
        .execute_batch(
            "CREATE TEMP VIEW \"Change\" AS
             SELECT id, device, seq, clockMs, counter, userId, userName, recordedAt, status
             FROM main.\"Change\"",
        )
        .unwrap();
    let actor = acting_user(&connection, user).unwrap();
    let statements = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&statements);
    connection
        .trace_v2(
            TraceEventCodes::SQLITE_TRACE_STMT,
            Some(move |event: TraceEvent<'_>| {
                if let TraceEvent::Stmt(_, sql) = event {
                    record.lock().unwrap().push(sql.to_owned());
                }
            }),
        )
        .unwrap();
    let found = list(&connection, &actor, &ConflictFilter::default())
        .unwrap()
        .len();
    let statements = statements.lock().unwrap().clone();
    (found, statements)
}

#[test]
fn lists_500_conflicts_with_one_query_and_without_reading_a_payload() {
    let world = World::new(2);
    world.field(0);
    let here = &world.dbs[0];
    let (found, few) = traced_list(here, &world.admins[0]);
    assert_eq!(found, 1);

    multiply(here, 500);
    let (found, many) = traced_list(here, &world.admins[0]);
    assert_eq!(found, 500);

    assert_eq!(many.len(), few.len(), "{many:?}");
    let reading = many
        .iter()
        .filter(|sql| sql.contains("FROM Conflict"))
        .count();
    assert_eq!(reading, 1, "{many:?}");
}
