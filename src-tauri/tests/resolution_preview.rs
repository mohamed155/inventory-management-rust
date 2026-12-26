#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T054 and T031: what the conflict dialog reads, and that previewing and saving a decision
//! are safe (FR-002, FR-023, FR-024, FR-027, SC-003).

mod common;

use common::sync::{now_ms, tick, Built, Replica, Shop, World, PRICE};
use inventory_management::conflicts::effects::Choice;
use inventory_management::conflicts::view::{details, preview, save, uncovered_units};
use inventory_management::conflicts::{
    ConflictDetails, FigureChange, ResolutionPreview, Side, SideValue,
};
use inventory_management::error::{AppError, ErrorCode};
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::purchases::write as purchases;
use inventory_management::purchases::{PurchaseInput, PurchaseLineInput};
use inventory_management::sales::write as sales;
use inventory_management::sales::{SaleInput, SaleLineInput, SalePaymentInput};
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::sync::resolve;
use serde_json::{json, Value};

fn admin(world: &World) -> Actor {
    acting_user(&world.dbs[0], &world.admins[0]).unwrap()
}

fn assistant(world: &World) -> Actor {
    acting_user(&world.dbs[0], &world.assistants[0]).unwrap()
}

fn open(world: &World, actor: &Actor, built: &Built) -> ConflictDetails {
    details(&world.dbs[0], actor, &built.id).unwrap()
}

fn choice(value: Value) -> Choice {
    serde_json::from_value(value).unwrap()
}

type Builder = fn(&World) -> Built;

/// One builder for every conflict type.
const EVERY_TYPE: [Builder; 14] = [
    |world| world.field(0),
    |world| world.edit_delete(0),
    |world| world.items(0),
    |world| world.count_correction(0),
    |world| world.paid_correction(0),
    |world| world.payment_range(0),
    |world| world.combined_rule(0),
    |world| world.shortage(0),
    |world| world.add_delete(0),
    |world| world.duplicate_phone(0),
    World::duplicate_username,
    World::last_admin,
    World::last_inventory,
    |world| {
        let original = world.field(0);
        world.resolution(&original)
    },
];

