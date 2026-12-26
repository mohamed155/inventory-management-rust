#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T050: story 4, the same conflicts on every device (research R5 to R8), and the named
//! cases of quickstart §2.
//!
//! "First" and "later" mean the agreed order. `write_at` and `edit_at` set it; writes made by the
//! app's functions use the system clock, so [`tick`] separates two writes whose order matters. Each
//! test checks the interim data before the conflict rows, so a failure shows which rule is missing.

mod common;

use std::collections::BTreeSet;
use std::thread::sleep;
use std::time::Duration;

use common::sync::{
    assert_converged, assert_invariants, converge, envelope, now_ms, Built, Replica, Shop, World,
    DAY_MS, INVENTORY, PRICE,
};
use inventory_management::customers::repo as customers;
use inventory_management::error::ErrorCode;
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::sales::{
    write as sale_write, SaleInput, SaleLineInput, SalePaymentInput,
};
use inventory_management::sync::conflicts::{conflict, conflict_id, ConflictType, HIDDEN};
use inventory_management::sync::replay::rebuild_all;
#[cfg(debug_assertions)]
use inventory_management::sync::replay::replays;
use inventory_management::users::repo as users;
use serde_json::{json, Value};

const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";
const LATER_DUE_DATE: &str = "2027-01-31T00:00:00.000Z";

/// The next write, on any database, gets a later clock than the last one.
fn tick() {
    sleep(Duration::from_millis(3));
}

/// Databases that share a shop, and a time after everything in it.
fn shared<const N: usize>() -> ([Replica; N], Shop, i64) {
    let replicas: [Replica; N] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open(&replicas[0], "owner");
    for other in &replicas[1..] {
        other.pull(&replicas[0]);
    }
    tick();
    (replicas, shop, now_ms() + 1_000)
}

/// Brings everybody up to date and checks that they agree, conflicts included.
fn merge(replicas: &[&Replica]) {
    converge(replicas);
    assert_converged(replicas);
}

// ---- conflicts ----------------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
struct Row {
    id: String,
    kind: String,
    scope: String,
    field: Option<String>,
    state: String,
}

