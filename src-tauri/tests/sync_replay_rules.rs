#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T039 and T040: how replay settles concurrent edits of one field (research R5) and deletes
//! that something else had not seen (research R4), and that the currency handover's change (R12) is
//! received like any other.

mod common;

use common::sync::{
    assert_converged, converge, now_ms, snapshot, tick, Replica, Resolving, Shop, INVENTORY, PRICE,
    STOCK,
};
use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::handover::preferences::CurrencyCode;
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::sales::{write as sale_write, SalePaymentInput};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::users::repo as users;

/// A shop on the first database that the others have received.
fn shared<const N: usize>() -> ([Replica; N], Shop) {
    let replicas: [Replica; N] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open(&replicas[0], "owner");
    for other in &replicas[1..] {
        other.pull(&replicas[0]);
    }
    (replicas, shop)
}

fn price(replica: &Replica, shop: &Shop) -> f64 {
    replica.value("Product", &shop.product, "unitPrice")
}

fn description(replica: &Replica, shop: &Shop) -> Option<String> {
    replica.value("Product", &shop.product, "description")
}

fn quantity(replica: &Replica, shop: &Shop) -> i64 {
    replica.value("ProductBatch", &shop.batch, "quantity")
}

fn has(replica: &Replica, table: &str, id: &str) -> bool {
    replica
        .query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM \"{table}\" WHERE id = ?1)"),
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

fn set_price(replica: &Replica, shop: &Shop, at: i64, value: f64) {
    replica.edit_at(at, &shop.user, "Product", &shop.product, "unitPrice", value);
}

fn describe(replica: &Replica, shop: &Shop, at: i64, value: &str) {
    replica.edit_at(
        at,
        &shop.user,
        "Product",
        &shop.product,
        "description",
        value,
    );
}

fn correct(replica: &Replica, shop: &Shop, quantity: i32) {
    products::update(
        replica,
        &shop.batch,
        &ProductBatchInput {
            id: Some(shop.batch.clone()),
            product_id: Some(shop.product.clone()),
            name: None,
            description: None,
            unit_price: Some(price(replica, shop)),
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

fn pay(replica: &Replica, shop: &Shop, sale: &str, amount: f64) {
    sale_write::update_payment(
        replica,
        sale,
        &SalePaymentInput {
            user_id: shop.user.clone(),
            amount,
            pay_due_date: "2026-12-31T00:00:00.000Z".to_owned(),
        },
    )
    .unwrap();
}

// ---- registers ----------------------------------------------------------------------------------

#[test]
fn of_three_concurrent_values_the_earliest_applies() {
    let (replicas, shop) = shared::<3>();
    let [a, b, c] = &replicas;
    let at = now_ms();
    set_price(c, &shop, at + 2_000, 7.0);
    set_price(b, &shop, at + 1_000, 5.0);
    set_price(a, &shop, at, 3.0);

    converge(&[c, b, a]);

    for replica in [a, b, c] {
        assert_eq!(price(replica, &shop), 3.0);
    }
    assert_converged(&[a, b, c]);
}

#[test]
fn equal_values_are_one_side_whose_later_edits_all_count() {
    let (replicas, shop) = shared::<3>();
    let [a, b, c] = &replicas;
    let at = now_ms();
    describe(a, &shop, at, "brown");
    describe(c, &shop, at + 500, "white");
    describe(b, &shop, at + 1_000, "brown");
    describe(b, &shop, at + 2_000, "brown basmati");

    converge(&[a, b, c]);

    // A's side started first, B's equal value joined it, so B's later edit continues that side.
    for replica in [a, b, c] {
        assert_eq!(
            description(replica, &shop).as_deref(),
            Some("brown basmati")
        );
    }
    assert_converged(&[a, b, c]);
}

#[test]
fn an_edit_of_the_applied_value_extends_it_and_the_held_value_stays_held() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let at = now_ms();
    set_price(a, &shop, at, 3.0);
    set_price(b, &shop, at + 1_000, 9.0);
    converge(&[a, b]);
    assert_eq!(price(b, &shop), 3.0);

    set_price(b, &shop, at + 2_000, 5.0);
    converge(&[a, b]);

    assert_eq!(price(a, &shop), 5.0);
    assert_converged(&[a, b]);
}

// ---- deletes ------------------------------------------------------------------------------------

#[test]
fn a_delete_is_held_by_an_edit_it_had_not_seen() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let customer = a.add_customer(&shop, "Nadia", None);
    b.pull(a);
    customers::delete(a, &customer, &shop.user).unwrap();
    b.edit_at(
        now_ms(),
        &shop.user,
        "Customer",
        &customer,
        "address",
        "Cairo",
    );

    converge(&[a, b]);

    for replica in [a, b] {
        let address: String = replica.value("Customer", &customer, "address");
        assert_eq!(address, "Cairo");
    }
    assert_converged(&[a, b]);
}

#[test]
fn a_delete_made_after_seeing_the_edit_applies() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let customer = a.add_customer(&shop, "Nadia", None);
    b.pull(a);
    b.edit_at(
        now_ms(),
        &shop.user,
        "Customer",
        &customer,
        "address",
        "Cairo",
    );
    a.pull(b);
    customers::delete(a, &customer, &shop.user).unwrap();

    converge(&[a, b]);

    assert!(!has(a, "Customer", &customer));
    assert!(!has(b, "Customer", &customer));
    assert_converged(&[a, b]);
}

