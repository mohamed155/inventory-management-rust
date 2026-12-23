#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T044, T045, T047 and T051: concurrent item edits, held correction payments, how conflicts
//! are identified and listed, and what the batch trigger lets the replay write.

mod common;

use std::thread::sleep;
use std::time::Duration;

use common::sync::{assert_converged, converge, now_ms, Replica, Shop, INVENTORY, PRICE, STOCK};
use inventory_management::customers::repo as customers;
use inventory_management::ledger::payments::sale_payments;
use inventory_management::sales::{write as sale_write, SaleInput, SaleLineInput};
use inventory_management::sync::conflicts::{conflict, conflicts, ConflictFilter, HIDDEN};

/// The next write, on any database, gets a later clock than the last one.
fn tick() {
    sleep(Duration::from_millis(3));
}

fn edit_sale(replica: &Replica, shop: &Shop, sale: &str, quantity: i32, paid: f64) {
    sale_write::update_with_items(
        replica,
        INVENTORY,
        sale,
        &SaleInput {
            user_id: shop.user.clone(),
            paid_amount: paid,
            discount: None,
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
        },
    )
    .unwrap();
}

/// Two databases that both have a sale of 3 units, paid 1.0.
fn shared_sale() -> ([Replica; 2], Shop, String) {
    let replicas: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open(&replicas[0], "owner");
    let sale = replicas[0].sell(&shop, 3);
    replicas[1].pull(&replicas[0]);
    tick();
    (replicas, shop, sale)
}

/// Quantity of the batch, units on the sale's lines, and its paid amount.
fn state(replica: &Replica, shop: &Shop, sale: &str) -> (i64, i64, f64) {
    replica
        .query_row(
            "SELECT b.quantity, (SELECT SUM(quantity) FROM SaleItem WHERE saleId = s.id), s.paidAmount
             FROM ProductBatch b, Sale s WHERE b.id = ?1 AND s.id = ?2",
            [shop.batch.as_str(), sale],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap()
}

fn history(replica: &Replica, sale: &str) -> Vec<f64> {
    sale_payments(replica, sale)
        .unwrap()
        .iter()
        .map(|payment| payment.amount)
        .collect()
}

fn listed(replica: &Replica) -> Vec<inventory_management::sync::conflicts::Conflict> {
    conflicts(replica, &ConflictFilter::default()).unwrap()
}

#[test]
fn a_later_item_edit_is_held_with_its_movements_and_correction() {
    let ([a, b], shop, sale) = shared_sale();
    edit_sale(&a, &shop, &sale, 5, 1.0);
    tick();
    edit_sale(&b, &shop, &sale, 7, 2.0);
    converge(&[&a, &b]);

    let stock = i64::from(STOCK);
    for replica in [&a, &b] {
        assert_eq!(state(replica, &shop, &sale), (stock - 5, 5, 1.0));
        assert_eq!(history(replica, &sale), [1.0]);
        let found = listed(replica);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].conflict_type, "items");
        let roles: Vec<(&str, i64)> = found[0]
            .parts
            .iter()
            .map(|part| {
                let lines = part.value.as_ref().unwrap();
                (part.role.as_str(), lines[0]["quantity"].as_i64().unwrap())
            })
            .collect();
        assert_eq!(roles, [("applied", 5), ("held", 7)]);
    }
    assert_eq!(listed(&a)[0].id, listed(&b)[0].id);
    assert_converged(&[&a, &b]);
}