fn rows(replica: &Replica) -> Vec<Row> {
    replica
        .prepare("SELECT id, type, scopeId, field, state FROM Conflict ORDER BY type, id")
        .unwrap()
        .query_map([], |row| {
            Ok(Row {
                id: row.get(0)?,
                kind: row.get(1)?,
                scope: row.get(2)?,
                field: row.get(3)?,
                state: row.get(4)?,
            })
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Exactly one conflict, open and of `kind`, on every database. Returns its ID.
fn the_conflict(replicas: &[&Replica], kind: &str) -> String {
    let first = rows(replicas[0]);
    assert_eq!(first.len(), 1, "expected one {kind} conflict: {first:#?}");
    assert_eq!(
        (first[0].kind.as_str(), first[0].state.as_str()),
        (kind, "open")
    );
    for replica in &replicas[1..] {
        assert_eq!(rows(replica), first);
    }
    first[0].id.clone()
}

/// The open conflicts of `kind`, wherever there may be others.
fn open_of(replica: &Replica, kind: &str) -> Vec<Row> {
    rows(replica)
        .into_iter()
        .filter(|row| row.kind == kind && row.state == "open")
        .collect()
}

/// What the held writes of a conflict wrote.
fn held_values(replica: &Replica, id: &str) -> Vec<Value> {
    conflict(replica, id)
        .unwrap()
        .parts
        .into_iter()
        .filter(|part| part.role == "held")
        .filter_map(|part| part.value)
        .collect()
}

/// The held writes of a conflict are exactly `by`'s, on that record (FR-041).
fn assert_held(replica: &Replica, id: &str, by: &Replica, table: &str, record: &str) {
    let held: BTreeSet<_> = conflict(replica, id)
        .unwrap()
        .parts
        .into_iter()
        .filter(|part| part.role == "held")
        .map(|part| (part.device_id, part.record_type, part.record_id))
        .collect();
    let wanted = (by.device_id(), table.to_owned(), record.to_owned());
    assert_eq!(held, BTreeSet::from([wanted]));
}

fn text(replica: &Replica, table: &str, id: &str, column: &str) -> Option<String> {
    replica.value(table, id, column)
}

fn exists(replica: &Replica, table: &str, id: &str) -> bool {
    replica
        .query_row(
            &format!("SELECT COUNT(*) FROM \"{table}\" WHERE id = ?1"),
            [id],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
        == 1
}

fn statuses(replica: &Replica) -> Vec<(String, i64, String)> {
    replica
        .prepare(
            "SELECT d.deviceId, c.seq, c.status FROM \"Change\" c JOIN Device d ON d.localId = c.device",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn status_of(replica: &Replica, line: &[u8]) -> String {
    let change = envelope(line);
    statuses(replica)
        .into_iter()
        .find(|(device, seq, _)| {
            change["device"] == device.as_str() && change["seq"].as_i64() == Some(*seq)
        })
        .expect("the change is stored")
        .2
}

// ---- writes -------------------------------------------------------------------------------------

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

fn save_sale(replica: &Replica, sale: &str, input: SaleInput) {
    sale_write::update_with_items(replica, INVENTORY, sale, &input).unwrap();
}

/// A sale of `quantity` that both databases hold.
fn shared_sale(a: &Replica, b: &Replica, shop: &Shop, quantity: i32) -> String {
    let sale = a.sell(shop, quantity);
    b.pull(a);
    tick();
    sale
}

/// A stock count: sets the batch to `quantity`, as the product form does.
fn count_stock(replica: &Replica, shop: &Shop, quantity: i32) {
    products::update(
        replica,
        &shop.batch,
        &ProductBatchInput {
            id: Some(shop.batch.clone()),
            product_id: Some(shop.product.clone()),
            name: None,
            description: None,
            unit_price: Some(PRICE),
            is_expirable: Some(false),
            quantity,
            production_date: None,
            expiration_date: None,
            user_id: shop.user.clone(),
            note: None,
        },
    )
    .unwrap();
}

fn delete_row(replica: &Replica, at: i64, user: &str, table: &str, id: &str) {
    replica.write_at(at, user, |transaction, _| {
        transaction
            .execute(&format!("DELETE FROM \"{table}\" WHERE id = ?1"), [id])
            .unwrap();
    });
}

/// A user with a real password hash, who can sign in.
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

/// `None` when the username and password do not match, `Some(true)` when they sign in, and
/// `Some(false)` when the user is blocked.
fn sign_in(replica: &Replica, username: &str, password: &str) -> Option<bool> {
    match users::sign_in(replica, username, password) {
        Ok(user) => user.map(|_| true),
        Err(error) => {
            assert_eq!(error.code, ErrorCode::SignInBlocked);
            Some(false)
        }
    }
}

// ---- changes the app cannot write ---------------------------------------------------------------

/// A resolution of `conflict_id` by a device that had seen everything `replica` holds. The app has no
/// command for it, so the change is written as contracts/change-format.md says.
fn resolution(
    replica: &Replica,
    shop: &Shop,
    conflict_id: &str,
    at: i64,
    set: (&str, &str, &str, &str),
) -> Vec<u8> {
    let (table, id, column, value) = set;
    let mut seen = serde_json::Map::new();
    for (device, seq, _) in statuses(replica) {
        let highest = seen.entry(device).or_insert(json!(0));
        *highest = json!(highest.as_i64().unwrap().max(seq));
    }
    let heads: Vec<Value> = replica
        .prepare(
            "SELECT DISTINCT d.deviceId, p.seq FROM ConflictPart p
             JOIN Device d ON d.localId = p.device WHERE p.conflictId = ?1",
        )
        .unwrap()
        .query_map([conflict_id], |row| {
            Ok(json!([row.get::<_, String>(0)?, row.get::<_, i64>(1)?]))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut fields = serde_json::Map::new();
    fields.insert(
        column.to_owned(),
        json!({"value": value, "replaces": heads.clone()}),
    );
    json!({
        "v": 1,
        "app": "3.0.0",
        "device": uuid::Uuid::new_v4().to_string(),
        "seq": 1,
        "clock": [at, 0],
        "at": "2026-12-23T00:00:00.000+00:00",
        "user": {"id": shop.user, "name": "owner"},
        "seen": seen,
        "unapplied": [],
        "touches": [[table, id, "write"], ["Inventory", INVENTORY, "child"]],
        "start": false,
        "proof": null,
        "body": {"ops": [{"op": "resolve", "conflictId": conflict_id, "settles": heads,
                          "ops": [{"op": "set", "type": table, "id": id, "fields": fields}]}]},
    })
    .to_string()
    .into_bytes()
}

/// The same change as an app with a newer body format would have written it: this app can only store
/// it.
fn as_newer(line: &[u8]) -> Vec<u8> {
    let mut change = envelope(line);
    change["v"] = json!(3);
    change["body"] = json!({"something": "new"});
    change.to_string().into_bytes()
}

fn last_own(replica: &Replica) -> Vec<u8> {
    replica.own_lines().pop().unwrap()
}

// ---- the story 4 table (SC-002), scenario 1 -----------------------------------------------------

#[test]
fn row_same_field() {
    let ([a, b], shop, at) = shared::<2>();
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        let address = text(replica, "Customer", &shop.customer, "address");
        assert_eq!(address.as_deref(), Some("Nile St"));
    }
    let id = the_conflict(&[&a, &b], "field");
    assert_eq!(held_values(&a, &id), [json!("Port Rd")]);
}

#[test]
fn row_edit_and_delete() {
    for edit_first in [false, true] {
        let ([a, b], shop, at) = shared::<2>();
        let (edit_at, delete_at) = if edit_first {
            (at, at + 1)
        } else {
            (at + 1, at)
        };
        delete_row(&a, delete_at, &shop.user, "Customer", &shop.customer);
        b.edit_at(
            edit_at,
            &shop.user,
            "Customer",
            &shop.customer,
            "address",
            "Port Rd",
        );

        merge(&[&a, &b]);

        for replica in [&a, &b] {
            let address = text(replica, "Customer", &shop.customer, "address");
            assert_eq!(address.as_deref(), Some("Port Rd"));
        }
        let id = the_conflict(&[&a, &b], "edit_delete");
        assert_held(&b, &id, &a, "Customer", &shop.customer);
    }
}

#[test]
fn row_items_of_one_sale() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = shared_sale(&a, &b, &shop, 3);
    save_sale(&a, &sale, sale_input(&shop, 1));
    tick();
    save_sale(&b, &sale, sale_input(&shop, 2));

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        let sold: i64 = replica
            .query_row(
                "SELECT SUM(quantity) FROM SaleItem WHERE saleId = ?1",
                [&sale],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sold, 1);
        assert_eq!(
            replica.value::<i64>("ProductBatch", &shop.batch, "quantity"),
            99
        );
    }
    let id = the_conflict(&[&a, &b], "items");
    assert_held(&a, &id, &b, "Sale", &sale);
}

#[test]
fn row_stock_count_of_one_batch() {
    let ([a, b], shop, _) = shared::<2>();
    count_stock(&a, &shop, 90);
    tick();
    count_stock(&b, &shop, 80);

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(
            replica.value::<i64>("ProductBatch", &shop.batch, "quantity"),
            90
        );
    }
    let id = the_conflict(&[&a, &b], "count_correction");
    assert_held(&a, &id, &b, "ProductBatch", &shop.batch);
}

#[test]
fn row_paid_amount_of_one_sale() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = shared_sale(&a, &b, &shop, 3);
    let paid = |amount| SaleInput {
        paid_amount: amount,
        ..sale_input(&shop, 3)
    };
    save_sale(&a, &sale, paid(3.0));
    tick();
    save_sale(&b, &sale, paid(5.0));

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 3.0);
    }
    let id = the_conflict(&[&a, &b], "paid_correction");
    assert_held(&a, &id, &b, "Sale", &sale);
}

#[test]
fn row_duplicate_phone() {
    for table in ["Customer", "Provider"] {
        let ([a, b], shop, at) = shared::<2>();
        let (first, second) = if table == "Customer" {
            (
                a.customer_at(at, &shop.user, "0300"),
                b.customer_at(at + 1, &shop.user, "0300"),
            )
        } else {
            (
                a.provider_at(at, &shop.user, "0300"),
                b.provider_at(at + 1, &shop.user, "0300"),
            )
        };

        merge(&[&a, &b]);

        for replica in [&a, &b] {
            assert_eq!(
                text(replica, table, &first, "phone").as_deref(),
                Some("0300")
            );
            assert_eq!(text(replica, table, &second, "phone"), None);
        }
        let id = the_conflict(&[&a, &b], "duplicate_phone");
        assert_held(&a, &id, &b, table, &second);
    }
}

/// FR-042: a third device giving out the phone joins the same conflict.
#[test]
fn row_duplicate_phone_on_three_devices_is_one_conflict() {
    let ([a, b, c], shop, at) = shared::<3>();
    a.customer_at(at, &shop.user, "0300");
    b.customer_at(at + 1, &shop.user, "0300");
    let third = c.customer_at(at + 2, &shop.user, "0300");
    merge(&[&a, &b]);
    let id = the_conflict(&[&a, &b], "duplicate_phone");

    merge(&[&a, &b, &c]);

    assert_eq!(text(&a, "Customer", &third, "phone"), None);
    assert_eq!(the_conflict(&[&a, &b, &c], "duplicate_phone"), id);
}

#[test]
fn row_duplicate_username() {
    let ([a, b], shop, at) = shared::<2>();
    a.user_at(at, &shop.user, "sara", "assistant");
    let second = b.user_at(at + 1, &shop.user, "sara", "assistant");

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        let name = text(replica, "User", &second, "username");
        assert_eq!(name, Some(format!("sara#{}", &second[..8])));
    }
    let id = the_conflict(&[&a, &b], "duplicate_username");
    assert_held(&a, &id, &b, "User", &second);
}

