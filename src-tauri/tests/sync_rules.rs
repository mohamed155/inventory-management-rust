#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T053 and T054: what the story 4 cases of `sync_conflicts.rs` do not reach.

mod common;

use std::thread::sleep;
use std::time::Duration;

use common::sync::{
    assert_converged, assert_invariants, converge, envelope, now_ms, Replica, Shop, INVENTORY,
    PRICE,
};
use inventory_management::sales::{write as sale_write, SaleInput, SaleLineInput};
use inventory_management::sync::replay::rebuild_all;

/// The next write gets a later clock than the last one.
fn tick() {
    sleep(Duration::from_millis(3));
}

fn shared() -> (Replica, Replica, Shop, i64) {
    let (a, b) = (Replica::new_install(), Replica::new_install());
    let shop = Shop::open(&a, "owner");
    b.pull(&a);
    tick();
    (a, b, shop, now_ms() + 1_000)
}

fn merge(a: &Replica, b: &Replica) {
    converge(&[a, b]);
    assert_converged(&[a, b]);
}

fn kinds(replica: &Replica) -> Vec<String> {
    replica
        .prepare("SELECT type FROM Conflict ORDER BY type")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn sale_input(shop: &Shop, quantity: i32, paid: f64, discount: Option<f64>) -> SaleInput {
    SaleInput {
        user_id: shop.user.clone(),
        paid_amount: paid,
        discount,
        date: "2026-06-10T20:30:00.000Z".to_owned(),
        pay_due_date: "2026-12-31T00:00:00.000Z".to_owned(),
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

fn save(replica: &Replica, sale: &str, input: SaleInput) {
    sale_write::update_with_items(replica, INVENTORY, sale, &input).unwrap();
}

#[test]
fn a_normal_edit_after_a_held_discount_applies_and_keeps_it_held() {
    let (a, b, shop, _) = shared();
    let sale = a.sell(&shop, 3);
    b.pull(&a);
    tick();
    save(&a, &sale, sale_input(&shop, 1, 1.0, None));
    tick();
    save(&b, &sale, sale_input(&shop, 3, 1.0, Some(5.0)));
    merge(&a, &b);
    assert_eq!(kinds(&a), ["combined_rule"]);

    save(&a, &sale, sale_input(&shop, 4, 1.0, Some(1.0)));
    assert_invariants(&a);
    merge(&a, &b);

    for replica in [&a, &b] {
        assert_eq!(replica.value::<f64>("Sale", &sale, "discount"), 1.0);
        assert_eq!(kinds(replica), ["combined_rule"]);
    }
}

#[test]
fn a_normal_edit_after_a_held_demotion_applies_and_keeps_it_held() {
    let (a, b, shop, at) = shared();
    let other = a.user_at(at, &shop.user, "sara", "admin");
    b.pull(&a);
    a.edit_at(at + 1, &shop.user, "User", &other, "role", "assistant");
    b.edit_at(at + 2, &other, "User", &shop.user, "role", "assistant");
    merge(&a, &b);
    assert_eq!(kinds(&a), ["last_admin"]);

    // Another admin again.
    a.edit_at(at + 3, &shop.user, "User", &other, "role", "admin");
    assert_invariants(&a);
    merge(&a, &b);

    for replica in [&a, &b] {
        // The edit applies. The demotion is still held, and takes effect now that another admin can
        // sign in (FR-048).
        assert_eq!(replica.value::<String>("User", &other, "role"), "admin");
        assert_eq!(
            replica.value::<String>("User", &shop.user, "role"),
            "assistant"
        );
        assert_eq!(kinds(replica), ["last_admin"]);
    }
}

/// A sale of 3 whose items and discount were saved concurrently, the second held: `first` is what
/// applies, `second` what would take the total below zero.
fn held_by_the_total(
    first: (i32, Option<f64>),
    second: (i32, Option<f64>),
) -> (Replica, Replica, Shop, String) {
    let (a, b, shop, _) = shared();
    let sale = a.sell(&shop, 3);
    b.pull(&a);
    tick();
    save(&a, &sale, sale_input(&shop, first.0, 1.0, first.1));
    tick();
    save(&b, &sale, sale_input(&shop, second.0, 1.0, second.1));
    merge(&a, &b);
    assert_eq!(kinds(&a), ["combined_rule"]);
    (a, b, shop, sale)
}

fn sold(replica: &Replica, sale: &str) -> i64 {
    replica
        .query_row(
            "SELECT SUM(quantity) FROM SaleItem WHERE saleId = ?1",
            [sale],
            |row| row.get(0),
        )
        .unwrap()
}

/// FR-044: the held value is held where it was written, not for good.
#[test]
fn a_held_discount_can_be_entered_again() {
    let (a, b, shop, sale) = held_by_the_total((1, None), (3, Some(5.0)));

    save(&a, &sale, sale_input(&shop, 4, 1.0, Some(5.0)));
    assert_invariants(&a);
    merge(&a, &b);

    for replica in [&a, &b] {
        assert_eq!(replica.value::<f64>("Sale", &sale, "discount"), 5.0);
        assert_eq!(sold(replica, &sale), 4);
        assert_eq!(kinds(replica), ["combined_rule"]);
    }
}

#[test]
fn held_items_can_be_entered_again() {
    let (a, b, shop, sale) = held_by_the_total((3, Some(5.0)), (1, None));

    save(&a, &sale, sale_input(&shop, 1, 1.0, Some(0.0)));
    assert_invariants(&a);
    merge(&a, &b);

    for replica in [&a, &b] {
        assert_eq!(sold(replica, &sale), 1);
        assert_eq!(
            replica.value::<i64>("ProductBatch", &shop.batch, "quantity"),
            99
        );
        assert_eq!(replica.value::<f64>("Sale", &sale, "discount"), 0.0);
        assert_eq!(kinds(replica), ["combined_rule"]);
    }
}

/// FR-041: what is held is the latest value of the held side.
#[test]
fn a_held_discount_is_listed_with_its_latest_value() {
    let (a, b, shop, _) = shared();
    let sale = a.sell(&shop, 3);
    b.pull(&a);
    tick();
    save(&a, &sale, sale_input(&shop, 1, 1.0, None));
    tick();
    save(&b, &sale, sale_input(&shop, 3, 1.0, Some(5.0)));
    tick();
    save(&b, &sale, sale_input(&shop, 3, 1.0, Some(4.0)));
    merge(&a, &b);

    for replica in [&a, &b] {
        let held: Vec<i64> = replica
            .prepare("SELECT seq FROM ConflictPart WHERE role = 'held'")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let latest = b.own_lines().pop().unwrap();
        assert_eq!(held, [envelope(&latest)["seq"].as_i64().unwrap()]);
        assert_eq!(replica.value::<f64>("Sale", &sale, "discount"), 0.0);
    }
}

/// FR-022 and FR-024: an edit of the items whose correction is held is held whole, and the other way
/// round.
#[test]
fn an_edit_of_the_items_is_one_unit_with_its_correction() {
    for items_first in [false, true] {
        let (a, b, shop, _) = shared();
        let sale = a.sell(&shop, 3);
        b.pull(&a);
        tick();
        // One device changes the paid amount only, the other the items and the paid amount.
        let (first, second) = if items_first {
            (
                sale_input(&shop, 2, 3.0, None),
                sale_input(&shop, 3, 4.0, None),
            )
        } else {
            (
                sale_input(&shop, 3, 4.0, None),
                sale_input(&shop, 2, 3.0, None),
            )
        };
        save(&a, &sale, first);
        tick();
        save(&b, &sale, second);

        merge(&a, &b);

        let (sold, paid) = if items_first { (2, 3.0) } else { (3, 4.0) };
        for replica in [&a, &b] {
            let quantity: i64 = replica
                .query_row(
                    "SELECT SUM(quantity) FROM SaleItem WHERE saleId = ?1",
                    [&sale],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(quantity, sold);
            assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), paid);
            assert_eq!(
                replica.value::<i64>("ProductBatch", &shop.batch, "quantity"),
                100 - sold
            );
            assert_eq!(kinds(replica), ["paid_correction"]);
        }
    }
}

/// FR-046: an amount that was already wrong before the upgrade is not a payment conflict.
#[test]
fn a_sale_out_of_range_before_the_upgrade_is_not_a_conflict() {
    const DATE: &str = "'2026-03-01T10:00:00.000+00:00'";
    let replica = Replica::upgraded(&format!(
        "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('inv-1', 'Main', {DATE}, {DATE});
         INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
             VALUES ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', {DATE}, {DATE});
         INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt)
             VALUES ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'inv-1', {DATE}, {DATE});
         INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt)
             VALUES ('sale-over', 'user-ada', 'cust-ali', 'inv-1', 50, {DATE}, {DATE}, 0, {DATE}, {DATE});"
    ));

    rebuild_all(&replica).unwrap();

    assert_eq!(kinds(&replica), Vec::<String>::new());
    let issues: i64 = replica
        .query_row(
            "SELECT COUNT(*) FROM DataIssue WHERE kind = 'paid_out_of_range' AND saleId = 'sale-over'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(issues, 1);
}