#[test]
fn a_customer_deleted_elsewhere_is_kept_for_a_new_sale() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let customer = a.add_customer(&shop, "Nadia", None);
    b.pull(a);
    customers::delete(a, &customer, &shop.user).unwrap();
    let sale = b.sell_to(&shop, &customer, 2);

    converge(&[a, b]);

    for replica in [a, b] {
        assert!(has(replica, "Customer", &customer));
        assert!(has(replica, "Sale", &sale));
        assert_eq!(quantity(replica, &shop), i64::from(STOCK) - 2);
    }
    assert_converged(&[a, b]);
}

#[test]
fn a_restored_sale_brings_back_the_customer_it_refers_to() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let customer = a.add_customer(&shop, "Nadia", None);
    let sale = a.sell_to(&shop, &customer, 3);
    pay(a, &shop, &sale, 3.0);
    b.pull(a);
    a.delete_sale(&shop, &sale);
    customers::delete(a, &customer, &shop.user).unwrap();
    b.edit_at(
        now_ms(),
        &shop.user,
        "Sale",
        &sale,
        "payDueDate",
        "2027-01-31T00:00:00.000+00:00",
    );

    converge(&[a, b]);

    for replica in [a, b] {
        assert!(has(replica, "Sale", &sale), "the sale is back");
        assert!(has(replica, "Customer", &customer), "so is its customer");
        assert_eq!(quantity(replica, &shop), i64::from(STOCK) - 3);
        let paid: f64 = replica.value("Sale", &sale, "paidAmount");
        assert_eq!(paid, 4.0);
    }
    assert_converged(&[a, b]);
}

/// A edits and deletes a sale while B deletes it: B's delete had not seen the edit and is held, A's
/// applies, and the stock returns once.
#[test]
fn one_applied_delete_of_a_record_is_enough() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let sale = a.sell(&shop, 3);
    b.pull(a);
    // B's delete comes first in agreed order, so its return movement is not simply the first one.
    b.delete_sale(&shop, &sale);
    a.edit_at(
        now_ms() + 1_000,
        &shop.user,
        "Sale",
        &sale,
        "payDueDate",
        "2027-01-31T00:00:00.000+00:00",
    );
    a.delete_sale(&shop, &sale);

    converge(&[a, b]);

    for replica in [a, b] {
        assert!(!has(replica, "Sale", &sale));
        assert_eq!(quantity(replica, &shop), i64::from(STOCK));
    }
    assert_converged(&[a, b]);
}

#[test]
fn a_batch_delete_is_held_by_a_sale_of_it() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    products::delete(a, &shop.batch, &shop.user).unwrap();
    let sale = b.sell(&shop, 2);

    converge(&[a, b]);

    for replica in [a, b] {
        assert!(has(replica, "Sale", &sale));
        assert_eq!(quantity(replica, &shop), i64::from(STOCK) - 2);
        assert_eq!(price(replica, &shop), PRICE);
    }
    assert_converged(&[a, b]);
}

