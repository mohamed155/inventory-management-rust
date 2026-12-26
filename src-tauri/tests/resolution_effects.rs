//! `conflicts::effects` through `sync::resolve::run` (spec 012 T051 to T053): each choice of the format
//! contract is previewed, saved, and exchanged, which also compares the databases and rebuilds each one.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;

use common::sync::{
    assert_converged, converge, envelope, exchange, now_ms, sale_of, tick, Built, Replica, Shop,
    World, PRICE, STOCK,
};
use inventory_management::conflicts::effects::{
    self, AlsoInput, Choice, CoverInput, FieldValue, LineInput, MoneyAnswer, Returned,
};
use inventory_management::conflicts::{history, ProblemCode};
use inventory_management::error::{AppError, ErrorCode};
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::purchases::{write as purchases, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::{write as sales, SaleInput, SaleLineInput, SalePaymentInput};
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::sync::resolve::{self, Mode, Outcome};
use inventory_management::users::password;
use serde_json::{json, Value};

const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

// ---- running a choice ---------------------------------------------------------------------------

fn actor(world: &World) -> Actor {
    acting_user(&world.dbs[0], &world.admins[0]).unwrap()
}

fn run(
    world: &World,
    conflict: &str,
    choice: &Choice,
    token: &str,
    mode: Mode,
) -> Result<Outcome, AppError> {
    resolve::run(
        &world.dbs[0],
        &actor(world),
        conflict,
        token,
        mode,
        |context| effects::apply(context, choice),
    )
}

fn preview(world: &World, conflict: &str, choice: &Choice) -> Result<Outcome, AppError> {
    let token = resolve::token(&world.dbs[0], &actor(world), conflict).unwrap();
    run(world, conflict, choice, &token, Mode::Preview)
}

fn refused(world: &World, built: &Built, choice: &Choice) -> ErrorCode {
    match preview(world, &built.id, choice) {
        Err(error) => error.code,
        Ok(outcome) => panic!("accepted: {outcome:?}"),
    }
}

/// Previews, saves and exchanges one decision of the first database's admin.
fn decide(world: &World, built: &Built, choice: &Choice) -> Outcome {
    let shown = preview(world, &built.id, choice)
        .unwrap_or_else(|error| panic!("preview: {:?} {:?}", error.code, error.internal_detail()));
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    let saved = run(world, &built.id, choice, &shown.token, Mode::Save)
        .unwrap_or_else(|error| panic!("save: {:?} {:?}", error.code, error.internal_detail()));
    assert_eq!(shown.changes, saved.changes);
    let replicas: Vec<_> = world.dbs.iter().collect();
    converge(&replicas);
    assert_converged(&replicas);
    for replica in replicas {
        let state: String = replica.value("Conflict", &built.id, "state");
        assert_eq!(state, "resolved");
        assert_eq!(open(replica), Vec::<String>::new());
    }
    saved
}

fn open(replica: &Replica) -> Vec<String> {
    replica
        .prepare("SELECT type FROM Conflict WHERE state <> 'resolved' ORDER BY type")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

// ---- what the database holds --------------------------------------------------------------------

/// A part of a conflict: the side key, its role and its record.
#[derive(Debug)]
struct Part {
    key: String,
    role: String,
    record_type: String,
    record_id: String,
}

fn parts(replica: &Replica, conflict: &str) -> Vec<Part> {
    replica
        .prepare(
            "SELECT d.deviceId || ':' || p.seq, p.role, p.recordType, p.recordId
             FROM ConflictPart p JOIN Device d ON d.localId = p.device
             JOIN \"Change\" c ON c.device = p.device AND c.seq = p.seq
             WHERE p.conflictId = ?1 AND p.role <> 'involved' ORDER BY c.clockMs, c.counter",
        )
        .unwrap()
        .query_map([conflict], |row| {
            Ok(Part {
                key: row.get(0)?,
                role: row.get(1)?,
                record_type: row.get(2)?,
                record_id: row.get(3)?,
            })
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// The side that database `database` wrote.
fn side_of(world: &World, conflict: &str, database: usize) -> String {
    let device = world.dbs[database].device_id();
    parts(&world.dbs[0], conflict)
        .into_iter()
        .rev()
        .find(|part| part.key.starts_with(&device))
        .expect("a side of that database")
        .key
}

fn records(replica: &Replica, conflict: &str) -> Vec<String> {
    let mut ids: Vec<String> = parts(replica, conflict)
        .into_iter()
        .map(|part| part.record_id)
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn exists(replica: &Replica, table: &str, id: &str) -> bool {
    replica
        .query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM \"{table}\" WHERE id = ?1)"),
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

fn text(replica: &Replica, table: &str, id: &str, column: &str) -> Option<String> {
    replica.value(table, id, column)
}

fn quantity(replica: &Replica, batch: &str) -> i64 {
    replica.value("ProductBatch", batch, "quantity")
}

fn paid(replica: &Replica, sale: &str) -> f64 {
    replica.value("Sale", sale, "paidAmount")
}

/// The `(batch, quantity)` lines of a sale, sorted.
fn lines(replica: &Replica, sale: &str) -> Vec<(String, i64)> {
    let mut lines: Vec<(String, i64)> = replica
        .prepare("SELECT batchId, quantity FROM SaleItem WHERE saleId = ?1")
        .unwrap()
        .query_map([sale], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    lines.sort();
    lines
}

fn sold(lines: &[(&str, i64)]) -> Vec<(String, i64)> {
    let mut lines: Vec<(String, i64)> = lines
        .iter()
        .map(|&(batch, quantity)| (batch.to_owned(), quantity))
        .collect();
    lines.sort();
    lines
}

// ---- choices ------------------------------------------------------------------------------------

fn value(value: &str) -> Choice {
    Choice::Value {
        value: Some(FieldValue::Text(value.to_owned())),
        side: None,
        password: None,
    }
}

fn of_side(side: String) -> Choice {
    Choice::Value {
        value: None,
        side: Some(side),
        password: None,
    }
}

fn keep_side(side: String) -> Choice {
    Choice::KeepSide { side, also: None }
}

fn line(product: &str, quantity: i32) -> LineInput {
    LineInput {
        product_id: product.to_owned(),
        name: None,
        quantity,
        unit_price: PRICE,
        is_expirable: None,
        production_date: None,
        expiration_date: None,
    }
}

fn edit(product: &str, quantity: i32, discount: f64) -> Choice {
    Choice::Edit {
        lines: vec![line(product, quantity)],
        discount,
        also: None,
    }
}

fn cover(parts: Vec<CoverInput>) -> Choice {
    Choice::Cover { parts, also: None }
}

fn handed_over(batch: &str, units: i32) -> CoverInput {
    CoverInput::HandedOver {
        batch_id: batch.to_owned(),
        units,
    }
}

fn other_batch(batch: &str, other: &str, units: i32) -> CoverInput {
    CoverInput::OtherBatch {
        batch_id: batch.to_owned(),
        other_batch_id: other.to_owned(),
        units,
    }
}

fn reduce(sale: &str, batch: &str, units: i32) -> CoverInput {
    CoverInput::Reduce {
        sale_id: sale.to_owned(),
        batch_id: batch.to_owned(),
        units,
    }
}

fn cancel(sale: &str) -> CoverInput {
    CoverInput::Cancel {
        sale_id: sale.to_owned(),
    }
}

fn returned(record: &str) -> AlsoInput {
    AlsoInput {
        money: BTreeMap::from([(record.to_owned(), MoneyAnswer::Returned(Returned::Returned))]),
        cover: Vec::new(),
    }
}

fn sale_product(replica: &Replica, sale: &str) -> String {
    replica
        .query_row(
            "SELECT productId FROM SaleItem WHERE saleId = ?1",
            [sale],
            |row| row.get(0),
        )
        .unwrap()
}

// ---- fields -------------------------------------------------------------------------------------

#[test]
fn a_field_takes_a_sides_value_or_a_new_one() {
    for database in [0, 1] {
        let world = World::new(2);
        let built = world.field(0);
        let side = side_of(&world, &built.id, database);

        decide(&world, &built, &of_side(side));

        let expected = ["Nile St", "Port Rd"][database];
        assert_eq!(
            text(&world.dbs[0], "Customer", &built.scope_id, "address").as_deref(),
            Some(expected)
        );
    }
    let world = World::new(2);
    let built = world.field(0);

    decide(&world, &built, &value("3 New Street"));

    assert_eq!(
        text(&world.dbs[0], "Customer", &built.scope_id, "address").as_deref(),
        Some("3 New Street")
    );
}

#[test]
fn a_field_can_be_emptied() {
    let world = World::new(2);
    let built = world.field(0);

    decide(
        &world,
        &built,
        &Choice::Value {
            value: None,
            side: None,
            password: None,
        },
    );

    assert_eq!(
        text(&world.dbs[0], "Customer", &built.scope_id, "address"),
        None
    );
}

/// Both databases change `column` of one record of `table`.
fn field_conflict(
    world: &World,
    table: &'static str,
    id: &str,
    column: &str,
    values: [&str; 2],
) -> Built {
    for (database, value) in values.into_iter().enumerate() {
        world.dbs[database].edit_at(now_ms(), &world.admins[database], table, id, column, value);
        tick();
    }
    world.merge();
    let conflict = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'field' AND scopeId = ?1 AND state = 'open'",
            [id],
            |row| row.get(0),
        )
        .expect("a field conflict");
    Built {
        id: conflict,
        kind: "field",
        record_type: table,
        scope_id: id.to_owned(),
        inventory_id: None,
    }
}

#[test]
fn a_value_that_normal_work_refuses_is_refused() {
    let world = World::new(2);
    let shop = world.product(0);
    let taken: String = world.dbs[0]
        .query_row(
            "SELECT phone FROM Customer WHERE id = ?1",
            [&world.shops[0].customer],
            |row| row.get(0),
        )
        .unwrap();
    let built = field_conflict(&world, "Customer", &shop.customer, "phone", ["111", "222"]);

    assert_eq!(
        refused(&world, &built, &value(&taken)),
        ErrorCode::PhoneConflict
    );
    decide(&world, &built, &value("333"));
}

#[test]
fn a_product_price_is_a_number() {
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
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'field' AND scopeId = ?1",
            [&shop.product],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built {
        id: conflict,
        kind: "field",
        record_type: "Product",
        scope_id: shop.product.clone(),
        inventory_id: None,
    };
    let price = |number| Choice::Value {
        value: Some(FieldValue::Number(number)),
        side: None,
        password: None,
    };

    assert_eq!(
        refused(&world, &built, &price(-1.0)),
        ErrorCode::PriceBelowZero
    );
    decide(&world, &built, &price(7.5));

    assert_eq!(
        world.dbs[0].value::<f64>("Product", &shop.product, "unitPrice"),
        7.5
    );
}

#[test]
fn a_password_is_one_of_the_two_or_a_new_one_and_never_written_as_typed() {
    for side in [Some(1), None] {
        let world = World::new(2);
        let user = world.assistants[0].clone();
        let built = field_conflict(&world, "User", &user, "password", ["$one", "$two"]);
        let choice = Choice::Value {
            value: None,
            side: side.map(|database| side_of(&world, &built.id, database)),
            password: side.is_none().then(|| "typed secret".to_owned()),
        };

        decide(&world, &built, &choice);

        for replica in &world.dbs {
            let hash = text(replica, "User", &user, "password").unwrap();
            match side {
                Some(_) => assert_eq!(hash, "$two"),
                None => assert!(password::verify("typed secret", &hash).unwrap()),
            }
            for line in replica.lines() {
                assert!(!String::from_utf8_lossy(&line).contains("typed secret"));
            }
        }
    }
}

// ---- deletes ------------------------------------------------------------------------------------

#[test]
fn a_held_delete_is_kept_back_or_made() {
    for delete in [false, true] {
        let world = World::new(2);
        let built = world.edit_delete(0);
        let choice = if delete {
            Choice::Delete {}
        } else {
            Choice::Keep {}
        };

        decide(&world, &built, &choice);

        assert_eq!(exists(&world.dbs[0], "Customer", &built.scope_id), !delete);
    }
}

#[test]
fn a_record_added_to_a_deleted_one_stays_or_moves() {
    let world = World::new(2);
    let built = world.add_delete(0);
    decide(&world, &built, &Choice::Keep {});
    assert!(exists(&world.dbs[0], "Customer", &built.scope_id));

    let world = World::new(2);
    let built = world.add_delete(0);
    let taker = world.shops[0].customer.clone();
    let sale: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Sale WHERE customerId = ?1",
            [&built.scope_id],
            |row| row.get(0),
        )
        .unwrap();

    decide(&world, &built, &Choice::Move { to: taker.clone() });

    assert!(!exists(&world.dbs[0], "Customer", &built.scope_id));
    assert_eq!(
        text(&world.dbs[0], "Sale", &sale, "customerId"),
        Some(taker)
    );
}

#[test]
fn a_move_to_a_customer_that_is_not_offered_is_refused() {
    let world = World::new(2);
    let built = world.add_delete(0);
    let other = world.shops[1].customer.clone();

    assert_eq!(
        refused(&world, &built, &Choice::Move { to: other }),
        ErrorCode::ChoiceNotAvailable
    );
}

// ---- duplicates ---------------------------------------------------------------------------------

#[test]
fn a_duplicate_phone_stays_with_one_customer() {
    for keeper in [0, 1] {
        let world = World::new(2);
        let built = world.duplicate_phone(0);
        let ids = records(&world.dbs[0], &built.id);
        let phone = ids
            .iter()
            .find_map(|id| text(&world.dbs[0], "Customer", id, "phone"))
            .unwrap();
        let (keeper, other) = (ids[keeper].clone(), ids[1 - keeper].clone());
        let assign = |value: Option<&str>| Choice::Assign {
            keeper: keeper.clone(),
            others: BTreeMap::from([(other.clone(), value.map(str::to_owned))]),
        };

        assert_eq!(
            refused(&world, &built, &assign(Some(&phone))),
            ErrorCode::PhoneConflict
        );
        let none = Choice::Assign {
            keeper: keeper.clone(),
            others: BTreeMap::new(),
        };
        assert_eq!(refused(&world, &built, &none), ErrorCode::ChoiceIncomplete);
        decide(&world, &built, &assign(None));

        assert_eq!(
            text(&world.dbs[0], "Customer", &keeper, "phone"),
            Some(phone)
        );
        assert_eq!(text(&world.dbs[0], "Customer", &other, "phone"), None);
    }
}

#[test]
fn a_duplicate_username_stays_with_one_user() {
    for keeper in [0, 1] {
        let world = World::new(2);
        let built = world.duplicate_username();
        let ids = records(&world.dbs[0], &built.id);
        let claimed: String = world.dbs[0]
            .query_row(
                "SELECT claimed FROM SignInBlock WHERE reason = 'username_held'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let (keeper, other) = (ids[keeper].clone(), ids[1 - keeper].clone());
        let choice = Choice::Assign {
            keeper: keeper.clone(),
            others: BTreeMap::from([(other.clone(), Some("someone-else".to_owned()))]),
        };

        decide(&world, &built, &choice);

        assert_eq!(
            text(&world.dbs[0], "User", &keeper, "username"),
            Some(claimed)
        );
        assert_eq!(
            text(&world.dbs[0], "User", &other, "username").as_deref(),
            Some("someone-else")
        );
    }
}

// ---- the last admin and inventory ---------------------------------------------------------------

#[test]
fn the_last_admin_stays() {
    let world = World::new(2);
    let built = world.last_admin();

    decide(&world, &built, &Choice::Keep {});
}

#[test]
fn another_admin_is_promoted_and_the_held_demotion_applies() {
    let world = World::new(2);
    let built = world.last_admin();
    let held = parts(&world.dbs[0], &built.id)
        .into_iter()
        .find(|part| part.role == "held")
        .unwrap()
        .record_id;
    let admin = world.assistants[0].clone();
    let choice = Choice::Promote {
        admin: admin.clone(),
        user: held.clone(),
    };

    decide(&world, &built, &choice);

    assert_eq!(
        text(&world.dbs[0], "User", &admin, "role").unwrap(),
        "admin"
    );
    assert_eq!(
        text(&world.dbs[0], "User", &held, "role").unwrap(),
        "assistant"
    );
}

#[test]
fn a_promotion_can_apply_a_held_delete() {
    let world = World::new(2);
    let [first, second] = [world.admins[0].clone(), world.admins[1].clone()];
    for (database, gone) in [(0, &second), (1, &first)] {
        inventory_management::users::repo::delete(
            &world.dbs[database],
            gone,
            &world.admins[database],
        )
        .unwrap();
        tick();
    }
    world.merge();
    let conflict: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'last_admin'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let held = parts(&world.dbs[0], &conflict)
        .into_iter()
        .find(|part| part.role == "held")
        .unwrap()
        .record_id;
    // The delete of the first admin came later, so it is the one held.
    assert_eq!(held, first);
    let built = Built {
        id: conflict,
        kind: "last_admin",
        record_type: "User",
        scope_id: "User".to_owned(),
        inventory_id: None,
    };
    let choice = Choice::Promote {
        admin: world.assistants[0].clone(),
        user: held,
    };

    decide(&world, &built, &choice);

    assert!(!exists(&world.dbs[0], "User", &first));
}

#[test]
fn the_last_inventory_stays_is_swapped_or_deleted() {
    let world = World::new(2);
    let built = world.last_inventory();
    decide(&world, &built, &Choice::Keep {});
    assert!(exists(&world.dbs[0], "Inventory", &world.inventories[1]));
    assert!(!exists(&world.dbs[0], "Inventory", &world.inventories[0]));

    let world = World::new(2);
    let built = world.last_inventory();
    let [gone, kept] = world.inventories.clone();

    decide(
        &world,
        &built,
        &Choice::Swap {
            inventory: gone.clone(),
        },
    );

    assert!(exists(&world.dbs[0], "Inventory", &gone));
    assert!(!exists(&world.dbs[0], "Inventory", &kept));
    assert!(exists(&world.dbs[0], "Product", &world.shops[0].product));
}

// ---- items and the combined rule ----------------------------------------------------------------

#[test]
fn either_side_of_two_sets_of_lines_is_kept() {
    for database in [0, 1] {
        let world = World::new(2);
        let built = world.items(0);
        let side = side_of(&world, &built.id, database);

        decide(&world, &built, &keep_side(side));

        let quantities: Vec<i64> = lines(&world.dbs[0], &built.scope_id)
            .into_iter()
            .map(|line| line.1)
            .collect();
        assert_eq!(quantities, [[1_i64], [2]][database]);
    }
}

#[test]
fn a_side_that_the_conflict_does_not_hold_is_refused() {
    let world = World::new(2);
    let built = world.items(0);
    let choice = keep_side(format!("{}:999", world.dbs[0].device_id()));

    assert_eq!(
        refused(&world, &built, &choice),
        ErrorCode::ChoiceNotAvailable
    );
    assert_eq!(
        refused(&world, &built, &Choice::Keep {}),
        ErrorCode::ChoiceNotAvailable
    );
}

#[test]
fn a_sale_is_edited_in_an_items_conflict_also_to_what_it_already_holds() {
    let world = World::new(2);
    let built = world.items(0);
    let product = sale_product(&world.dbs[0], &built.scope_id);
    decide(&world, &built, &edit(&product, 4, 0.5));
    assert_eq!(lines(&world.dbs[0], &built.scope_id)[0].1, 4);
    assert_eq!(
        world.dbs[0].value::<f64>("Sale", &built.scope_id, "discount"),
        0.5
    );

    let world = World::new(2);
    let built = world.items(0);
    let product = sale_product(&world.dbs[0], &built.scope_id);
    let now = lines(&world.dbs[0], &built.scope_id)[0].1;

    decide(
        &world,
        &built,
        &edit(&product, i32::try_from(now).unwrap(), 0.0),
    );

    assert_eq!(lines(&world.dbs[0], &built.scope_id)[0].1, now);
}

#[test]
fn an_edit_that_leaves_too_much_paid_needs_the_answer_in_the_same_choice() {
    let world = World::new(2);
    let built = world.items(0);
    let product = sale_product(&world.dbs[0], &built.scope_id);
    let quantity = lines(&world.dbs[0], &built.scope_id)[0].1;
    // The total becomes 0.5, under the 1 that is paid.
    let discount = quantity as f64 * PRICE - 0.5;
    let quantity = i32::try_from(quantity).unwrap();

    let problems = preview(&world, &built.id, &edit(&product, quantity, discount))
        .unwrap()
        .problems;
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].code, ProblemCode::ExtraMoney);

    let choice = Choice::Edit {
        lines: vec![line(&product, quantity)],
        discount,
        also: Some(returned(&built.scope_id)),
    };
    decide(&world, &built, &choice);

    assert_eq!(paid(&world.dbs[0], &built.scope_id), 0.5);
}

#[test]
fn a_combined_rule_is_kept_or_edited() {
    let world = World::new(2);
    let built = world.combined_rule(0);
    decide(&world, &built, &Choice::Keep {});

    let world = World::new(2);
    let built = world.combined_rule(0);
    let product = sale_product(&world.dbs[0], &built.scope_id);

    decide(&world, &built, &edit(&product, 3, 0.0));

    assert_eq!(
        world.dbs[0].value::<f64>("Sale", &built.scope_id, "discount"),
        0.0
    );
}

/// A sale of 3 units of 100 whose lines one database sets to `first` units and the other to `second`.
fn two_lines(stock: i32, first: i32, second: i32) -> (World, Shop, Built) {
    let world = World::new(2);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "lines", stock);
    let sale = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    world.merge();
    for (database, quantity) in [(0, first), (1, second)] {
        let input = sale_input(&shop, &world.admins[database], quantity, 1.0);
        sales::update_with_items(&world.dbs[database], &place, &sale, &input).unwrap();
        tick();
    }
    world.merge();
    let conflict = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'items' AND scopeId = ?1",
            [&sale],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built {
        id: conflict,
        kind: "items",
        record_type: "Sale",
        scope_id: sale,
        inventory_id: Some(place),
    };
    (world, shop, built)
}

fn sale_input(shop: &Shop, user: &str, quantity: i32, paid: f64) -> SaleInput {
    SaleInput {
        user_id: user.to_owned(),
        paid_amount: paid,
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

#[test]
fn keeping_a_side_that_runs_short_takes_the_cover_in_the_same_choice() {
    // 5 units. One side holds 1 of them, the other 5, and 3 of the freed 4 are sold meanwhile.
    let (world, shop, built) = two_lines(5, 1, 5);
    assert_eq!(lines(&world.dbs[0], &built.scope_id)[0].1, 1);
    world.dbs[0].sell_in(&world.inventories[0], &shop, &shop.customer, 3);
    world.merge();
    let side = side_of(&world, &built.id, 1);
    let short = preview(&world, &built.id, &keep_side(side.clone())).unwrap();
    assert_eq!(short.problems.len(), 1, "{:?}", short.problems);
    assert_eq!(short.problems[0].code, ProblemCode::MissingUnits);
    assert_eq!(short.problems[0].amount, 3.0);
    let choice = Choice::KeepSide {
        side,
        also: Some(AlsoInput {
            money: BTreeMap::new(),
            cover: vec![handed_over(&shop.batch, 3)],
        }),
    };

    decide(&world, &built, &choice);

    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
    assert_eq!(lines(&world.dbs[0], &built.scope_id)[0].1, 5);
}

#[test]
fn keeping_a_side_that_costs_less_than_was_paid_takes_the_money_answer() {
    let (world, _, built) = two_lines(100, 4, 1);
    assert_eq!(lines(&world.dbs[0], &built.scope_id)[0].1, 4);
    // Pays everything the sale costs now.
    let payment = SalePaymentInput {
        user_id: world.admins[0].clone(),
        amount: 4.0 * PRICE - 1.0,
        pay_due_date: DUE_DATE.to_owned(),
    };
    sales::update_payment(&world.dbs[0], &built.scope_id, &payment).unwrap();
    world.merge();
    let side = side_of(&world, &built.id, 1);
    let shown = preview(&world, &built.id, &keep_side(side.clone())).unwrap();
    assert_eq!(shown.problems.len(), 1, "{:?}", shown.problems);
    assert_eq!(shown.problems[0].code, ProblemCode::ExtraMoney);
    let choice = Choice::KeepSide {
        side,
        also: Some(returned(&built.scope_id)),
    };

    decide(&world, &built, &choice);

    assert_eq!(paid(&world.dbs[0], &built.scope_id), PRICE);
}

// ---- a purchase ---------------------------------------------------------------------------------

fn purchase_input(shop: &Shop, user: &str, quantity: i32) -> PurchaseInput {
    PurchaseInput {
        user_id: user.to_owned(),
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
            is_expirable: Some(false),
            quantity,
            unit_price: PRICE,
            production_date: None,
            expiration_date: None,
        }],
    }
}

/// A purchase of 5 units that one database edited to 6 and the other to 7.
fn edited_purchase(world: &World) -> (Shop, Built) {
    let place = world.inventories[0].clone();
    let shop = world.product(0);
    let purchase = purchases::create(
        &world.dbs[0],
        &place,
        &purchase_input(&shop, &world.admins[0], 5),
    )
    .unwrap()
    .id;
    world.merge();
    for (database, quantity) in [(0, 6), (1, 7)] {
        let input = purchase_input(&shop, &world.admins[database], quantity);
        purchases::update_with_items(&world.dbs[database], &place, &purchase, &input).unwrap();
        tick();
    }
    world.merge();
    let id = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'items' AND scopeId = ?1",
            [&purchase],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built {
        id,
        kind: "items",
        record_type: "Purchase",
        scope_id: purchase,
        inventory_id: Some(place),
    };
    (shop, built)
}

/// A line of a product that does not exist yet.
fn new_product(name: &str, quantity: i32) -> LineInput {
    LineInput {
        name: Some(name.to_owned()),
        is_expirable: Some(false),
        ..line("", quantity)
    }
}

fn edited_to(lines: Vec<LineInput>) -> Choice {
    Choice::Edit {
        lines,
        discount: 0.0,
        also: None,
    }
}

/// The name, stock and units of each line of a purchase.
fn bought(replica: &Replica, purchase: &str) -> Vec<(String, i64, i64)> {
    replica
        .prepare(
            "SELECT p.name, b.quantity, i.quantity FROM PurchaseItem i
             JOIN Product p ON p.id = i.productId JOIN ProductBatch b ON b.id = i.batchId
             WHERE i.purchaseId = ?1 ORDER BY i.quantity",
        )
        .unwrap()
        .query_map([purchase], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_purchase_is_edited_into_a_new_batch() {
    let world = World::new(2);
    let (shop, built) = edited_purchase(&world);
    let mut dated = line(&shop.product, 8);
    dated.expiration_date = Some("2027-05-05T00:00:00.000Z".to_owned());

    decide(&world, &built, &edited_to(vec![dated]));

    for replica in &world.dbs {
        let (expires, quantity): (String, i64) = replica
            .query_row(
                "SELECT b.expirationDate, b.quantity FROM PurchaseItem i
                 JOIN ProductBatch b ON b.id = i.batchId WHERE i.purchaseId = ?1",
                [&built.scope_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(expires.starts_with("2027-05-05"), "{expires}");
        assert_eq!(quantity, 8);
    }
}

#[test]
fn a_purchase_is_edited_to_add_a_new_product() {
    let world = World::new(2);
    let (shop, built) = edited_purchase(&world);

    decide(
        &world,
        &built,
        &edited_to(vec![line(&shop.product, 8), new_product("Tea", 3)]),
    );

    for replica in &world.dbs {
        let lines = bought(replica, &built.scope_id);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], ("Tea".to_owned(), 3, 3));
        assert_eq!(lines[1].2, 8);
    }
    // The history keeps the name the product had when it was decided (FR-050).
    let entry = || history::details(&world.dbs[0], &actor(&world), &built.id).unwrap();
    let decided = entry();
    assert!(format!("{:?}", decided.values).contains("Tea"));
    let tea: String = world.dbs[0]
        .query_row("SELECT id FROM Product WHERE name = 'Tea'", [], |row| {
            row.get(0)
        })
        .unwrap();
    tick();
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[0],
        "Product",
        &tea,
        "name",
        "Renamed",
    );
    assert_eq!(entry(), decided);
}

#[test]
fn the_same_new_product_decided_on_two_devices_is_made_once() {
    let world = World::new(2);
    let (shop, built) = edited_purchase(&world);
    let choice = edited_to(vec![line(&shop.product, 8), new_product("Tea", 3)]);
    for database in [0, 1] {
        let replica = &world.dbs[database];
        let admin = acting_user(replica, &world.admins[database]).unwrap();
        let go = |token: &str, mode| {
            resolve::run(replica, &admin, &built.id, token, mode, |context| {
                effects::apply(context, &choice)
            })
            .unwrap()
        };
        let token = resolve::token(replica, &admin, &built.id).unwrap();
        let shown = go(&token, Mode::Preview);
        go(&shown.token, Mode::Save);
        tick();
    }

    world.merge();

    for replica in &world.dbs {
        assert_eq!(open(replica), Vec::<String>::new());
        let made: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM Product WHERE name = 'Tea'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(made, 1);
    }
}

/// The decision that does not count keeps its new product, with nothing applied, so that what was
/// done with it since stays readable.
#[test]
fn a_new_product_of_a_disputed_decision_can_be_sold_before_the_others_are_received() {
    let world = World::new(2);
    let (shop, built) = edited_purchase(&world);
    let choices = [
        edit(&shop.product, 9, 0.0),
        edited_to(vec![line(&shop.product, 8), new_product("Tea", 3)]),
    ];
    for (database, choice) in choices.iter().enumerate() {
        let replica = &world.dbs[database];
        let admin = acting_user(replica, &world.admins[database]).unwrap();
        let go = |token: &str, mode| {
            resolve::run(replica, &admin, &built.id, token, mode, |context| {
                effects::apply(context, choice)
            })
            .unwrap()
        };
        let token = resolve::token(replica, &admin, &built.id).unwrap();
        let shown = go(&token, Mode::Preview);
        go(&shown.token, Mode::Save);
        tick();
        replica.user_at(
            now_ms(),
            &world.admins[0],
            &format!("later-{database}"),
            "assistant",
        );
        tick();
    }
    let place = world.inventories[0].clone();
    let product: String = world.dbs[1]
        .query_row("SELECT id FROM Product WHERE name = 'Tea'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let tea = Shop {
        product,
        ..shop.as_user(&world.admins[1])
    };
    world.dbs[1].sell_in(&place, &tea, &tea.customer, 1);

    world.merge();

    for replica in &world.dbs {
        assert!(open(replica).contains(&"resolution".to_owned()));
        assert!(exists(replica, "Product", &tea.product));
    }
}

// ---- counts and money ---------------------------------------------------------------------------

#[test]
fn a_count_is_a_side_or_entered() {
    for database in [0, 1] {
        let world = World::new(2);
        let built = world.count_correction(0);
        let side = side_of(&world, &built.id, database);

        decide(&world, &built, &keep_side(side));

        assert_eq!(quantity(&world.dbs[0], &built.scope_id), [90, 80][database]);
    }
    let world = World::new(2);
    let built = world.count_correction(0);
    assert_eq!(
        refused(&world, &built, &Choice::Count { count: -1 }),
        ErrorCode::InsufficientStock
    );
    decide(&world, &built, &Choice::Count { count: 70 });
    assert_eq!(quantity(&world.dbs[0], &built.scope_id), 70);

    let world = World::new(2);
    let built = world.count_correction(0);
    let now = i32::try_from(quantity(&world.dbs[0], &built.scope_id)).unwrap();
    decide(&world, &built, &Choice::Count { count: now });
}

#[test]
fn a_paid_amount_is_a_side_or_entered() {
    for database in [0, 1] {
        let world = World::new(2);
        let built = world.paid_correction(0);
        let side = side_of(&world, &built.id, database);

        decide(&world, &built, &keep_side(side));

        assert_eq!(paid(&world.dbs[0], &built.scope_id), [3.0, 5.0][database]);
    }
    let world = World::new(2);
    let built = world.paid_correction(0);
    assert_eq!(
        refused(&world, &built, &Choice::Amount { amount: 7.0 }),
        ErrorCode::PaidExceedsTotal
    );
    assert_eq!(
        refused(&world, &built, &Choice::Amount { amount: -1.0 }),
        ErrorCode::PaidBelowZero
    );
    decide(&world, &built, &Choice::Amount { amount: 2.0 });
    assert_eq!(paid(&world.dbs[0], &built.scope_id), 2.0);
}

fn payment_of(replica: &Replica, sale: &str, cents: i64) -> String {
    replica
        .query_row(
            "SELECT id FROM Payment WHERE saleId = ?1 AND amountCents = ?2",
            rusqlite::params![sale, cents],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn extra_money_is_removed_returned_or_taken_by_new_lines() {
    let world = World::new(2);
    let built = world.payment_range(0);
    let small = payment_of(&world.dbs[0], &built.scope_id, 100);
    let large = payment_of(&world.dbs[0], &built.scope_id, 400);
    let remove = |payment: &str| Choice::Remove {
        payments: vec![payment.to_owned()],
    };
    // Removing 1 of 5 leaves 4, above the total of 2.
    assert_eq!(
        refused(&world, &built, &remove(&small)),
        ErrorCode::ChoiceIncomplete
    );
    assert_eq!(
        refused(&world, &built, &remove("nothing")),
        ErrorCode::ChoiceNotAvailable
    );
    decide(&world, &built, &remove(&large));
    assert_eq!(paid(&world.dbs[0], &built.scope_id), 1.0);

    let world = World::new(2);
    let built = world.payment_range(0);
    decide(&world, &built, &Choice::Returned {});
    assert_eq!(paid(&world.dbs[0], &built.scope_id), 2.0);

    let world = World::new(2);
    let built = world.payment_range(0);
    let product = sale_product(&world.dbs[0], &built.scope_id);
    decide(&world, &built, &edit(&product, 3, 0.0));
    assert_eq!(paid(&world.dbs[0], &built.scope_id), 5.0);
}

/// A sale paid -1.00, made as `row_payments_below_zero` of `sync_conflicts.rs` does.
fn below_zero() -> (World, Built) {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = world.product(0);
    let sale = sales::create(
        &world.dbs[0],
        &place,
        &sale_input(&shop, &world.admins[0], 3, 1.0),
    )
    .unwrap()
    .id;
    world.merge();
    let [a, b, c] = [&world.dbs[0], &world.dbs[1], &world.dbs[2]];
    let input = sale_input(&shop, &world.admins[0], 3, 0.0);
    sales::update_with_items(a, &place, &sale, &input).unwrap();
    tick();
    let before = b.lines();
    let payment = SalePaymentInput {
        user_id: world.admins[1].clone(),
        amount: 1.0,
        pay_due_date: DUE_DATE.to_owned(),
    };
    sales::update_payment(b, &sale, &payment).unwrap();
    let altered: Vec<Vec<u8>> = b
        .lines()
        .into_iter()
        .filter(|line| !before.contains(line))
        .map(|line| {
            let mut change = envelope(&line);
            let payment: &mut Value = change["body"]["ops"]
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
    tick();
    assert_eq!(paid(a, &sale), -1.0);
    let conflict = a
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'payment_range' AND scopeId = ?1",
            [&sale],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built {
        id: conflict,
        kind: "payment_range",
        record_type: "Sale",
        scope_id: sale,
        inventory_id: Some(place),
    };
    (world, built)
}

#[test]
fn nothing_is_returned_for_a_paid_amount_below_0() {
    let (world, built) = below_zero();

    assert_eq!(
        refused(&world, &built, &Choice::Returned {}),
        ErrorCode::ChoiceNotAvailable
    );
    let answered = Choice::Edit {
        lines: vec![line(&sale_product(&world.dbs[0], &built.scope_id), 3)],
        discount: 0.0,
        also: Some(returned(&built.scope_id)),
    };
    assert_eq!(
        refused(&world, &built, &answered),
        ErrorCode::ChoiceNotAvailable
    );
}

// ---- shortages ----------------------------------------------------------------------------------

/// A batch of `stock` units that both databases sell `quantity` of at once. Returns the two sales, the
/// later one second.
fn short(stock: i32, quantity: i32) -> (World, Shop, [String; 2], Built) {
    let world = World::new(2);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", stock);
    world.merge();
    let sales = [0, 1].map(|database| {
        let shop = shop.as_user(&world.admins[database]);
        let sale = world.dbs[database].sell_in(&place, &shop, &shop.customer, quantity);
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
    let built = Built {
        id: conflict,
        kind: "shortage",
        record_type: "ProductBatch",
        scope_id: shop.batch.clone(),
        inventory_id: Some(place),
    };
    (world, shop, sales, built)
}

fn second_batch(world: &World, shop: &Shop, units: i32) -> String {
    let id = products::create(
        &world.dbs[0],
        &world.inventories[0],
        &ProductBatchInput {
            id: None,
            product_id: Some(shop.product.clone()),
            name: None,
            description: None,
            unit_price: Some(PRICE),
            is_expirable: Some(false),
            quantity: units,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .unwrap()
    .id;
    world.merge();
    id
}

#[test]
fn goods_handed_over_close_a_shortage() {
    let (world, shop, sales, built) = short(3, 3);

    decide(&world, &built, &cover(vec![handed_over(&shop.batch, 3)]));

    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
    for sale in &sales {
        assert_eq!(lines(&world.dbs[0], sale), sold(&[(&shop.batch, 3)]));
    }
}

#[test]
fn either_sale_is_cancelled_or_reduced() {
    for at in [0, 1] {
        let (world, shop, sales, built) = short(3, 3);

        let outcome = decide(&world, &built, &cover(vec![cancel(&sales[at])]));

        assert!(!exists(&world.dbs[0], "Sale", &sales[at]));
        assert!(outcome.removed_payments > 0.0);
        assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
    }
    // Two sales of 4 of 5 units: 3 are missing.
    let (world, shop, sales, built) = short(5, 4);

    decide(
        &world,
        &built,
        &cover(vec![reduce(&sales[0], &shop.batch, 3)]),
    );

    assert_eq!(lines(&world.dbs[0], &sales[0]), sold(&[(&shop.batch, 1)]));
    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
}

#[test]
fn another_batch_takes_over_units_of_the_short_sale_first() {
    let (world, shop, sales, built) = short(3, 3);
    let other = second_batch(&world, &shop, 10);

    decide(
        &world,
        &built,
        &cover(vec![
            other_batch(&shop.batch, &other, 2),
            handed_over(&shop.batch, 1),
        ]),
    );

    assert_eq!(lines(&world.dbs[0], &sales[0]), sold(&[(&shop.batch, 3)]));
    assert_eq!(
        lines(&world.dbs[0], &sales[1]),
        sold(&[(&shop.batch, 1), (&other, 2)])
    );
    assert_eq!(quantity(&world.dbs[0], &other), 8);
    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
}

#[test]
fn every_way_of_covering_can_be_mixed() {
    let (world, shop, sales, built) = short(3, 3);
    let other = second_batch(&world, &shop, 10);

    decide(
        &world,
        &built,
        &cover(vec![
            reduce(&sales[0], &shop.batch, 1),
            other_batch(&shop.batch, &other, 1),
            handed_over(&shop.batch, 1),
        ]),
    );

    assert_eq!(lines(&world.dbs[0], &sales[0]), sold(&[(&shop.batch, 2)]));
    assert_eq!(
        lines(&world.dbs[0], &sales[1]),
        sold(&[(&shop.batch, 2), (&other, 1)])
    );
    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
}

#[test]
fn a_shortage_without_a_sale_takes_a_pair_of_corrections() {
    // Database 0 sells 60 of 100 and database 1 then counts 10, which took 90 of the 100 it saw.
    let world = World::new(2);
    let shop = world.product(0);
    let place = world.inventories[0].clone();
    world.dbs[0].sell_in(&place, &shop.as_user(&world.admins[0]), &shop.customer, 60);
    tick();
    let count = ProductBatchInput {
        id: Some(shop.batch.clone()),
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
    products::update(&world.dbs[1], &shop.batch, &count).unwrap();
    world.merge();
    let (conflict, units): (String, i32) = world.dbs[0]
        .query_row(
            "SELECT id, units FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
            [&shop.batch],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let held_sale = parts(&world.dbs[0], &conflict)
        .iter()
        .any(|part| part.record_type == "Sale" && part.role == "held");
    let built = Built {
        id: conflict,
        kind: "shortage",
        record_type: "ProductBatch",
        scope_id: shop.batch.clone(),
        inventory_id: Some(place),
    };
    let other = second_batch(&world, &shop, 100);

    decide(
        &world,
        &built,
        &cover(vec![other_batch(&shop.batch, &other, units)]),
    );

    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
    assert_eq!(
        quantity(&world.dbs[0], &other),
        100 - i64::from(units),
        "held sale: {held_sale}"
    );
}

#[test]
fn a_cover_that_is_not_offered_or_adds_up_wrong_is_refused() {
    let (world, shop, sales, built) = short(3, 3);
    let other = second_batch(&world, &shop, 1);
    let code = |parts| refused(&world, &built, &cover(parts));
    let batch = &shop.batch;

    assert_eq!(
        code(vec![handed_over(batch, 2)]),
        ErrorCode::ChoiceIncomplete
    );
    assert_eq!(
        code(vec![handed_over(batch, 4)]),
        ErrorCode::ChoiceNotAvailable
    );
    assert_eq!(
        code(vec![cancel(&sales[0]), handed_over(batch, 1)]),
        ErrorCode::ChoiceNotAvailable
    );
    assert_eq!(
        code(vec![handed_over(&other, 3)]),
        ErrorCode::ChoiceNotAvailable
    );
    assert_eq!(
        code(vec![other_batch(batch, &other, 3)]),
        ErrorCode::InsufficientStock
    );
    assert_eq!(
        code(vec![reduce(&sales[0], batch, 3)]),
        ErrorCode::ChoiceNotAvailable
    );
    assert_eq!(
        code(vec![cancel(&sales[0]), cancel(&sales[0])]),
        ErrorCode::ChoiceNotAvailable
    );
}

// ---- what the review added -----------------------------------------------------------------------

fn state(replica: &Replica, conflict: &str) -> String {
    replica.value("Conflict", conflict, "state")
}

/// Previews and saves a decision that leaves other conflicts open, then exchanges it.
fn decide_among_others(world: &World, built: &Built, choice: &Choice) {
    let shown = preview(world, &built.id, choice)
        .unwrap_or_else(|error| panic!("{:?} {:?}", error.code, error.internal_detail()));
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    run(world, &built.id, choice, &shown.token, Mode::Save).unwrap();
    let replicas: Vec<_> = world.dbs.iter().collect();
    converge(&replicas);
    assert_converged(&replicas);
    for replica in replicas {
        assert_eq!(state(replica, &built.id), "resolved");
    }
}

#[test]
fn a_swap_deletes_the_held_inventory_and_no_later_one() {
    let world = World::new(2);
    let built = world.last_inventory();
    let [gone, held] = world.inventories.clone();
    // One whose id sorts before the held one.
    let later = loop {
        let id = inventories::create(&world.dbs[0], "Later", None, &world.admins[0])
            .unwrap()
            .id;
        if id < held {
            break id;
        }
    };
    world.merge();

    decide(
        &world,
        &built,
        &Choice::Swap {
            inventory: gone.clone(),
        },
    );

    assert!(exists(&world.dbs[0], "Inventory", &gone));
    assert!(exists(&world.dbs[0], "Inventory", &later));
    assert!(!exists(&world.dbs[0], "Inventory", &held));
}

#[test]
fn the_last_inventory_left_is_deleted_once_another_exists() {
    let world = World::new(2);
    let built = world.last_inventory();
    let held = world.inventories[1].clone();
    let later = inventories::create(&world.dbs[0], "Later", None, &world.admins[0])
        .unwrap()
        .id;
    world.merge();

    decide(&world, &built, &Choice::Delete {});

    assert!(exists(&world.dbs[0], "Inventory", &later));
    assert!(!exists(&world.dbs[0], "Inventory", &held));
}

#[test]
fn a_cancel_in_a_kept_side_leaves_an_unrelated_shortage_alone() {
    let (world, shop, built) = two_lines(5, 1, 5);
    let place = world.inventories[0].clone();
    let taking = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    world.merge();
    let other = Shop::stock(&world.dbs[0], &place, &world.admins[0], "other", 1);
    world.merge();
    for database in [0, 1] {
        let shop = other.as_user(&world.admins[database]);
        world.dbs[database].sell_in(&place, &shop, &shop.customer, 1);
        tick();
    }
    world.merge();
    let choice = Choice::KeepSide {
        side: side_of(&world, &built.id, 1),
        also: Some(AlsoInput {
            money: BTreeMap::new(),
            cover: vec![cancel(&taking)],
        }),
    };

    decide_among_others(&world, &built, &choice);

    assert!(!exists(&world.dbs[0], "Sale", &taking));
    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
    assert_eq!(open(&world.dbs[0]), ["shortage"]);
}

/// An edit takes from every batch of the product before it runs short, so no other batch can cover it.
/// Edits the sale to 7 units, with one way of covering what that misses.
fn edit_short(shop: &Shop, cover: CoverInput) -> Choice {
    Choice::Edit {
        lines: vec![line(&shop.product, 7)],
        discount: 0.0,
        also: Some(AlsoInput {
            money: BTreeMap::new(),
            cover: vec![cover],
        }),
    }
}

#[test]
fn an_edit_that_runs_short_takes_every_way_of_covering() {
    // 10 units, 6 of them in another sale: editing to 7 takes more than there are.
    for way in ["handed_over", "reduce", "cancel"] {
        let (world, shop, built) = two_lines(10, 1, 2);
        let place = world.inventories[0].clone();
        let taking = world.dbs[0].sell_in(&place, &shop, &shop.customer, 6);
        world.merge();
        let short = preview(&world, &built.id, &edit(&shop.product, 7, 0.0)).unwrap();
        assert_eq!(short.problems.len(), 1, "{way}: {:?}", short.problems);
        let units = short.problems[0].amount as i32;
        let part = match way {
            "handed_over" => handed_over(&shop.batch, units),
            "reduce" => reduce(&taking, &shop.batch, units),
            _ => cancel(&taking),
        };

        decide(&world, &built, &edit_short(&shop, part));
    }
}

#[test]
fn extra_money_is_answered_by_removing_payments() {
    let (world, _, built) = two_lines(100, 4, 1);
    let payment = SalePaymentInput {
        user_id: world.admins[0].clone(),
        amount: 4.0 * PRICE - 1.0,
        pay_due_date: DUE_DATE.to_owned(),
    };
    sales::update_payment(&world.dbs[0], &built.scope_id, &payment).unwrap();
    world.merge();
    let large = payment_of(
        &world.dbs[0],
        &built.scope_id,
        ((4.0 * PRICE - 1.0) * 100.0) as i64,
    );
    let choice = Choice::KeepSide {
        side: side_of(&world, &built.id, 1),
        also: Some(AlsoInput {
            money: BTreeMap::from([(built.scope_id.clone(), MoneyAnswer::Removed(vec![large]))]),
            cover: Vec::new(),
        }),
    };

    decide(&world, &built, &choice);

    assert_eq!(paid(&world.dbs[0], &built.scope_id), 1.0);
}

#[test]
fn a_cover_takes_the_money_answer_of_a_reduced_sale() {
    let (world, shop, sales_made, built) = short(3, 3);
    let payment = SalePaymentInput {
        user_id: world.admins[0].clone(),
        amount: 3.0 * PRICE - 1.0,
        pay_due_date: DUE_DATE.to_owned(),
    };
    sales::update_payment(&world.dbs[0], &sales_made[0], &payment).unwrap();
    world.merge();
    let parts = vec![
        reduce(&sales_made[0], &shop.batch, 2),
        handed_over(&shop.batch, 1),
    ];
    let shown = preview(&world, &built.id, &cover(parts.clone())).unwrap();
    assert_eq!(shown.problems.len(), 1, "{:?}", shown.problems);
    let choice = Choice::Cover {
        parts,
        also: Some(returned(&sales_made[0])),
    };

    decide(&world, &built, &choice);

    assert_eq!(paid(&world.dbs[0], &sales_made[0]), PRICE);
}

#[test]
fn a_paid_amount_below_0_takes_an_entered_amount() {
    let (world, built) = below_zero();

    let choice = Choice::Amount { amount: 1.0 };
    let shown = preview(&world, &built.id, &choice).unwrap();

    run(&world, &built.id, &choice, &shown.token, Mode::Save).unwrap();

    // Database 1 logged its own payment unaltered, so it is left out.
    let replicas = [&world.dbs[0], &world.dbs[2]];
    converge(&replicas);
    assert_converged(&replicas);
    for replica in replicas {
        assert_eq!(state(replica, &built.id), "resolved");
        assert_eq!(paid(replica, &built.scope_id), 1.0);
    }
}

#[test]
fn the_current_paid_amount_can_be_entered() {
    let world = World::new(2);
    let built = world.paid_correction(0);
    let now = paid(&world.dbs[0], &built.scope_id);

    decide(&world, &built, &Choice::Amount { amount: now });

    assert_eq!(paid(&world.dbs[0], &built.scope_id), now);
}

#[test]
fn a_kept_side_that_runs_short_takes_units_back_and_from_another_batch() {
    let (world, shop, built) = two_lines(5, 1, 5);
    let place = world.inventories[0].clone();
    let taking = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    world.merge();
    let spare = second_batch(&world, &shop, 5);
    let choice = Choice::KeepSide {
        side: side_of(&world, &built.id, 1),
        also: Some(AlsoInput {
            money: BTreeMap::new(),
            cover: vec![
                reduce(&taking, &shop.batch, 2),
                other_batch(&shop.batch, &spare, 1),
            ],
        }),
    };

    decide(&world, &built, &choice);

    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
    assert_eq!(quantity(&world.dbs[0], &spare), 4);
}

// ---- checking again (T075) -----------------------------------------------------------------------

/// A shortage of 3 units settled by `cover`, which the purchase a third database made then explains,
/// so it is to be checked again. The second batch has 5 units before the cover.
struct Checked {
    world: World,
    batch: String,
    second: String,
    built: Built,
}

fn to_check(cover_with: impl Fn(&str, &str) -> CoverInput) -> Checked {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 3);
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
            quantity: 5,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .unwrap()
    .id;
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
    let choice = cover(vec![cover_with(&batch, &second)]);
    let shown = preview(&world, &id, &choice).unwrap();
    run(&world, &id, &choice, &shown.token, Mode::Save).unwrap();
    world.merge();
    let state: String = world.dbs[0].value("Conflict", &id, "state");
    assert_eq!(state, "needs_review");
    let built = Built {
        id,
        kind: "shortage",
        record_type: "ProductBatch",
        scope_id: batch.clone(),
        inventory_id: Some(place),
    };
    Checked {
        world,
        batch,
        second,
        built,
    }
}

fn confirm(counts: &[(&str, i32)]) -> Choice {
    Choice::Confirm {
        counts: counts
            .iter()
            .map(|&(batch, count)| (batch.to_owned(), count))
            .collect(),
    }
}

fn recounts(replica: &Replica, conflict: &str) -> Vec<(String, i64)> {
    replica
        .prepare(
            "SELECT batchId, change FROM StockMovement
             WHERE purpose = 'recount' AND conflictId = ?1 ORDER BY change",
        )
        .unwrap()
        .query_map([conflict], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn confirming_the_counts_as_they_are_records_no_stock() {
    let checked = to_check(|batch, _| handed_over(batch, 3));
    let now = i32::try_from(quantity(&checked.world.dbs[0], &checked.batch)).unwrap();

    decide(
        &checked.world,
        &checked.built,
        &confirm(&[(&checked.batch, now)]),
    );

    assert_eq!(recounts(&checked.world.dbs[0], &checked.built.id), vec![]);
    assert_eq!(
        quantity(&checked.world.dbs[0], &checked.batch),
        i64::from(now)
    );
}

#[test]
fn real_counts_correct_each_batch_the_decision_touched() {
    let checked = to_check(|batch, second| other_batch(batch, second, 3));
    let first = &checked.world.dbs[0];
    let now = i32::try_from(quantity(first, &checked.batch)).unwrap();
    let other = i32::try_from(quantity(first, &checked.second)).unwrap();

    decide(
        &checked.world,
        &checked.built,
        &confirm(&[(&checked.batch, now - 4), (&checked.second, other + 1)]),
    );

    for replica in &checked.world.dbs {
        assert_eq!(
            recounts(replica, &checked.built.id),
            vec![(checked.batch.clone(), -4), (checked.second.clone(), 1)]
        );
        assert_eq!(quantity(replica, &checked.batch), i64::from(now - 4));
        assert_eq!(quantity(replica, &checked.second), i64::from(other + 1));
    }
}

#[test]
fn a_check_counts_exactly_the_batches_the_decision_touched() {
    let checked = to_check(|batch, second| other_batch(batch, second, 3));
    let (batch, second) = (checked.batch.as_str(), checked.second.as_str());
    let refuse = |counts: &[(&str, i32)]| refused(&checked.world, &checked.built, &confirm(counts));

    assert_eq!(refuse(&[]), ErrorCode::ChoiceIncomplete);
    assert_eq!(refuse(&[(batch, 1)]), ErrorCode::ChoiceIncomplete);
    assert_eq!(
        refuse(&[(batch, 1), (second, -1)]),
        ErrorCode::ChoiceNotAvailable
    );
    assert_eq!(
        refuse(&[(batch, 1), (second, 1), ("another", 1)]),
        ErrorCode::ChoiceNotAvailable
    );
}

// ---- two decisions (T074) ------------------------------------------------------------------------

/// Databases 0 and 1 decide `built` differently, database 1 later, and exchange. Returns the dispute.
fn dispute(world: &World, built: &Built, choices: [&Choice; 2]) -> Built {
    for (database, choice) in choices.into_iter().enumerate() {
        let replica = &world.dbs[database];
        let admin = acting_user(replica, &world.admins[database]).unwrap();
        let go = |token: &str, mode| {
            resolve::run(replica, &admin, &built.id, token, mode, |context| {
                effects::apply(context, choice)
            })
            .unwrap()
        };
        let token = resolve::token(replica, &admin, &built.id).unwrap();
        let shown = go(&token, Mode::Preview);
        go(&shown.token, Mode::Save);
        tick();
        // So that what the next database writes is later in agreed order.
        replica.user_at(
            now_ms(),
            &world.admins[0],
            &format!("later-{database}"),
            "assistant",
        );
        tick();
    }
    world.merge();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    Built {
        id,
        kind: "resolution",
        ..built.clone()
    }
}

/// The side of a dispute that applies, or the one that is held.
fn decision(world: &World, built: &Built, role: &str) -> Choice {
    let side = parts(&world.dbs[0], &built.id)
        .into_iter()
        .find(|part| part.role == role)
        .expect("a decision")
        .key;
    Choice::Adopt { side, also: None }
}

fn addresses(world: &World) -> (Built, Built) {
    let original = world.field(0);
    let disputed = dispute(world, &original, [&value("First St"), &value("Second St")]);
    (original, disputed)
}

fn address(replica: &Replica, built: &Built) -> Option<String> {
    text(replica, "Customer", &built.scope_id, "address")
}

#[test]
fn adopting_the_decision_that_applies_settles_the_dispute() {
    let world = World::new(2);
    let (original, disputed) = addresses(&world);
    let choice = decision(&world, &disputed, "applied");

    decide(&world, &disputed, &choice);

    for replica in &world.dbs {
        assert_eq!(address(replica, &original).as_deref(), Some("First St"));
    }
}

#[test]
fn adopting_the_held_decision_applies_it() {
    let world = World::new(2);
    let (original, disputed) = addresses(&world);
    let choice = decision(&world, &disputed, "held");

    decide(&world, &disputed, &choice);

    for replica in &world.dbs {
        assert_eq!(address(replica, &original).as_deref(), Some("Second St"));
    }
}

#[test]
fn only_a_decision_of_the_dispute_can_be_adopted() {
    let world = World::new(2);
    let original = world.field(0);
    // An edit, which is a side of the original and no decision.
    let side = side_of(&world, &original.id, 0);
    let disputed = dispute(&world, &original, [&value("First St"), &value("Second St")]);

    assert_eq!(
        refused(&world, &disputed, &Choice::Adopt { side, also: None }),
        ErrorCode::ChoiceNotAvailable
    );
}

#[test]
fn a_new_value_replaces_both_disputed_ones() {
    let world = World::new(2);
    let (original, disputed) = addresses(&world);

    decide(&world, &disputed, &value("Third St"));

    for replica in &world.dbs {
        assert_eq!(address(replica, &original).as_deref(), Some("Third St"));
    }
}

#[test]
fn a_side_of_the_original_can_still_be_chosen_in_a_dispute() {
    let world = World::new(2);
    let (original, disputed) = addresses(&world);
    let side = side_of(&world, &original.id, 1);

    decide(&world, &disputed, &of_side(side));

    for replica in &world.dbs {
        assert_eq!(address(replica, &original).as_deref(), Some("Port Rd"));
    }
}

#[test]
fn a_new_paid_amount_replaces_both_disputed_ones() {
    let world = World::new(2);
    let original = world.paid_correction(0);
    let amounts = [4.0, 2.0].map(|amount| Choice::Amount { amount });
    let disputed = dispute(&world, &original, [&amounts[0], &amounts[1]]);

    decide(&world, &disputed, &Choice::Amount { amount: 5.0 });

    for replica in &world.dbs {
        assert_eq!(paid(replica, &original.scope_id), 5.0);
    }
}

#[test]
fn a_new_count_replaces_both_disputed_ones() {
    let world = World::new(2);
    let original = world.count_correction(0);
    let counts = [70, 60].map(|count| Choice::Count { count });
    let disputed = dispute(&world, &original, [&counts[0], &counts[1]]);

    decide(&world, &disputed, &Choice::Count { count: 50 });

    for replica in &world.dbs {
        assert_eq!(quantity(replica, &original.scope_id), 50);
    }
}

// ---- adopting a decision that deletes or removes (FR-028) ----------------------------------------

/// Whether saving `adopt` asks to be confirmed.
fn adopt_is_confirmed(world: &World, built: &Built) -> bool {
    let conflict =
        inventory_management::sync::conflicts::conflict(&world.dbs[0], &built.id).unwrap();
    resolve::offered(&world.dbs[0], &actor(world), &conflict)
        .unwrap()
        .into_iter()
        .find(|option| option.kind == "adopt")
        .expect("adopt is offered")
        .confirm
}

/// The preview's counts, as pairs.
fn counted(outcome: &Outcome) -> Vec<(&str, u32)> {
    outcome
        .deletes
        .iter()
        .map(|one| (one.record_type.as_str(), one.count))
        .collect()
}

#[test]
fn adopting_an_edit_asks_for_nothing_to_confirm() {
    let world = World::new(2);
    let (_, disputed) = addresses(&world);

    assert!(!adopt_is_confirmed(&world, &disputed));
}

#[test]
fn an_adopted_delete_is_reported_and_confirmed() {
    let world = World::new(2);
    let original = world.edit_delete(0);
    let disputed = dispute(&world, &original, [&Choice::Keep {}, &Choice::Delete {}]);
    assert!(exists(&world.dbs[0], "Customer", &original.scope_id));
    assert!(adopt_is_confirmed(&world, &disputed));
    let choice = decision(&world, &disputed, "held");

    decide(&world, &disputed, &choice);

    assert!(!exists(&world.dbs[0], "Customer", &original.scope_id));
}

#[test]
fn an_adopted_inventory_delete_counts_what_goes_with_it() {
    let world = World::new(2);
    let branch = inventories::create(&world.dbs[0], "Shed", None, &world.admins[0])
        .unwrap()
        .id;
    world.merge();
    inventories::delete(&world.dbs[0], &branch, &world.admins[0]).unwrap();
    tick();
    world.dbs[1].customer_in(&branch, now_ms(), &world.admins[1], None);
    world.merge();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'add_delete' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let original = Built {
        id,
        kind: "add_delete",
        record_type: "Inventory",
        scope_id: branch.clone(),
        inventory_id: Some(branch.clone()),
    };
    let disputed = dispute(&world, &original, [&Choice::Keep {}, &Choice::Delete {}]);
    assert!(adopt_is_confirmed(&world, &disputed));
    let choice = decision(&world, &disputed, "held");

    let outcome = preview(&world, &disputed.id, &choice).unwrap();
    assert_eq!(counted(&outcome), [("Customer", 1)]);
    let saved = decide(&world, &disputed, &choice);
    assert_eq!(counted(&saved), [("Customer", 1)]);
    assert!(!exists(&world.dbs[0], "Inventory", &branch));
}

#[test]
fn an_adopted_sale_cancel_reports_the_money_that_goes_with_it() {
    let (world, shop, sales, built) = short(3, 3);
    let money = paid(&world.dbs[0], &sales[0]);
    assert!(money > 0.0);
    let disputed = dispute(
        &world,
        &built,
        [
            &cover(vec![handed_over(&shop.batch, 3)]),
            &cover(vec![cancel(&sales[0])]),
        ],
    );
    assert!(adopt_is_confirmed(&world, &disputed));
    let choice = decision(&world, &disputed, "held");

    let outcome = preview(&world, &disputed.id, &choice).unwrap();
    assert_eq!(outcome.removed_payments, money);
    decide(&world, &disputed, &choice);

    assert!(!exists(&world.dbs[0], "Sale", &sales[0]));
}

#[test]
fn an_adopted_payment_removal_reports_the_amount_removed() {
    let world = World::new(2);
    let built = world.payment_range(0);
    let (payment, cents): (String, i64) = world.dbs[0]
        .query_row(
            "SELECT id, amountCents FROM Payment WHERE saleId = ?1 AND amountCents = 400",
            [&built.scope_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let disputed = dispute(
        &world,
        &built,
        [
            &Choice::Returned {},
            &Choice::Remove {
                payments: vec![payment],
            },
        ],
    );
    assert!(adopt_is_confirmed(&world, &disputed));
    let choice = decision(&world, &disputed, "held");

    let outcome = preview(&world, &disputed.id, &choice).unwrap();

    assert_eq!(outcome.removed_payments, cents as f64 / 100.0);
}

// ---- which money an answer may touch (format contract, "also") -----------------------------------

#[test]
fn a_payment_of_a_sale_that_the_choice_leaves_within_its_total_is_not_removed() {
    let (world, shop, sales, built) = short(3, 3);
    let choice = Choice::Cover {
        parts: vec![handed_over(&shop.batch, 3)],
        also: Some(AlsoInput {
            money: BTreeMap::from([(
                sales[0].clone(),
                MoneyAnswer::Removed(vec![payment_of(
                    &world.dbs[0],
                    &sales[0],
                    (paid(&world.dbs[0], &sales[0]) * 100.0).round() as i64,
                )]),
            )]),
            cover: Vec::new(),
        }),
    };

    assert_eq!(
        refused(&world, &built, &choice),
        ErrorCode::ChoiceNotAvailable
    );
}

#[test]
fn money_that_another_conflict_is_about_is_not_answered_by_this_choice() {
    let world = World::new(2);
    let over = world.payment_range(0);
    let built = world.shortage(0);
    let choice = Choice::Cover {
        parts: vec![handed_over(&built.scope_id, 20)],
        also: Some(returned(&over.scope_id)),
    };

    assert_eq!(
        refused(&world, &built, &choice),
        ErrorCode::ChoiceNotAvailable
    );
}

/// What the preview reports can be answered, also while another conflict is about the same money.
#[test]
fn extra_money_that_the_choice_reports_can_be_answered() {
    let world = World::new(2);
    let place = world.inventories[0].clone();
    let shop = world.product(0);
    let input = |quantity: i32, database: usize| SaleInput {
        user_id: world.admins[database].clone(),
        paid_amount: 1.0,
        discount: None,
        date: "2026-06-10T00:00:00.000Z".to_owned(),
        pay_due_date: "2026-06-10T00:00:00.000Z".to_owned(),
        customer_id: Some(shop.customer.clone()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: shop.product.clone(),
            quantity,
            unit_price: 2.0,
        }],
    };
    let [zero, one] = [&world.dbs[0], &world.dbs[1]];
    let sale = sales::create(zero, &place, &input(3, 0)).unwrap().id;
    world.merge();
    // The earlier edit applies, and the payment made beside it is then above its total.
    sales::update_with_items(zero, &place, &sale, &input(1, 0)).unwrap();
    tick();
    sales::update_with_items(one, &place, &sale, &input(2, 1)).unwrap();
    tick();
    let payment = SalePaymentInput {
        user_id: world.admins[1].clone(),
        amount: 3.0,
        pay_due_date: "2026-06-10T00:00:00.000Z".to_owned(),
    };
    sales::update_payment(one, &sale, &payment).unwrap();
    world.merge();
    let admin = actor(&world);
    let id = |kind: &str| -> String {
        zero.query_row(
            "SELECT id FROM Conflict WHERE type = ?1 AND scopeId = ?2 AND state = 'open'",
            [kind, sale.as_str()],
            |row| row.get(0),
        )
        .unwrap()
    };
    let items = id("items");
    id("payment_range");

    let choice = |also| Choice::Edit {
        lines: vec![line(&shop.product, 1)],
        discount: 0.0,
        also,
    };
    let go = |choice: &Choice, token: &str, mode| {
        resolve::run(zero, &admin, &items, token, mode, |context| {
            effects::apply(context, choice)
        })
    };
    let token = resolve::token(zero, &admin, &items).unwrap();
    let shown = go(&choice(None), &token, Mode::Preview).unwrap();
    let reported = shown
        .problems
        .iter()
        .any(|problem| problem.record_id == sale);
    let answered = go(&choice(Some(returned(&sale))), &token, Mode::Preview);

    // Reported and answerable, or neither.
    match answered {
        Ok(answered) => {
            assert!(reported, "{:?}", shown.problems);
            assert!(answered.problems.is_empty(), "{:?}", answered.problems);
        }
        Err(error) => assert!(!reported, "{error:?} {:?}", shown.problems),
    }
}

/// A demotion that the maker had not seen does not undo a decision, nor what it created.
#[test]
fn a_new_product_of_a_decision_made_beside_a_demotion_is_kept() {
    let world = World::new(2);
    let (shop, built) = edited_purchase(&world);
    let replica = &world.dbs[1];
    let admin = acting_user(replica, &world.admins[1]).unwrap();
    let choice = edited_to(vec![line(&shop.product, 8), new_product("Tea", 3)]);
    world.dbs[0].edit_at(
        now_ms(),
        &world.admins[0],
        "User",
        &world.admins[1],
        "role",
        "assistant",
    );
    tick();
    let token = resolve::token(replica, &admin, &built.id).unwrap();
    let go = |token: &str, mode| {
        resolve::run(replica, &admin, &built.id, token, mode, |context| {
            effects::apply(context, &choice)
        })
        .unwrap()
    };
    let shown = go(&token, Mode::Preview);
    go(&shown.token, Mode::Save);
    tick();
    let product: String = replica
        .query_row("SELECT id FROM Product WHERE name = 'Tea'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let tea = Shop {
        product,
        ..shop.as_user(&world.admins[1])
    };
    replica.sell_in(&world.inventories[0], &tea, &tea.customer, 1);

    world.merge();

    let all: Vec<&Replica> = world.dbs.iter().collect();
    common::sync::assert_converged(&all);
    for replica in &world.dbs {
        assert!(exists(replica, "Product", &tea.product));
        // A demotion it had not seen does not make it refused (research R5).
        assert_eq!(open(replica), Vec::<String>::new());
    }
}

// ---- a new decision on a dispute that changes lines ----------------------------------------------

#[test]
fn a_new_edit_on_a_dispute_can_raise_a_quantity() {
    let world = World::new(2);
    let original = world.combined_rule(0);
    let sale = original.scope_id.clone();
    let product: String = world.dbs[0]
        .query_row(
            "SELECT productId FROM SaleItem WHERE saleId = ?1",
            [&sale],
            |row| row.get(0),
        )
        .unwrap();
    let edit = |quantity| Choice::Edit {
        lines: vec![LineInput {
            product_id: product.clone(),
            name: None,
            quantity,
            unit_price: PRICE,
            is_expirable: None,
            production_date: None,
            expiration_date: None,
        }],
        discount: 0.0,
        also: None,
    };
    let disputed = dispute(&world, &original, [&edit(4), &Choice::Keep {}]);

    decide(&world, &disputed, &edit(5));

    for replica in &world.dbs {
        let sold: i64 = replica
            .query_row(
                "SELECT SUM(quantity) FROM SaleItem WHERE saleId = ?1",
                [&sale],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sold, 5);
    }
}

#[test]
fn the_counting_reduction_can_be_made_again_on_a_dispute() {
    let world = World::new(2);
    let original = world.shortage(0);
    let batch = original.scope_id.clone();
    let sale: String = world.dbs[0]
        .query_row(
            "SELECT saleId FROM SaleItem WHERE batchId = ?1 ORDER BY saleId",
            [&batch],
            |row| row.get(0),
        )
        .unwrap();
    let cover = |part| Choice::Cover {
        parts: vec![part],
        also: None,
    };
    let reduce = cover(CoverInput::Reduce {
        sale_id: sale.clone(),
        batch_id: batch.clone(),
        units: 20,
    });
    let handed_over = cover(CoverInput::HandedOver {
        batch_id: batch.clone(),
        units: 20,
    });
    let disputed = dispute(&world, &original, [&reduce, &handed_over]);

    decide(&world, &disputed, &reduce);

    for replica in &world.dbs {
        assert_eq!(lines(replica, &sale), sold(&[(&batch, 40)]));
        assert_eq!(quantity(replica, &batch), 0);
    }
}

// ---- checking a shortage again (FR-047a) ---------------------------------------------------------

/// Two sales of 3 of a batch of 3, settled by `cover` while a purchase of 10 units was not seen, so
/// that it is to be checked again. Returns the world, the conflict, the batch and another batch of the
/// product.
fn settled_then_explained(
    cover: impl FnOnce(&str, &str) -> CoverInput,
) -> (World, String, String, String) {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 3);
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
            quantity: 5,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .unwrap()
    .id;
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
    let conflict: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
            [&batch],
            |row| row.get(0),
        )
        .unwrap();
    let choice = Choice::Cover {
        parts: vec![cover(&batch, &second)],
        also: None,
    };
    let shown = preview(&world, &conflict, &choice).unwrap();
    run(&world, &conflict, &choice, &shown.token, Mode::Save).unwrap();
    tick();
    world.merge();
    for replica in &world.dbs {
        let state: String = replica.value("Conflict", &conflict, "state");
        assert_eq!(state, "needs_review");
    }
    (world, conflict, batch, second)
}

/// The batches `confirm` asks a count of.
fn counted_batches(world: &World, conflict: &str) -> Vec<String> {
    let found = inventory_management::sync::conflicts::conflict(&world.dbs[0], conflict).unwrap();
    let mut batches: Vec<String> = resolve::offered(&world.dbs[0], &actor(world), &found)
        .unwrap()
        .into_iter()
        .find(|option| option.kind == "confirm")
        .expect("confirm is offered")
        .options
        .into_iter()
        .map(|target| target.id)
        .collect();
    batches.sort();
    batches
}

#[test]
fn checking_a_shortage_again_counts_every_batch_the_decision_moved_units_of() {
    // The short sale's units move to the other batch by new lines, not by a correction.
    let (world, conflict, batch, second) =
        settled_then_explained(|batch, second| CoverInput::OtherBatch {
            batch_id: batch.to_owned(),
            other_batch_id: second.to_owned(),
            units: 3,
        });

    let mut expected = vec![batch, second];
    expected.sort();
    assert_eq!(counted_batches(&world, &conflict), expected);
}

#[test]
fn a_shortage_whose_batch_is_gone_can_still_be_confirmed() {
    let (world, conflict, _, _) = settled_then_explained(|batch, _| CoverInput::HandedOver {
        batch_id: batch.to_owned(),
        units: 3,
    });
    inventories::delete(&world.dbs[0], &world.inventories[0], &world.admins[0]).unwrap();
    world.merge();
    assert_eq!(counted_batches(&world, &conflict), Vec::<String>::new());
    let choice = Choice::Confirm {
        counts: BTreeMap::new(),
    };

    let shown = preview(&world, &conflict, &choice)
        .unwrap_or_else(|error| panic!("preview: {:?} {:?}", error.code, error.internal_detail()));
    let saved = run(&world, &conflict, &choice, &shown.token, Mode::Save)
        .unwrap_or_else(|error| panic!("save: {:?} {:?}", error.code, error.internal_detail()));

    world.merge();
    for replica in &world.dbs {
        let state: String = replica.value("Conflict", &conflict, "state");
        assert_eq!(state, "resolved");
    }
    assert_converged(&world.dbs.iter().collect::<Vec<_>>());
    // Its history entry, which names a batch that is gone, can still be read.
    history::details(&world.dbs[0], &actor(&world), &saved.entry.unwrap()).unwrap();
}

/// The choices of a dispute are those of the data without the disputed decisions.
#[test]
fn a_dispute_offers_its_choices_with_the_figures_from_before_the_decisions() {
    let world = World::new(2);
    let original = world.shortage(0);
    let batch = original.scope_id.clone();
    let sale: String = world.dbs[0]
        .query_row(
            "SELECT saleId FROM SaleItem WHERE batchId = ?1 ORDER BY saleId",
            [&batch],
            |row| row.get(0),
        )
        .unwrap();
    let cover = |part| Choice::Cover {
        parts: vec![part],
        also: None,
    };
    let reduce = cover(CoverInput::Reduce {
        sale_id: sale.clone(),
        batch_id: batch.clone(),
        units: 20,
    });
    let handed_over = cover(CoverInput::HandedOver {
        batch_id: batch.clone(),
        units: 20,
    });
    let disputed = dispute(&world, &original, [&reduce, &handed_over]);
    // What applies now already has the reduction of the counting decision.
    assert_eq!(lines(&world.dbs[0], &sale), sold(&[(&batch, 40)]));

    let found =
        inventory_management::sync::conflicts::conflict(&world.dbs[0], &disputed.id).unwrap();
    let units = resolve::offered(&world.dbs[0], &actor(&world), &found)
        .unwrap()
        .into_iter()
        .find(|option| option.kind == "cover")
        .expect("cover is offered")
        .options
        .into_iter()
        .find(|target| target.id == sale)
        .and_then(|target| target.amount);

    assert_eq!(units, Some(60.0));
    assert_eq!(lines(&world.dbs[0], &sale), sold(&[(&batch, 40)]));
}

/// The shortage of [`settled_then_explained`], covered in two ways on databases 0 and 1, and the
/// dispute then settled on database 0 by `settle`, all without the purchase.
fn disputed_then_explained(
    decisions: [fn(&str, &str, &str) -> CoverInput; 2],
    settle: impl FnOnce(&World, &str, &str, &str) -> Choice,
) -> (World, String, String, String) {
    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "short", 3);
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
            quantity: 5,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .unwrap()
    .id;
    world.merge();
    world.dbs[2].buy(&shop, 10);
    tick();
    for database in [0, 1] {
        let shop = shop.as_user(&world.admins[database]);
        world.dbs[database].sell_in(&place, &shop, &shop.customer, 3);
        tick();
    }
    let apart = [&world.dbs[0], &world.dbs[1]];
    converge(&apart);
    let batch = shop.batch.clone();
    let original: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
            [&batch],
            |row| row.get(0),
        )
        .unwrap();
    // Databases 0 and 1 cover it differently, without the purchase.
    let save = |database: usize, conflict: &str, choice: &Choice| {
        let replica = &world.dbs[database];
        let admin = acting_user(replica, &world.admins[database]).unwrap();
        let go = |token: &str, mode| {
            resolve::run(replica, &admin, conflict, token, mode, |context| {
                effects::apply(context, choice)
            })
            .unwrap()
        };
        let token = resolve::token(replica, &admin, conflict).unwrap();
        let shown = go(&token, Mode::Preview);
        go(&shown.token, Mode::Save);
        tick();
    };
    let cover = |part| Choice::Cover {
        parts: vec![part],
        also: None,
    };
    let sale: String = world.dbs[0]
        .query_row("SELECT id FROM Sale ORDER BY id", [], |row| row.get(0))
        .unwrap();
    for (database, part) in decisions.into_iter().enumerate() {
        save(database, &original, &cover(part(&batch, &second, &sale)));
    }
    converge(&apart);
    let dispute: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    save(0, &dispute, &settle(&world, &dispute, &batch, &second));
    world.merge();
    let state: String = world.dbs[0].value("Conflict", &original, "state");
    assert_eq!(state, "needs_review");
    (world, original, batch, second)
}

fn hand_over(batch: &str, _: &str, _: &str) -> CoverInput {
    CoverInput::HandedOver {
        batch_id: batch.to_owned(),
        units: 3,
    }
}

/// A new decision on a dispute records its stock under the dispute, and the shortage it decides about
/// is the one checked again.
#[test]
fn checking_a_shortage_again_counts_the_batches_a_decision_on_its_dispute_moved() {
    let cancel = |_: &str, _: &str, sale: &str| CoverInput::Cancel {
        sale_id: sale.to_owned(),
    };
    let (world, original, batch, second) =
        disputed_then_explained([hand_over, cancel], |_, _, batch, second| Choice::Cover {
            parts: vec![CoverInput::OtherBatch {
                batch_id: batch.to_owned(),
                other_batch_id: second.to_owned(),
                units: 3,
            }],
            also: None,
        });

    let mut expected = vec![batch, second];
    expected.sort();
    assert_eq!(counted_batches(&world, &original), expected);
}

/// The stock rows of a decision that does not count change nothing.
#[test]
fn checking_a_shortage_again_leaves_out_the_batches_of_a_decision_that_does_not_count() {
    let other_batch = |batch: &str, second: &str, _: &str| CoverInput::OtherBatch {
        batch_id: batch.to_owned(),
        other_batch_id: second.to_owned(),
        units: 3,
    };
    let (world, original, batch, _) =
        disputed_then_explained([hand_over, other_batch], |world, dispute, _, _| {
            Choice::Adopt {
                side: side_of(world, dispute, 0),
                also: None,
            }
        });

    assert_eq!(counted_batches(&world, &original), vec![batch]);
}

#[test]
fn an_answer_takes_units_only_from_a_sale_of_a_missing_batch() {
    let (world, shop, built) = two_lines(5, 1, 5);
    let place = world.inventories[0].clone();
    world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    let other = Shop::stock(&world.dbs[0], &place, &world.admins[0], "other", 1);
    let unrelated = world.dbs[0].sell_in(&place, &other, &other.customer, 1);
    world.merge();
    let answered = |side: usize, cover: Vec<CoverInput>| Choice::KeepSide {
        side: side_of(&world, &built.id, side),
        also: Some(AlsoInput {
            money: BTreeMap::new(),
            cover,
        }),
    };

    // 3 units are missing with the second side, and none of them is in the other sale.
    let short = answered(1, vec![handed_over(&shop.batch, 3), cancel(&unrelated)]);
    assert_eq!(
        refused(&world, &built, &short),
        ErrorCode::ChoiceNotAvailable
    );
    // Nothing is missing with the first side.
    let not_short = answered(0, vec![cancel(&unrelated)]);
    assert_eq!(
        refused(&world, &built, &not_short),
        ErrorCode::ChoiceNotAvailable
    );
    assert!(exists(&world.dbs[0], "Sale", &unrelated));
}

#[test]
fn a_new_decision_on_a_dispute_takes_the_answers_it_causes() {
    let (world, shop, built) = two_lines(5, 1, 5);
    let disputed = dispute(
        &world,
        &built,
        [&edit(&shop.product, 1, 0.0), &edit(&shop.product, 2, 0.0)],
    );
    world.dbs[0].sell_in(&world.inventories[0], &shop, &shop.customer, 3);
    world.merge();
    let side = side_of(&world, &built.id, 1);
    let short = preview(&world, &disputed.id, &keep_side(side.clone())).unwrap();
    assert_eq!(short.problems.len(), 1, "{:?}", short.problems);
    let choice = Choice::KeepSide {
        side,
        also: Some(AlsoInput {
            money: BTreeMap::new(),
            cover: vec![handed_over(&shop.batch, short.problems[0].amount as i32)],
        }),
    };

    decide(&world, &disputed, &choice);

    assert_eq!(quantity(&world.dbs[0], &shop.batch), 0);
}

// ---- keeping a side that was edited later (T140) ------------------------------------------------

/// The sale of `built` as its items now are, with one changed: `quantity` and `paid_amount`, by the
/// admin of `database`.
fn edit_sale(world: &World, database: usize, built: &Built, quantity: i32, paid_amount: f64) {
    let replica = &world.dbs[database];
    let column = |sql: &str| {
        replica
            .query_row(sql, [&built.scope_id], |row| row.get::<_, String>(0))
            .unwrap()
    };
    let shop = Shop {
        user: world.admins[database].clone(),
        customer: column("SELECT customerId FROM Sale WHERE id = ?1"),
        provider: String::new(),
        product: column(
            "SELECT b.productId FROM SaleItem i JOIN ProductBatch b ON b.id = i.batchId
             WHERE i.saleId = ?1",
        ),
        batch: String::new(),
    };
    tick();
    let input = SaleInput {
        paid_amount,
        ..sale_of(&shop, &shop.customer, quantity)
    };
    sales::update_with_items(
        replica,
        built.inventory_id.as_deref().unwrap(),
        &built.scope_id,
        &input,
    )
    .unwrap();
    tick();
}

fn count_batch(world: &World, database: usize, built: &Built, quantity: i32) {
    let replica = &world.dbs[database];
    let product: String = replica.value("ProductBatch", &built.scope_id, "productId");
    tick();
    let input = ProductBatchInput {
        id: Some(built.scope_id.clone()),
        product_id: Some(product),
        name: None,
        description: None,
        unit_price: Some(PRICE),
        is_expirable: Some(false),
        quantity,
        production_date: None,
        expiration_date: None,
        user_id: world.admins[database].clone(),
        note: None,
    };
    products::update(replica, &built.scope_id, &input).unwrap();
    tick();
}

/// The quantity of each line, the paid amount and the stock left, of the one sale of `built`.
fn sale_figures(replica: &Replica, built: &Built) -> (Vec<i64>, f64, i64) {
    let lines = lines(replica, &built.scope_id);
    let stock = quantity(replica, &lines[0].0);
    (
        lines.iter().map(|line| line.1).collect(),
        paid(replica, &built.scope_id),
        stock,
    )
}

#[test]
fn a_kept_set_of_lines_applies_as_it_was_after_a_later_edit() {
    for (database, kept) in [(0, 1), (1, 2)] {
        // The later edit changes only the lines, or the paid amount with them.
        for later_paid in [1.0, 4.0] {
            let world = World::new(2);
            let built = world.items(0);
            let side = side_of(&world, &built.id, database);
            edit_sale(&world, 0, &built, 7, later_paid);
            world.merge();

            decide(&world, &built, &keep_side(side));

            assert_eq!(
                sale_figures(&world.dbs[0], &built),
                (vec![kept], 1.0, i64::from(STOCK) - kept),
                "database {database}, paid {later_paid}"
            );
        }
    }
}

#[test]
fn a_kept_count_applies_after_a_later_count() {
    for (database, kept) in [(0, 90), (1, 80)] {
        let world = World::new(2);
        let built = world.count_correction(0);
        let side = side_of(&world, &built.id, database);
        count_batch(&world, 0, &built, 33);
        world.merge();

        decide(&world, &built, &keep_side(side));

        assert_eq!(quantity(&world.dbs[0], &built.scope_id), kept);
    }
}

#[test]
fn a_kept_paid_amount_applies_after_a_later_correction() {
    for (database, kept) in [(0, 3.0), (1, 5.0)] {
        let world = World::new(2);
        let built = world.paid_correction(0);
        let side = side_of(&world, &built.id, database);
        edit_sale(&world, 0, &built, 3, 2.0);
        world.merge();

        decide(&world, &built, &keep_side(side));

        assert_eq!(paid(&world.dbs[0], &built.scope_id), kept);
        assert_eq!(sale_figures(&world.dbs[0], &built).0, [3]);
    }
}

/// An edit made after the decision applies as usual.
#[test]
fn an_edit_after_a_kept_side_applies() {
    let world = World::new(2);
    let built = world.items(0);
    let side = side_of(&world, &built.id, 0);
    edit_sale(&world, 0, &built, 7, 1.0);
    world.merge();
    decide(&world, &built, &keep_side(side));

    edit_sale(&world, 1, &built, 5, 1.0);
    world.merge();

    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        assert_eq!(sale_figures(replica, &built).0, [5]);
        assert_eq!(open(replica), Vec::<String>::new());
    }
}

/// Saves `choice` on database 0 without exchanging it.
fn save_only(world: &World, built: &Built, choice: &Choice) {
    let shown = preview(world, &built.id, choice).unwrap();
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    run(world, &built.id, choice, &shown.token, Mode::Save).unwrap();
}

/// Database 1 edits the sale again, on top of a later edit that the decision then saw and set aside,
/// without knowing of the decision: its edit is held and the conflict opens, so nothing is lost
/// without being shown.
#[test]
fn an_unseen_edit_on_top_of_a_set_aside_edit_opens_the_conflict() {
    let world = World::new(2);
    let built = world.items(0);
    let side = side_of(&world, &built.id, 0);
    edit_sale(&world, 0, &built, 7, 1.0);
    world.merge();
    edit_sale(&world, 1, &built, 9, 1.0);
    save_only(&world, &built, &keep_side(side));
    world.merge();

    for replica in &world.dbs {
        for rebuilt in [false, true] {
            if rebuilt {
                rebuild_all(replica).unwrap();
            }
            assert_eq!(sale_figures(replica, &built).0, [1], "rebuilt {rebuilt}");
            assert_eq!(open(replica), ["items"], "rebuilt {rebuilt}");
        }
    }
    assert_converged(&[&world.dbs[0], &world.dbs[1]]);
}

#[test]
fn an_unseen_count_on_top_of_a_set_aside_count_opens_the_conflict() {
    let world = World::new(2);
    let built = world.count_correction(0);
    let side = side_of(&world, &built.id, 0);
    count_batch(&world, 0, &built, 33);
    world.merge();
    count_batch(&world, 1, &built, 44);
    save_only(&world, &built, &keep_side(side));
    world.merge();

    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        assert_eq!(quantity(replica, &built.scope_id), 90);
        assert_eq!(open(replica), ["count_correction"]);
    }
    assert_converged(&[&world.dbs[0], &world.dbs[1]]);
}

/// An edit made straight on the kept side, without knowing of the decision, is not one that the
/// decision set aside.
#[test]
fn an_unseen_edit_of_the_kept_side_still_applies() {
    let world = World::new(2);
    let built = world.items(0);
    let side = side_of(&world, &built.id, 0);
    edit_sale(&world, 1, &built, 9, 1.0);
    // Database 1 edited on the side that applies, which is that of database 0.
    save_only(&world, &built, &keep_side(side));
    world.merge();

    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        assert_eq!(sale_figures(replica, &built).0, [9]);
    }
    assert_converged(&[&world.dbs[0], &world.dbs[1]]);
}

/// A field is kept by writing its value again, so a later edit gives way to it.
#[test]
fn a_kept_value_of_a_field_applies_after_a_later_edit() {
    for (database, kept) in [(0, "Nile St"), (1, "Port Rd")] {
        let world = World::new(2);
        let built = world.field(0);
        let side = side_of(&world, &built.id, database);
        tick();
        world.dbs[0].edit_at(
            now_ms(),
            &world.admins[0],
            "Customer",
            &built.scope_id,
            "address",
            "Third St",
        );
        world.merge();

        decide(&world, &built, &of_side(side));

        assert_eq!(
            text(&world.dbs[0], "Customer", &built.scope_id, "address").as_deref(),
            Some(kept)
        );
    }
}

/// Two sets of lines, each saved with a paid amount of its own, and then a correction of the paid
/// amount alone, on top of database 0's side.
fn paid_after_items(world: &World) -> (Built, String) {
    // Each side corrects what it paid, together with its lines.
    let shop = world.product(0);
    let place = world.inventories[0].clone();
    let sale = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    world.merge();
    let built = Built {
        id: String::new(),
        kind: "items",
        record_type: "Sale",
        scope_id: sale.clone(),
        inventory_id: Some(place),
    };
    edit_sale(world, 0, &built, 1, 0.5);
    edit_sale(world, 1, &built, 2, 0.75);
    world.merge();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'items' AND scopeId = ?1",
            [&sale],
            |row| row.get(0),
        )
        .unwrap();
    let built = Built { id, ..built };
    let side = side_of(world, &built.id, 0);
    edit_sale(world, 0, &built, 1, 0.25);
    world.merge();
    (built, side)
}

/// The sale's figures on both databases, after exchange and after a rebuild.
fn both_hold(world: &World, built: &Built, lines: i64, paid_amount: f64) {
    for replica in &world.dbs {
        for rebuilt in [false, true] {
            if rebuilt {
                rebuild_all(replica).unwrap();
            }
            let found = sale_figures(replica, built);
            assert_eq!(
                (found.0, found.1),
                (vec![lines], paid_amount),
                "rebuilt {rebuilt}"
            );
        }
    }
    assert_converged(&[&world.dbs[0], &world.dbs[1]]);
}

/// A side applies with the payment it made, so a later correction of it gives way too.
#[test]
fn a_kept_set_of_lines_applies_with_its_payment_after_a_later_correction() {
    let world = World::new(2);
    let (built, side) = paid_after_items(&world);

    save_only(&world, &built, &keep_side(side));
    world.merge();

    both_hold(&world, &built, 1, 0.5);
}

#[test]
fn an_unseen_correction_on_top_of_a_set_aside_one_opens_a_conflict() {
    let world = World::new(2);
    let (built, side) = paid_after_items(&world);
    edit_sale(&world, 1, &built, 1, 0.1);

    save_only(&world, &built, &keep_side(side));
    world.merge();

    both_hold(&world, &built, 1, 0.5);
    for replica in &world.dbs {
        let paid_conflicts: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM Conflict
                 WHERE type = 'paid_correction' AND scopeId = ?1 AND state = 'open'",
                [&built.scope_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(paid_conflicts, 1);
    }
}

/// A sale of 3 that paid 1.0, and its items conflict: database 0 saves 1 unit, which leaves the paid
/// amount, then corrects the paid amount alone once per entry of `corrected`. Database 1 saves 2
/// units with a paid amount of its own. Nothing is exchanged yet, so the conflict has no ID.
fn saves_beside_items(world: &World, corrected: &[f64]) -> Built {
    let shop = world.product(0);
    let place = world.inventories[0].clone();
    let sale = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    world.merge();
    let built = Built {
        id: String::new(),
        kind: "items",
        record_type: "Sale",
        scope_id: sale.clone(),
        inventory_id: Some(place),
    };
    edit_sale(world, 0, &built, 1, 1.0);
    for &amount in corrected {
        edit_sale(world, 0, &built, 1, amount);
    }
    edit_sale(world, 1, &built, 2, 0.75);
    built
}

/// [`saves_beside_items`], exchanged. `before` runs ahead of the exchange.
fn paid_beside_items(world: &World, corrected: &[f64], before: impl Fn(&World, &Built)) -> Built {
    let built = saves_beside_items(world, corrected);
    before(world, &built);
    world.merge();
    let id = items_conflict(&world.dbs[0], &built.scope_id);
    Built { id, ..built }
}

fn items_conflict(replica: &Replica, sale: &str) -> String {
    replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'items' AND scopeId = ?1",
            [sale],
            |row| row.get(0),
        )
        .unwrap()
}

/// The side of the other device that saved lines applies with its payment, so a paid correction made
/// beside it gives way, as one made on top of it does.
#[test]
fn a_kept_set_of_lines_applies_with_its_payment_over_a_correction_made_beside_it() {
    for corrected in [&[0.5][..], &[0.5, 0.25][..]] {
        let world = World::new(2);
        let built = paid_beside_items(&world, corrected, |_, _| {});
        assert_eq!(open(&world.dbs[0]), ["items"]);
        let side = side_of(&world, &built.id, 1);

        decide(&world, &built, &keep_side(side));

        both_hold(&world, &built, 2, 0.75);
        assert_eq!(sale_figures(&world.dbs[0], &built).2, i64::from(STOCK) - 2);
    }
}

#[test]
fn an_unseen_correction_on_top_of_one_set_aside_beside_the_kept_side_opens_a_conflict() {
    let world = World::new(2);
    let built = paid_beside_items(&world, &[0.5], |_, _| {});
    let side = side_of(&world, &built.id, 1);
    edit_sale(&world, 1, &built, 1, 0.1);

    save_only(&world, &built, &keep_side(side));
    world.merge();

    both_hold(&world, &built, 2, 0.75);
    for replica in &world.dbs {
        assert_eq!(open(replica), ["paid_correction"]);
    }
}

#[test]
fn an_unseen_correction_beside_the_kept_side_opens_a_conflict() {
    let world = World::new(3);
    let built = saves_beside_items(&world, &[0.5]);
    // Database 2 corrects the paid amount without having the others' changes, nor they its.
    edit_sale(&world, 2, &built, 3, 0.1);
    exchange(&world.dbs[0], &world.dbs[1]);
    let built = Built {
        id: items_conflict(&world.dbs[0], &built.scope_id),
        ..built
    };
    let side = side_of(&world, &built.id, 1);

    save_only(&world, &built, &keep_side(side));
    world.merge();

    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        assert_eq!(sale_figures(replica, &built).0, [2]);
        assert_eq!(open(replica), ["paid_correction"]);
    }
}

/// Keeping the side that already applied leaves a paid conflict that was there to be decided.
#[test]
fn keeping_the_applied_lines_leaves_an_open_paid_conflict() {
    let world = World::new(2);
    let shop = world.product(0);
    let place = world.inventories[0].clone();
    let sale = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    world.merge();
    let built = Built {
        id: String::new(),
        kind: "items",
        record_type: "Sale",
        scope_id: sale.clone(),
        inventory_id: Some(place),
    };
    edit_sale(&world, 0, &built, 1, 0.75);
    edit_sale(&world, 1, &built, 2, 1.0);
    edit_sale(&world, 1, &built, 2, 0.5);
    world.merge();
    let built = Built {
        id: items_conflict(&world.dbs[0], &sale),
        ..built
    };
    assert_eq!(open(&world.dbs[0]), ["items", "paid_correction"]);
    let side = side_of(&world, &built.id, 0);

    save_only(&world, &built, &keep_side(side));
    world.merge();

    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        assert_eq!(sale_figures(replica, &built).0, [1]);
        assert_eq!(open(replica), ["paid_correction"]);
    }
    assert_converged(&[&world.dbs[0], &world.dbs[1]]);
}

/// Two paid corrections that were already in conflict with each other stay to be decided.
#[test]
fn keeping_a_held_side_leaves_an_open_conflict_of_two_corrections() {
    let world = World::new(3);
    let built = paid_beside_items(&world, &[0.5], |world, built| {
        edit_sale(world, 2, built, 3, 0.1);
    });
    assert_eq!(open(&world.dbs[0]), ["items", "paid_correction"]);
    let side = side_of(&world, &built.id, 1);

    save_only(&world, &built, &keep_side(side));
    world.merge();

    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        assert_eq!(sale_figures(replica, &built).0, [2]);
        assert_eq!(open(replica), ["paid_correction"]);
    }
}

/// The paid correction of the applied lines was already in conflict with one made alone, which keeping
/// the other side does not decide.
#[test]
fn keeping_a_held_side_leaves_the_open_conflict_of_the_applied_sides_correction() {
    let world = World::new(3);
    let shop = world.product(0);
    let place = world.inventories[0].clone();
    let sale = world.dbs[0].sell_in(&place, &shop, &shop.customer, 3);
    world.merge();
    let built = Built {
        id: String::new(),
        kind: "items",
        record_type: "Sale",
        scope_id: sale.clone(),
        inventory_id: Some(place),
    };
    edit_sale(&world, 0, &built, 1, 0.75);
    edit_sale(&world, 1, &built, 2, 0.5);
    edit_sale(&world, 2, &built, 3, 0.1);
    world.merge();
    let built = Built {
        id: items_conflict(&world.dbs[0], &sale),
        ..built
    };
    assert_eq!(open(&world.dbs[0]), ["items", "paid_correction"]);
    let side = side_of(&world, &built.id, 1);

    save_only(&world, &built, &keep_side(side));
    world.merge();

    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        assert_eq!(sale_figures(replica, &built).0, [2]);
        assert_eq!(open(replica), ["paid_correction"]);
    }
}

/// A side saved twice is kept with the payment it made, against a correction made beside the first
/// save, whether the second save paid anew or not.
#[test]
fn a_kept_set_of_lines_saved_twice_applies_over_a_correction_made_beside_it() {
    for (second_paid, paid_amount) in [(0.6, 0.6), (0.75, 0.75)] {
        let world = World::new(2);
        let built = saves_beside_items(&world, &[0.5]);
        edit_sale(&world, 1, &built, 4, second_paid);
        world.merge();
        let built = Built {
            id: items_conflict(&world.dbs[0], &built.scope_id),
            ..built
        };
        let side = side_of(&world, &built.id, 1);

        decide(&world, &built, &keep_side(side));

        both_hold(&world, &built, 4, paid_amount);
        assert_eq!(sale_figures(&world.dbs[0], &built).2, i64::from(STOCK) - 4);
    }
}

/// A paid correction saved between two saves of the items is part of the side.
#[test]
fn a_kept_set_of_lines_keeps_the_correction_saved_between_its_saves() {
    let world = World::new(2);
    let built = saves_beside_items(&world, &[0.5]);
    edit_sale(&world, 1, &built, 2, 0.6);
    edit_sale(&world, 1, &built, 4, 0.6);
    world.merge();
    let built = Built {
        id: items_conflict(&world.dbs[0], &built.scope_id),
        ..built
    };
    let side = side_of(&world, &built.id, 1);

    decide(&world, &built, &keep_side(side));

    both_hold(&world, &built, 4, 0.6);
}

// ---- what a group of equal and adopting decisions had seen (T143, T144) ---------------------------

const KINDS: [&str; 3] = ["items", "count", "paid"];

/// A conflict of `kind` in `databases` databases, and the value of database 0's side.
fn sided(databases: usize, kind: &str) -> (World, Built, i64) {
    let world = World::new(databases);
    let (built, kept) = match kind {
        "items" => (world.items(0), 1),
        "count" => (world.count_correction(0), 90),
        _ => (world.paid_correction(0), 3),
    };
    (world, built, kept)
}

/// A later edit of what the conflict is about, to `value`.
fn later(world: &World, kind: &str, database: usize, built: &Built, value: i32) {
    match kind {
        "items" => edit_sale(world, database, built, value, 1.0),
        "count" => count_batch(world, database, built, value),
        _ => edit_sale(world, database, built, 3, f64::from(value)),
    }
}

fn later_value(kind: &str) -> i32 {
    match kind {
        "items" => 7,
        "count" => 33,
        _ => 2,
    }
}

fn shown_value(replica: &Replica, kind: &str, built: &Built) -> i64 {
    match kind {
        "items" => sale_figures(replica, built).0[0],
        "count" => quantity(replica, &built.scope_id),
        _ => paid(replica, &built.scope_id).round() as i64,
    }
}

/// Saves `choice` on database `database`, after everything so far in agreed order.
fn save_on(world: &World, database: usize, conflict: &str, choice: &Choice) -> Outcome {
    tick();
    let who = acting_user(&world.dbs[database], &world.admins[database]).unwrap();
    let replica = &world.dbs[database];
    let token = resolve::token(replica, &who, conflict).unwrap();
    let go = |token: &str, mode| {
        resolve::run(replica, &who, conflict, token, mode, |context| {
            effects::apply(context, choice)
        })
    };
    let shown = go(&token, Mode::Preview).unwrap();
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    let saved = go(&shown.token, Mode::Save).unwrap();
    assert_eq!(shown.changes, saved.changes);
    tick();
    saved
}

/// Every database shows `value` and `left_open`, after exchange and after a rebuild.
fn all_show(world: &World, kind: &str, built: &Built, value: i64, left_open: &[&str], case: &str) {
    for replica in &world.dbs {
        for rebuilt in [false, true] {
            if rebuilt {
                rebuild_all(replica).unwrap();
            }
            assert_eq!(
                shown_value(replica, kind, built),
                value,
                "{kind} {case} rebuilt {rebuilt}"
            );
            assert_eq!(open(replica), left_open, "{kind} {case} rebuilt {rebuilt}");
        }
    }
    let replicas: Vec<_> = world.dbs.iter().collect();
    assert_converged(&replicas);
}

/// Database 2 receives the changes of databases 0 and 1 in the order `from`, then all exchange.
fn exchange_from(world: &World, from: [usize; 2]) {
    for database in from {
        world.dbs[2].pull(&world.dbs[database]);
    }
    world.merge();
}

#[test]
fn equal_keeps_set_aside_what_either_had_seen() {
    for kind in KINDS {
        for order in ["edit first", "edit between", "aware first"] {
            for from in [[0, 1], [1, 0]] {
                let (world, built, kept) = sided(3, kind);
                let choice = keep_side(side_of(&world, &built.id, 0));
                let edit = || later(&world, kind, 0, &built, later_value(kind));
                let save = |database| {
                    save_on(&world, database, &built.id, &choice);
                };
                match order {
                    "edit first" => {
                        edit();
                        save(1);
                        save(0);
                    }
                    "edit between" => {
                        save(1);
                        edit();
                        save(0);
                    }
                    _ => {
                        edit();
                        save(0);
                        save(1);
                    }
                }
                exchange_from(&world, from);
                all_show(
                    &world,
                    kind,
                    &built,
                    kept,
                    &[],
                    &format!("{order} {from:?}"),
                );
            }
        }
    }
}

#[test]
fn three_equal_keeps_set_aside_what_any_had_seen() {
    for kind in KINDS {
        let (world, built, kept) = sided(3, kind);
        let choice = keep_side(side_of(&world, &built.id, 0));
        save_on(&world, 1, &built.id, &choice);
        later(&world, kind, 0, &built, later_value(kind));
        save_on(&world, 0, &built.id, &choice);
        later(&world, kind, 2, &built, later_value(kind) + 1);
        save_on(&world, 2, &built.id, &choice);
        world.merge();
        all_show(&world, kind, &built, kept, &[], "three");
    }
}

/// The ID of the dispute, and the choice that adopts what database `database` decided.
fn adopting(world: &World, conflict: &str, database: usize) -> (String, Choice) {
    let replica = &world.dbs[0];
    let dispute: String = replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let side: String = replica
        .query_row(
            "SELECT d.deviceId || ':' || x.seq FROM Decision x JOIN Device d ON d.localId = x.device
             WHERE x.conflictId = ?1 AND d.deviceId = ?2",
            [conflict, &world.dbs[database].device_id()],
            |row| row.get(0),
        )
        .unwrap();
    (dispute, Choice::Adopt { side, also: None })
}

#[test]
fn an_adopter_sets_aside_what_it_had_seen() {
    for kind in KINDS {
        for order in ["edit first", "edit between", "other decides first"] {
            let (world, built, kept) = sided(2, kind);
            let side = keep_side(side_of(&world, &built.id, 0));
            let other = keep_side(side_of(&world, &built.id, 1));
            let edit = || later(&world, kind, 0, &built, later_value(kind));
            match order {
                "edit first" => {
                    edit();
                    save_on(&world, 1, &built.id, &side);
                    save_on(&world, 0, &built.id, &other);
                }
                "edit between" => {
                    save_on(&world, 1, &built.id, &side);
                    edit();
                    save_on(&world, 0, &built.id, &other);
                }
                _ => {
                    edit();
                    save_on(&world, 0, &built.id, &other);
                    save_on(&world, 1, &built.id, &side);
                }
            }
            world.merge();
            let (dispute, adopt) = adopting(&world, &built.id, 1);
            let before = shown_value(&world.dbs[0], kind, &built);
            let saved = save_on(&world, 0, &dispute, &adopt);
            assert_eq!(
                saved.changes.is_empty(),
                before == kept,
                "{kind} {order}: {:?}",
                saved.changes
            );
            world.merge();
            all_show(&world, kind, &built, kept, &[], order);
        }
    }
}

/// An edit made after seeing a decision is not one that the adopter's group sets aside.
#[test]
fn an_edit_on_top_of_an_adopted_decision_stays() {
    for kind in KINDS {
        let (world, built, _) = sided(2, kind);
        let side = keep_side(side_of(&world, &built.id, 0));
        let other = keep_side(side_of(&world, &built.id, 1));
        save_on(&world, 1, &built.id, &side);
        save_on(&world, 0, &built.id, &other);
        world.merge();
        later(&world, kind, 0, &built, later_value(kind));
        let (dispute, adopt) = adopting(&world, &built.id, 1);
        save_on(&world, 0, &dispute, &adopt);
        world.merge();
        let value = i64::from(later_value(kind));
        all_show(&world, kind, &built, value, &[], "on top");
    }
}

/// A later edit with a payment, and a paid correction on top of one set aside, which only the second
/// decision had seen.
#[test]
fn equal_keeps_give_way_to_neither_lines_with_a_payment_nor_a_later_correction() {
    let (world, built, _) = sided(2, "items");
    let choice = keep_side(side_of(&world, &built.id, 0));
    save_on(&world, 1, &built.id, &choice);
    edit_sale(&world, 0, &built, 7, 4.0);
    save_on(&world, 0, &built.id, &choice);
    world.merge();
    both_hold(&world, &built, 1, 1.0);
    for replica in &world.dbs {
        assert_eq!(open(replica), Vec::<String>::new());
    }

    let world = World::new(2);
    let (built, side) = paid_after_items(&world);
    let choice = keep_side(side);
    save_on(&world, 1, &built.id, &choice);
    edit_sale(&world, 0, &built, 1, 0.1);
    save_on(&world, 0, &built.id, &choice);
    world.merge();
    both_hold(&world, &built, 1, 0.5);
    for replica in &world.dbs {
        assert_eq!(open(replica), Vec::<String>::new());
    }
}

/// An unseen edit that equals a seen one applies, as it would alone, in both orders.
#[test]
fn an_unseen_edit_equal_to_a_seen_one_applies() {
    for kind in KINDS {
        for seen_first in [true, false] {
            // What each of the two edits again, on top of its own.
            for follow in [None, Some(0), Some(1)] {
                let (world, built, _) = sided(3, kind);
                let choice = keep_side(side_of(&world, &built.id, 0));
                let value = later_value(kind);
                let order = if seen_first { [0, 1] } else { [1, 0] };
                for database in order {
                    later(&world, kind, database, &built, value);
                }
                if let Some(database) = follow {
                    later(&world, kind, database, &built, value + 2);
                }
                save_on(&world, 0, &built.id, &choice);
                exchange_from(&world, order);
                let applies = if follow == Some(1) { value + 2 } else { value };
                let case = format!("seen_first {seen_first} follow {follow:?}");
                all_show(&world, kind, &built, i64::from(applies), &[], &case);
            }
        }
    }
}

#[test]
fn twins_that_one_decision_each_had_seen_are_both_set_aside() {
    for kind in KINDS {
        for first in [0, 1] {
            let (world, built, kept) = sided(2, kind);
            let choice = keep_side(side_of(&world, &built.id, 0));
            later(&world, kind, 0, &built, later_value(kind));
            later(&world, kind, 1, &built, later_value(kind));
            save_on(&world, first, &built.id, &choice);
            save_on(&world, 1 - first, &built.id, &choice);
            world.merge();
            all_show(&world, kind, &built, kept, &[], &format!("first {first}"));
        }
    }
}

/// Each of two equal decisions had seen a different correction beside the side: both give way, and
/// neither alone was in a conflict with the other.
#[test]
fn equal_keeps_give_way_to_the_correction_beside_that_each_had_seen() {
    for order in [[0, 2], [2, 0]] {
        let world = World::new(3);
        let built = saves_beside_items(&world, &[]);
        world.merge();
        let built = Built {
            id: items_conflict(&world.dbs[0], &built.scope_id),
            ..built
        };
        let choice = keep_side(side_of(&world, &built.id, 1));
        edit_sale(&world, 0, &built, 1, 0.5);
        edit_sale(&world, 2, &built, 1, 0.1);
        for database in order {
            save_on(&world, database, &built.id, &choice);
        }
        world.merge();
        for replica in &world.dbs {
            rebuild_all(replica).unwrap();
            let found = sale_figures(replica, &built);
            assert_eq!((found.0, found.1), (vec![2], 0.75), "{order:?}");
            assert_eq!(open(replica), Vec::<String>::new(), "{order:?}");
        }
    }
}

/// The unseen edit that shared a node with a seen one keeps its place in agreed order.
#[test]
fn an_unseen_twin_keeps_its_place_before_a_later_unseen_edit() {
    let (world, built, _) = sided(3, "items");
    let choice = keep_side(side_of(&world, &built.id, 0));
    edit_sale(&world, 0, &built, 7, 1.0);
    edit_sale(&world, 1, &built, 7, 1.0);
    edit_sale(&world, 2, &built, 9, 1.0);
    save_on(&world, 0, &built.id, &choice);
    world.merge();
    all_show(
        &world,
        "items",
        &built,
        7,
        &["items"],
        "twin and a later one",
    );
}

// ---- a claim of the value that the decision had not seen -----------------------------------------

/// Two databases claim a value and database 0 decides who keeps it. The claim of database 2, which
/// has not exchanged yet, is made `third_at` in agreed order: 0 before both, 1 between them, 2 after
/// both and 3 after the decision.
fn a_third_claim(table: &str, keeper_held: bool, third_at: usize) {
    let case = format!("{table} keeper held {keeper_held}, third at {third_at}");
    let (column, conflict_type) = match table {
        "User" => ("username", "duplicate_username"),
        _ => ("phone", "duplicate_phone"),
    };
    let world = World::new(3);
    let value = uuid::Uuid::new_v4().to_string();
    let base = world.dbs[0].lines();
    let claim = |database: usize| {
        let (replica, admin) = (&world.dbs[database], &world.admins[database]);
        let id = match table {
            "User" => replica.user_at(now_ms(), admin, &value, "assistant"),
            _ => replica.customer_in(common::sync::INVENTORY, now_ms(), admin, Some(&value)),
        };
        tick();
        id
    };
    let early = (third_at == 0).then(|| claim(2));
    let first = claim(0);
    let between = (third_at == 1).then(|| claim(2));
    let second = claim(1);
    let after = (third_at == 2).then(|| claim(2));
    converge(&[&world.dbs[0], &world.dbs[1]]);
    tick();
    let open_of_type = |replica: &Replica| -> Vec<String> {
        replica
            .prepare("SELECT id FROM Conflict WHERE type = ?1 AND state = 'open'")
            .unwrap()
            .query_map([conflict_type], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let conflict = open_of_type(&world.dbs[0]).remove(0);
    let (keeper, other) = if keeper_held {
        (second, first)
    } else {
        (first, second)
    };
    let other_value = format!("renamed-{value}");
    save_on(
        &world,
        0,
        &conflict,
        &Choice::Assign {
            keeper: keeper.clone(),
            others: BTreeMap::from([(other.clone(), Some(other_value.clone()))]),
        },
    );
    tick();
    let third = early.or(between).or(after).unwrap_or_else(|| claim(2));
    world.merge();

    let made: Vec<(usize, Vec<u8>)> = world
        .dbs
        .iter()
        .enumerate()
        .flat_map(|(index, db)| {
            db.own_lines()
                .into_iter()
                .filter(|line| !base.contains(line))
                .map(move |line| (index, line))
        })
        .collect();
    assert_eq!(made.len(), 4, "{case}");
    let expected = common::sync::snapshot(&world.dbs[0]);
    for number in 0..24 {
        let mut left: Vec<usize> = (0..4).collect();
        let mut rest = number;
        let fresh = Replica::new_install();
        fresh.receive_lines(&world.dbs[0], &base);
        while !left.is_empty() {
            let (from, line) = &made[left.remove(rest % left.len())];
            rest /= left.len() + 1;
            fresh.receive_lines(&world.dbs[*from], std::slice::from_ref(line));
        }
        assert_eq!(
            common::sync::snapshot(&fresh),
            expected,
            "{case} order {number}"
        );
        rebuild_all(&fresh).unwrap();
        assert_eq!(
            common::sync::snapshot(&fresh),
            expected,
            "{case} order {number} rebuilt"
        );
    }

    let mut again = Vec::new();
    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        again = open_of_type(replica);
        assert_eq!(again.len(), 1, "{case}");
        // The record the first decision gave another value is not asked about again. A held claim
        // made after the decision opens the conflict whole, as any change not seen does.
        let found: std::collections::BTreeSet<String> =
            records(replica, &again[0]).into_iter().collect();
        let asked = [keeper.clone(), third.clone()].into();
        match third_at {
            3 => assert!(found.is_superset(&asked), "{case} {found:?}"),
            _ => assert_eq!(found, asked, "{case}"),
        }
    }

    // Deciding again gives the keeper the value for good.
    let others = records(&world.dbs[0], &again[0])
        .into_iter()
        .filter(|id| *id != keeper)
        .enumerate()
        .map(|(index, id)| {
            let name = (table == "User").then(|| format!("again-{index}-{value}"));
            (id, name)
        })
        .collect();
    let choice = Choice::Assign {
        keeper: keeper.clone(),
        others,
    };
    save_on(&world, 0, &again[0], &choice);
    world.merge();
    for replica in &world.dbs {
        rebuild_all(replica).unwrap();
        assert_eq!(
            text(replica, table, &keeper, column).as_deref(),
            Some(value.as_str()),
            "{case}"
        );
        if third_at != 3 {
            assert_eq!(
                text(replica, table, &other, column).as_deref(),
                Some(other_value.as_str()),
                "{case}"
            );
        }
        assert_eq!(open(replica), Vec::<String>::new(), "{case}");
        let blocked: i64 = replica
            .query_row("SELECT COUNT(*) FROM SignInBlock", [], |row| row.get(0))
            .unwrap();
        assert_eq!(blocked, 0, "{case}");
    }
}

#[test]
fn a_phone_claim_unseen_by_the_decision_keeps_it_open_for_a_held_keeper() {
    for third_at in 0..4 {
        a_third_claim("Customer", true, third_at);
    }
}

#[test]
fn a_phone_claim_unseen_by_the_decision_keeps_it_open_for_a_applied_keeper() {
    for third_at in 0..4 {
        a_third_claim("Customer", false, third_at);
    }
}

#[test]
fn a_username_claim_unseen_by_the_decision_keeps_it_open_for_a_held_keeper() {
    for third_at in 0..4 {
        a_third_claim("User", true, third_at);
    }
}

#[test]
fn a_username_claim_unseen_by_the_decision_keeps_it_open_for_a_applied_keeper() {
    for third_at in 0..4 {
        a_third_claim("User", false, third_at);
    }
}

/// The original shortage is open again beside the dispute, with a sale the dispute never saw. The
/// dialog's count reads what preview and save read: all 30 units missing with the decisions set aside.
#[test]
fn a_shortage_dispute_counts_the_units_that_its_save_covers() {
    use inventory_management::conflicts::view::uncovered_units;

    let world = World::new(3);
    let place = world.inventories[0].clone();
    let shop = Shop::stock(&world.dbs[0], &place, &world.admins[0], "dispute", 100);
    world.merge();
    let sales = [(0, 60), (1, 60), (2, 10)].map(|(database, quantity)| {
        let shop = shop.as_user(&world.admins[database]);
        let sale = world.dbs[database].sell_in(&place, &shop, &shop.customer, quantity);
        tick();
        sale
    });
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let shortage: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
            [&shop.batch],
            |row| row.get(0),
        )
        .unwrap();

    // The first admin says the goods were handed over; the second cancels their sale instead.
    let handed = cover(vec![handed_over(&shop.batch, 20)]);
    let shown = preview(&world, &shortage, &handed).unwrap();
    run(&world, &shortage, &handed, &shown.token, Mode::Save).unwrap();
    tick();
    let second = acting_user(&world.dbs[1], &world.admins[1]).unwrap();
    let cancelled = cover(vec![cancel(&sales[1])]);
    let decide = |token: &str, mode| {
        resolve::run(&world.dbs[1], &second, &shortage, token, mode, |context| {
            effects::apply(context, &cancelled)
        })
        .unwrap()
    };
    let token = resolve::token(&world.dbs[1], &second, &shortage).unwrap();
    let shown = decide(&token, Mode::Preview);
    decide(&shown.token, Mode::Save);
    tick();
    world.merge();
    assert_eq!(open(&world.dbs[0]), ["resolution", "shortage"]);
    let dispute: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state <> 'resolved'",
            [],
            |row| row.get(0),
        )
        .unwrap();

    for (handed, left) in [(0, 30), (10, 20), (20, 10), (30, 0)] {
        let parts = match handed {
            0 => Vec::new(),
            units => vec![handed_over(&shop.batch, units)],
        };
        let choice = cover(parts);
        let counted = uncovered_units(&world.dbs[0], &actor(&world), &dispute, &choice).unwrap();
        assert_eq!(counted, left, "{handed} handed over");
        let accepted = preview(&world, &dispute, &choice).map(|_| ());
        match left {
            0 => assert!(accepted.is_ok(), "{handed} handed over"),
            _ => assert_eq!(
                accepted.map_err(|error| error.code),
                Err(ErrorCode::ChoiceIncomplete),
                "{handed} handed over"
            ),
        }
    }

    let all = cover(vec![handed_over(&shop.batch, 30)]);
    let shown = preview(&world, &dispute, &all).unwrap();
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    run(&world, &dispute, &all, &shown.token, Mode::Save).unwrap();
    world.merge();
    for replica in &world.dbs {
        assert_eq!(open(replica), Vec::<String>::new());
    }
}
