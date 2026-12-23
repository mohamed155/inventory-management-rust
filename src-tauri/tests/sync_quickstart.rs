#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 quickstart section 3 without the app. The saves are the app's own repository functions and
//! each exchange makes the library calls of `examples/exchange_changes.rs`, in its order (a to b, then
//! b to a). The example itself is not run.

mod common;

use common::sync::{exchange, snapshot, Replica, Shop};
use inventory_management::error::ErrorCode;
use inventory_management::sync::conflicts::{conflicts, ConflictFilter};

/// A conflict's ID, its type with its state, and its units.
type Listed = (String, String, Option<i64>);

/// What the example prints of one database: sales, the batch's quantity and the conflicts.
fn printed(replica: &Replica, shop: &Shop) -> (i64, i64, Vec<Listed>) {
    let listed = conflicts(replica, &ConflictFilter::default())
        .unwrap()
        .into_iter()
        .map(|conflict| {
            (
                conflict.id,
                format!("{} {}", conflict.conflict_type, conflict.state),
                conflict.units,
            )
        })
        .collect();
    (
        replica.count("Sale"),
        replica.value("ProductBatch", &shop.batch, "quantity"),
        listed,
    )
}

#[test]
fn steps_1_to_3_two_new_databases_sell_the_same_stock() {
    // 1. Two new databases; after one exchange both have the product with a batch of 3.
    let a = Replica::new_install();
    let b = Replica::new_install();
    let shop = Shop::open_with_stock(&a, "owner", 3);
    exchange(&a, &b);
    for replica in [&a, &b] {
        assert_eq!(printed(replica, &shop), (0, 3, Vec::new()));
    }

    // 2. Sell 3 in each, then exchange.
    a.sell(&shop, 3);
    b.sell(&shop, 3);
    exchange(&a, &b);

    let (sales, quantity, listed) = printed(&a, &shop);
    assert_eq!((sales, quantity), (2, 0));
    let [(_, kind, units)] = listed.as_slice() else {
        panic!("expected one conflict, found {}", listed.len());
    };
    assert_eq!((kind.as_str(), *units), ("shortage open", Some(3)));
    // The same counts and the same conflict ID on the other database.
    assert_eq!(printed(&b, &shop), (sales, quantity, listed));

    // 3. Exchange again.
    let before = (snapshot(&a), snapshot(&b));
    assert_eq!(b.pull(&a).applied, 0);
    assert_eq!(a.pull(&b).applied, 0);
    assert_eq!((snapshot(&a), snapshot(&b)), before);
}

/// An old database, from before spec 010.
const OLD_DATA: &str = "
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
VALUES ('u1', 'Old', 'Owner', 'old-owner', 'not-a-hash', 'admin',
        '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
";

#[test]
fn step_4_two_upgrades_of_one_old_database_refuse_each_other() {
    let a = Replica::upgraded(OLD_DATA);
    let b = Replica::upgraded(OLD_DATA);
    let state = |replica: &Replica| {
        (
            common::sha256(&replica.path()).unwrap(),
            common::dump(&replica.path()).unwrap(),
        )
    };
    let before = (state(&a), state(&b));

    for (sender, receiver) in [(&a, &b), (&b, &a)] {
        let sets = sender.sets_for(receiver);
        assert!(!sets.is_empty());
        for set in sets {
            let error = receiver.try_receive(&set).expect_err("another dataset");
            assert_eq!(error.code, ErrorCode::DatasetMismatch);
        }
    }

    assert_eq!((state(&a), state(&b)), before);
}