#[test]
fn row_last_admin() {
    let ([a, b], shop, at) = shared::<2>();
    let other = a.user_at(at, &shop.user, "sara", "admin");
    b.pull(&a);
    a.edit_at(at + 1, &shop.user, "User", &other, "role", "assistant");
    b.edit_at(at + 2, &other, "User", &shop.user, "role", "assistant");

    merge(&[&a, &b]);

    // The demotion that would leave no admin is held.
    for replica in [&a, &b] {
        assert_eq!(
            text(replica, "User", &other, "role").as_deref(),
            Some("assistant")
        );
        assert_eq!(
            text(replica, "User", &shop.user, "role").as_deref(),
            Some("admin")
        );
    }
    let id = the_conflict(&[&a, &b], "last_admin");
    assert_held(&a, &id, &b, "User", &shop.user);
}

#[test]
fn row_last_inventory() {
    let ([a, b], shop, _) = shared::<2>();
    let second = inventories::create(&a, "Branch", None, &shop.user)
        .unwrap()
        .id;
    b.pull(&a);
    tick();
    inventories::delete(&a, INVENTORY, &shop.user).unwrap();
    tick();
    inventories::delete(&b, &second, &shop.user).unwrap();

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(replica.count("Inventory"), 1);
        assert!(exists(replica, "Inventory", &second));
    }
    let id = the_conflict(&[&a, &b], "last_inventory");
    assert_held(&a, &id, &b, "Inventory", &second);
}

#[test]
fn row_payments_above_the_total() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = shared_sale(&a, &b, &shop, 3);
    save_sale(&a, &sale, sale_input(&shop, 1));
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

    // Every payment is kept; the paid amount that is wrong is the conflict.
    for replica in [&a, &b] {
        assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 5.0);
        assert_eq!(replica.count("Payment"), 2);
    }
    let id = the_conflict(&[&a, &b], "payment_range");
    // It holds nothing: every payment is kept.
    assert!(conflict(&a, &id)
        .unwrap()
        .parts
        .iter()
        .all(|part| part.role != "held"));
}