#[test]
fn a_held_side_is_held_with_every_later_step_of_it() {
    let ([a, b], shop, sale) = shared_sale();
    edit_sale(&a, &shop, &sale, 5, 1.0);
    tick();
    edit_sale(&b, &shop, &sale, 7, 1.0);
    edit_sale(&b, &shop, &sale, 9, 1.0);
    tick();
    edit_sale(&a, &shop, &sale, 4, 1.0);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(state(replica, &shop, &sale), (i64::from(STOCK) - 4, 4, 1.0));
        assert_eq!(listed(replica).len(), 1);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn the_same_item_edit_on_two_devices_counts_once() {
    let ([a, b], shop, sale) = shared_sale();
    edit_sale(&a, &shop, &sale, 5, 1.0);
    tick();
    edit_sale(&b, &shop, &sale, 5, 1.0);
    converge(&[&a, &b]);
    for replica in [&a, &b] {
        assert_eq!(state(replica, &shop, &sale), (i64::from(STOCK) - 5, 5, 1.0));
        assert_eq!(listed(replica), []);
    }
    assert_converged(&[&a, &b]);
}

#[test]
fn a_third_password_joins_the_conflict_and_no_password_is_listed() {
    let replicas: [Replica; 3] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open(&replicas[0], "owner");
    let [a, b, c] = &replicas;
    b.pull(a);
    c.pull(a);
    let now = now_ms();
    a.edit_at(
        now + 10,
        &shop.user,
        "User",
        &shop.user,
        "password",
        "secret-a",
    );
    b.edit_at(
        now + 20,
        &shop.user,
        "User",
        &shop.user,
        "password",
        "secret-b",
    );
    c.edit_at(
        now + 30,
        &shop.user,
        "User",
        &shop.user,
        "password",
        "secret-c",
    );

    converge(&[a, b]);
    let id = listed(a)[0].id.clone();
    converge(&[a, b, c]);
    for replica in [a, b, c] {
        let found = conflict(replica, &id).unwrap();
        assert_eq!(
            (found.conflict_type.as_str(), found.parts.len()),
            ("field", 3)
        );
        assert_eq!(found.field.as_deref(), Some("password"));
        for part in &found.parts {
            assert_eq!(part.value.as_ref().unwrap().as_str(), Some(HIDDEN));
        }
        assert!(!format!("{found:?}").contains("secret"));
    }
    assert_converged(&[a, b, c]);
}

#[test]
fn only_the_replay_may_lower_a_negative_batch_and_not_below_its_baseline() {
    let replica = Replica::new_install();
    let set_mode = |mode: &str| {
        replica
            .execute("UPDATE SyncState SET mode = ?1, currentChange = 1", [mode])
            .unwrap();
    };
    let write = |batch: &str, quantity: i64| {
        replica
            .execute(
                "UPDATE ProductBatch SET quantity = ?1 WHERE id = ?2",
                rusqlite::params![quantity, batch],
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    let refused = |batch: &str, quantity: i64| {
        let error = write(batch, quantity).unwrap_err();
        assert!(error.contains("NEGATIVE_STOCK"), "{error}");
    };
    // Rolled back at the end: the rows are not logged.
    replica.execute_batch("BEGIN").unwrap();
    set_mode("apply");
    replica
        .execute_batch(
            "INSERT INTO Product (id, name, unitPrice, inventoryId, createdAt, updatedAt)
                 VALUES ('p', 'P', 1.0, 'default', '', '');
             INSERT INTO BatchBaseline (batchId, quantity) VALUES ('negative', -5), ('positive', 5);
             INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES
                 ('negative', 'p', 0, ''), ('positive', 'p', 0, ''), ('none', 'p', 0, '');",
        )
        .unwrap();

    write("negative", -2).unwrap();
    write("negative", -4).unwrap();
    write("negative", -5).unwrap();
    refused("negative", -6);
    refused("positive", -1);
    refused("none", -1);

    write("negative", -2).unwrap();
    for mode in ["none", "local"] {
        set_mode(mode);
        refused("negative", -3);
    }
    replica.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn a_held_delete_is_shown_by_what_held_it_and_keeps_its_id() {
    let replicas: [Replica; 3] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open(&replicas[0], "owner");
    let [a, b, c] = &replicas;
    let customer = a.add_customer(&shop, "Mona", None);
    b.pull(a);
    c.pull(a);
    tick();
    customers::delete(a, &customer, &shop.user).unwrap();
    tick();
    b.sell_to(&shop, &customer, 1);
    tick();
    c.edit_at(
        now_ms(),
        &shop.user,
        "Customer",
        &customer,
        "address",
        "Giza",
    );

    let held = |replica: &Replica| -> (String, String) {
        let found = listed(replica);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].scope_id, customer);
        (found[0].id.clone(), found[0].conflict_type.clone())
    };
    converge(&[a, b]);
    let (id, shown) = held(a);
    assert_eq!(shown, "add_delete");
    converge(&[a, b, c]);
    for replica in [a, b, c] {
        assert_eq!(held(replica), (id.clone(), "edit_delete".to_owned()));
    }
    assert_converged(&[a, b, c]);
}

/// The type and the parts of every conflict of `record`.
fn parts_of(replica: &Replica, record: &str) -> (String, Vec<(String, i64, String, String)>) {
    let found = conflicts(
        replica,
        &ConflictFilter {
            scope_id: Some(record.to_owned()),
            ..ConflictFilter::default()
        },
    )
    .unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let parts = found[0]
        .parts
        .iter()
        .map(|part| {
            (
                part.device_id.clone(),
                part.seq,
                part.role.clone(),
                part.record_id.clone(),
            )
        })
        .collect();
    (found[0].conflict_type.clone(), parts)
}

#[test]
fn a_later_ordinary_sale_does_not_join_a_shortage() {
    let replicas: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let [a, b] = &replicas;
    let shop = Shop::open_with_stock(a, "owner", 3);
    b.pull(a);
    tick();
    a.sell(&shop, 3);
    tick();
    b.sell(&shop, 3);
    converge(&[a, b]);
    let before = parts_of(a, &shop.batch);
    tick();
    a.buy(&shop, 10);
    a.sell(&shop, 2);
    converge(&[a, b]);
    for replica in [a, b] {
        assert_eq!(parts_of(replica, &shop.batch), before);
    }
    assert_converged(&[a, b]);
}

#[test]
fn a_later_save_of_a_record_that_came_back_does_not_join_its_conflict() {
    let replicas: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let [a, b] = &replicas;
    let shop = Shop::open(a, "owner");
    let customer = a.add_customer(&shop, "Mona", None);
    b.pull(a);
    tick();
    customers::delete(a, &customer, &shop.user).unwrap();
    tick();
    b.sell_to(&shop, &customer, 1);
    converge(&[a, b]);
    let before = parts_of(a, &customer);
    assert_eq!(before.0, "add_delete");
    tick();
    a.edit_at(
        now_ms(),
        &shop.user,
        "Customer",
        &customer,
        "address",
        "Giza",
    );
    tick();
    b.sell_to(&shop, &customer, 1);
    converge(&[a, b]);
    for replica in [a, b] {
        assert_eq!(parts_of(replica, &customer), before);
    }
    assert_converged(&[a, b]);
}

#[test]
fn a_delete_held_by_a_reference_names_the_record_that_refers() {
    let replicas: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let [a, b] = &replicas;
    let shop = Shop::open(a, "owner");
    let customer = a.add_customer(&shop, "Mona", None);
    let sale = a.sell_to(&shop, &customer, 1);
    b.pull(a);
    tick();
    a.delete_sale(&shop, &sale);
    customers::delete(a, &customer, &shop.user).unwrap();
    tick();
    b.edit_at(
        now_ms(),
        &shop.user,
        "Sale",
        &sale,
        "payDueDate",
        "2027-01-01T00:00:00.000+00:00",
    );
    converge(&[a, b]);
    for replica in [a, b] {
        let (_, parts) = parts_of(replica, &customer);
        assert!(
            parts
                .iter()
                .any(|part| part.2 == "involved" && part.3 == sale),
            "{parts:?}"
        );
    }
    assert_converged(&[a, b]);
}