#[test]
fn an_inventory_delete_is_held_by_an_edit_inside_it() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    inventories::create(a, "Second", None, &shop.user).unwrap();
    let sale = a.sell(&shop, 1);
    b.pull(a);
    inventories::delete(a, INVENTORY, &shop.user).unwrap();
    describe(b, &shop, now_ms(), "kept");

    converge(&[a, b]);

    for replica in [a, b] {
        assert!(has(replica, "Inventory", INVENTORY));
        assert!(has(replica, "Sale", &sale));
        assert!(has(replica, "Customer", &shop.customer));
        assert!(has(replica, "Provider", &shop.provider));
        assert_eq!(description(replica, &shop).as_deref(), Some("kept"));
        assert_eq!(quantity(replica, &shop), i64::from(STOCK) - 1);
    }
    assert_converged(&[a, b]);
}

// ---- the currency handover ----------------------------------------------------------------------

const OLD_DATA: &str = "
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
";

#[test]
fn the_handover_change_is_received_by_a_device_that_joined_before_it_and_by_a_new_one() {
    let upgraded = Replica::upgraded(OLD_DATA);
    let earlier = Replica::new_install();
    earlier.pull(&upgraded);

    inventories::adopt_device_currency(&upgraded, CurrencyCode::Sar).unwrap();
    let report = earlier.pull(&upgraded);
    assert_eq!((report.applied, report.rejected), (1, 0));
    let later = Replica::new_install();
    later.pull(&upgraded);

    for replica in [&upgraded, &earlier, &later] {
        let currency: String = replica.value("Inventory", INVENTORY, "currency");
        assert_eq!(currency, "SAR");
    }
    assert_converged(&[&upgraded, &earlier, &later]);
}

#[test]
fn the_handover_after_an_ordinary_save_is_received_too() {
    let upgraded = Replica::upgraded(OLD_DATA);
    let earlier = Replica::new_install();
    earlier.pull(&upgraded);
    customers::update(
        &upgraded,
        "cust-ali",
        &CustomerInput {
            firstname: "Aly".to_owned(),
            lastname: "Hassan".to_owned(),
            phone: None,
            address: None,
        },
        "user-ada",
    )
    .unwrap();

    inventories::adopt_device_currency(&upgraded, CurrencyCode::Sar).unwrap();
    let report = earlier.pull(&upgraded);

    assert_eq!((report.applied, report.rejected), (2, 0));
    assert_converged(&[&upgraded, &earlier]);
}

// ---- reused ids (T082, T087) --------------------------------------------------------------------

/// `lines` with every `from` replaced by `to`: the same changes, naming another record.
fn renamed(lines: &[Vec<u8>], pairs: &[(&str, &str)]) -> Vec<Vec<u8>> {
    lines
        .iter()
        .map(|line| {
            let mut text = String::from_utf8(line.clone()).unwrap();
            for (from, to) in pairs {
                text = text.replace(from, to);
            }
            text.into_bytes()
        })
        .collect()
}

fn ids(replica: &Replica, sql: &str, of: &str) -> String {
    replica.query_row(sql, [of], |row| row.get(0)).unwrap()
}

/// What another database made after `shared`, one line per change.
fn own_after(replica: &Replica, before: usize) -> Vec<Vec<u8>> {
    replica.own_lines().split_off(before)
}

/// Delivers `first` (made by A) and `forged` (made by B, reusing ids of A's) in both orders and at
/// once, each with an unrelated change. All three end up alike, with `rows` of `table`.
fn every_order(a: &Replica, shop: &Shop, first: &[Vec<u8>], forged: &[Vec<u8>]) -> [Replica; 3] {
    let receivers: [Replica; 3] = std::array::from_fn(|_| {
        let replica = Replica::new_install();
        // Everything A had before the change in question.
        let mut lines = a.lines();
        lines.retain(|line| !first.contains(line));
        replica.receive_lines(a, &lines);
        replica
    });
    let [one, two, three] = &receivers;
    one.receive_lines(a, first);
    one.receive_lines(a, forged);
    two.receive_lines(a, forged);
    two.receive_lines(a, first);
    let both: Vec<Vec<u8>> = forged.iter().chain(first).cloned().collect();
    three.receive_lines(a, &both);
    for replica in &receivers {
        assert_eq!(replica.count("User"), 1, "the shop of {}", shop.user);
    }
    assert_converged(&[one, two, three]);
    for replica in &receivers {
        let noted: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM SyncDiagnostic WHERE code = 'rejected: a reused id'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(noted >= 1, "the ignored change is not diagnosed");
    }
    receivers
}