/// Two amounts that each leave the sale paid at least 0, and together take it below (story 4). The
/// app's own payments are above 0 and concurrent corrections fork, so the second amount is written by
/// hand: a payment change of another device, made an old payment of -1.
#[test]
fn row_payments_below_zero() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = shared_sale(&a, &b, &shop, 3);
    let unpaid = SaleInput {
        paid_amount: 0.0,
        ..sale_input(&shop, 3)
    };
    save_sale(&a, &sale, unpaid);
    tick();
    let before = b.lines();
    sale_write::update_payment(
        &b,
        &sale,
        &SalePaymentInput {
            user_id: shop.user.clone(),
            amount: 1.0,
            pay_due_date: DUE_DATE.to_owned(),
        },
    )
    .unwrap();
    let altered: Vec<Vec<u8>> = b
        .lines()
        .into_iter()
        .filter(|line| !before.contains(line))
        .map(|line| {
            let mut change = envelope(&line);
            let payment = change["body"]["ops"]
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
    let c = Replica::new_install();
    c.pull(&a);

    assert_eq!(a.receive_lines(&b, &altered).applied, 1);
    assert_eq!(c.receive_lines(&b, &altered).applied, 1);

    assert_converged(&[&a, &c]);
    for replica in [&a, &c] {
        assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), -1.0);
        assert_eq!(replica.count("Payment"), 3);
    }
    let id = the_conflict(&[&a, &c], "payment_range");
    assert!(conflict(&a, &id)
        .unwrap()
        .parts
        .iter()
        .all(|part| part.role != "held"));
}

#[test]
fn row_delete_and_addition() {
    let ([a, b], shop, _) = shared::<2>();
    customers::delete(&a, &shop.customer, &shop.user).unwrap();
    tick();
    let sale = b.sell(&shop, 1);

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert!(exists(replica, "Customer", &shop.customer));
        assert!(exists(replica, "Sale", &sale));
    }
    let id = the_conflict(&[&a, &b], "add_delete");
    assert_held(&b, &id, &a, "Customer", &shop.customer);
}

/// A new discount larger than the newly edited items' total.
#[test]
fn row_edits_that_together_break_a_rule() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = shared_sale(&a, &b, &shop, 3);
    save_sale(&a, &sale, sale_input(&shop, 1));
    tick();
    let discounted = SaleInput {
        discount: Some(5.0),
        ..sale_input(&shop, 3)
    };
    save_sale(&b, &sale, discounted);

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        let discount: Option<f64> = replica.value("Sale", &sale, "discount");
        assert_eq!(discount.unwrap_or_default(), 0.0);
    }
    let id = the_conflict(&[&a, &b], "combined_rule");
    assert_held(&a, &id, &b, "Sale", &sale);
}

// ---- story 4 scenarios --------------------------------------------------------------------------

#[test]
fn scenario_2_changes_to_other_records_still_merge() {
    let ([a, b], shop, at) = shared::<2>();
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    merge(&[&a, &b]);
    let id = the_conflict(&[&a, &b], "field");

    a.edit_at(
        at + 2,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        3.0,
    );
    let customer = b.add_customer(&shop, "Sami", Some("0103"));
    let sale = b.sell(&shop, 1);
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(
            replica.value::<f64>("Product", &shop.product, "unitPrice"),
            3.0
        );
        assert!(exists(replica, "Customer", &customer));
        assert!(exists(replica, "Sale", &sale));
    }
    assert_eq!(the_conflict(&[&a, &b], "field"), id);
}

#[test]
fn scenario_3_a_third_edit_joins_the_conflict() {
    let ([a, b, c], shop, at) = shared::<3>();
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    c.edit_at(
        at + 2,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Canal Sq",
    );
    merge(&[&a, &b]);
    let id = the_conflict(&[&a, &b], "field");

    merge(&[&a, &b, &c]);

    assert_eq!(the_conflict(&[&a, &b, &c], "field"), id);
    assert_eq!(
        held_values(&c, &id)
            .into_iter()
            .map(|value| value.to_string())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["\"Canal Sq\"".to_owned(), "\"Port Rd\"".to_owned()])
    );
    let address = text(&c, "Customer", &shop.customer, "address");
    assert_eq!(address.as_deref(), Some("Nile St"));
}

#[test]
fn scenario_4_a_normal_edit_keeps_the_conflict_open() {
    let ([a, b], shop, at) = shared::<2>();
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    merge(&[&a, &b]);
    let id = the_conflict(&[&a, &b], "field");

    a.edit_at(
        at + 2,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Canal Sq",
    );
    assert_invariants(&a);
    merge(&[&a, &b]);

    let address = text(&b, "Customer", &shop.customer, "address");
    assert_eq!(address.as_deref(), Some("Canal Sq"));
    assert_eq!(the_conflict(&[&a, &b], "field"), id);
    assert_eq!(held_values(&b, &id), [json!("Port Rd")]);
}

#[test]
fn scenario_5_a_resolution_applies_and_closes_the_conflict_everywhere() {
    let ([a, b], shop, at) = shared::<2>();
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    merge(&[&a, &b]);
    let id = the_conflict(&[&a, &b], "field");

    let target = ("Customer", shop.customer.as_str(), "address", "Port Rd");
    let line = resolution(&a, &shop, &id, at + 2, target);
    a.receive_lines(&a, std::slice::from_ref(&line));
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        let address = text(replica, "Customer", &shop.customer, "address");
        assert_eq!(address.as_deref(), Some("Port Rd"));
        let states: Vec<_> = rows(replica)
            .into_iter()
            .map(|row| (row.id, row.state))
            .collect();
        assert_eq!(states, [(id.clone(), "resolved".to_owned())]);
    }
}

