#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T056: resolutions made with `sync::conflicts::resolve` (FR-045, research R5).

mod common;

use std::thread::sleep;
use std::time::Duration;

use common::sync::{assert_converged, converge, now_ms, Replica, Shop, DAY_MS, INVENTORY, PRICE};
use inventory_management::error::ErrorCode;
use inventory_management::sales::{
    write as sale_write, SaleInput, SaleLineInput, SalePaymentInput,
};
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::conflicts::{
    conflict, conflicts, resolve, Conflict, ConflictFilter, FieldChoice, Resolution,
};
use inventory_management::sync::format::Change;
use inventory_management::users::repo as users;
use serde_json::{json, Value};

const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

fn tick() {
    sleep(Duration::from_millis(3));
}

fn shared<const N: usize>() -> ([Replica; N], Shop, i64) {
    let replicas: [Replica; N] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open(&replicas[0], "owner");
    for other in &replicas[1..] {
        other.pull(&replicas[0]);
    }
    tick();
    (replicas, shop, now_ms() + 1_000)
}

fn merge(replicas: &[&Replica]) {
    converge(replicas);
    assert_converged(replicas);
}

fn all(replica: &Replica) -> Vec<Conflict> {
    conflicts(replica, &ConflictFilter::default()).unwrap()
}

fn open(replica: &Replica) -> Vec<Conflict> {
    all(replica)
        .into_iter()
        .filter(|one| one.state == "open")
        .collect()
}

fn only_open(replica: &Replica) -> Conflict {
    let mut found = open(replica);
    assert_eq!(found.len(), 1, "{found:#?}");
    found.remove(0)
}

fn state(replica: &Replica, id: &str) -> String {
    conflict(replica, id).unwrap().state
}

fn held(conflict: &Conflict) -> Vec<Value> {
    conflict
        .parts
        .iter()
        .filter(|part| part.role == "held")
        .filter_map(|part| part.value.clone())
        .collect()
}

fn choose(table: &str, id: &str, column: &str, value: &str) -> Resolution {
    Resolution {
        writes: vec![FieldChoice {
            record_type: table.to_owned(),
            id: id.to_owned(),
            column: column.to_owned(),
            value: json!(value),
        }],
    }
}

fn settle(replica: &Replica, user: &str, id: &str, resolution: &Resolution) {
    tick();
    let actor = acting_user(replica, user).unwrap();
    resolve(replica, &actor, id, resolution).unwrap();
}

/// Makes the next change of `replica` later in agreed order than one change another database made
/// after both had the same changes. The clocks are equal there, however long the test waits.
fn go_second(replica: &Replica, shop: &Shop) {
    replica.add_customer(shop, "later", None);
}

fn text(replica: &Replica, table: &str, id: &str, column: &str) -> Option<String> {
    replica.value(table, id, column)
}

fn address(replica: &Replica, shop: &Shop) -> String {
    text(replica, "Customer", &shop.customer, "address").unwrap()
}

fn set_address(replica: &Replica, at: i64, shop: &Shop, value: &str) {
    replica.edit_at(at, &shop.user, "Customer", &shop.customer, "address", value);
}

/// Two databases with an open conflict on the customer's address: `a` wrote "Nile St" first.
fn address_conflict<const N: usize>() -> ([Replica; N], Shop, i64, String) {
    let (replicas, shop, at) = shared::<N>();
    set_address(&replicas[0], at, &shop, "Nile St");
    set_address(&replicas[1], at + 1, &shop, "Port Rd");
    merge(&[&replicas[0], &replicas[1]]);
    let id = only_open(&replicas[0]).id;
    (replicas, shop, at, id)
}

#[test]
fn the_chosen_value_applies_and_closes_the_conflict_everywhere() {
    let ([a, b], shop, _, id) = address_conflict::<2>();
    let chosen = choose("Customer", &shop.customer, "address", "Port Rd");

    settle(&a, &shop.user, &id, &chosen);
    assert_eq!(address(&a, &shop), "Port Rd");
    assert_eq!(state(&a, &id), "resolved");
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(address(replica, &shop), "Port Rd");
        assert_eq!(state(replica, &id), "resolved");
        assert!(open(replica).is_empty());
    }
}