/// The only admin takes a username that an earlier create of another user holds. It keeps the name
/// (FR-048), so its claim is the applied one and the other is held (T092).
#[test]
fn the_kept_admin_that_takes_back_a_username_holds_the_applied_claim() {
    let (a, b, shop, at) = shared();
    let other = a.user_at(at, &shop.user, "boss", "assistant");
    b.edit_at(at + 1, &shop.user, "User", &shop.user, "username", "boss");

    merge(&a, &b);

    for replica in [&a, &b] {
        assert_eq!(
            replica.value::<String>("User", &shop.user, "username"),
            "boss"
        );
        let role = |user: &str| -> String {
            replica
                .query_row(
                    "SELECT p.role FROM ConflictPart p JOIN Conflict c ON c.id = p.conflictId
                     WHERE c.type = 'duplicate_username' AND p.recordId = ?1",
                    [user],
                    |row| row.get(0),
                )
                .unwrap()
        };
        assert_eq!(role(&shop.user), "applied");
        assert_eq!(role(&other), "held");
    }
}

/// Resolving that conflict settles the claim as it is held now, and closes it everywhere.
#[test]
fn the_swapped_username_conflict_can_be_resolved() {
    use inventory_management::sync::actor::acting_user;
    use inventory_management::sync::conflicts::{resolve, Resolution};

    let (a, b, shop, at) = shared();
    a.user_at(at, &shop.user, "boss", "assistant");
    b.edit_at(at + 1, &shop.user, "User", &shop.user, "username", "boss");
    merge(&a, &b);
    let id: String = a
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'duplicate_username'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    tick();

    let actor = acting_user(&a, &shop.user).unwrap();
    resolve(&a, &actor, &id, &Resolution::default()).unwrap();
    merge(&a, &b);

    for replica in [&a, &b] {
        let open: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM Conflict WHERE state = 'open'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(open, 0);
        assert_eq!(
            replica.value::<String>("User", &shop.user, "username"),
            "boss"
        );
    }
}