#[test]
fn scenario_6_two_different_resolutions_conflict() {
    let ([a, b], shop, at) = shared::<2>();
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    merge(&[&a, &b]);
    let id = the_conflict(&[&a, &b], "field");

    let target = |value| ("Customer", shop.customer.as_str(), "address", value);
    let first = resolution(&a, &shop, &id, at + 2, target("Canal Sq"));
    let second = resolution(&b, &shop, &id, at + 3, target("Palm Ave"));
    a.receive_lines(&a, std::slice::from_ref(&first));
    b.receive_lines(&b, std::slice::from_ref(&second));
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        let address = text(replica, "Customer", &shop.customer, "address");
        assert_eq!(address.as_deref(), Some("Canal Sq"));
        let open: Vec<_> = rows(replica)
            .into_iter()
            .filter(|row| row.state == "open")
            .collect();
        assert_eq!(open.len(), 1, "{open:#?}");
        assert_ne!(open[0].id, id);
        assert_eq!(held_values(replica, &open[0].id), [json!("Palm Ave")]);
    }
}

#[test]
fn scenario_7_a_held_delete_brings_the_customer_back() {
    let ([a, b], shop, at) = shared::<2>();
    let before = a.customer_at(at, &shop.user, "0300");
    a.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &before,
        "address",
        "Nile St",
    );
    b.pull(&a);
    delete_row(&a, at + 2, &shop.user, "Customer", &before);
    assert!(!exists(&a, "Customer", &before));
    b.edit_at(at + 3, &shop.user, "Customer", &before, "lastname", "Ali");

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(
            text(replica, "Customer", &before, "phone").as_deref(),
            Some("0300")
        );
        assert_eq!(
            text(replica, "Customer", &before, "address").as_deref(),
            Some("Nile St")
        );
        assert_eq!(
            text(replica, "Customer", &before, "lastname").as_deref(),
            Some("Ali")
        );
    }
    the_conflict(&[&a, &b], "edit_delete");
}

#[test]
fn scenario_8_the_later_value_of_the_earlier_side() {
    let ([a, b], shop, at) = shared::<2>();
    a.edit_at(at, &shop.user, "Product", &shop.product, "unitPrice", 11.0);
    a.edit_at(
        at + 2,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        12.0,
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        13.0,
    );

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(
            replica.value::<f64>("Product", &shop.product, "unitPrice"),
            12.0
        );
    }
    let id = the_conflict(&[&a, &b], "field");
    assert_eq!(held_values(&a, &id), [json!(13.0)]);
}

#[test]
fn scenario_9_two_counts_of_the_same_number_apply_once() {
    let replicas: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open_with_stock(&replicas[0], "owner", 7);
    let [a, b] = &replicas;
    b.pull(a);
    tick();
    count_stock(a, &shop, 5);
    tick();
    count_stock(b, &shop, 5);

    merge(&[a, b]);

    for replica in [a, b] {
        assert_eq!(
            replica.value::<i64>("ProductBatch", &shop.batch, "quantity"),
            5
        );
    }
    the_conflict(&[a, b], "count_correction");
}

#[test]
fn scenario_10_a_user_deleted_while_selling_is_kept_and_cannot_sign_in() {
    let ([a, b], shop, _) = shared::<2>();
    let user = add_user(&a, &shop.user, "sara", "assistant");
    b.pull(&a);
    tick();
    users::delete(&a, &user, &shop.user).unwrap();
    tick();
    let seller = Shop {
        user: user.clone(),
        ..shop.clone()
    };
    let sale = b.sell(&seller, 1);

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert!(exists(replica, "User", &user));
        assert!(exists(replica, "Sale", &sale));
    }
    for replica in [&a, &b] {
        assert_eq!(sign_in(replica, "sara", "password-1"), Some(false));
    }
    the_conflict(&[&a, &b], "add_delete");
}

/// With two roles, only a deletion can disagree with a demotion.
#[test]
fn scenario_11_a_demotion_holds_against_a_deletion() {
    for delete_first in [false, true] {
        let ([a, b], shop, at) = shared::<2>();
        let user = add_user(&a, &shop.user, "sara", "admin");
        b.pull(&a);
        let (demote_at, delete_at) = if delete_first {
            (at + 1, at)
        } else {
            (at, at + 1)
        };
        a.edit_at(demote_at, &shop.user, "User", &user, "role", "assistant");
        delete_row(&b, delete_at, &shop.user, "User", &user);

        merge(&[&a, &b]);

        for replica in [&a, &b] {
            assert_eq!(
                text(replica, "User", &user, "role").as_deref(),
                Some("assistant")
            );
            assert_eq!(sign_in(replica, "sara", "password-1"), Some(false));
        }
        the_conflict(&[&a, &b], "edit_delete");
    }
}

#[test]
fn scenario_12_two_new_passwords_both_stop_working() {
    let ([a, b], shop, _) = shared::<2>();
    // Another admin who can sign in, so that the block leaves the shop one.
    add_user(&a, &shop.user, "boss", "admin");
    let user = add_user(&a, &shop.user, "sara", "assistant");
    b.pull(&a);
    tick();
    set_password(&a, &shop.user, &user, "password-a");
    tick();
    set_password(&b, &shop.user, &user, "password-b");

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(sign_in(replica, "sara", "password-a"), Some(false));
        assert_ne!(sign_in(replica, "sara", "password-b"), Some(true));
        assert_eq!(sign_in(replica, "boss", "password-1"), Some(true));
    }
    let id = the_conflict(&[&a, &b], "field");
    assert_eq!(held_values(&a, &id), [json!(HIDDEN)]);
}

