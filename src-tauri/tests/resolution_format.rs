#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T027: the version 2 change format (contracts/resolution-format.md), what a resolution must
//! be for a device to accept it. Each rejection test first has its unchanged base accepted, then
//! changes one thing.

mod common;

use inventory_management::sync::actor::acting_user;
use inventory_management::sync::format::{v2, Change};
use inventory_management::sync::transaction::LoggedTransaction;
use rusqlite::params;
use serde_json::{json, Value};

use common::sync::{
    check_line, db_time, envelope, now_ms, store_line, Built, Replica, Resolving, Shop, World,
    PRICE,
};

const AT: &str = "2026-06-10T20:30:00.000Z";

fn world() -> World {
    World::new(2)
}

fn accepts(world: &World, resolving: &Resolving) {
    if let Err(error) = resolving.check(&world.dbs[0], &world.admins[0]) {
        panic!("refused: {:?}", error.internal_detail());
    }
}

fn refuses_line(replica: &Replica, line: &[u8], reason: &str) {
    let error = check_line(replica, line).expect_err("accepted");
    let detail = error.internal_detail().unwrap_or_default();
    assert!(
        detail.contains(reason),
        "expected `{reason}`, got `{detail}`"
    );
}

fn refuses(world: &World, resolving: &Resolving, reason: &str) {
    let replica = &world.dbs[0];
    refuses_line(replica, &resolving.line(replica, &world.admins[0]), reason);
}

/// `base` with one change, refused for `reason`.
fn broken(world: &World, base: &Resolving, reason: &str, change: impl FnOnce(&mut Resolving)) {
    let mut resolving = base.clone();
    change(&mut resolving);
    refuses(world, &resolving, reason);
}

/// The same for the envelope, for what [`Resolving`] computes.
fn broken_envelope(world: &World, base: &Resolving, reason: &str, change: impl FnOnce(&mut Value)) {
    let replica = &world.dbs[0];
    let mut made = base.envelope(replica, &world.admins[0]);
    change(&mut made);
    refuses_line(replica, made.to_string().as_bytes(), reason);
}

fn set(record_type: &str, id: &str, column: &str, value: Value, replaces: Vec<Value>) -> Value {
    json!({"op": "set", "type": record_type, "id": id,
           "fields": {column: {"value": value, "replaces": replaces}}})
}

fn movement(batch: &str, change: i64, kind: &str) -> Value {
    json!({"id": "", "batchId": batch, "change": change, "kind": kind,
           "createdAt": AT, "beforeUpgrade": false})
}

fn movement_op(batch: &str, change: i64, purpose: &str) -> Value {
    let mut op = movement(batch, change, "stock_correction");
    op["op"] = "movement".into();
    op["purpose"] = purpose.into();
    op
}