fn password(world: &World) -> Built {
    let user = world.assistants[1].clone();
    for (database, hash) in [(0, "$2b$12$firstfirstfirst"), (1, "$2b$12$secondsecond")] {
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
    let id = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE scopeId = ?1 AND field = 'password'",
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
}

// ---- reading a conflict --------------------------------------------------------------------------

#[test]
fn every_type_has_its_details() {
    for build in EVERY_TYPE {
        let world = World::new(2);
        let built = build(&world);
        let actor = admin(&world);
        let found = open(&world, &actor, &built);
        let kind = built.kind;

        assert_eq!(found.item.id, built.id, "{kind}");
        assert_eq!(found.item.conflict_type, kind);
        assert_eq!(found.item.inventory_id, built.inventory_id, "{kind}");
        assert_eq!(
            found.token,
            resolve::token(&world.dbs[0], &actor, &built.id).unwrap(),
            "{kind}"
        );
        assert!(!found.sides.is_empty(), "{kind} has no sides");
        assert!(!found.choices.is_empty(), "{kind} has no choices");
        // A choice names a side by the key the sides have. A dispute also offers the choices of
        // its original, whose sides are those of what was decided before.
        let keys: Vec<&str> = found
            .sides
            .iter()
            .chain(found.previous.iter().flat_map(|previous| &previous.sides))
            .map(|side| side.key.as_str())
            .collect();
        for target in found
            .choices
            .iter()
            .flat_map(|choice| &choice.options)
            .filter(|target| target.record_type == "Side")
        {
            assert!(
                keys.contains(&target.id.as_str()),
                "{kind}: {} is no side",
                target.id
            );
        }
    }
}

#[test]
fn the_sides_and_current_values_of_a_field() {
    let world = World::new(2);
    let built = world.field(0);
    let found = open(&world, &admin(&world), &built);

    let values: Vec<_> = found
        .sides
        .iter()
        .map(|side| side.value.clone().unwrap())
        .collect();
    let text = |value: &str| SideValue::Text {
        value: Some(value.to_owned()),
    };
    assert_eq!(values, [text("Nile St"), text("Port Rd")]);
    assert_eq!(found.sides.iter().filter(|side| side.applied).count(), 1);
    for side in &found.sides {
        assert_eq!(side.field.as_deref(), Some("address"));
        assert_eq!(side.differs, ["value"]);
    }
    let customer = &found.records[0];
    assert_eq!(customer.record_type, "Customer");
    assert_eq!(customer.record_id, built.scope_id);
    assert!(!customer.title.is_empty());
    let applied = found.sides.iter().find(|side| side.applied).unwrap();
    let now = customer
        .figures
        .iter()
        .find(|figure| figure.field == "address")
        .unwrap();
    assert_eq!(Some(&now.value), applied.value.as_ref());
    assert!(found.previous.is_none());
}

/// A record ID in a current value is shown as the record's name.
#[test]
fn a_current_value_that_names_a_record_shows_its_name() {
    let world = World::new(2);
    let built = world.items(0);
    let found = open(&world, &admin(&world), &built);

    let sale = found
        .records
        .iter()
        .find(|record| record.record_type == "Sale")
        .unwrap();
    for field in ["customerId", "userId", "inventoryId"] {
        let value = sale
            .figures
            .iter()
            .find(|figure| figure.field == field)
            .unwrap();
        let SideValue::Text { value: Some(name) } = &value.value else {
            panic!("{field} is no text");
        };
        assert!(uuid::Uuid::parse_str(name).is_err(), "{field} is {name}");
        assert_ne!(name, "default");
    }
}

#[test]
fn no_password_or_hash_is_in_the_details() {
    let world = World::new(2);
    let built = password(&world);
    let found = open(&world, &admin(&world), &built);

    assert_eq!(found.sides.len(), 2);
    for side in &found.sides {
        assert_eq!(side.value, Some(SideValue::Hidden));
    }
    let shown = serde_json::to_string(&found).unwrap();
    assert!(!shown.contains("$2b$"), "{shown}");
}

#[test]
fn who_may_read_a_conflict() {
    let world = World::new(2);
    let user = world.duplicate_username();
    let items = world.items(0);
    let read = |actor: &Actor, id: &str| details(&world.dbs[0], actor, id);

    // A user conflict is hidden from an assistant, and so is that there is one.
    assert_eq!(
        read(&assistant(&world), &user.id).unwrap_err().code,
        ErrorCode::NotFound
    );
    let seen = read(&assistant(&world), &items.id).unwrap();
    assert!(!seen.item.can_resolve);
    assert!(seen.choices.is_empty());
    assert!(!seen.sides.is_empty());
    assert_eq!(
        read(&admin(&world), "no-such-conflict").unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[test]
fn a_conflict_that_was_closed_meanwhile_says_so() {
    let world = World::new(2);
    let built = world.field(0);
    world.resolve(0, &built.id, "Nile St");

    assert_eq!(
        details(&world.dbs[0], &admin(&world), &built.id)
            .unwrap_err()
            .code,
        ErrorCode::ConflictClosed
    );
}

#[test]
fn a_dispute_shows_what_was_decided_before() {
    let world = World::new(2);
    let original = world.field(0);
    let dispute = world.resolution(&original);
    let found = open(&world, &admin(&world), &dispute);

    assert!(found.previous.is_some());
    assert_eq!(found.sides.len(), 2);
    for side in &found.sides {
        assert_eq!(side.field.as_deref(), Some("address"));
        assert!(side.value.is_some());
    }
}

// ---- the units still uncovered -------------------------------------------------------------------

/// Two sales of 60 from 100 units: 20 are missing.
fn shortage() -> (World, Built, Vec<String>) {
    let world = World::new(2);
    let built = world.shortage(0);
    let sales = sales_of(&world, &built);
    (world, built, sales)
}

fn first_sale(world: &World, built: &Built) -> String {
    sales_of(world, built).remove(0)
}

fn sales_of(world: &World, built: &Built) -> Vec<String> {
    world.dbs[0]
        .prepare(
            "SELECT recordId FROM ConflictPart WHERE conflictId = ?1 AND recordType = 'Sale'
             AND role <> 'involved' GROUP BY recordId ORDER BY recordId",
        )
        .unwrap()
        .query_map([&built.id], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn the_uncovered_units_follow_the_parts() {
    let (world, built, sales) = shortage();
    let batch = &built.scope_id;
    let actor = admin(&world);
    let left = |parts: Value| {
        let cover = choice(json!({"kind": "cover", "parts": parts}));
        uncovered_units(&world.dbs[0], &actor, &built.id, &cover).unwrap()
    };
    let changes = world.dbs[0].total_changes();

    assert_eq!(left(json!([])), 20);
    let over = json!({"how": "handed_over", "batchId": batch, "units": 5});
    assert_eq!(left(json!([over])), 15);
    let reduce = json!({"how": "reduce", "saleId": sales[0], "batchId": batch, "units": 8});
    assert_eq!(left(json!([over, reduce])), 7);
    // A cancelled sale returns more than is missing.
    assert_eq!(left(json!([{"how": "cancel", "saleId": sales[0]}])), 0);
    assert_eq!(world.dbs[0].total_changes(), changes);
}

#[test]
fn who_may_ask_for_uncovered_units() {
    let (world, built, _) = shortage();
    let field = world.field(1);
    let cover = choice(json!({"kind": "cover", "parts": []}));
    let ask = |actor: &Actor, id: &str, cover: &Choice| {
        uncovered_units(&world.dbs[0], actor, id, cover)
            .unwrap_err()
            .code
    };

    assert_eq!(
        ask(&assistant(&world), &built.id, &cover),
        ErrorCode::ResolutionNotAllowed
    );
    assert_eq!(
        ask(&admin(&world), &field.id, &cover),
        ErrorCode::ChoiceNotAvailable
    );
    let keep = choice(json!({"kind": "keep"}));
    assert_eq!(
        ask(&admin(&world), &built.id, &keep),
        ErrorCode::ChoiceNotAvailable
    );
}

// ---- previewing and saving -----------------------------------------------------------------------

const DUE: &str = "2026-12-31T00:00:00.000Z";

/// Every row of every table, the sync and local ones too.
fn dump(replica: &Replica) -> Vec<String> {
    let tables: Vec<String> = replica
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut rows = Vec::new();
    for table in tables {
        let mut statement = replica
            .prepare(&format!("SELECT * FROM \"{table}\""))
            .unwrap();
        let columns = statement.column_count();
        let mut found: Vec<String> = statement
            .query_map([], |row| {
                let values = (0..columns)
                    .map(|at| row.get::<_, rusqlite::types::Value>(at))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(format!("{table}{values:?}"))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        found.sort();
        rows.extend(found);
    }
    rows
}

fn see(
    world: &World,
    built: &Built,
    token: &str,
    value: &Value,
) -> Result<ResolutionPreview, AppError> {
    let entered = choice(value.clone());
    preview(&world.dbs[0], &admin(world), &built.id, token, &entered)
}

/// The preview of `value` for the conflict as it is now.
fn seen(world: &World, built: &Built, value: &Value) -> ResolutionPreview {
    let token = open(world, &admin(world), built).token;
    see(world, built, &token, value).unwrap()
}

fn keep_side(world: &World, built: &Built) -> Value {
    let found = open(world, &admin(world), built);
    let side = found.sides.iter().find(|side| !side.applied).unwrap();
    json!({"kind": "keep_side", "side": side.key})
}

/// The value of the side that doesn't apply.
fn other_value(world: &World, built: &Built) -> Value {
    let found = open(world, &admin(world), built);
    let side = found.sides.iter().find(|side| !side.applied).unwrap();
    json!({"kind": "value", "side": side.key})
}

type Entered = fn(&World, &Built) -> Value;

/// Choices of several kinds, each with the conflict it is for.
const CHOICES: [(Builder, Entered); 6] = [
    (|world| world.field(0), other_value),
    (|world| world.items(0), keep_side),
    (
        |world| world.count_correction(0),
        |_, _| json!({"kind": "count", "count": 42}),
    ),
    (
        |world| world.paid_correction(0),
        |_, _| json!({"kind": "amount", "amount": 1.0}),
    ),
    (
        |world| world.payment_range(0),
        |_, _| json!({"kind": "returned"}),
    ),
    (
        |world| world.shortage(0),
        |_, built| {
            let part = json!({"how": "handed_over", "batchId": built.scope_id, "units": 20});
            json!({"kind": "cover", "parts": [part]})
        },
    ),
];

#[test]
fn a_preview_changes_no_table_and_its_token_saves() {
    for (build, entered) in CHOICES {
        let world = World::new(2);
        let built = build(&world);
        let value = entered(&world, &built);
        let before = dump(&world.dbs[0]);

        let shown = seen(&world, &built, &value);

        let kind = built.kind;
        assert_eq!(dump(&world.dbs[0]), before, "{kind}");
        assert!(shown.problems.is_empty(), "{kind}: {:?}", shown.problems);
        let entry = save(
            &world.dbs[0],
            &admin(&world),
            &built.id,
            &shown.token,
            &choice(value),
        )
        .unwrap_or_else(|error| panic!("{kind}: {error:?}"));
        assert_eq!(entry.item.conflict_type.as_deref(), Some(kind));
        // What the preview showed is what the entry says changed.
        let listed = |changes: &[FigureChange]| {
            changes
                .iter()
                .map(|change| {
                    (
                        change.record_type.clone(),
                        change.record_id.clone(),
                        change.field.clone(),
                        change.before.clone(),
                        change.after.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        // Goods handed over leave every figure as it is.
        assert_eq!(shown.changes.is_empty(), kind == "shortage", "{kind}");
        assert_eq!(listed(&entry.changes), listed(&shown.changes), "{kind}");
        assert_eq!(
            details(&world.dbs[0], &admin(&world), &built.id)
                .unwrap_err()
                .code,
            ErrorCode::ConflictClosed,
            "{kind}"
        );
    }
}

#[test]
fn a_preview_names_records_and_hides_passwords() {
    let world = World::new(2);
    let built = world.items(0);
    let shown = seen(&world, &built, &keep_side(&world, &built));
    for change in &shown.changes {
        for value in [&change.before, &change.after] {
            if let Some(SideValue::Text { value: Some(text) }) = value {
                assert!(
                    uuid::Uuid::parse_str(text).is_err(),
                    "{} is {text}",
                    change.field
                );
            }
        }
    }

    let world = World::new(2);
    let built = password(&world);
    let typed = json!({"kind": "value", "password": "correct horse"});
    let before = dump(&world.dbs[0]);
    let shown = seen(&world, &built, &typed);

    assert_eq!(dump(&world.dbs[0]), before);
    let change = shown
        .changes
        .iter()
        .find(|change| change.field == "password")
        .unwrap();
    assert_eq!(change.before, Some(SideValue::Hidden));
    assert_eq!(change.after, Some(SideValue::Hidden));
    let entry = save(
        &world.dbs[0],
        &admin(&world),
        &built.id,
        &shown.token,
        &choice(typed),
    )
    .unwrap();
    for text in [
        serde_json::to_string(&shown).unwrap(),
        serde_json::to_string(&entry).unwrap(),
    ] {
        assert!(!text.contains("$2b$"), "{text}");
        assert!(!text.contains("correct horse"), "{text}");
    }
}

/// Opens the conflict, lets `change` alter something its dialog shows, and expects the old token to be
/// refused, by a preview and by a save.
fn stale(world: &World, built: &Built, value: Value, change: impl FnOnce()) {
    let shown = seen(world, built, &value);
    let opened = open(world, &admin(world), built).token;
    change();
    tick();
    let before = dump(&world.dbs[0]);

    assert_eq!(
        see(world, built, &opened, &value).unwrap_err().code,
        ErrorCode::ConflictChanged
    );
    let saved = save(
        &world.dbs[0],
        &admin(world),
        &built.id,
        &shown.token,
        &choice(value),
    );
    assert_eq!(saved.unwrap_err().code, ErrorCode::ConflictChanged);
    assert_eq!(dump(&world.dbs[0]), before);
}

#[test]
fn a_token_is_stale_after_a_new_side() {
    let world = World::new(3);
    let customer = world.dbs[0].add_customer(&world.shop(0, 0), "Three", None);
    world.merge();
    // Database 2 writes its own address before it has seen the other two.
    let edit = |database: usize, address: &str| {
        world.dbs[database].edit_at(
            now_ms(),
            &world.admins[database],
            "Customer",
            &customer,
            "address",
            address,
        );
        tick();
    };
    edit(2, "Old Rd");
    edit(0, "Nile St");
    edit(1, "Port Rd");
    world.dbs[0].pull(&world.dbs[1]);
    let id = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE scopeId = ?1 AND field = 'address'",
            [&customer],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built {
        id,
        kind: "field",
        record_type: "Customer",
        scope_id: customer.clone(),
        inventory_id: None,
    };
    let sides = || open(&world, &admin(&world), &built).sides.len();
    assert_eq!(sides(), 2);
    let value = other_value(&world, &built);
    stale(&world, &built, value, || {
        world.dbs[0].pull(&world.dbs[2]);
        assert_eq!(sides(), 3);
    });
}

#[test]
fn a_token_is_stale_after_a_current_value_changed() {
    let world = World::new(2);
    let built = world.field(0);
    let value = other_value(&world, &built);
    stale(&world, &built, value, || {
        world.dbs[0].edit_at(
            now_ms(),
            &world.admins[0],
            "Customer",
            &built.scope_id,
            "lastname",
            "Renamed",
        );
    });
}

/// A second batch of the shortage's product, with `quantity` units.
fn second_batch(world: &World, built: &Built, quantity: i32) -> String {
    let product: String = world.dbs[0].value("ProductBatch", &built.scope_id, "productId");
    let input = ProductBatchInput {
        id: None,
        product_id: Some(product),
        name: None,
        description: None,
        unit_price: Some(PRICE),
        is_expirable: Some(false),
        quantity,
        production_date: None,
        expiration_date: None,
        user_id: world.admins[0].clone(),
        note: None,
    };
    let batch = products::create(&world.dbs[0], &world.inventories[0], &input)
        .unwrap()
        .id;
    assert_ne!(batch, built.scope_id);
    batch
}

#[test]
fn a_token_is_stale_after_another_batch_got_stock() {
    let (world, built, _) = shortage();
    let part = json!({"how": "handed_over", "batchId": built.scope_id, "units": 20});
    stale(
        &world,
        &built,
        json!({"kind": "cover", "parts": [part]}),
        || {
            second_batch(&world, &built, 5);
        },
    );
}

/// The shortage's first sale as normal work would edit it, at `price` for a unit.
fn edit_sale(world: &World, sale: &str, price: f64) {
    let replica = &world.dbs[0];
    let (customer, product, quantity): (String, String, i32) = replica
        .query_row(
            "SELECT s.customerId, i.productId, SUM(i.quantity) FROM Sale s
             JOIN SaleItem i ON i.saleId = s.id WHERE s.id = ?1",
            [sale],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let input = SaleInput {
        user_id: world.admins[0].clone(),
        customer_id: Some(customer),
        date: replica.value("Sale", sale, "date"),
        pay_due_date: DUE.to_owned(),
        paid_amount: replica.value("Sale", sale, "paidAmount"),
        discount: None,
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: product,
            quantity,
            unit_price: price,
        }],
    };
    sales::update_with_items(replica, &world.inventories[0], sale, &input).unwrap();
}

#[test]
fn a_token_is_stale_after_a_sale_total_changed() {
    let (world, built, sales) = shortage();
    let part = json!({"how": "handed_over", "batchId": built.scope_id, "units": 20});
    stale(
        &world,
        &built,
        json!({"kind": "cover", "parts": [part]}),
        || {
            edit_sale(&world, &sales[0], PRICE + 1.0);
        },
    );
}

#[test]
fn a_token_is_stale_after_a_paid_amount_changed() {
    let (world, built, sales) = shortage();
    let part = json!({"how": "handed_over", "batchId": built.scope_id, "units": 20});
    stale(
        &world,
        &built,
        json!({"kind": "cover", "parts": [part]}),
        || {
            let payment = SalePaymentInput {
                user_id: world.admins[0].clone(),
                amount: 1.0,
                pay_due_date: DUE.to_owned(),
            };
            sales::update_payment(&world.dbs[0], &sales[0], &payment).unwrap();
        },
    );
}

#[test]
fn a_token_is_stale_after_the_choices_changed() {
    let world = World::new(2);
    let built = world.add_delete(0);
    stale(&world, &built, json!({"kind": "keep"}), || {
        // One more customer that the records could move to.
        world.dbs[0].add_customer(&world.shop(0, 0), "Nour", None);
    });
}

#[test]
fn a_save_of_another_choice_than_previewed_is_refused() {
    let world = World::new(2);
    let built = world.count_correction(0);
    let shown = seen(&world, &built, &json!({"kind": "count", "count": 42}));
    let before = dump(&world.dbs[0]);
    let other = choice(json!({"kind": "count", "count": 43}));

    let saved = save(
        &world.dbs[0],
        &admin(&world),
        &built.id,
        &shown.token,
        &other,
    );

    assert_eq!(saved.unwrap_err().code, ErrorCode::ConflictChanged);
    // The token of the dialog, with no preview, saves nothing.
    let opened = open(&world, &admin(&world), &built).token;
    let entered = choice(json!({"kind": "count", "count": 42}));
    let saved = save(&world.dbs[0], &admin(&world), &built.id, &opened, &entered);
    assert_eq!(saved.unwrap_err().code, ErrorCode::ConflictChanged);
    assert_eq!(dump(&world.dbs[0]), before);
}

#[test]
fn an_admin_demoted_before_saving_is_refused() {
    let world = World::new(2);
    let built = world.items(0);
    let value = keep_side(&world, &built);
    let was_admin = admin(&world);
    let shown = seen(&world, &built, &value);
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[1],
        "User",
        &world.admins[0],
        "role",
        "assistant",
    );
    let before = dump(&world.dbs[0]);

    let saved = save(
        &world.dbs[0],
        &was_admin,
        &built.id,
        &shown.token,
        &choice(value.clone()),
    );

    assert_eq!(saved.unwrap_err().code, ErrorCode::ResolutionNotAllowed);
    let again = see(&world, &built, &shown.token, &value);
    assert_eq!(again.unwrap_err().code, ErrorCode::ResolutionNotAllowed);
    assert_eq!(dump(&world.dbs[0]), before);
}

#[test]
fn what_is_too_large_to_show_is_cut_and_still_saved() {
    let world = World::new(2);
    let customer = world.dbs[0].add_customer(&world.shop(0, 0), "Long", None);
    world.merge();
    let built = {
        let large = ["a".repeat(270 * 1024), "b".repeat(270 * 1024)];
        for (database, address) in large.iter().enumerate() {
            world.dbs[database].edit_at(
                now_ms(),
                &world.admins[database],
                "Customer",
                &customer,
                "address",
                address,
            );
            tick();
        }
        world.merge();
        let id = world.dbs[0]
            .query_row(
                "SELECT id FROM Conflict WHERE scopeId = ?1 AND field = 'address'",
                [&customer],
                |row| row.get(0),
            )
            .unwrap();
        Built {
            id,
            kind: "field",
            record_type: "Customer",
            scope_id: customer.clone(),
            inventory_id: None,
        }
    };
    let value = other_value(&world, &built);
    let shown = seen(&world, &built, &value);

    let entry = save(
        &world.dbs[0],
        &admin(&world),
        &built.id,
        &shown.token,
        &choice(value),
    )
    .unwrap();

    assert!(entry.cut > 0);
    assert!(entry.changes.len() < shown.changes.len());
}

/// Whatever step of a save fails, nothing of it stays.
#[test]
fn a_failure_at_each_step_leaves_nothing() {
    let steps = [
        ("the normal write", "Customer", "UPDATE"),
        ("the change", "Change", "INSERT"),
        ("its touches", "ChangeTouch", "INSERT"),
        ("the field head", "FieldHead", "INSERT"),
        ("the decision", "Decision", "INSERT"),
        ("the conflict", "Conflict", "UPDATE"),
    ];
    let world = World::new(2);
    let built = world.field(0);
    let value = other_value(&world, &built);
    let shown = seen(&world, &built, &value);
    let before = dump(&world.dbs[0]);

    for (step, table, event) in steps {
        world.dbs[0]
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail BEFORE {event} ON \"{table}\"
                 BEGIN SELECT RAISE(ABORT, 'injected'); END"
            ))
            .unwrap();
        let entered = choice(value.clone());
        let saved = save(
            &world.dbs[0],
            &admin(&world),
            &built.id,
            &shown.token,
            &entered,
        );
        world.dbs[0].execute_batch("DROP TRIGGER fail").unwrap();

        assert!(saved.is_err(), "{step} did not fail");
        assert!(world.dbs[0].is_autocommit(), "{step}");
        assert_eq!(dump(&world.dbs[0]), before, "{step}");
    }
    let entered = choice(value);
    save(
        &world.dbs[0],
        &admin(&world),
        &built.id,
        &shown.token,
        &entered,
    )
    .unwrap();
}

/// The choices of a shortage and of an edit that move stock.
const MOVES_STOCK: [(Builder, Entered); 4] = [
    (
        |world| world.shortage(0),
        |world, built| {
            let other = second_batch(world, built, 30);
            let part = json!({"how": "other_batch", "batchId": built.scope_id,
                              "otherBatchId": other, "units": 20});
            json!({"kind": "cover", "parts": [part]})
        },
    ),
    (
        |world| world.shortage(0),
        |world, built| {
            let part = json!({"how": "reduce", "saleId": first_sale(world, built),
                              "batchId": built.scope_id, "units": 20});
            json!({"kind": "cover", "parts": [part]})
        },
    ),
    (
        |world| world.shortage(0),
        |world, built| {
            let part = json!({"how": "cancel", "saleId": first_sale(world, built)});
            json!({"kind": "cover", "parts": [part]})
        },
    ),
    (
        |world| world.items(0),
        |world, built| {
            let product: String = world.dbs[0]
                .query_row(
                    "SELECT productId FROM SaleItem WHERE saleId = ?1",
                    [&built.scope_id],
                    |row| row.get(0),
                )
                .unwrap();
            let line = json!({"productId": product, "quantity": 7, "unitPrice": PRICE});
            json!({"kind": "edit", "lines": [line], "discount": 0.0})
        },
    ),
];

#[test]
fn no_batch_goes_below_zero_at_any_moment() {
    for (build, entered) in CHOICES.into_iter().chain(MOVES_STOCK) {
        let world = World::new(2);
        let built = build(&world);
        let value = entered(&world, &built);
        world.dbs[0]
            .execute_batch(
                "CREATE TEMP TRIGGER below_zero_update AFTER UPDATE ON ProductBatch
                 WHEN NEW.quantity < 0 BEGIN SELECT RAISE(ABORT, 'below zero'); END;
                 CREATE TEMP TRIGGER below_zero_insert AFTER INSERT ON ProductBatch
                 WHEN NEW.quantity < 0 BEGIN SELECT RAISE(ABORT, 'below zero'); END;",
            )
            .unwrap();

        let shown = seen(&world, &built, &value);
        save(
            &world.dbs[0],
            &admin(&world),
            &built.id,
            &shown.token,
            &choice(value),
        )
        .unwrap_or_else(|error| panic!("{}: {error:?}", built.kind));
    }
}

/// The save may take the acting admin's own role, and still returns its entry.
#[test]
fn a_decision_that_demotes_the_one_who_saves_it_returns_its_entry() {
    let world = World::new(2);
    let built = world.last_admin();
    let value = json!({"kind": "promote", "admin": world.assistants[0], "user": world.admins[0]});
    let actor = admin(&world);
    let shown = seen(&world, &built, &value);

    let entry = save(
        &world.dbs[0],
        &actor,
        &built.id,
        &shown.token,
        &choice(value),
    )
    .unwrap();

    assert_eq!(entry.item.choice.as_deref(), Some("promote"));
    let role: String = world.dbs[0].value("User", &world.admins[0], "role");
    assert_eq!(role, "assistant");
}

// ---- what the dialog needs to start an edit and to answer missing units ---------------------------

const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

fn sale_input(shop: &Shop, user: &str, quantity: i32) -> SaleInput {
    SaleInput {
        user_id: user.to_owned(),
        paid_amount: 1.0,
        discount: None,
        date: DATE.to_owned(),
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

/// A sale of 3 from `stock` units, edited to `first` and to `second`, and a sale of `other` units.
fn edited_twice(stock: i32, first: i32, second: i32, other: i32) -> (World, Shop, Built, String) {
    let world = World::new(2);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "lines", stock);
    let sale = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    world.merge();
    for (database, quantity) in [(0, first), (1, second)] {
        let input = sale_input(&shop, &world.admins[database], quantity);
        sales::update_with_items(&world.dbs[database], &place, &sale, &input).unwrap();
        tick();
    }
    world.merge();
    let taking = world.dbs[0].sell_in(&place, &shop, &shop.customer, other);
    world.merge();
    let id = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'items' AND scopeId = ?1",
            [&sale],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built {
        id,
        kind: "items",
        record_type: "Sale",
        scope_id: sale,
        inventory_id: Some(place),
    };
    (world, shop, built, taking)
}

#[test]
fn a_problem_of_missing_units_names_the_sales_that_can_give_them_up() {
    let (world, shop, built, taking) = edited_twice(10, 1, 2, 6);
    let edit = |also: Value| {
        json!({"kind": "edit", "discount": 0.0, "also": also, "lines": [{
            "productId": shop.product, "quantity": 7, "unitPrice": PRICE,
            "isExpirable": null, "productionDate": null, "expirationDate": null,
        }]})
    };

    let short = seen(&world, &built, &edit(Value::Null));

    assert_eq!(short.problems.len(), 1, "{:?}", short.problems);
    let problem = &short.problems[0];
    let found: Vec<_> = problem
        .sales
        .iter()
        .map(|sale| (sale.record_type.as_str(), sale.id.as_str(), sale.amount))
        .collect();
    // Not the sale that the choice itself sets.
    assert_eq!(found, [("Sale", taking.as_str(), Some(6.0))]);
    assert!(!problem.sales[0].title.is_empty());
    assert_eq!(problem.sales[0].date.as_deref(), Some(DATE));
    assert_eq!(problem.sales[0].total, Some(6.0 * PRICE));

    let reduce = json!({"how": "reduce", "saleId": problem.sales[0].id,
        "batchId": problem.record_id, "units": problem.amount as i32});
    let answered = seen(
        &world,
        &built,
        &edit(json!({"money": {}, "cover": [reduce]})),
    );
    assert_eq!(answered.problems, []);
}

#[test]
fn a_kept_side_that_runs_short_names_the_other_sales() {
    let (world, _, built, taking) = edited_twice(5, 1, 5, 3);
    let sides = open(&world, &admin(&world), &built).sides;
    let larger = sides.iter().find(|side| !side.applied).unwrap();

    let short = seen(
        &world,
        &built,
        &json!({"kind": "keep_side", "side": larger.key, "also": null}),
    );

    let sales: Vec<&str> = short
        .problems
        .iter()
        .flat_map(|problem| &problem.sales)
        .map(|sale| sale.id.as_str())
        .collect();
    assert_eq!(sales, [taking.as_str()], "{:?}", short.problems);
}

/// The other batches of a problem are those an answer can draw from: with the stock that the choice
/// itself leaves them.
#[test]
fn a_problem_of_missing_units_names_the_other_batches_that_the_choice_leaves_stock_in() {
    let (world, shop, built, _) = edited_twice(5, 1, 5, 3);
    let input = ProductBatchInput {
        id: None,
        product_id: Some(shop.product.clone()),
        name: None,
        description: None,
        unit_price: Some(PRICE),
        is_expirable: Some(false),
        quantity: 1,
        production_date: None,
        expiration_date: Some("2027-03-01T00:00:00.000Z".to_owned()),
        user_id: world.admins[0].clone(),
        note: None,
    };
    let other = products::create(&world.dbs[0], &world.inventories[0], &input)
        .unwrap()
        .id;
    let listed = |shown: &ResolutionPreview| {
        let [problem] = shown.problems.as_slice() else {
            panic!("one problem: {:?}", shown.problems);
        };
        problem
            .batches
            .iter()
            .map(|batch| {
                (
                    batch.id.clone(),
                    batch.amount,
                    batch.expiration_date.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let sides = open(&world, &admin(&world), &built).sides;
    let larger = sides.iter().find(|side| !side.applied).unwrap();

    // A kept side holds its own batches.
    let kept = seen(
        &world,
        &built,
        &json!({"kind": "keep_side", "side": larger.key, "also": null}),
    );
    assert_eq!(
        listed(&kept),
        [(
            other,
            Some(1.0),
            Some("2027-03-01T00:00:00.000Z".to_owned())
        )]
    );

    // An edit that runs short has taken what the other batch had.
    let edit = json!({"kind": "edit", "discount": 0.0, "also": null, "lines": [{
        "productId": shop.product, "quantity": 7, "unitPrice": PRICE,
        "isExpirable": null, "productionDate": null, "expirationDate": null,
    }]});
    assert_eq!(listed(&seen(&world, &built, &edit)), []);
}

/// A line's product, quantity, price and dates.
type ShownLine<'a> = (&'a str, i32, f64, Option<&'a str>, Option<&'a str>);

fn edit_lines(side: &Side) -> Vec<ShownLine<'_>> {
    side.edit_lines
        .iter()
        .flatten()
        .map(|line| {
            (
                line.product_id.as_str(),
                line.quantity,
                line.unit_price,
                line.production_date.as_deref(),
                line.expiration_date.as_deref(),
            )
        })
        .collect()
}

#[test]
fn the_sides_of_a_sale_carry_the_lines_to_edit() {
    let (world, shop, built, _) = edited_twice(10, 1, 2, 1);
    let found = open(&world, &admin(&world), &built);

    let mut lines: Vec<_> = found.sides.iter().map(edit_lines).collect();
    lines.sort_by_key(|side| side.first().map(|line| line.1));

    let product = shop.product.as_str();
    assert_eq!(
        lines,
        [
            [(product, 1, PRICE, None, None)],
            [(product, 2, PRICE, None, None)]
        ]
    );
}

#[test]
fn the_sides_of_a_purchase_carry_the_dates_of_their_batches() {
    let world = World::new(2);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "dated", 10);
    let purchase = world.dbs[0].buy(&shop, 3);
    world.merge();
    let dates = [
        ("2026-01-01T00:00:00.000Z", "2027-01-01T00:00:00.000Z"),
        ("2026-02-01T00:00:00.000Z", "2027-02-01T00:00:00.000Z"),
    ];
    for (database, (made, expires)) in dates.into_iter().enumerate() {
        let input = PurchaseInput {
            user_id: world.admins[database].clone(),
            paid_amount: 1.0,
            discount: None,
            date: DATE.to_owned(),
            pay_due_date: DUE_DATE.to_owned(),
            provider_id: Some(shop.provider.clone()),
            provider_name: None,
            provider_phone: None,
            provider_address: None,
            products: vec![PurchaseLineInput {
                id: Some(shop.product.clone()),
                name: None,
                is_expirable: Some(true),
                quantity: 3,
                unit_price: PRICE,
                production_date: Some(made.to_owned()),
                expiration_date: Some(expires.to_owned()),
            }],
        };
        purchases::update_with_items(&world.dbs[database], &place, &purchase, &input).unwrap();
        tick();
    }
    world.merge();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'items' AND scopeId = ?1",
            [&purchase],
            |row| row.get(0),
        )
        .unwrap();

    let found = details(&world.dbs[0], &admin(&world), &id).unwrap();

    let mut lines: Vec<_> = found.sides.iter().map(edit_lines).collect();
    lines.sort_by_key(|side| side.first().and_then(|line| line.3));
    let product = shop.product.as_str();
    assert_eq!(
        lines,
        dates.map(|(made, expires)| vec![(product, 3, PRICE, Some(made), Some(expires))])
    );
}