#[test]
fn scenario_12_the_only_admin_who_can_sign_in_keeps_a_password() {
    let ([a, b], shop, _) = shared::<2>();
    let admin = add_user(&a, &shop.user, "boss", "admin");
    // The shop's own user has no usable password, so it must not count as an admin.
    a.edit_at(now_ms(), &admin, "User", &shop.user, "role", "assistant");
    b.pull(&a);
    tick();
    set_password(&a, &admin, &admin, "password-a");
    tick();
    set_password(&b, &admin, &admin, "password-b");

    merge(&[&a, &b]);

    // The normal interim rule: the earlier side's password applies.
    for replica in [&a, &b] {
        assert_eq!(sign_in(replica, "boss", "password-a"), Some(true));
        assert_eq!(sign_in(replica, "boss", "password-b"), None);
    }
    the_conflict(&[&a, &b], "field");
}

// ---- quickstart §2 ------------------------------------------------------------------------------

#[test]
fn case_a_held_chain_of_counts_never_applies_a_step() {
    let replicas: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open_with_stock(&replicas[0], "owner", 7);
    let [a, b] = &replicas;
    b.pull(a);
    tick();
    count_stock(a, &shop, 5);
    tick();
    count_stock(a, &shop, 4);
    tick();
    count_stock(b, &shop, 6);

    merge(&[a, b]);

    for replica in [a, b] {
        assert_eq!(
            replica.value::<i64>("ProductBatch", &shop.batch, "quantity"),
            4
        );
    }
    the_conflict(&[a, b], "count_correction");
}

#[test]
fn case_a_held_sale_delete_holds_the_customer_delete_too() {
    let ([a, b], shop, _) = shared::<2>();
    let sale = shared_sale(&a, &b, &shop, 2);
    a.delete_sale(&shop, &sale);
    tick();
    customers::delete(&a, &shop.customer, &shop.user).unwrap();
    tick();
    let due = SaleInput {
        pay_due_date: LATER_DUE_DATE.to_owned(),
        ..sale_input(&shop, 2)
    };
    save_sale(&b, &sale, due);

    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert!(exists(replica, "Sale", &sale));
        assert!(exists(replica, "Customer", &shop.customer));
        assert_eq!(
            replica.value::<i64>("ProductBatch", &shop.batch, "quantity"),
            98
        );
    }
    let kinds: Vec<_> = rows(&a)
        .into_iter()
        .map(|row| (row.kind, row.scope))
        .collect();
    assert_eq!(
        kinds,
        [
            ("add_delete".to_owned(), shop.customer.clone()),
            ("edit_delete".to_owned(), sale.clone()),
        ]
    );
}

#[test]
fn case_a_newer_change_creates_a_customer_that_is_sold_to() {
    let ([a, old], shop, _) = shared::<2>();
    let customer = a.add_customer(&shop, "Hana", Some("0104"));
    let created = as_newer(&last_own(&a));
    a.sell_to(&shop, &customer, 1);
    let sold = last_own(&a);

    let report = old.receive_lines(&a, &[created, sold.clone()]);

    // It waits for the update; it is not rejected. That it applies after the update is T062.
    assert_eq!((report.needs_update, report.rejected), (2, 0));
    assert!(report.update_needed);
    assert_eq!(status_of(&old, &sold), "needs_update");
    assert_eq!(old.count("Sale"), 0);
}