#[test]
fn a_record_id_used_twice_keeps_the_earlier_record() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let first_before = a.own_lines().len();
    let first = a.add_customer(&shop, "Nadia", None);
    std::thread::sleep(std::time::Duration::from_millis(3));
    let second = b.add_customer(&shop, "Omar", None);
    let extra = b.add_customer(&shop, "Sami", None);
    let forged = renamed(&b.own_lines(), &[(&second, &first)]);

    let receivers = every_order(a, &shop, &own_after(a, first_before), &forged);

    for replica in &receivers {
        assert_eq!(
            replica.value::<String>("Customer", &first, "firstname"),
            "Nadia"
        );
        assert!(has(replica, "Customer", &extra), "the unrelated change");
    }
}

#[test]
fn a_line_id_used_twice_keeps_the_earlier_sale() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let first_before = a.own_lines().len();
    let first = a.sell(&shop, 2);
    std::thread::sleep(std::time::Duration::from_millis(3));
    let second = b.sell(&shop, 5);
    let line = "SELECT id FROM SaleItem WHERE saleId = ?1";
    let (ours, theirs) = (ids(a, line, &first), ids(b, line, &second));
    let forged = renamed(&b.own_lines(), &[(&theirs, &ours)]);

    let receivers = every_order(a, &shop, &own_after(a, first_before), &forged);

    for replica in &receivers {
        assert!(has(replica, "Sale", &first));
        assert!(
            !has(replica, "Sale", &second),
            "the whole change is ignored"
        );
        assert_eq!(quantity(replica, &shop), i64::from(STOCK) - 2);
    }
}

#[test]
fn a_sale_id_used_twice_keeps_the_earlier_sale_and_what_followed_it_is_ignored() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let first_before = a.own_lines().len();
    let first = a.sell(&shop, 2);
    std::thread::sleep(std::time::Duration::from_millis(3));
    let second = b.sell(&shop, 5);
    pay(b, &shop, &second, 3.0);
    let forged = renamed(&b.own_lines(), &[(&second, &first)]);

    let receivers = every_order(a, &shop, &own_after(a, first_before), &forged);

    for replica in &receivers {
        assert_eq!(replica.value::<f64>("Sale", &first, "paidAmount"), 1.0);
        assert_eq!(quantity(replica, &shop), i64::from(STOCK) - 2);
    }
}

#[test]
fn a_movement_id_used_twice_keeps_the_earlier_movement() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let first_before = a.own_lines().len();
    let first = a.sell(&shop, 2);
    std::thread::sleep(std::time::Duration::from_millis(3));
    let second = b.sell(&shop, 5);
    let movement = "SELECT id FROM StockMovement WHERE saleId = ?1";
    let (ours, theirs) = (ids(a, movement, &first), ids(b, movement, &second));
    let forged = renamed(&b.own_lines(), &[(&theirs, &ours)]);

    let receivers = every_order(a, &shop, &own_after(a, first_before), &forged);

    for replica in &receivers {
        assert!(
            !has(replica, "Sale", &second),
            "the whole change is ignored"
        );
        assert_eq!(quantity(replica, &shop), i64::from(STOCK) - 2);
    }
}

#[test]
fn a_payment_id_used_twice_keeps_the_earlier_payment() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let first_before = a.own_lines().len();
    let first = a.sell(&shop, 2);
    std::thread::sleep(std::time::Duration::from_millis(3));
    let second = b.sell(&shop, 5);
    let payment = "SELECT id FROM Payment WHERE saleId = ?1";
    let (ours, theirs) = (ids(a, payment, &first), ids(b, payment, &second));
    let forged = renamed(&b.own_lines(), &[(&theirs, &ours)]);

    let receivers = every_order(a, &shop, &own_after(a, first_before), &forged);

    for replica in &receivers {
        assert!(
            !has(replica, "Sale", &second),
            "the whole change is ignored"
        );
        assert_eq!(replica.value::<f64>("Sale", &first, "paidAmount"), 1.0);
    }
}

/// Delivers A's and B's changes to two new databases in both orders, and compares them.
fn both_orders(a: &Replica, first: &[Vec<u8>], forged: &[Vec<u8>]) -> [Replica; 2] {
    let receivers: [Replica; 2] = std::array::from_fn(|_| {
        let replica = Replica::new_install();
        let mut lines = a.lines();
        lines.retain(|line| !first.contains(line));
        replica.receive_lines(a, &lines);
        replica
    });
    let [one, two] = &receivers;
    one.receive_lines(a, first);
    one.receive_lines(a, forged);
    two.receive_lines(a, forged);
    two.receive_lines(a, first);
    assert_converged(&[one, two]);
    receivers
}