#[test]
fn only_an_open_conflict_can_be_resolved() {
    let ([a, _b], shop, _, id) = address_conflict::<2>();
    settle(&a, &shop.user, &id, &Resolution::default());
    let lines = a.lines();
    let actor = acting_user(&a, &shop.user).unwrap();

    for other in [id.as_str(), "no-such-conflict"] {
        let error = resolve(&a, &actor, other, &Resolution::default()).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
    }
    assert_eq!(a.lines(), lines);
}

#[test]
fn keeping_and_replacing_on_two_devices_is_a_new_conflict() {
    let ([a, b], shop, _, id) = address_conflict::<2>();

    settle(&a, &shop.user, &id, &Resolution::default());
    let other = choose("Customer", &shop.customer, "address", "Port Rd");
    go_second(&b, &shop);
    settle(&b, &shop.user, &id, &other);
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(address(replica, &shop), "Nile St");
        assert_eq!(state(replica, &id), "resolved");
        let new = only_open(replica);
        assert_eq!(new.conflict_type, "resolution");
        assert_eq!(held(&new), [json!("Port Rd")]);
    }

    // Which can be resolved in turn.
    let new = only_open(&a).id;
    let third = choose("Customer", &shop.customer, "address", "Canal Sq");
    settle(&a, &shop.user, &new, &third);
    merge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(address(replica, &shop), "Canal Sq");
        assert!(open(replica).is_empty(), "{:#?}", open(replica));
    }
}

#[test]
fn the_same_resolution_on_two_devices_is_no_conflict() {
    let ([a, b], shop, _, id) = address_conflict::<2>();
    let chosen = choose("Customer", &shop.customer, "address", "Port Rd");

    settle(&a, &shop.user, &id, &chosen);
    settle(&b, &shop.user, &id, &chosen);
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(address(replica, &shop), "Port Rd");
        assert!(open(replica).is_empty(), "{:#?}", open(replica));
    }
}

#[test]
fn a_resolution_after_a_side_wrote_twice_leaves_nothing_open() {
    let ([a, b], shop, at) = shared::<2>();
    set_address(&a, at, &shop, "Nile St");
    set_address(&a, at + 1, &shop, "Canal Sq");
    set_address(&b, at + 2, &shop, "Port Rd");
    merge(&[&a, &b]);
    let id = only_open(&a).id;

    let chosen = choose("Customer", &shop.customer, "address", "Port Rd");
    settle(&b, &shop.user, &id, &chosen);
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(address(replica, &shop), "Port Rd");
        assert_eq!(state(replica, &id), "resolved");
        assert!(open(replica).is_empty(), "{:#?}", open(replica));
    }
}

#[test]
fn an_unseen_edit_on_a_settled_side_reopens_the_same_conflict() {
    let ([a, b, c], shop, at, id) = address_conflict::<3>();
    c.pull(&a);
    let chosen = choose("Customer", &shop.customer, "address", "Port Rd");
    settle(&a, &shop.user, &id, &chosen);
    set_address(&c, at + 5_000, &shop, "Palm Ave");

    merge(&[&a, &b, &c]);

    for replica in [&a, &b, &c] {
        assert_eq!(address(replica, &shop), "Port Rd");
        let reopened = only_open(replica);
        assert_eq!(reopened.id, id);
        assert!(held(&reopened).contains(&json!("Palm Ave")));
    }
}

/// An edit made knowing of the resolution is an ordinary edit.
#[test]
fn an_edit_after_a_resolution_applies() {
    let ([a, b], shop, at, id) = address_conflict::<2>();
    settle(&a, &shop.user, &id, &Resolution::default());
    merge(&[&a, &b]);

    set_address(&b, at + 5_000, &shop, "Palm Ave");
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(address(replica, &shop), "Palm Ave");
        assert_eq!(state(replica, &id), "resolved");
        assert!(open(replica).is_empty());
    }
}