#[test]
fn case_an_edit_then_a_sale_for_a_deleted_customer_are_one_conflict() {
    let ([a, b, c], shop, _) = shared::<3>();
    customers::delete(&a, &shop.customer, &shop.user).unwrap();
    tick();
    b.edit_at(
        now_ms(),
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    tick();
    c.sell(&shop, 1);

    a.pull(&b);
    assert!(exists(&a, "Customer", &shop.customer));
    let id = the_conflict(&[&a], "edit_delete");
    a.pull(&c);

    let kinds: Vec<_> = rows(&a).into_iter().map(|row| row.id).collect();
    assert_eq!(kinds, [id]);
    merge(&[&a, &b, &c]);
}

#[test]
fn case_an_unseen_branch_reopens_a_resolved_conflict() {
    let ([a, b, c], shop, at) = shared::<3>();
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    c.edit_at(
        at + 2,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Canal Sq",
    );
    merge(&[&a, &b]);
    let id = the_conflict(&[&a, &b], "field");
    let target = ("Customer", shop.customer.as_str(), "address", "Port Rd");
    let line = resolution(&a, &shop, &id, at + 3, target);
    a.receive_lines(&a, std::slice::from_ref(&line));
    b.pull(&a);
    assert!(open_of(&a, "field").is_empty());

    merge(&[&a, &b, &c]);

    for replica in [&a, &b, &c] {
        let open = open_of(replica, "field");
        assert_eq!(open.len(), 1, "{open:#?}");
        assert_eq!(open[0].id, id);
        let address = text(replica, "Customer", &shop.customer, "address");
        assert_eq!(address.as_deref(), Some("Port Rd"));
    }
}

#[test]
fn case_the_first_owner_changes_a_duplicated_phone() {
    let ([a, b], shop, at) = shared::<2>();
    let first = a.customer_at(at, &shop.user, "0300");
    let second = b.customer_at(at + 1, &shop.user, "0300");
    merge(&[&a, &b]);

    a.edit_at(at + 2, &shop.user, "Customer", &first, "phone", "0301");
    assert_invariants(&a);
    merge(&[&a, &b]);

    for replica in [&a, &b] {
        assert_eq!(
            text(replica, "Customer", &first, "phone").as_deref(),
            Some("0301")
        );
        assert_eq!(text(replica, "Customer", &second, "phone"), None);
    }
    the_conflict(&[&a, &b], "duplicate_phone");
}

#[test]
fn case_a_waiting_change_is_not_overwritten_silently() {
    let ([a, b, c], shop, at) = shared::<3>();
    a.add_customer(&shop, "Sami", Some("0103"));
    let needed = last_own(&a);
    b.pull(&a);
    b.edit_at(
        at + 60_000,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        3.0,
    );
    assert_eq!(c.receive_lines(&b, &b.own_lines()).waiting, 1);
    c.edit_at(
        at + 61_000,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        9.0,
    );
    assert!(envelope(&last_own(&c))["seen"].get(b.device_id()).is_none());

    c.receive_lines(&a, &[needed]);
    merge(&[&a, &b, &c]);

    assert_eq!(c.value::<f64>("Product", &shop.product, "unitPrice"), 3.0);
    let id = the_conflict(&[&a, &b, &c], "field");
    assert_eq!(held_values(&c, &id), [json!(9.0)]);
}

#[test]
fn case_an_old_app_holding_a_newer_change_saves_after_it() {
    let ([a, old, other], shop, at) = shared::<3>();
    // A newer app whose clock is a day ahead.
    a.edit_at(
        at + DAY_MS,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    let newer = as_newer(&last_own(&a));
    assert_eq!(
        old.receive_lines(&a, std::slice::from_ref(&newer))
            .needs_update,
        1
    );

    old.edit_at(at, &shop.user, "Product", &shop.product, "unitPrice", 3.0);
    let saved = last_own(&old);

    let clock = |line: &[u8]| {
        let change = envelope(line);
        (
            change["clock"][0].as_i64().unwrap(),
            change["clock"][1].as_i64().unwrap(),
        )
    };
    assert!(clock(&saved) > clock(&newer));
    for replica in [&a, &other] {
        let report = replica.receive_lines(&old, &[newer.clone(), saved.clone()]);
        assert_eq!(report.rejected, 0);
        assert_eq!(status_of(replica, &saved), "ready");
    }
}

#[test]
fn case_an_old_phone_sells_to_a_customer_a_newer_pc_edited() {
    let ([pc, phone, other], shop, at) = shared::<3>();
    pc.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    let newer = as_newer(&last_own(&pc));
    phone.receive_lines(&pc, std::slice::from_ref(&newer));
    let sale = phone.sell(&shop, 1);
    let sold = last_own(&phone);

    let report = other.receive_lines(&pc, &[newer.clone(), sold.clone()]);
    assert_eq!(report.waiting, 0);
    assert_eq!(status_of(&other, &sold), "ready");
    assert!(exists(&other, "Sale", &sale));

    // The PC's own later changes about the customer wait on the phone.
    pc.pull(&phone);
    pc.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    let later = last_own(&pc);
    phone.receive_lines(&pc, std::slice::from_ref(&later));
    assert_eq!(status_of(&phone, &later), "needs_update");
    let address = text(&phone, "Customer", &shop.customer, "address");
    assert_eq!(address, None);
}

#[test]
fn case_the_same_newer_set_in_every_order_waits_the_same() {
    let ([a, b, _], shop, at) = shared::<3>();
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    let newer = as_newer(&last_own(&a));
    a.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    let dependent = last_own(&a);
    b.edit_at(
        at + 2,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        3.0,
    );
    let unrelated = last_own(&b);
    let lines = [newer, dependent, unrelated];

    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0], [1, 0, 2]] {
        let old = Replica::new_install();
        old.receive_lines(&a, &b.lines().into_iter().take(4).collect::<Vec<_>>());
        for index in order {
            old.receive_lines(&a, std::slice::from_ref(&lines[index]));
        }
        let found: Vec<_> = lines.iter().map(|line| status_of(&old, line)).collect();
        assert_eq!(
            found,
            ["needs_update", "needs_update", "ready"],
            "{order:?}"
        );
    }
}

#[test]
fn case_a_short_sale_deleted_locally_closes_the_shortage_at_once() {
    let replicas: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open_with_stock(&replicas[0], "owner", 3);
    let [a, b] = &replicas;
    b.pull(a);
    tick();
    a.sell(&shop, 3);
    tick();
    let short = b.sell(&shop, 3);
    merge(&[a, b]);
    assert_eq!(open_of(a, "shortage").len(), 1);

    a.delete_sale(&shop, &short);

    assert!(open_of(a, "shortage").is_empty());
    assert_invariants(a);
}

// ---- local saves replay only where they must (T057, research R5) --------------------------------

/// A replay removes an `AppliedAmount` row that the log does not give, so one planted here shows
/// whether a save ran it.
#[test]
#[cfg(debug_assertions)]
fn only_a_save_that_touches_a_conflict_replays() {
    let ([a, b], shop, at) = shared::<2>();
    let other = a.add_customer(&shop, "Other", None);
    b.pull(&a);
    a.edit_at(
        at,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Nile St",
    );
    b.edit_at(
        at + 1,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Port Rd",
    );
    merge(&[&a, &b]);
    the_conflict(&[&a, &b], "field");
    a.execute(
        "INSERT INTO AppliedAmount (recordId, applied, held) VALUES ('planted', 0, 1)",
        [],
    )
    .unwrap();

    a.edit_at(
        at + 10,
        &shop.user,
        "Customer",
        &other,
        "address",
        "Dock St",
    );
    a.add_customer(&shop, "Third", None);
    assert_eq!(a.count("AppliedAmount"), 1, "an unrelated save replayed");

    // A customer is replayed by itself (spec 012, research R7), which leaves the planted row.
    replays::take();
    a.edit_at(
        at + 11,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "Hill Rd",
    );
    assert_eq!(replays::take(), (0, 1), "the save did not replay");
    a.execute("DELETE FROM AppliedAmount WHERE recordId = 'planted'", [])
        .unwrap();
    the_conflict(&[&a], "field");
}

// ---- what a conflict stores for the list (spec 012) ---------------------------------------------