/// A payment and a count correction of a sale and batch that both have.
#[test]
fn reused_ids_on_a_shared_sale_and_batch_keep_the_earlier_ones() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let sale = a.sell(&shop, 2);
    b.pull(a);
    let first_before = a.own_lines().len();
    std::thread::sleep(std::time::Duration::from_millis(3));
    pay(a, &shop, &sale, 3.0);
    correct(a, &shop, 90);
    std::thread::sleep(std::time::Duration::from_millis(3));
    pay(b, &shop, &sale, 1.0);
    correct(b, &shop, 50);
    let newest = |replica: &Replica, table: &str| -> String {
        replica
            .query_row(
                &format!("SELECT id FROM \"{table}\" ORDER BY rowid DESC LIMIT 1"),
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    let forged = renamed(
        &b.own_lines(),
        &[
            (&newest(b, "Payment"), &newest(a, "Payment")),
            (&newest(b, "StockMovement"), &newest(a, "StockMovement")),
        ],
    );

    let receivers = both_orders(a, &own_after(a, first_before), &forged);

    for replica in &receivers {
        assert_eq!(replica.value::<f64>("Sale", &sale, "paidAmount"), 4.0);
        assert_eq!(quantity(replica, &shop), 90);
    }
}

/// A deleted sale holds no row, so its line and payment ids are not taken.
#[test]
fn the_ids_of_a_deleted_sale_may_be_used_again() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let first_before = a.own_lines().len();
    let first = a.sell(&shop, 2);
    let line = "SELECT id FROM SaleItem WHERE saleId = ?1";
    let payment = "SELECT id FROM Payment WHERE saleId = ?1";
    let ours = (ids(a, line, &first), ids(a, payment, &first));
    a.delete_sale(&shop, &first);
    std::thread::sleep(std::time::Duration::from_millis(3));
    let second = b.sell(&shop, 5);
    let theirs = (ids(b, line, &second), ids(b, payment, &second));
    let forged = renamed(
        &b.own_lines(),
        &[(&theirs.0, &ours.0), (&theirs.1, &ours.1)],
    );

    let receivers = both_orders(a, &own_after(a, first_before), &forged);

    for replica in &receivers {
        assert!(has(replica, "Sale", &second));
        assert_eq!(replica.value::<f64>("Sale", &second, "paidAmount"), 1.0);
        assert_eq!(quantity(replica, &shop), i64::from(STOCK) - 5);
    }
}

/// A batch ID used twice does not lift a batch that was really below zero at the upgrade: its starting
/// records explain the quantity, so it keeps it (FR-030).
#[test]
fn a_reused_batch_id_leaves_a_batch_upgraded_below_zero_as_it_was() {
    const BATCH: &str = "0b7e6b0a-2f57-4f4e-9d2a-6c1f3a9e4d11";
    let at = "2026-01-01T00:00:00.000+00:00";
    let a = Replica::upgraded(&format!(
        "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('inv-1', 'Main', '{at}', '{at}');
         INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
             VALUES ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '{at}', '{at}');
         INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt)
             VALUES ('prod-sugar', 'Sugar', NULL, 2, 'inv-1', '{at}', '{at}');
         INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt)
             VALUES ('{BATCH}', 'prod-sugar', NULL, NULL, -2, '{at}');"
    ));
    let stock = |replica: &Replica| replica.value::<i64>("ProductBatch", BATCH, "quantity");
    assert_eq!(stock(&a), -2);

    // A database that never saw that one names its own new batch with the same ID, later. Had it
    // seen the batch, the checks would reject the change as a record created twice.
    let b = Replica::new_install();
    let shop = Shop::open(&b, "owner");
    let forged = renamed(&b.own_lines(), &[(&shop.batch, BATCH)]);

    let receivers = both_orders(&a, &a.lines(), &forged);
    a.receive_lines(&a, &forged);

    let [one, two] = &receivers;
    assert_converged(&[&a, one, two]);
    for replica in [&a, one, two] {
        // The change must have been left out for the reuse, not rejected by a check.
        let noted: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM SyncDiagnostic WHERE code = 'rejected: a reused id'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(noted >= 1, "the reused id was not reached");
        assert_eq!(stock(replica), -2);
        let kept = snapshot(replica);
        rebuild_all(replica).unwrap();
        assert_eq!(snapshot(replica), kept);
    }
}