fn sale_input(shop: &Shop, quantity: i32) -> SaleInput {
    SaleInput {
        user_id: shop.user.clone(),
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

#[test]
fn keeping_the_applied_items_leaves_stock_and_paid_amount_alone() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = a.sell(&shop, 3);
    b.pull(&a);
    tick();
    sale_write::update_with_items(&a, INVENTORY, &sale, &sale_input(&shop, 1)).unwrap();
    tick();
    sale_write::update_with_items(&b, INVENTORY, &sale, &sale_input(&shop, 2)).unwrap();
    merge(&[&a, &b]);
    let id = only_open(&a).id;

    settle(&b, &shop.user, &id, &Resolution::default());
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(state(replica, &id), "resolved");
        assert_eq!(
            replica.value::<i64>("ProductBatch", &shop.batch, "quantity"),
            99
        );
        assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 1.0);
    }
}

#[test]
fn two_resolutions_of_a_duplicate_phone_never_both_apply() {
    let ([a, b], shop, at) = shared::<2>();
    let first = a.customer_at(at, &shop.user, "0300");
    let second = b.customer_at(at + 1, &shop.user, "0300");
    merge(&[&a, &b]);
    let id = only_open(&a).id;

    settle(
        &a,
        &shop.user,
        &id,
        &choose("Customer", &first, "phone", "0301"),
    );
    go_second(&b, &shop);
    settle(
        &b,
        &shop.user,
        &id,
        &choose("Customer", &second, "phone", "0302"),
    );
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(text(replica, "Customer", &first, "phone").unwrap(), "0301");
        assert_ne!(
            text(replica, "Customer", &second, "phone").as_deref(),
            Some("0302")
        );
        assert_eq!(state(replica, &id), "resolved");
        assert_eq!(only_open(replica).conflict_type, "resolution");
    }
}

/// A payment conflict that was resolved, and later fixed by an ordinary edit, was still resolved:
/// without the resolution it would exist.
#[test]
fn a_resolved_payment_conflict_stays_in_the_list() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = a.sell(&shop, 3);
    b.pull(&a);
    tick();
    sale_write::update_with_items(&a, INVENTORY, &sale, &sale_input(&shop, 1)).unwrap();
    tick();
    sale_write::update_payment(
        &b,
        &sale,
        &SalePaymentInput {
            user_id: shop.user.clone(),
            amount: 4.0,
            pay_due_date: DUE_DATE.to_owned(),
        },
    )
    .unwrap();
    merge(&[&a, &b]);
    let id = only_open(&a).id;

    settle(&a, &shop.user, &id, &Resolution::default());
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(state(replica, &id), "resolved");
        // A compressed payload cannot be searched, so the row says it holds a resolution: without
        // that, a later save would replay only part of the log (research R2).
        let flagged: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM \"Change\" WHERE resolves = 1 AND status = 'ready'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(flagged, 1, "made here and received alike");
    }
}

fn add_user(replica: &Replica, by: &str, username: &str, role: &str) -> String {
    users::create(
        replica,
        users::NewUser {
            firstname: username.to_owned(),
            lastname: "Test".to_owned(),
            username: username.to_owned(),
            password: "password-1".to_owned(),
            role: Some(role.to_owned()),
        },
        Some(by),
    )
    .unwrap()
    .id
}

fn set_password(replica: &Replica, by: &str, user: &str, password: &str) {
    users::update(
        replica,
        user,
        users::UserUpdate {
            password: Some(password.to_owned()),
            ..users::UserUpdate::default()
        },
        by,
    )
    .unwrap();
}

fn password_conflict() -> ([Replica; 2], Shop, String, String) {
    let ([a, b], shop, _) = shared::<2>();
    let user = add_user(&a, &shop.user, "sara", "admin");
    b.pull(&a);
    tick();
    set_password(&a, &shop.user, &user, "password-a");
    tick();
    set_password(&b, &shop.user, &user, "password-b");
    merge(&[&a, &b]);
    let id = only_open(&a).id;
    ([a, b], shop, user, id)
}

#[test]
fn a_resolved_password_conflict_lets_the_user_sign_in() {
    let ([a, b], shop, _, id) = password_conflict();
    assert!(users::sign_in(&a, "sara", "password-a").is_err());

    settle(&a, &shop.user, &id, &Resolution::default());
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert!(users::sign_in(replica, "sara", "password-a")
            .unwrap()
            .is_some());
    }
}