#[derive(Debug, PartialEq)]
struct Stored {
    kind: String,
    scope: String,
    field: Option<String>,
    record_type: String,
    inventory: Option<String>,
    fork: String,
    original: [Option<String>; 3],
    since: i64,
}

fn stored(replica: &Replica, id: &str) -> Stored {
    replica
        .query_row(
            "SELECT type, scopeId, field, recordType, inventoryId, fork, originalId, originalType,
                    originalField, sinceMs
             FROM Conflict WHERE id = ?1",
            [id],
            |row| {
                Ok(Stored {
                    kind: row.get(0)?,
                    scope: row.get(1)?,
                    field: row.get(2)?,
                    record_type: row.get(3)?,
                    inventory: row.get(4)?,
                    fork: row.get(5)?,
                    original: [row.get(6)?, row.get(7)?, row.get(8)?],
                    since: row.get(9)?,
                })
            },
        )
        .unwrap()
}

/// The time of the first held change. A conflict that holds nothing exists since the latest change
/// that takes part in it.
fn since_of(replica: &Replica, id: &str) -> i64 {
    replica
        .query_row(
            "SELECT COALESCE(MIN(CASE WHEN p.role = 'held' THEN c.clockMs END), MAX(c.clockMs))
             FROM ConflictPart p JOIN \"Change\" c ON c.device = p.device AND c.seq = p.seq
             WHERE p.conflictId = ?1 AND p.role <> 'involved'",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

fn type_of(kind: &str) -> ConflictType {
    use ConflictType::*;
    [
        Field,
        EditDelete,
        Items,
        CountCorrection,
        PaidCorrection,
        DuplicateUsername,
        DuplicatePhone,
        LastAdmin,
        LastInventory,
        PaymentRange,
        AddDelete,
        CombinedRule,
        Shortage,
        Resolution,
    ]
    .into_iter()
    .find(|one| one.as_str() == kind)
    .expect("a known type")
}

fn assert_stored(world: &World, built: &Built) -> Stored {
    let replica = &world.dbs[0];
    let row = stored(replica, &built.id);
    let kind = built.kind;
    assert_eq!(row.kind, kind);
    assert_eq!(row.scope, built.scope_id, "{kind}: scope");
    assert_eq!(row.record_type, built.record_type, "{kind}: recordType");
    assert_eq!(row.inventory, built.inventory_id, "{kind}: inventoryId");
    assert_eq!(
        conflict_id(
            type_of(&row.kind),
            &row.scope,
            row.field.as_deref(),
            &row.fork
        ),
        built.id,
        "{kind}: the ID of the stored columns"
    );
    assert_eq!(row.since, since_of(replica, &built.id), "{kind}: sinceMs");
    assert!(row.since > 0, "{kind}: sinceMs");
    if kind != "resolution" {
        assert_eq!(row.original, [None, None, None], "{kind}: original");
    }
    row
}

fn assert_original(row: &Stored, original: &Built, field: Option<&str>) {
    assert_eq!(
        row.original,
        [
            Some(original.id.clone()),
            Some(original.kind.to_owned()),
            field.map(str::to_owned)
        ]
    );
}

#[test]
fn every_type_stores_its_record_inventory_fork_and_age() {
    let world = World::new(3);
    let built = [
        world.field(1),
        world.edit_delete(1),
        world.items(1),
        world.count_correction(1),
        world.paid_correction(1),
        world.payment_range(1),
        world.combined_rule(1),
        world.shortage(1),
        world.add_delete(1),
        world.duplicate_phone(1),
        world.duplicate_username(),
        world.last_admin(),
    ];
    for one in &built {
        assert_stored(&world, one);
    }

    let world = World::new(2);
    let last = world.last_inventory();
    assert_stored(&world, &last);
}

#[test]
fn a_resolution_conflict_stores_its_original() {
    let world = World::new(2);
    let field = world.field(1);
    let first = world.resolution(&field);
    let row = assert_stored(&world, &first);
    assert_original(&row, &field, Some("address"));

    let second = world.resolution(&first);
    // Spec 011 gives a dispute about a dispute no field, and the ID holds that.
    let row = assert_stored(&world, &second);
    assert_original(&row, &first, Some("address"));
}

#[test]
fn a_rebuild_fills_the_columns_of_stored_conflicts() {
    let world = World::new(2);
    let field = world.field(1);
    let dispute = world.resolution(&field);
    let shortage = world.shortage(1);
    let replica = &world.dbs[0];
    let ids = [&field.id, &dispute.id, &shortage.id];
    let before: Vec<Stored> = ids.iter().map(|id| stored(replica, id)).collect();
    replica
        .execute(
            "UPDATE Conflict SET recordType = '', inventoryId = NULL, fork = '', originalId = NULL,
                 originalType = NULL, originalField = NULL, sinceMs = 0",
            [],
        )
        .unwrap();

    rebuild_all(replica).unwrap();

    let after: Vec<Stored> = ids.iter().map(|id| stored(replica, id)).collect();
    assert_eq!(after, before);
    for one in [&field, &dispute, &shortage] {
        assert_stored(&world, one);
    }
}

#[test]
fn a_resolved_conflict_of_a_deleted_record_keeps_its_inventory() {
    let world = World::new(2);
    let field = world.field(1);
    world.resolve(0, &field.id, "Canal Sq");
    world.merge();
    customers::delete(&world.dbs[0], &field.scope_id, &world.admins[0]).unwrap();
    world.merge();
    assert!(!exists(&world.dbs[1], "Customer", &field.scope_id));

    assert_stored(&world, &field);
}