// ---- an admin whose delete was held (spec 012 T131) ---------------------------------------------

fn role(replica: &Replica, user: &str) -> Option<String> {
    has(replica, "User", user).then(|| replica.value("User", user, "role"))
}

fn open_conflicts(replica: &Replica) -> Vec<String> {
    replica
        .prepare("SELECT type FROM Conflict WHERE state IN ('open', 'needs_review') ORDER BY type")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Two admins delete each other: the second one's delete of the owner is held.
fn deleted_each_other() -> ([Replica; 2], String, String) {
    let ([one, two], shop) = shared::<2>();
    let owner = shop.user.clone();
    let second = one.user_at(now_ms(), &owner, "second", "admin");
    two.pull(&one);
    tick();
    users::delete(&one, &second, &owner).unwrap();
    tick();
    users::delete(&two, &owner, &second).unwrap();
    tick();
    converge(&[&one, &two]);
    assert_eq!(role(&one, &owner).as_deref(), Some("admin"));
    assert_eq!(open_conflicts(&one), ["last_admin"]);
    ([one, two], owner, second)
}

/// The owner keeps what applies.
fn keep_the_admin(replica: &Replica, owner: &str) {
    let conflict: String = replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'last_admin'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let keep = Resolving::of(replica, &conflict, serde_json::json!({"kind": "keep"}));
    keep.check(replica, owner).expect("a valid resolution");
    keep.store(replica, owner);
    tick();
}

#[test]
fn a_held_admin_is_deleted_later_once_another_admin_exists() {
    for kept_by_decision in [false, true] {
        let ([one, two], owner, _) = deleted_each_other();
        if kept_by_decision {
            keep_the_admin(&one, &owner);
        }
        let third = one.user_at(now_ms(), &owner, "third", "admin");
        tick();

        users::delete(&one, &owner, &third).unwrap();

        assert_eq!(role(&one, &owner), None, "{kept_by_decision}");
        rebuild_all(&one).unwrap();
        assert_eq!(role(&one, &owner), None, "{kept_by_decision}");
        converge(&[&one, &two]);
        assert_converged(&[&one, &two]);
        for replica in [&one, &two] {
            assert_eq!(role(replica, &owner), None, "{kept_by_decision}");
            assert!(open_conflicts(replica).is_empty(), "{kept_by_decision}");
        }
    }
}

/// The later delete is judged at its own place: here the held admin takes the other one's role, or
/// deletes them, at the same time.
#[test]
fn a_held_admin_deleted_again_while_still_the_last_is_held_again() {
    for kept_by_decision in [false, true] {
        for delete_first in [true, false] {
            for demotes in [true, false] {
                let case = format!(
                    "decided {kept_by_decision}, delete first {delete_first}, demotes {demotes}"
                );
                let ([one, two], owner, _) = deleted_each_other();
                if kept_by_decision {
                    keep_the_admin(&one, &owner);
                }
                let third = one.user_at(now_ms(), &owner, "third", "admin");
                converge(&[&one, &two]);
                tick();
                let again = || {
                    users::delete(&two, &owner, &third).unwrap();
                    tick();
                };
                let against = || {
                    if demotes {
                        one.edit_at(now_ms(), &owner, "User", &third, "role", "assistant");
                    } else {
                        users::delete(&one, &third, &owner).unwrap();
                    }
                    tick();
                };
                if delete_first {
                    again();
                    against();
                } else {
                    against();
                    again();
                }
                converge(&[&one, &two]);
                assert_converged(&[&one, &two]);

                for replica in [&one, &two] {
                    for rebuilt in [false, true] {
                        if rebuilt {
                            rebuild_all(replica).unwrap();
                        }
                        let admins = [&owner, &third]
                            .iter()
                            .filter(|user| role(replica, user).as_deref() == Some("admin"))
                            .count();
                        assert_eq!(admins, 1, "{case}");
                        assert_eq!(open_conflicts(replica), ["last_admin"], "{case}");
                    }
                }
            }
        }
    }
}