fn payment_op(sale: &str, cents: i64) -> Value {
    json!({"op": "payment", "id": "", "saleId": sale, "cents": cents, "kind": "correction",
           "createdAt": AT})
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

fn side_record(resolving: &Resolving, role: &str) -> String {
    let parts = resolving.sides["parts"].as_array().unwrap();
    let part = parts.iter().find(|part| part[2] == role).unwrap();
    part[4].as_str().unwrap().to_owned()
}

fn side_write(resolving: &Resolving, role: &str) -> Value {
    let parts = resolving.sides["parts"].as_array().unwrap();
    let part = parts.iter().find(|part| part[2] == role).unwrap();
    json!([part[0], part[1]])
}

// ---- one valid resolution per kind --------------------------------------------------------------

/// The customer's address: keep the second one.
fn address(world: &World) -> (Built, Resolving) {
    let built = world.field(0);
    let choice = json!({"kind": "value", "value": "Port Rd"});
    let mut resolving = Resolving::of(&world.dbs[0], &built.id, choice);
    resolving.ops = vec![set(
        "Customer",
        &built.scope_id,
        "address",
        json!("Port Rd"),
        resolving.side_writes(None),
    )];
    (built, resolving)
}

/// The items of a sale: one line of `quantity` units in place of what applies.
fn edited_items(world: &World, built: &Built, quantity: i64) -> Resolving {
    let replica = &world.dbs[0];
    let line = |column: &str| {
        text(
            replica,
            &format!("SELECT {column} FROM SaleItem WHERE saleId = ?1"),
            &built.scope_id,
        )
    };
    let (product, batch) = (line("productId"), line("batchId"));
    let now = number(
        replica,
        "SELECT quantity FROM SaleItem WHERE saleId = ?1",
        &built.scope_id,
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
    let mut moved = movement(&batch, now - quantity, "sale_edited");
    moved["saleId"] = built.scope_id.clone().into();
    resolving.ops = vec![json!({
        "op": "items", "type": "Sale", "id": built.scope_id, "lines": [new],
        "movements": [moved], "replaces": resolving.side_writes(None),
    })];
    resolving
}

#[test]
fn every_choice_of_a_field_delete_items_count_and_paid_conflict_is_accepted() {
    let world = world();
    let (_, resolving) = address(&world);
    accepts(&world, &resolving);

    let built = world.edit_delete(0);
    let replica = &world.dbs[0];
    accepts(
        &world,
        &Resolving::of(replica, &built.id, json!({"kind": "keep"})),
    );
    let mut delete = Resolving::of(replica, &built.id, json!({"kind": "delete"}));
    delete.ops = vec![
        json!({"op": "delete", "type": "Customer", "id": built.scope_id,
                             "movements": []}),
    ];
    accepts(&world, &delete);

    let built = world.items(0);
    let replica = &world.dbs[0];
    let mut pick = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let write = side_write(&pick, "held");
    pick.choice = json!({"kind": "keep_side", "write": write});
    pick.ops = vec![json!({"op": "pick", "type": "Sale", "id": built.scope_id,
                           "field": "items", "write": write})];
    accepts(&world, &pick);
    accepts(&world, &edited_items(&world, &built, 3));
    broken(
        &world,
        &edited_items(&world, &built, 3),
        "movements",
        |it| {
            it.ops[0]["movements"][0]["change"] = json!(-50);
        },
    );

    let built = world.count_correction(0);
    let replica = &world.dbs[0];
    let now = number(
        replica,
        "SELECT quantity FROM ProductBatch WHERE id = ?1",
        &built.scope_id,
    );
    let mut count = Resolving::of(replica, &built.id, json!({"kind": "count", "count": 70}));
    let mut recount = movement_op(&built.scope_id, 70 - now, "recount");
    recount["replaces"] = json!(count.side_writes(None));
    count.ops = vec![recount];
    accepts(&world, &count);

    let built = world.paid_correction(0);
    let replica = &world.dbs[0];
    let mut amount = Resolving::of(replica, &built.id, json!({"kind": "amount", "cents": 400}));
    let mut payment = payment_op(&built.scope_id, 100);
    payment["replaces"] = json!(amount.side_writes(None));
    amount.ops = vec![payment];
    accepts(&world, &amount);

    let built = world.combined_rule(0);
    let keep = Resolving::of(&world.dbs[0], &built.id, json!({"kind": "keep"}));
    accepts(&world, &keep);
}

#[test]
fn every_choice_of_a_duplicate_is_accepted() {
    let world = world();
    for (built, column) in [
        (world.duplicate_phone(0), "phone"),
        (world.duplicate_username(), "username"),
    ] {
        let replica = &world.dbs[0];
        let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
        let keeper = side_record(&resolving, "applied");
        let other = side_record(&resolving, "held");
        let value = if column == "phone" {
            Value::Null
        } else {
            json!("someone-else")
        };
        let record_type = built.record_type;
        resolving.choice =
            json!({"kind": "assign", "keeper": keeper, "others": {other.clone(): value}});
        resolving.ops = vec![set(
            record_type,
            &other,
            column,
            value,
            resolving.side_writes(Some(&other)),
        )];
        accepts(&world, &resolving);
        broken(&world, &resolving, "choice", |it| it.ops.clear());
    }
}

#[test]
fn every_choice_of_the_last_admin_and_the_last_inventory_is_accepted() {
    let world = world();
    let built = world.last_admin();
    let replica = &world.dbs[0];
    accepts(
        &world,
        &Resolving::of(replica, &built.id, json!({"kind": "keep"})),
    );
    let assistant = &world.assistants[0];
    let mut promote = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let held = side_record(&promote, "held");
    promote.choice = json!({"kind": "promote", "admin": assistant, "user": held});
    promote.ops = vec![
        set(
            "User",
            assistant,
            "role",
            json!("admin"),
            vec![creation(replica, assistant)],
        ),
        set(
            "User",
            &held,
            "role",
            json!("assistant"),
            promote.side_writes(Some(&held)),
        ),
    ];
    accepts(&world, &promote);
    broken(&world, &promote, "choice", |it| it.ops.swap(0, 1));

    let world = World::new(2);
    let built = world.last_inventory();
    let replica = &world.dbs[0];
    let kept = side_record(
        &Resolving::of(replica, &built.id, json!({"kind": "keep"})),
        "held",
    );
    accepts(
        &world,
        &Resolving::of(replica, &built.id, json!({"kind": "keep"})),
    );
    let gone = world
        .inventories
        .iter()
        .find(|inventory| **inventory != kept)
        .unwrap();
    let deleted_by = replica
        .lines()
        .iter()
        .map(|line| envelope(line))
        .find(|change| {
            change["body"]["ops"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["op"] == "delete" && op["id"] == gone.as_str())
        })
        .map(|change| json!([change["device"], change["seq"]]))
        .unwrap();
    let delete_kept = json!({"op": "delete", "type": "Inventory", "id": kept, "movements": []});
    let mut delete = Resolving::of(replica, &built.id, json!({"kind": "delete"}));
    delete.ops = vec![delete_kept.clone()];
    accepts(&world, &delete);
    let mut swap = Resolving::of(
        replica,
        &built.id,
        json!({"kind": "swap", "inventory": gone}),
    );
    swap.ops = vec![
        json!({"op": "restore", "type": "Inventory", "id": gone, "deletes": [deleted_by]}),
        delete_kept,
    ];
    accepts(&world, &swap);
    broken(&world, &swap, "delete", |it| {
        it.ops[0]["deletes"] = json!([]);
    });
}

#[test]
fn every_choice_of_a_payment_and_an_addition_conflict_is_accepted() {
    let world = world();
    let built = world.payment_range(0);
    let replica = &world.dbs[0];
    let sale = &built.scope_id;
    let (paid, cents): (String, i64) = replica
        .query_row(
            "SELECT id, amountCents FROM Payment WHERE saleId = ?1 ORDER BY amountCents DESC LIMIT 1",
            [sale],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let mut remove = Resolving::of(
        replica,
        &built.id,
        json!({"kind": "remove", "payments": [paid]}),
    );
    let mut entry = payment_op(sale, -cents);
    entry["purpose"] = "removed".into();
    entry["removes"] = paid.clone().into();
    remove.ops = vec![entry];
    accepts(&world, &remove);
    broken(&world, &remove, "payment", |it| {
        it.ops[0]["cents"] = json!(-cents + 1);
    });
    broken(&world, &remove, "payment", |it| {
        it.ops[0]["removes"] = json!("no-such-payment");
    });
    broken(&world, &remove, "choice", |it| {
        it.choice["payments"] = json!(["another"]);
    });

    let mut returned = Resolving::of(replica, &built.id, json!({"kind": "returned"}));
    let mut entry = payment_op(sale, -300);
    entry["purpose"] = "returned".into();
    returned.ops = vec![entry];
    accepts(&world, &returned);
    broken(&world, &returned, "payment", |it| {
        it.ops[0]["cents"] = json!(300);
    });

    // A removed payment can't be removed a second time.
    let mut again = remove.clone();
    remove.store(replica, &world.admins[0]);
    again.round = 2;
    refuses(&world, &again, "payment");

    let built = world.add_delete(0);
    let replica = &world.dbs[0];
    accepts(
        &world,
        &Resolving::of(replica, &built.id, json!({"kind": "keep"})),
    );
    let customer = &built.scope_id;
    let sale = text(
        replica,
        "SELECT id FROM Sale WHERE customerId = ?1",
        customer,
    );
    let taker = &world.shops[0].customer;
    let mut moved = Resolving::of(replica, &built.id, json!({"kind": "move", "to": taker}));
    moved.ops = vec![
        set(
            "Sale",
            &sale,
            "customerId",
            json!(taker),
            vec![creation(replica, &sale)],
        ),
        json!({"op": "delete", "type": "Customer", "id": customer, "movements": []}),
    ];
    accepts(&world, &moved);
    broken(&world, &moved, "choice", |it| {
        it.ops.pop();
    });
}

/// A shortage of 20 units, with the sale that is short.
fn shortage(world: &World) -> (Built, Resolving, String) {
    let built = world.shortage(0);
    let replica = &world.dbs[0];
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let sale = side_record(&resolving, "held");
    resolving.choice = json!({"kind": "cover", "parts": [
        {"how": "handed_over", "batchId": built.scope_id, "units": 20}]});
    resolving.covers = json!({ built.scope_id.clone(): 20 });
    resolving.ops = vec![movement_op(&built.scope_id, 20, "handed_over")];
    (built, resolving, sale)
}

/// An `items` of `sale` with these `(product, batch, quantity)` lines and stock movements.
fn split_items(
    replica: &Replica,
    sale: &str,
    lines: &[(&str, &str, i64)],
    movements: &[(&str, i64)],
) -> Value {
    let lines: Vec<Value> = lines
        .iter()
        .map(|(product, batch, quantity)| {
            json!({"id": "", "productId": product, "batchId": batch, "quantity": quantity,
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

#[test]
fn every_way_of_covering_a_shortage_is_accepted() {
    let world = world();
    let (built, handed, sale) = shortage(&world);
    accepts(&world, &handed);
    let replica = &world.dbs[0];
    let batch = built.scope_id.clone();
    let product = text(
        replica,
        "SELECT productId FROM ProductBatch WHERE id = ?1",
        &batch,
    );

    let mut reduce = handed.clone();
    reduce.choice["parts"] =
        json!([{"how": "reduce", "saleId": sale, "batchId": batch, "units": 20}]);
    reduce.ops = vec![split_items(
        replica,
        &sale,
        &[(&product, &batch, 40)],
        &[(&batch, 20)],
    )];
    accepts(&world, &reduce);
    broken(&world, &reduce, "choice", |it| {
        it.choice["parts"][0]["units"] = json!(19);
    });

    let mut cancel = handed.clone();
    cancel.choice["parts"] = json!([{"how": "cancel", "saleId": sale}]);
    let mut returned = movement(&batch, 60, "sale_deleted");
    returned["saleId"] = sale.clone().into();
    cancel.ops = vec![json!({"op": "delete", "type": "Sale", "id": sale, "movements": [returned]})];
    accepts(&world, &cancel);
    broken(&world, &cancel, "choice", |it| {
        it.choice["parts"] = json!([{"how": "cancel", "saleId": sale},
            {"how": "reduce", "saleId": sale, "batchId": batch, "units": 1}]);
    });

    // Another batch of the same product.
    let second = world.dbs[0].write_at(now_ms(), &world.admins[0], |transaction, _| {
        let id = uuid::Uuid::new_v4().to_string();
        transaction
            .execute(
                "INSERT INTO ProductBatch (id, productId, quantity, createdAt)
                 VALUES (?1, ?2, 0, ?3)",
                params![id, product, db_time(now_ms())],
            )
            .unwrap();
        id
    });
    let mut other = handed.clone();
    other.choice["parts"] = json!([
        {"how": "other_batch", "batchId": batch, "otherBatchId": second, "units": 20}]);
    other.ops = vec![split_items(
        &world.dbs[0],
        &sale,
        &[(&product, &batch, 40), (&product, &second, 20)],
        &[(&batch, 20), (&second, -20)],
    )];
    accepts(&world, &other);
    // A shortage of a sale moves its lines; it has no pair of corrections.
    broken(&world, &other, "choice", |it| {
        it.ops = vec![
            movement_op(&second, -20, "other_batch"),
            movement_op(&batch, 20, "other_batch"),
        ];
    });

    // handed_over and other_batch cover no more than is missing.
    broken(&world, &handed, "missing", |it| {
        it.choice["parts"][0]["units"] = json!(21);
        it.ops[0]["change"] = json!(21);
    });
    broken(&world, &handed, "missing", |it| {
        it.covers = json!({});
    });
    broken(&world, &handed, "covers", |it| {
        it.covers[&batch] = json!(0);
    });
    broken(&world, &handed, "product", |it| {
        it.covers[&world.shops[0].batch] = json!(1);
    });
    broken(&world, &handed, "choice", |it| {
        it.ops[0]["change"] = json!(19);
    });
}

#[test]
fn a_shortage_without_a_sale_uses_a_pair_of_corrections_and_confirm_recounts() {
    let world = world();
    let shop = world.product(0);
    let batch = shop.batch.clone();
    // Database 0 sells 60 and database 1 then counts 10, which took 90 of the 100 it saw.
    world.dbs[0].sell_in(
        &world.inventories[0],
        &shop.as_user(&world.admins[0]),
        &shop.customer,
        60,
    );
    common::sync::tick();
    let input = inventory_management::products::ProductBatchInput {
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
    };
    inventory_management::products::repo::update(&world.dbs[1], &batch, &input).unwrap();
    world.merge();
    let replica = &world.dbs[0];
    let conflict = text(
        replica,
        "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
        &batch,
    );
    let units = number(
        replica,
        "SELECT units FROM Conflict WHERE id = ?1",
        &conflict,
    );
    let second = world.dbs[0].write_at(now_ms(), &world.admins[0], |transaction, _| {
        let id = uuid::Uuid::new_v4().to_string();
        transaction
            .execute(
                "INSERT INTO ProductBatch (id, productId, quantity, createdAt)
                 VALUES (?1, ?2, 0, ?3)",
                params![id, shop.product, db_time(now_ms())],
            )
            .unwrap();
        id
    });
    let replica = &world.dbs[0];
    let mut pair = Resolving::of(
        replica,
        &conflict,
        json!({"kind": "cover", "parts": [
            {"how": "other_batch", "batchId": batch, "otherBatchId": second, "units": units}]}),
    );
    pair.covers = json!({ batch.clone(): units });
    pair.ops = vec![
        movement_op(&second, -units, "other_batch"),
        movement_op(&batch, units, "other_batch"),
    ];
    accepts(&world, &pair);

    let mut confirm = Resolving::of(
        replica,
        &conflict,
        json!({"kind": "confirm", "counts": {batch.clone(): 5}}),
    );
    let mut recount = movement_op(&batch, 5, "recount");
    recount["replaces"] = json!([creation(replica, &batch)]);
    let mut writes = confirm.side_writes(Some(&batch));
    recount["replaces"]
        .as_array_mut()
        .unwrap()
        .append(&mut writes);
    confirm.ops = vec![recount];
    // Only a decision that was made can be checked again.
    refuses(&world, &confirm, "confirm");
    pair.store(replica, &world.admins[0]);
    confirm.round = 2;
    accepts(&world, &confirm);
    broken(&world, &confirm, "choice", |it| {
        it.choice["counts"] = json!({});
    });
}

/// A dispute between two addresses chosen for one conflict.
fn dispute(world: &World) -> (Built, Built, Resolving) {
    let original = world.field(0);
    let built = world.resolution(&original);
    let replica = &world.dbs[0];
    let mut adopt = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let write = side_write(&adopt, "held");
    adopt.choice = json!({"kind": "adopt", "write": write});
    adopt.ops = vec![json!({"op": "adopt", "write": write})];
    adopt.round = 1;
    (original, built, adopt)
}

#[test]
fn a_dispute_is_settled_by_adopting_or_by_a_new_decision() {
    let world = world();
    let (original, _, adopt) = dispute(&world);
    accepts(&world, &adopt);
    broken(&world, &adopt, "adopt", |it| {
        let write = json!(creation(&world.dbs[0], &original.scope_id));
        it.choice["write"] = write.clone();
        it.ops[0]["write"] = write;
    });

    let mut value = adopt.clone();
    value.choice = json!({"kind": "value", "value": "Third St"});
    value.ops = vec![set(
        "Customer",
        &original.scope_id,
        "address",
        json!("Third St"),
        value.side_writes(None),
    )];
    accepts(&world, &value);
}

// ---- about and sides ------------------------------------------------------------------------------

#[test]
fn the_conflict_id_comes_from_about() {
    let world = world();
    let (built, resolving) = address(&world);
    assert_eq!(resolving.conflict_id(), built.id);
    let mut other = resolving.clone();
    other.about["fork"] = json!("another");
    assert_ne!(other.conflict_id(), built.id);
    other.about["fork"] = resolving.about["fork"].clone();
    other.about["type"] = json!("add_delete");
    let delete = other.conflict_id();
    other.about["type"] = json!("edit_delete");
    assert_eq!(other.conflict_id(), delete, "one kind, one ID");
}

#[test]
fn the_record_type_of_about_must_be_the_records() {
    let world = world();
    let (_, resolving) = address(&world);
    accepts(&world, &resolving);
    broken(&world, &resolving, "unknown record", |it| {
        it.about["recordType"] = json!("Provider");
    });
    broken(&world, &resolving, "about", |it| {
        it.about["recordType"] = json!("Nothing");
    });
    broken(&world, &resolving, "unknown record", |it| {
        it.about["id"] = json!(uuid::Uuid::new_v4().to_string());
    });
    broken(&world, &resolving, "about", |it| {
        it.about["field"] = json!("inventoryId");
    });
    broken(&world, &resolving, "about", |it| {
        it.about["type"] = json!("newer");
    });
    broken(&world, &resolving, "about", |it| {
        it.about["original"] = it.about.clone();
    });
    // A target that neither about, a side nor the choice names.
    let other = world.shops[0].customer.clone();
    broken(&world, &resolving, "choice", |it| {
        it.ops[0]["id"] = json!(other);
    });
}

#[test]
fn a_dispute_needs_an_original_that_passes_the_same_checks_at_most_8_deep() {
    let world = world();
    let (_, _, adopt) = dispute(&world);
    accepts(&world, &adopt);
    broken(&world, &adopt, "about", |it| {
        it.about.as_object_mut().unwrap().remove("original");
    });
    broken(&world, &adopt, "unknown record", |it| {
        it.about["original"]["recordType"] = json!("Provider");
    });
    let nest = |about: &mut Value, levels: usize| {
        for _ in 0..levels {
            let mut outer = about.clone();
            outer["type"] = json!("resolution");
            outer["original"] = about.clone();
            *about = outer;
        }
    };
    broken(&world, &adopt, "deep", |it| nest(&mut it.about, 8));
}

#[test]
fn sides_are_sorted_seen_and_fit_about() {
    let world = world();
    let (_, resolving) = address(&world);
    accepts(&world, &resolving);
    broken(&world, &resolving, "sides", |it| {
        it.sides["parts"].as_array_mut().unwrap().reverse();
    });
    broken(&world, &resolving, "sides", |it| {
        let first = it.sides["parts"][0].clone();
        it.sides["parts"].as_array_mut().unwrap().insert(0, first);
    });
    broken(&world, &resolving, "sides", |it| {
        for part in it.sides["parts"].as_array_mut().unwrap() {
            part[2] = json!("involved");
        }
    });
    broken(&world, &resolving, "had not seen", |it| {
        it.sides["parts"][0][1] = json!(100_000);
    });
    broken(&world, &resolving, "sides", |it| {
        it.sides["units"] = json!(1);
    });
    let (_, handed, _) = shortage(&world);
    broken(&world, &handed, "sides", |it| {
        it.sides["units"] = Value::Null;
    });
    // A sale called the customer's text: the side does not fit.
    let shop = world.shop(0, 0);
    let sale = world.dbs[0].sell(&shop, 1);
    broken(&world, &resolving, "sides", |it| {
        let part = &mut it.sides["parts"][0];
        part[3] = json!("Sale");
        part[4] = json!(sale);
    });
}

#[test]
fn a_password_is_set_to_what_the_named_change_wrote() {
    let world = world();
    let user = world.dbs[0].user_at(now_ms(), &world.admins[0], "worker", "assistant");
    world.merge();
    for (database, hash) in [(0, "hash-a"), (1, "hash-b")] {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[database],
            "User",
            &user,
            "password",
            hash,
        );
        common::sync::tick();
    }
    world.merge();
    let replica = &world.dbs[0];
    let conflict = text(
        replica,
        "SELECT id FROM Conflict WHERE field = 'password' AND scopeId = ?1",
        &user,
    );
    let mut kept = Resolving::of(replica, &conflict, json!({"kind": "keep"}));
    let write = side_write(&kept, "held");
    kept.choice = json!({"kind": "value", "write": write});
    kept.ops = vec![set(
        "User",
        &user,
        "password",
        json!("hash-b"),
        kept.side_writes(None),
    )];
    accepts(&world, &kept);
    broken(&world, &kept, "choice", |it| {
        it.ops[0]["fields"]["password"]["value"] = json!("hash-c");
    });
}

// ---- round, key and IDs ---------------------------------------------------------------------------

#[test]
fn the_round_follows_the_highest_round_seen() {
    let world = world();
    let (_, mut resolving) = address(&world);
    broken(&world, &resolving, "round", |it| it.round = 2);
    // A version 1 resolution is round 1.
    let conflict = resolving.conflict_id();
    world.resolve(0, &conflict, "Third St");
    broken(&world, &resolving, "round", |it| it.round = 1);
    resolving.round = 2;
    resolving.ops[0]["fields"]["address"]["replaces"] = json!(resolving.side_writes(None));
    accepts(&world, &resolving);
    // Two resolutions of round 2 make the next one round 3, not 4.
    resolving.store(&world.dbs[0], &world.admins[0]);
    let mut second = resolving.clone();
    second.round = 3;
    accepts(&world, &second);
    broken(&world, &second, "round", |it| it.round = 4);
}

#[test]
fn equal_choices_have_one_key_whatever_the_spelling() {
    let key = |choice: Value| {
        let choice: v2::Choice = serde_json::from_value(choice).unwrap();
        v2::decision_key("c", 1, &choice, &[]).unwrap()
    };
    assert_eq!(
        key(json!({"kind": "value", "value": 13})),
        key(json!({"value": 13.0, "kind": "value"}))
    );
    assert_ne!(
        key(json!({"kind": "value", "value": 13})),
        key(json!({"kind": "value", "value": 12.5}))
    );
    let part = |batch: &str| json!({"how": "handed_over", "batchId": batch, "units": 1});
    assert_eq!(
        key(json!({"kind": "cover", "parts": [part("a"), part("b")]})),
        key(json!({"kind": "cover", "parts": [part("b"), part("a")]}))
    );
    let canonical: v2::Choice =
        serde_json::from_value(json!({"kind": "value", "value": null})).unwrap();
    assert_eq!(
        canonical.canonical().unwrap(),
        r#"{"kind":"value","value":null}"#
    );
    let sorted: v2::Choice =
        serde_json::from_value(json!({"kind": "swap", "inventory": "i"})).unwrap();
    assert_eq!(
        sorted.canonical().unwrap(),
        r#"{"inventory":"i","kind":"swap"}"#
    );
    let first: v2::Choice = serde_json::from_value(json!({"kind": "keep"})).unwrap();
    assert_ne!(
        v2::decision_key("c", 1, &first, &[]).unwrap(),
        v2::decision_key("c", 2, &first, &[]).unwrap()
    );
}

#[test]
fn the_key_holds_values_but_no_ids_or_stock_differences() {
    let world = world();
    let built = world.items(0);
    let resolving = edited_items(&world, &built, 3);
    let mut other = resolving.clone();
    other.ops[0]["movements"][0]["change"] = json!(99);
    other.ops[0]["movements"][0]["createdAt"] = json!("2027-01-01T00:00:00.000Z");
    other.ops[0]["lines"][0]["id"] = json!("x");
    assert_eq!(other.key(), resolving.key());
    other.ops[0]["lines"][0]["quantity"] = json!(4);
    assert_ne!(other.key(), resolving.key());
}

#[test]
fn new_ids_are_derived_from_the_key_and_the_position() {
    let world = world();
    let built = world.items(0);
    let base = edited_items(&world, &built, 3);
    accepts(&world, &base);
    let random = || json!(uuid::Uuid::new_v4().to_string());
    broken(&world, &base, "derived", |it| {
        it.ops[0]["lines"][0]["id"] = random()
    });
    broken(&world, &base, "derived", |it| {
        it.ops[0]["movements"][0]["id"] = random();
    });
}

#[test]
fn a_line_of_a_replaced_version_keeps_its_id() {
    let world = world();
    let built = world.items(0);
    let mut base = edited_items(&world, &built, 3);
    let replica = &world.dbs[0];
    let write = side_write(&base, "held");
    let old = replica
        .lines()
        .iter()
        .map(|line| envelope(line))
        .find(|change| change["device"] == write[0] && change["seq"] == write[1])
        .and_then(|change| {
            let ops = change["body"]["ops"].as_array().unwrap().clone();
            ops.into_iter().find(|op| op["op"] == "items")
        })
        .map(|op| op["lines"][0]["id"].clone())
        .unwrap();
    base.ops[0]["lines"][0]["id"] = old;
    accepts(&world, &base);
}

// ---- touches --------------------------------------------------------------------------------------

#[test]
fn touches_are_those_of_the_operations_about_covers_and_sides() {
    let world = world();
    let (built, resolving) = address(&world);
    let without = |touches: &mut Value, record: &str| {
        touches
            .as_array_mut()
            .unwrap()
            .retain(|touch| touch[1] != record);
    };
    broken_envelope(&world, &resolving, "touches", |it| {
        without(&mut it["touches"], &built.scope_id);
    });
    broken_envelope(&world, &resolving, "touches", |it| {
        it["touches"]
            .as_array_mut()
            .unwrap()
            .push(json!(["Sale", "x", "child"]));
    });
    // Without operations, about's record is still written.
    let kept = world.edit_delete(0);
    let keep = Resolving::of(&world.dbs[0], &kept.id, json!({"kind": "keep"}));
    let touches = keep.touches(&world.dbs[0]);
    assert!(touches.contains(&json!(["Customer", kept.scope_id, "write"])));
    accepts(&world, &keep);
    broken_envelope(&world, &keep, "touches", |it| {
        without(&mut it["touches"], &kept.scope_id);
    });
    // A covered batch is a child.
    let (_, handed, _) = shortage(&world);
    accepts(&world, &handed);
    // A duplicate has no record of its own: each side is written.
    let duplicate = world.duplicate_phone(0);
    let resolving = {
        let mut resolving = Resolving::of(&world.dbs[0], &duplicate.id, json!({"kind": "keep"}));
        let keeper = side_record(&resolving, "applied");
        let other = side_record(&resolving, "held");
        resolving.choice =
            json!({"kind": "assign", "keeper": keeper, "others": {other.clone(): null}});
        resolving.ops = vec![set(
            "Customer",
            &other,
            "phone",
            Value::Null,
            resolving.side_writes(Some(&other)),
        )];
        resolving
    };
    let keeper = side_record(&resolving, "applied");
    assert!(resolving
        .touches(&world.dbs[0])
        .contains(&json!(["Customer", keeper, "write"])));
    accepts(&world, &resolving);
    broken_envelope(&world, &resolving, "touches", |it| {
        without(&mut it["touches"], &keeper);
    });
}

#[test]
fn adopt_touches_what_the_adopted_resolution_touches() {
    let world = world();
    let (original, _, adopt) = dispute(&world);
    accepts(&world, &adopt);
    broken_envelope(&world, &adopt, "touches", |it| {
        it["touches"]
            .as_array_mut()
            .unwrap()
            .retain(|touch| touch[1] != original.scope_id.as_str());
    });
}

// ---- shown ----------------------------------------------------------------------------------------

#[test]
fn shown_never_holds_a_password_and_is_at_most_256_kib() {
    let world = world();
    let (_, resolving) = address(&world);
    broken(&world, &resolving, "password", |it| {
        it.shown["changes"] = json!([{"field": "password", "before": "x"}]);
    });
    broken(&world, &resolving, "password", |it| {
        it.shown["names"] = json!({"password": "x"});
    });
    let mut unchanged = resolving.clone();
    unchanged.shown["changes"] = json!([{"field": "password", "before": null, "after": null}]);
    accepts(&world, &unchanged);
    broken(&world, &resolving, "shown", |it| {
        it.shown["names"] = json!({"a": "x".repeat(256 * 1024)});
    });
    let mut large = resolving.clone();
    large.shown["names"] = json!({"a": "x".repeat(255 * 1024)});
    large.shown["deletes"] = json!([{"recordType": "Sale", "count": 3}]);
    large.shown["cut"] = json!(7);
    accepts(&world, &large);
}

// ---- unknown fields and versions ------------------------------------------------------------------

#[test]
fn an_unknown_field_anywhere_is_refused() {
    let world = world();
    let (_, resolving) = address(&world);
    accepts(&world, &resolving);
    let pointers = [
        "/body",
        "/body/ops/0",
        "/body/ops/0/about",
        "/body/ops/0/sides",
        "/body/ops/0/choice",
        "/body/ops/0/shown",
        "/body/ops/0/ops/0",
        "/body/ops/0/ops/0/fields/address",
    ];
    for pointer in pointers {
        broken_envelope(&world, &resolving, "cannot be read", |it| {
            it.pointer_mut(pointer).unwrap()["future"] = json!(1);
        });
    }
    // Choices without values too.
    for kind in ["keep", "delete", "returned"] {
        let read: Result<v2::Choice, _> =
            serde_json::from_value(json!({"kind": kind, "future": 1}));
        assert!(read.is_err(), "{kind}");
        let read: Result<v2::Choice, _> = serde_json::from_value(json!({"kind": kind}));
        assert!(read.is_ok(), "{kind}");
    }
}

#[test]
fn a_version_2_body_is_exactly_one_resolve_with_only_its_operations() {
    let world = world();
    let (built, resolving) = address(&world);
    broken_envelope(&world, &resolving, "cannot be read", |it| {
        it["body"]["ops"] = json!([]);
    });
    broken_envelope(&world, &resolving, "cannot be read", |it| {
        let one = it["body"]["ops"][0].clone();
        it["body"]["ops"].as_array_mut().unwrap().push(one);
    });
    broken_envelope(&world, &resolving, "cannot be read", |it| {
        it["body"] = json!({"ops": [{"op": "set", "type": "Customer", "id": built.scope_id,
                                     "fields": {}}]});
    });
    broken_envelope(&world, &resolving, "start", |it| it["start"] = json!(true));
    for op in ["baseline", "resolve"] {
        broken(&world, &resolving, "cannot be read", |it| {
            it.ops[0] = json!({"op": op, "type": "Customer", "id": "x", "fields": {}});
        });
    }
    broken(&world, &resolving, "only a product or a batch", |it| {
        it.ops[0] = json!({"op": "create", "type": "Customer", "id": "x", "fields": {}});
    });
}

#[test]
fn version_2_operations_and_fields_are_refused_in_version_1() {
    let world = world();
    let shop = world.shop(0, 0);
    world.dbs[0].sell(&shop, 1);
    let replica = &world.dbs[0];
    let line = replica.lines().pop().unwrap();
    let write = creation(replica, &shop.batch);
    let other = &world.dbs[1];
    let receive = |change: &Value| {
        let mut change = change.clone();
        change["device"] = json!(uuid::Uuid::new_v4().to_string());
        change["seq"] = json!(1);
        change["seen"] = json!({});
        other.receive_lines(replica, &[change.to_string().into_bytes()])
    };
    other.pull(replica);
    let mut base = envelope(&line);
    base["clock"] = json!([now_ms(), 0]);
    for op in [
        json!({"op": "pick", "type": "ProductBatch", "id": shop.batch, "field": "items",
               "write": write}),
        json!({"op": "restore", "type": "Inventory", "id": "default", "deletes": [write]}),
        json!({"op": "adopt", "write": write}),
    ] {
        let mut change = base.clone();
        change["body"] = json!({"ops": [op]});
        assert_eq!(receive(&change).rejected, 1, "{change}");
    }
    for field in ["purpose", "removes"] {
        let mut change = base.clone();
        change["body"] = json!({"ops": [movement_op(&shop.batch, 1, "recount")]});
        change["body"]["ops"][0]["id"] = json!(uuid::Uuid::new_v4().to_string());
        change["body"]["ops"][0]["kind"] = json!("sale");
        change["body"]["ops"][0]
            .as_object_mut()
            .unwrap()
            .remove("purpose");
        change["body"]["ops"][0][field] = json!("recount");
        assert_eq!(receive(&change).rejected, 1, "{change}");
    }
}

#[test]
fn a_received_version_2_resolution_is_ready_and_a_newer_version_waits() {
    let world = world();
    let (_, resolving) = address(&world);
    let [a, b] = [&world.dbs[0], &world.dbs[1]];
    let line = resolving.line(a, &world.admins[0]);
    let report = b.receive_lines(a, std::slice::from_ref(&line));
    assert_eq!(
        (report.applied, report.rejected, report.needs_update),
        (1, 0, 0)
    );
    assert!(Change::parse(&line).unwrap().may_resolve());

    let mut newer = envelope(&line);
    newer["v"] = json!(3);
    newer["device"] = json!(uuid::Uuid::new_v4().to_string());
    newer["seq"] = json!(1);
    let report = b.receive_lines(a, &[newer.to_string().into_bytes()]);
    assert_eq!(report.needs_update, 1);
}

#[test]
fn a_stored_resolution_counts_for_later_ones_and_a_later_edit_may_name_it() {
    let world = world();
    let (built, resolving) = address(&world);
    let line = resolving.line(&world.dbs[0], &world.admins[0]);
    store_line(&world.dbs[0], &line);
    let change = envelope(&line);
    let write = json!([change["device"], change["seq"]]);

    // An ordinary save of the record still works.
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[0],
        "Customer",
        &built.scope_id,
        "address",
        "After",
    );
    let mut next = resolving.clone();
    next.round = 2;
    next.ops[0]["fields"]["address"]["replaces"]
        .as_array_mut()
        .unwrap()
        .push(write);
    accepts(&world, &next);
}

// ---- outside a resolution (T036) ------------------------------------------------------------------

#[test]
fn an_ordinary_save_can_not_write_the_columns_of_a_resolution() {
    let replica = Replica::new_install();
    let shop = Shop::open(&replica, "owner");
    let sale = replica.sell(&shop, 1);
    let actor = acting_user(&replica, &shop.user).unwrap();
    for (table, column, value) in [
        ("StockMovement", "purpose", "recount"),
        ("StockMovement", "conflictId", "c"),
        ("Payment", "purpose", "returned"),
        ("Payment", "conflictId", "c"),
        ("Payment", "removesId", "p"),
    ] {
        let transaction = LoggedTransaction::begin(&replica, &actor).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        if table == "StockMovement" {
            transaction
                .execute(
                    &format!(
                        "INSERT INTO StockMovement (id, batchId, change, type, createdAt,
                             beforeUpgrade, {column}) VALUES (?1, ?2, 1, 'stock_correction', ?3, 0, ?4)"
                    ),
                    params![id, shop.batch, db_time(now_ms()), value],
                )
                .unwrap();
        } else {
            transaction
                .execute(
                    &format!(
                        "INSERT INTO Payment (id, saleId, amountCents, kind, createdAt, {column})
                         VALUES (?1, ?2, 1, 'payment', ?3, ?4)"
                    ),
                    params![id, sale, db_time(now_ms()), value],
                )
                .unwrap();
        }
        let error = transaction.commit().expect_err(column);
        let detail = error.internal_detail().unwrap_or_default();
        assert!(detail.contains("resolution"), "{table}.{column}: {detail}");
    }
}

// ---- what a choice may not reach ------------------------------------------------------------------

#[test]
fn assign_reaches_only_the_sides() {
    let world = world();
    let built = world.duplicate_phone(0);
    let replica = &world.dbs[0];
    let mut resolving = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let keeper = side_record(&resolving, "applied");
    let other = side_record(&resolving, "held");
    let stranger = world.shops[0].customer.clone();
    resolving.choice = json!({"kind": "assign", "keeper": keeper, "others": {other.clone(): null}});
    resolving.ops = vec![set(
        "Customer",
        &other,
        "phone",
        Value::Null,
        resolving.side_writes(Some(&other)),
    )];
    accepts(&world, &resolving);
    broken(&world, &resolving, "no side", |it| {
        it.choice["others"][&stranger] = Value::Null;
        it.ops.push(set(
            "Customer",
            &stranger,
            "phone",
            Value::Null,
            vec![creation(replica, &stranger)],
        ));
    });
    broken(&world, &resolving, "no side", |it| {
        it.choice["keeper"] = json!(stranger);
    });
}

#[test]
fn covering_changes_only_the_units_of_the_sale_it_names() {
    let world = world();
    let (built, handed, sale) = shortage(&world);
    let replica = &world.dbs[0];
    let batch = built.scope_id.clone();
    let product = text(
        replica,
        "SELECT productId FROM ProductBatch WHERE id = ?1",
        &batch,
    );
    let other = side_record(&handed, "applied");
    let mut reduce = handed.clone();
    reduce.choice["parts"] =
        json!([{"how": "reduce", "saleId": sale, "batchId": batch, "units": 20}]);
    reduce.ops = vec![split_items(
        replica,
        &sale,
        &[(&product, &batch, 40)],
        &[(&batch, 20)],
    )];
    accepts(&world, &reduce);
    broken(&world, &reduce, "lines", |it| {
        it.ops[0]["lines"][0]["unitPrice"] = json!(1.0);
    });
    // 19 units of one sale and 1 of the other, but all 20 taken from the first.
    broken(&world, &reduce, "lines", |it| {
        it.choice["parts"] = json!([
            {"how": "reduce", "saleId": sale, "batchId": batch, "units": 19},
            {"how": "reduce", "saleId": other, "batchId": batch, "units": 1}]);
        it.ops
            .push(split_items(replica, &other, &[(&product, &batch, 60)], &[]));
    });
    broken(&world, &handed, "missing", |it| {
        it.covers[&batch] = json!(19);
        it.choice["parts"][0]["units"] = json!(19);
        it.ops[0]["change"] = json!(19);
    });
}

#[test]
fn a_move_retargets_only_what_referred_to_the_deleted_record() {
    let world = world();
    let built = world.add_delete(0);
    let shop = world.shop(0, 0);
    let unrelated = world.dbs[0].sell(&shop, 1);
    let replica = &world.dbs[0];
    let customer = &built.scope_id;
    let sale = text(
        replica,
        "SELECT id FROM Sale WHERE customerId = ?1",
        customer,
    );
    let taker = &world.shops[0].customer;
    let mut moved = Resolving::of(replica, &built.id, json!({"kind": "move", "to": taker}));
    let give = |sale: &str| {
        set(
            "Sale",
            sale,
            "customerId",
            json!(taker),
            vec![creation(replica, sale)],
        )
    };
    moved.ops = vec![
        give(&sale),
        json!({"op": "delete", "type": "Customer", "id": customer, "movements": []}),
    ];
    accepts(&world, &moved);
    broken(&world, &moved, "choice", |it| {
        it.ops.insert(0, give(&unrelated));
    });
}

// ---- a dispute is decided with the sides of its original ------------------------------------------

/// The dispute between two stored decisions of one conflict, whose sides wrote `records` first.
fn disputed(first: &Resolving, lines: [&[u8]; 2], records: [(&str, &str); 2]) -> Resolving {
    let parts: Vec<v2::SidePart> = lines
        .iter()
        .zip(records)
        .zip(["applied", "held"])
        .map(|((line, record), role)| {
            let change = envelope(line);
            v2::SidePart(
                change["device"].as_str().unwrap().to_owned(),
                change["seq"].as_u64().unwrap(),
                role.to_owned(),
                record.0.to_owned(),
                record.1.to_owned(),
            )
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut about = first.about.clone();
    about["type"] = "resolution".into();
    about["fork"] = "disputed".into();
    about["original"] = first.about.clone();
    Resolving::new(
        about,
        json!({"parts": parts, "units": null}),
        json!({"kind": "keep"}),
    )
}

#[test]
fn a_dispute_may_keep_a_side_of_the_original() {
    let world = world();
    let built = world.items(0);
    let replica = &world.dbs[0];
    let admin = &world.admins[0];
    let original = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let keep = |role: &str| {
        let mut pick = original.clone();
        let write = side_write(&original, role);
        pick.choice = json!({"kind": "keep_side", "write": write});
        pick.ops = vec![json!({"op": "pick", "type": "Sale", "id": built.scope_id,
                               "field": "items", "write": write})];
        pick
    };
    let first = keep("applied").store(replica, admin);
    let mut second = keep("held");
    second.round = 2;
    let second = second.store(replica, admin);

    let record = ("Sale", built.scope_id.as_str());
    let mut dispute = disputed(&original, [&first, &second], [record, record]);
    let write = side_write(&original, "held");
    dispute.choice = json!({"kind": "keep_side", "write": write});
    dispute.ops = vec![json!({"op": "pick", "type": "Sale", "id": built.scope_id,
                              "field": "items", "write": write})];
    accepts(&world, &dispute);
}

#[test]
fn a_dispute_about_the_last_admin_names_the_held_user_of_the_original() {
    let world = world();
    let built = world.last_admin();
    let replica = &world.dbs[0];
    let admin = &world.admins[0];
    let original = Resolving::of(replica, &built.id, json!({"kind": "keep"}));
    let held = side_record(&original, "held");
    let promote = |base: &Resolving, new: &str, replaced: Vec<Value>| {
        let mut promote = base.clone();
        promote.choice = json!({"kind": "promote", "admin": new, "user": held});
        promote.ops = vec![
            set("User", new, "role", json!("admin"), replaced),
            set(
                "User",
                &held,
                "role",
                json!("assistant"),
                original.side_writes(Some(&held)),
            ),
        ];
        promote
    };
    let [one, two] = [&world.assistants[0], &world.assistants[1]];
    let first = promote(&original, one, vec![creation(replica, one)]).store(replica, admin);
    let mut second = promote(&original, two, vec![creation(replica, two)]);
    second.round = 2;
    let second = second.store(replica, admin);

    let dispute = disputed(&original, [&first, &second], [("User", one), ("User", two)]);
    let write = |line: &[u8]| json!([envelope(line)["device"], envelope(line)["seq"]]);
    accepts(
        &world,
        &promote(&dispute, one, vec![creation(replica, one), write(&first)]),
    );
}

#[test]
fn a_dispute_cancels_only_a_sale_of_the_original_shortage() {
    let world = world();
    let (built, handed, sale) = shortage(&world);
    let shop = world.shop(0, 0);
    let unrelated = world.dbs[0].sell(&shop, 1);
    let replica = &world.dbs[0];
    let admin = &world.admins[0];
    let first = handed.store(replica, admin);
    let mut again = handed.clone();
    again.round = 2;
    let second = again.store(replica, admin);

    let batch = ("ProductBatch", built.scope_id.as_str());
    let base = disputed(&handed, [&first, &second], [batch, batch]);
    let cancel = |sale: &str, batch: &str, units: i64| {
        let mut cancel = base.clone();
        cancel.choice = json!({"kind": "cover", "parts": [{"how": "cancel", "saleId": sale}]});
        let mut returned = movement(batch, units, "sale_deleted");
        returned["saleId"] = sale.into();
        cancel.ops =
            vec![json!({"op": "delete", "type": "Sale", "id": sale, "movements": [returned]})];
        cancel
    };
    accepts(&world, &cancel(&sale, &built.scope_id, 60));
    refuses(&world, &cancel(&unrelated, &shop.batch, 1), "no side");
}

#[test]
fn an_answer_takes_units_only_from_a_sale_of_a_covered_batch() {
    let world = world();
    let built = world.items(0);
    let mut own = world.shop(0, 0);
    let unrelated = world.dbs[0].sell(&own, 2);
    let (other_product, other_batch) = (own.product.clone(), own.batch.clone());
    let sold = |column: &str| {
        text(
            &world.dbs[0],
            &format!("SELECT {column} FROM SaleItem WHERE saleId = ?1"),
            &built.scope_id,
        )
    };
    own.product = sold("productId");
    own.batch = sold("batchId");
    let batch = own.batch.clone();
    let same = world.dbs[0].sell(&own, 2);
    world.merge();
    let base = edited_items(&world, &built, 3);

    let cancelled = |sale: &str, of: &str| {
        let mut resolving = base.clone();
        resolving.choice["also"] =
            json!({"money": {}, "cover": [{"how": "cancel", "saleId": sale}]});
        let mut returned = movement(of, 2, "sale_deleted");
        returned["saleId"] = sale.into();
        resolving
            .ops
            .push(json!({"op": "delete", "type": "Sale", "id": sale, "movements": [returned]}));
        resolving.covers = json!({ batch.clone(): 2 });
        resolving
    };
    accepts(&world, &cancelled(&same, &batch));
    refuses(
        &world,
        &cancelled(&unrelated, &other_batch),
        "without the missing units",
    );
    broken(
        &world,
        &cancelled(&same, &batch),
        "without the missing units",
        |it| {
            it.covers = json!({});
        },
    );

    let mut reduced = base.clone();
    reduced.choice["also"] = json!({"money": {}, "cover": [
        {"how": "reduce", "saleId": unrelated, "batchId": other_batch, "units": 1}]});
    reduced.ops.push(split_items(
        &world.dbs[0],
        &unrelated,
        &[(&other_product, &other_batch, 1)],
        &[(&other_batch, 1)],
    ));
    refuses(&world, &reduced, "without the missing units");
}