/// The t055 gap: a demotion that only the losing resolution made still takes effect.
#[test]
fn a_demotion_held_in_a_resolution_conflict_takes_effect() {
    let ([a, b], shop, user, id) = password_conflict();

    settle(&a, &shop.user, &id, &choose("User", &user, "role", "admin"));
    go_second(&b, &shop);
    settle(
        &b,
        &shop.user,
        &id,
        &choose("User", &user, "role", "assistant"),
    );
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(only_open(replica).conflict_type, "resolution");
        assert_eq!(text(replica, "User", &user, "role").unwrap(), "assistant");
    }

    let new = only_open(&a).id;
    settle(
        &a,
        &shop.user,
        &new,
        &choose("User", &user, "role", "admin"),
    );
    merge(&[&a, &b]);
    for replica in [&a, &b] {
        assert!(open(replica).is_empty(), "{:#?}", open(replica));
        assert_eq!(text(replica, "User", &user, "role").unwrap(), "admin");
    }
}

/// An edit made while the conflict is open extends the side that applies, so that is what is kept.
#[test]
fn keeping_keeps_an_edit_made_while_the_conflict_was_open() {
    let ([a, b], shop, at, id) = address_conflict::<2>();
    set_address(&b, at + DAY_MS, &shop, "Port Said");
    merge(&[&a, &b]);

    settle(&a, &shop.user, &id, &Resolution::default());
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(address(replica, &shop), "Port Said");
        assert!(open(replica).is_empty(), "{:#?}", open(replica));
    }
}

/// The resolution writes a field that no two sides had written, and an edit it had not seen writes it
/// too: that is a conflict like any other (FR-040).
#[test]
fn an_unseen_edit_of_a_field_only_the_resolution_wrote_is_a_conflict() {
    let ([a, b, c], shop, at) = shared::<3>();
    let first = a.customer_at(at, &shop.user, "0300");
    b.customer_at(at + 1, &shop.user, "0300");
    merge(&[&a, &b]);
    let id = only_open(&a).id;
    c.pull(&a);

    settle(
        &a,
        &shop.user,
        &id,
        &choose("Customer", &first, "phone", "0301"),
    );
    c.edit_at(at + 5_000, &shop.user, "Customer", &first, "phone", "0309");
    merge(&[&a, &b, &c]);

    for replica in [&a, &b, &c] {
        assert_eq!(text(replica, "Customer", &first, "phone").unwrap(), "0301");
        let new = only_open(replica);
        assert_eq!(new.conflict_type, "field");
        assert_eq!(held(&new), [json!("0309")]);
    }
}

/// JSON may spell any character as an escape, so the flag comes from the parsed operations and not
/// from the text of the payload.
#[test]
fn a_received_resolution_spelt_with_an_escape_is_still_found() {
    let ([a, b], shop, _, id) = address_conflict::<2>();
    settle(&a, &shop.user, &id, &Resolution::default());
    let before = b.lines();
    let escaped: Vec<Vec<u8>> = a
        .lines()
        .into_iter()
        .filter(|line| !before.contains(line))
        .map(|line| {
            let text = String::from_utf8(line).unwrap();
            assert!(text.contains(r#""op":"resolve""#), "{text}");
            text.replace(r#""op":"resolve""#, r#""op":"\u0072esolve""#)
                .into_bytes()
        })
        .collect();

    assert_eq!(b.receive_lines(&a, &escaped).applied, 1);

    let flagged: i64 = b
        .query_row(
            "SELECT COUNT(*) FROM \"Change\" WHERE resolves = 1 AND status = 'ready'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(flagged, 1);
    assert_eq!(state(&b, &id), "resolved");
}

/// The column is never updated, and a newer body may be readable by a later app: a body that cannot be
/// read here counts as one that may resolve, which only costs a full replay.
#[test]
fn a_body_that_cannot_be_read_counts_as_one_that_may_resolve() {
    let replica = Replica::new_install();
    Shop::open(&replica, "owner");
    let line = replica.lines().pop().unwrap();
    let mut envelope: Value = serde_json::from_slice(&line).unwrap();
    assert!(!Change::parse(&line).unwrap().may_resolve());

    envelope["v"] = json!(2);
    envelope["body"] = json!({"ops": [{"op": "something-newer"}]});
    let newer = serde_json::to_vec(&envelope).unwrap();

    assert!(Change::parse(&newer).unwrap().may_resolve());
}

// Resolutions written by hand: `resolve` writes fields only, and format version 1 also carries the
// items of a sale and a delete (spec 12 offers them).

/// What `maker`, a copy of a database, did after `before` of its own changes, as a resolution of
/// `conflict`. An `items` in it replaces every write the conflict is about.
fn as_resolution(maker: &Replica, before: usize, conflict: &Conflict) -> Vec<Vec<u8>> {
    let settles: Vec<Value> = conflict
        .parts
        .iter()
        .map(|part| json!([part.device_id, part.seq]))
        .collect();
    maker.own_lines()[before..]
        .iter()
        .map(|line| {
            let mut change: Value = serde_json::from_slice(line).unwrap();
            let mut ops = change["body"]["ops"].take();
            for op in ops.as_array_mut().unwrap() {
                if op["op"] == "items" {
                    op["replaces"] = json!(settles);
                }
            }
            change["body"]["ops"] = json!([{
                "op": "resolve", "conflictId": conflict.id, "settles": settles, "ops": ops,
            }]);
            serde_json::to_vec(&change).unwrap()
        })
        .collect()
}

fn stock(replica: &Replica, shop: &Shop) -> i64 {
    replica.value("ProductBatch", &shop.batch, "quantity")
}

/// Gives `resolution` to both and checks that it closed the conflict and that they agree.
fn settle_both(a: &Replica, b: &Replica, maker: &Replica, resolution: &[Vec<u8>]) {
    for replica in [a, b] {
        let report = replica.receive_lines(maker, resolution);
        assert_eq!((report.applied, report.rejected), (1, 0));
        assert!(open(replica).is_empty(), "{:#?}", open(replica));
    }
    assert_converged(&[a, b]);
}

#[test]
fn a_resolution_may_apply_the_held_items_of_a_sale() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = a.sell(&shop, 3);
    b.pull(&a);
    tick();
    sale_write::update_with_items(&a, INVENTORY, &sale, &sale_input(&shop, 1)).unwrap();
    tick();
    sale_write::update_with_items(&b, INVENTORY, &sale, &sale_input(&shop, 2)).unwrap();
    merge(&[&a, &b]);
    let conflict = only_open(&a);
    assert_eq!(stock(&a, &shop), 99);

    let maker = a.copy();
    let before = maker.own_lines().len();
    tick();
    sale_write::update_with_items(&maker, INVENTORY, &sale, &sale_input(&shop, 2)).unwrap();
    let resolution = as_resolution(&maker, before, &conflict);
    settle_both(&a, &b, &maker, &resolution);

    for replica in [&a, &b] {
        assert_eq!(state(replica, &conflict.id), "resolved");
        assert_eq!(stock(replica, &shop), 98);
        let sold: i64 = replica
            .query_row(
                "SELECT quantity FROM SaleItem WHERE saleId = ?1",
                [&sale],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sold, 2);
    }
}

#[test]
fn a_resolution_may_apply_a_held_delete() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = a.sell(&shop, 3);
    b.pull(&a);
    tick();
    sale_write::update_with_items(&a, INVENTORY, &sale, &sale_input(&shop, 1)).unwrap();
    tick();
    b.delete_sale(&shop, &sale);
    merge(&[&a, &b]);
    let conflict = only_open(&a);
    assert_eq!(stock(&a, &shop), 99);

    let maker = a.copy();
    let before = maker.own_lines().len();
    tick();
    maker.delete_sale(&shop, &sale);
    let resolution = as_resolution(&maker, before, &conflict);
    settle_both(&a, &b, &maker, &resolution);

    for replica in [&a, &b] {
        assert_eq!(replica.count("Sale"), 0);
        assert_eq!(stock(replica, &shop), 100);
    }
}
