#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T036: story 2, merging without losing anything. Waiting changes, relaying, wrong clocks,
//! interruptions, datasets and new installs. No sale here exceeds the stock (story 3 does).

mod common;

use common::sync::{
    assert_converged, converge, db_time, envelope, lines_of, now_ms, set_of, snapshot, Replica,
    Shop, DAY_MS, INVENTORY, PRICE, STOCK,
};
use inventory_management::error::ErrorCode;
use inventory_management::sync::format::stored_bytes;

/// A shop on the first database that the others have received.
fn shared<const N: usize>() -> ([Replica; N], Shop) {
    let replicas: [Replica; N] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open(&replicas[0], "owner");
    for other in &replicas[1..] {
        let report = other.pull(&replicas[0]);
        assert_eq!(report.applied, replicas[0].lines().len());
        assert_eq!(other.count("Product"), 1, "the shop did not arrive");
    }
    (replicas, shop)
}

fn quantity(replica: &Replica, shop: &Shop) -> i64 {
    replica.value("ProductBatch", &shop.batch, "quantity")
}

fn description(replica: &Replica, shop: &Shop) -> Option<String> {
    replica.value("Product", &shop.product, "description")
}

fn price(replica: &Replica, shop: &Shop) -> f64 {
    replica.value("Product", &shop.product, "unitPrice")
}

fn assert_no_conflicts(replicas: &[&Replica]) {
    for replica in replicas {
        assert_eq!(replica.count("Conflict"), 0);
    }
}

fn permutations(count: usize) -> Vec<Vec<usize>> {
    if count == 0 {
        return vec![Vec::new()];
    }
    permutations(count - 1)
        .into_iter()
        .flat_map(|shorter| {
            (0..count).map(move |position| {
                let mut longer = shorter.clone();
                longer.insert(position, count - 1);
                longer
            })
        })
        .collect()
}

/// Three databases that each sold, bought and edited offline, after sharing a shop.
fn three_offline() -> ([Replica; 3], Shop) {
    let (replicas, shop) = shared::<3>();
    let [a, b, c] = &replicas;
    let at = now_ms();

    a.sell(&shop, 2);
    a.edit_at(
        at,
        &shop.user,
        "Product",
        &shop.product,
        "description",
        "from A",
    );
    a.add_customer(&shop, "Amal", Some("0101"));
    a.buy(&shop, 3);

    b.buy(&shop, 5);
    b.edit_at(
        at + 1_000,
        &shop.user,
        "Customer",
        &shop.customer,
        "address",
        "from B",
    );
    b.sell(&shop, 1);

    let gone = c.sell(&shop, 3);
    c.delete_sale(&shop, &gone);
    c.edit_at(
        at + 2_000,
        &shop.user,
        "Provider",
        &shop.provider,
        "name",
        "from C",
    );
    // The same field as A's edit: whatever the rule for it, everyone must agree.
    c.edit_at(
        at + 3_000,
        &shop.user,
        "Product",
        &shop.product,
        "description",
        "from C",
    );
    c.sell(&shop, 1);
    c.buy(&shop, 2);
    (replicas, shop)
}

fn deliver(receiver: &Replica, sets: &[Vec<u8>]) {
    for set in sets {
        receiver.receive(set);
    }
}

/// Delivers sets that already arrived once more.
fn assert_repeat_changes_nothing(receiver: &Replica, sets: &[Vec<u8>]) {
    for set in sets {
        let report = receiver.receive(set);
        assert_eq!(report.known, lines_of(set).len());
        assert_eq!(report.applied, 0);
    }
}

#[test]
fn every_order_of_exchange_gives_the_same_data() {
    let (replicas, shop) = three_offline();
    let pairs = [(0, 1), (1, 2), (2, 0)];
    let mut expected: Option<Vec<String>> = None;
    for order in permutations(pairs.len()) {
        let copies = [replicas[0].copy(), replicas[1].copy(), replicas[2].copy()];
        for index in order {
            let (one, other) = pairs[index];
            let there = copies[one].sets_for(&copies[other]);
            deliver(&copies[other], &there);
            let back = copies[other].sets_for(&copies[one]);
            deliver(&copies[one], &back);
            assert_repeat_changes_nothing(&copies[other], &there);
            assert_repeat_changes_nothing(&copies[one], &back);
        }
        let all = [&copies[0], &copies[1], &copies[2]];
        converge(&all);
        assert_converged(&all);
        // The starting stock, purchases of 3, 5 and 2, and sales of 2, 1 and 1.
        assert_eq!(quantity(&copies[0], &shop), i64::from(STOCK) + 6);
        assert_eq!(copies[0].count("Sale"), 3);
        assert_eq!(copies[0].count("Purchase"), 3);
        assert_eq!(copies[0].count("Customer"), 2);
        let data = snapshot(&copies[0]);
        match &expected {
            Some(expected) => assert_eq!(&data, expected),
            None => expected = Some(data),
        }
    }
}

#[test]
fn every_delivery_order_into_a_new_install_gives_the_same_data() {
    let (replicas, _shop) = three_offline();
    let [a, b, c] = &replicas;
    // B made none of the shop's changes, so what it holds but did not make is the shop.
    let b_offline = b.own_lines();
    let shop_lines: Vec<_> = b
        .lines()
        .into_iter()
        .filter(|line| !b_offline.contains(line))
        .collect();
    let a_offline: Vec<_> = a
        .own_lines()
        .into_iter()
        .filter(|line| !shop_lines.contains(line))
        .collect();
    let mut c_offline = c.own_lines();
    let c_later = c_offline.split_off(c_offline.len() / 2);
    let chunks = [shop_lines, a_offline, b_offline, c_offline, c_later];
    let total: usize = chunks.iter().map(Vec::len).sum();

    let reference = [a.copy(), b.copy(), c.copy()];
    let all = [&reference[0], &reference[1], &reference[2]];
    converge(&all);
    assert_converged(&all);
    let expected = snapshot(&reference[0]);
    assert_eq!(reference[0].count("Change") as usize, total);

    for order in permutations(chunks.len()) {
        let receiver = Replica::new_install();
        let mut applied = 0;
        for &index in &order {
            applied += receiver.receive_lines(a, &chunks[index]).applied;
            // Interrupted and repeated: what arrived once changes nothing again.
            let again = receiver.receive_lines(a, &chunks[index]);
            assert_eq!(again.known, chunks[index].len());
            assert_eq!(again.applied, 0);
        }
        assert_eq!(applied, total, "order {order:?} lost a change");
        assert_eq!(snapshot(&receiver), expected, "order {order:?}");
    }
}

#[test]
fn receiving_a_change_again_changes_nothing() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    a.sell(&shop, 2);
    let sets = a.sets_for(b);
    for set in &sets {
        b.receive(set);
    }
    assert_eq!(b.count("Sale"), 1);
    let before = common::dump(&b.path()).unwrap();

    for set in &sets {
        let report = b.receive(set);
        assert_eq!(report.known, lines_of(set).len());
        assert_eq!(report.applied, 0);
        assert!(report.changed.is_empty());
    }

    assert_eq!(common::dump(&b.path()).unwrap(), before);
    assert_eq!(quantity(b, &shop), i64::from(STOCK) - 2);
}

#[test]
fn edits_to_different_fields_both_apply() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let at = now_ms();
    a.edit_at(at, &shop.user, "Product", &shop.product, "unitPrice", 3.0);
    b.edit_at(
        at + 1_000,
        &shop.user,
        "Product",
        &shop.product,
        "description",
        "long grain",
    );

    converge(&[a, b]);

    for replica in [a, b] {
        assert_eq!(price(replica, &shop), 3.0);
        assert_eq!(description(replica, &shop).as_deref(), Some("long grain"));
    }
    assert_no_conflicts(&[a, b]);
    assert_converged(&[a, b]);
}

#[test]
fn a_sale_waits_for_its_customer() {
    let (replicas, shop) = shared::<3>();
    let [a, b, c] = &replicas;
    let customer = b.add_customer(&shop, "Nadia", Some("0102"));
    let created = b.own_lines();
    a.pull(b);
    a.sell_to(&shop, &customer, 2);
    let sale = a.own_lines().split_off(a.own_lines().len() - 1);

    let report = c.receive_lines(a, &sale);

    assert_eq!(report.waiting, 1);
    assert_eq!(report.applied, 0);
    assert_eq!(c.count("Sale"), 0);
    assert_eq!(c.count("Conflict"), 0);
    assert_eq!(quantity(c, &shop), i64::from(STOCK));

    let report = c.receive_lines(b, &created);

    assert_eq!(report.applied, 2);
    assert_eq!(report.waiting, 0);
    assert_eq!(c.count("Sale"), 1);
    assert_eq!(quantity(c, &shop), i64::from(STOCK) - 2);
    converge(&[a, b, c]);
    assert_converged(&[a, b, c]);
}

#[test]
fn a_relayed_change_keeps_its_device_user_and_time() {
    let (replicas, shop) = shared::<3>();
    let [a, b, c] = &replicas;
    a.sell(&shop, 1);
    let made = a.own_lines().pop().unwrap();
    b.pull(a);
    assert_eq!(c.pull(b).applied, 1);

    let row = |replica: &Replica| -> (String, String, String, Vec<u8>) {
        replica
            .query_row(
                "SELECT d.deviceId, c.userName, c.recordedAt, c.payload FROM \"Change\" c
                 JOIN Device d ON d.localId = c.device ORDER BY c.clockMs DESC, c.counter DESC LIMIT 1",
                [],
                |row| {
                    let stored: Vec<u8> = row.get(3)?;
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        stored_bytes(&stored).unwrap(),
                    ))
                },
            )
            .unwrap()
    };
    let on_c = row(c);
    assert_eq!(on_c, row(a));
    assert_eq!(on_c.0, a.device_id());
    assert_eq!(on_c.1, "owner");
    assert_eq!(on_c.3, made);
    assert_converged(&[a, b, c]);
}

/// B edits a price after receiving A's edit of it, each with its own wrong or right clock.
fn second_edit_wins(a_offset: i64, b_offset: i64) {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    a.edit_at(
        now_ms() + a_offset,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        5.0,
    );
    b.pull(a);
    assert_eq!(price(b, &shop), 5.0, "A's edit did not arrive");
    b.edit_at(
        now_ms() + b_offset,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        7.0,
    );

    converge(&[a, b]);

    assert_eq!(price(a, &shop), 7.0);
    assert_eq!(price(b, &shop), 7.0);
    assert_no_conflicts(&[a, b]);
    assert_converged(&[a, b]);
}

#[test]
fn a_later_edit_applies_although_its_clock_is_a_day_behind() {
    second_edit_wins(0, -DAY_MS);
}

#[test]
fn a_later_edit_applies_although_the_first_clock_was_a_day_ahead() {
    second_edit_wins(DAY_MS, 0);
}

#[test]
fn the_same_value_on_two_devices_is_no_conflict() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let at = now_ms();
    a.edit_at(
        at,
        &shop.user,
        "Product",
        &shop.product,
        "description",
        "brown",
    );
    b.edit_at(
        at + 1_000,
        &shop.user,
        "Product",
        &shop.product,
        "description",
        "brown",
    );

    converge(&[a, b]);

    assert_eq!(a.count("Change"), b.count("Change"));
    assert_eq!(description(a, &shop).as_deref(), Some("brown"));
    assert_eq!(description(b, &shop).as_deref(), Some("brown"));
    assert_no_conflicts(&[a, b]);
    assert_converged(&[a, b]);
}

#[test]
fn a_sale_deleted_on_two_devices_returns_its_stock_once() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let sale = a.sell(&shop, 3);
    b.pull(a);
    assert_eq!(
        quantity(b, &shop),
        i64::from(STOCK) - 3,
        "the sale did not arrive"
    );
    a.delete_sale(&shop, &sale);
    b.delete_sale(&shop, &sale);

    converge(&[a, b]);

    for replica in [a, b] {
        assert_eq!(replica.count("Sale"), 0);
        assert_eq!(quantity(replica, &shop), i64::from(STOCK));
    }
    assert_no_conflicts(&[a, b]);
    assert_converged(&[a, b]);
}

// ---- waiting changes and forks ------------------------------------------------------------------

/// Quickstart §2: C holds B's price edit as waiting, then edits the price itself. Returns the
/// databases after C's edit, with the change of A that B's edit needs, and C's edit.
fn edit_while_a_change_waits() -> ([Replica; 3], Shop, Vec<Vec<u8>>, Vec<u8>) {
    let (replicas, shop) = shared::<3>();
    let [a, b, c] = &replicas;
    a.add_customer(&shop, "Sami", Some("0103"));
    let needed = a.own_lines().split_off(a.own_lines().len() - 1);
    b.pull(a);
    // Taken here, so that B's clock stays before C's on a slow machine too.
    let at = now_ms();
    b.edit_at(
        at + 1_000,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        3.0,
    );

    assert_eq!(c.receive_lines(b, &b.own_lines()).waiting, 1);
    assert_eq!(price(c, &shop), PRICE);
    c.edit_at(
        at + 2_000,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        9.0,
    );
    let edit = c.own_lines().pop().unwrap();
    (replicas, shop, needed, edit)
}

#[test]
fn a_waiting_change_is_not_listed_as_seen() {
    let (replicas, _shop, _needed, edit) = edit_while_a_change_waits();
    let [_, b, _] = &replicas;

    let edit = envelope(&edit);

    assert!(
        edit["seen"].get(b.device_id()).is_none(),
        "seen lists B's waiting change: {}",
        edit["seen"]
    );
}

#[test]
fn an_edit_made_while_a_change_waits_does_not_overwrite_it() {
    let (replicas, shop, needed, _edit) = edit_while_a_change_waits();
    let [a, b, c] = &replicas;
    assert_eq!(c.receive_lines(a, &needed).waiting, 0);

    converge(&[a, b, c]);

    // Neither had seen the other: the earlier one applies and C's is held.
    for replica in [a, b, c] {
        assert_eq!(price(replica, &shop), 3.0);
    }
    assert_converged(&[a, b, c]);
}

#[test]
fn concurrent_edits_of_one_field_apply_the_earlier_side() {
    let (replicas, shop) = shared::<2>();
    let [a, b] = &replicas;
    let at = now_ms();
    a.edit_at(at, &shop.user, "Product", &shop.product, "unitPrice", 3.0);
    a.edit_at(
        at + 1_000,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        4.0,
    );
    b.edit_at(
        at + 2_000,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        9.0,
    );

    converge(&[a, b]);

    // A's side started earlier, so its latest value applies. `updatedAt` is simply the latest.
    for replica in [a, b] {
        assert_eq!(price(replica, &shop), 4.0);
        let updated: String = replica.value("Product", &shop.product, "updatedAt");
        assert_eq!(updated, db_time(at + 2_000));
    }
    assert_converged(&[a, b]);
}

// ---- interruptions ------------------------------------------------------------------------------

/// A database with a few changes that B has not received.
fn behind() -> ([Replica; 2], Shop) {
    let (replicas, shop) = shared::<2>();
    let [a, _] = &replicas;
    a.sell(&shop, 2);
    a.add_customer(&shop, "Hana", Some("0104"));
    a.sell(&shop, 1);
    a.buy(&shop, 4);
    a.edit_at(
        now_ms(),
        &shop.user,
        "Product",
        &shop.product,
        "description",
        "after",
    );
    (replicas, shop)
}

#[test]
fn an_exchange_interrupted_between_sets_continues_where_it_stopped() {
    let (replicas, shop) = behind();
    let [a, b] = &replicas;
    let missing: Vec<_> = a.sets_for(b).iter().flat_map(|set| lines_of(set)).collect();
    assert_eq!(missing.len(), 5);
    let dataset = a.dataset_id();

    b.receive(&set_of(dataset.as_deref(), &missing[..2]));
    assert_eq!(b.count("Sale"), 1);
    assert_eq!(b.count("Customer"), 2);
    common::sync::assert_invariants(b);

    // The next exchange offers only what is left.
    let rest: Vec<_> = a.sets_for(b).iter().flat_map(|set| lines_of(set)).collect();
    assert_eq!(rest, missing[2..]);
    assert_eq!(b.pull(a).applied, 3);
    assert_eq!(quantity(b, &shop), i64::from(STOCK) + 1);
    assert_converged(&[a, b]);
}

#[test]
fn a_set_cut_off_in_transit_changes_nothing() {
    let (replicas, _shop) = behind();
    let [a, b] = &replicas;
    let set = a.sets_for(b).remove(0);
    let end = set[..set.len() - 1]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .unwrap();
    let before = common::dump(&b.path()).unwrap();

    let error = b.try_receive(&set[..=end]).expect_err("a cut set");

    assert_eq!(error.code, ErrorCode::SetMalformed);
    assert_eq!(common::dump(&b.path()).unwrap(), before);
    b.pull(a);
    assert_converged(&[a, b]);
}

/// Fails a write part-way through applying a set, as a full disk or a lost process would.
fn failure_inside_a_set(trigger: &str) {
    let (replicas, _shop) = behind();
    let [a, b] = &replicas;
    let sets = a.sets_for(b);
    assert_eq!(sets.len(), 1);
    b.execute_batch(&format!(
        "CREATE TEMP TRIGGER interrupt {trigger} BEGIN SELECT RAISE(ABORT, 'interrupted'); END;"
    ))
    .unwrap();
    let before = common::dump(&b.path()).unwrap();

    b.try_receive(&sets[0]).expect_err("the interruption");

    assert_eq!(common::dump(&b.path()).unwrap(), before);
    b.execute_batch("DROP TRIGGER temp.interrupt;").unwrap();
    assert_eq!(b.pull(a).applied, 5);
    assert_converged(&[a, b]);
}

#[test]
fn a_failure_while_storing_a_set_changes_nothing() {
    // The shop is A's changes 1 to 4, so this is in the middle of the set.
    failure_inside_a_set("BEFORE INSERT ON \"Change\" WHEN NEW.seq = 7");
}

#[test]
fn a_failure_while_applying_a_set_changes_nothing() {
    failure_inside_a_set("BEFORE INSERT ON Purchase");
}

// ---- datasets and new installs ------------------------------------------------------------------

/// Written with the pre-spec-010 schema. The built-in inventory was deleted.
const OLD_DATA: &str = "
DELETE FROM Inventory WHERE id = 'default';
INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES
    ('inv-1', 'Main', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('prod-rice', 'Rice', NULL, 1.5, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-many', 'prod-rice', NULL, NULL, 2, '2026-01-02T03:04:05.000+00:00');
INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES
    ('sale-sub', 'user-ada', 'cust-ali', 'inv-1', 33.333, '2026-06-09T21:00:00.000+00:00', '2026-06-09T21:00:00.000+00:00', 0, '2026-06-09T21:00:00.000+00:00', '2026-06-09T21:00:00.000+00:00');
INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES
    ('sale-sub-item', 'sale-sub', 'prod-rice', 'batch-many', 1, 43.333);
";

#[test]
fn databases_upgraded_separately_refuse_each_other_and_stay_unchanged() {
    let one = Replica::upgraded(OLD_DATA);
    let other = Replica::upgraded(OLD_DATA);
    assert!(one.dataset_id().is_some() && other.dataset_id().is_some());
    assert_ne!(one.dataset_id(), other.dataset_id());
    let offers = [(one.sets_for(&other), &other), (other.sets_for(&one), &one)];
    let state = |replica: &Replica| {
        (
            common::sha256(&replica.path()).unwrap(),
            common::dump(&replica.path()).unwrap(),
        )
    };
    let before = (state(&one), state(&other));

    for (sets, receiver) in offers {
        assert!(!sets.is_empty());
        for set in sets {
            let error = receiver.try_receive(&set).expect_err("another dataset");
            assert_eq!(error.code, ErrorCode::DatasetMismatch);
        }
    }

    assert_eq!((state(&one), state(&other)), before);
}

#[test]
fn a_new_install_joins_and_both_keep_working() {
    let (replicas, shop) = behind();
    let [a, _] = &replicas;
    let gone = a.sell(&shop, 5);
    a.delete_sale(&shop, &gone);
    let joiner = Replica::new_install();

    let report = joiner.pull(a);

    assert_eq!(report.applied, a.lines().len());
    assert_eq!(joiner.count("Sale"), 2);
    assert_eq!(quantity(&joiner, &shop), i64::from(STOCK) + 1);
    assert_converged(&[a, &joiner]);

    joiner.sell(&shop, 1);
    assert_eq!(a.pull(&joiner).applied, 1);
    assert_eq!(quantity(a, &shop), i64::from(STOCK));
    assert_converged(&[a, &joiner]);
}

#[test]
fn a_new_install_joins_an_upgraded_database_and_adopts_its_dataset() {
    let upgraded = Replica::upgraded(OLD_DATA);
    let joiner = Replica::new_install();
    assert_eq!(joiner.dataset_id(), None);
    assert_eq!(joiner.count("Inventory"), 1);

    let report = joiner.pull(&upgraded);

    assert_eq!(report.applied, upgraded.lines().len());
    assert_eq!(joiner.dataset_id(), upgraded.dataset_id());
    let paid: f64 = joiner.value("Sale", "sale-sub", "paidAmount");
    assert_eq!(paid.to_bits(), 33.333f64.to_bits());
    // The shop had deleted the built-in inventory, so it goes from the new device too.
    let inventory: String = joiner
        .query_row("SELECT id FROM Inventory", [], |row| row.get(0))
        .unwrap();
    assert_eq!(inventory, "inv-1");
    assert_converged(&[&upgraded, &joiner]);
}

#[test]
fn two_new_installs_merge_their_data() {
    let one = Replica::new_install();
    let other = Replica::new_install();
    let first = Shop::open(&one, "first");
    let second = Shop::open(&other, "second");
    one.sell(&first, 2);
    other.buy(&second, 3);
    one.edit_at(
        now_ms(),
        &first.user,
        "Inventory",
        INVENTORY,
        "name",
        "Ours",
    );

    converge(&[&one, &other]);

    for replica in [&one, &other] {
        assert_eq!(replica.dataset_id(), None);
        assert_eq!(replica.count("User"), 2);
        assert_eq!(replica.count("Inventory"), 1);
        assert_eq!(replica.count("Product"), 2);
        let name: String = replica.value("Inventory", INVENTORY, "name");
        assert_eq!(name, "Ours");
        assert_eq!(quantity(replica, &first), i64::from(STOCK) - 2);
        assert_eq!(quantity(replica, &second), i64::from(STOCK) + 3);
    }
    assert_no_conflicts(&[&one, &other]);
    assert_converged(&[&one, &other]);
}

/// One read of the log, as `source` writes it, and what its plan must do.
struct Lookup {
    source: &'static str,
    sql: &'static str,
    /// Each must be part of some step of the plan.
    uses: &'static [&'static str],
}

const COMPOSE: &str = include_str!("../src/sync/compose.rs");
const VALIDATE: &str = include_str!("../src/sync/validate.rs");
const REPLAY: &str = include_str!("../src/sync/replay/mod.rs");
const RECEIVE: &str = include_str!("../src/sync/receive.rs");
const TRANSACTION: &str = include_str!("../src/sync/transaction.rs");

const TOUCHED: &str = "SEARCH t USING PRIMARY KEY (recordType=? AND recordId=?)";
const BY_PLACE: &str = "USING INDEX sqlite_autoindex_Change_1 (device=? AND seq=?)";
const IN_AGREED_ORDER: &str = "USING INDEX Change_clockMs_counter_idx";
const SET_ASIDE: &str = "USING COVERING INDEX Change_needs_update_idx";
const WAITING: &str = "USING COVERING INDEX Change_waiting_idx";

/// The touch, agreed-order, conflict and waiting-change lookups.
const LOOKUPS: &[Lookup] = &[
    // The changes that wrote a record.
    Lookup {
        source: COMPOSE,
        sql: "SELECT c.payload, d.deviceId, c.seq FROM ChangeTouch t
              JOIN Change c ON c.device = t.device AND c.seq = t.seq
              JOIN Device d ON d.localId = c.device
              WHERE t.recordType = ?1 AND t.recordId = ?2 AND t.role = 'write' AND c.status = 'ready'
              ORDER BY c.clockMs, c.counter, d.deviceId",
        uses: &[TOUCHED, BY_PLACE],
    },
    Lookup {
        source: VALIDATE,
        sql: r#"SELECT d.deviceId, c.seq, c.id FROM ChangeTouch t
              JOIN "Change" c ON c.device = t.device AND c.seq = t.seq
              JOIN Device d ON d.localId = c.device
              WHERE t.recordType = ?1 AND t.recordId = ?2 AND t.role = 'write' AND c.status = ?3"#,
        uses: &[TOUCHED, BY_PLACE],
    },
    // The whole log, to replay it. Only equal clocks are sorted.
    Lookup {
        source: REPLAY,
        sql: r#"SELECT c.payload, c.device, c.seq FROM "Change" c JOIN Device d ON d.localId = c.device
              WHERE c.status = 'ready' ORDER BY c.clockMs, c.counter, d.deviceId"#,
        uses: &[IN_AGREED_ORDER],
    },
    Lookup {
        source: RECEIVE,
        sql: r#"SELECT c.id, c.payload FROM "Change" c JOIN Device d ON d.localId = c.device
              WHERE c.status = 'needs_update' ORDER BY c.clockMs, c.counter, d.deviceId"#,
        uses: &[IN_AGREED_ORDER],
    },
    // The highest clock, on every save.
    Lookup {
        source: TRANSACTION,
        sql: r#"SELECT clockMs, counter FROM "Change" WHERE status <> 'waiting' ORDER BY clockMs DESC, counter DESC LIMIT 1"#,
        uses: &[IN_AGREED_ORDER],
    },
    // What this device has seen, on every save.
    Lookup {
        source: TRANSACTION,
        sql: r#"SELECT seq FROM "Change" WHERE device = ?1 AND status <> 'waiting' ORDER BY seq DESC LIMIT 1"#,
        uses: &["USING INDEX sqlite_autoindex_Change_1 (device=?)"],
    },
    Lookup {
        source: TRANSACTION,
        sql: r#"SELECT d.localId, d.deviceId, c.seq FROM "Change" c JOIN Device d ON d.localId = c.device
              WHERE c.status = 'needs_update' ORDER BY d.deviceId, c.seq"#,
        uses: &[SET_ASIDE],
    },
    Lookup {
        source: RECEIVE,
        sql: r#"SELECT EXISTS (SELECT 1 FROM "Change" WHERE status = 'needs_update')"#,
        uses: &[SET_ASIDE],
    },
    // One change, or one device's past.
    Lookup {
        source: RECEIVE,
        sql: r#"SELECT payload FROM "Change" WHERE device = ?1 AND seq = ?2"#,
        uses: &[BY_PLACE],
    },
    Lookup {
        source: VALIDATE,
        sql: r#"SELECT c.id FROM "Change" c JOIN Device d ON d.localId = c.device
              WHERE d.deviceId = ?1 AND c.seq = ?2 AND c.status = 'ready'"#,
        uses: &[BY_PLACE],
    },
    Lookup {
        source: VALIDATE,
        sql: r#"SELECT c.clockMs, c.counter, c.status FROM "Change" c JOIN Device d ON d.localId = c.device
              WHERE d.deviceId = ?1 AND c.seq <= ?2 ORDER BY c.seq DESC"#,
        uses: &["USING INDEX sqlite_autoindex_Change_1 (device=? AND seq<?)"],
    },
    // The newest write of a field.
    Lookup {
        source: COMPOSE,
        sql: "SELECT d.deviceId, h.seq FROM FieldHead h JOIN Device d ON d.localId = h.device WHERE h.recordId = ?1 AND h.field = ?2",
        uses: &["USING INDEX sqlite_autoindex_FieldHead_1 (recordId=? AND field=?)"],
    },
    // Whether a saved record is in a conflict, once for each touched ID.
    Lookup {
        source: TRANSACTION,
        sql: "SELECT 1 FROM Conflict WHERE scopeId = ?1 AND (?2 OR state <> 'resolved')",
        uses: &["INDEX Conflict_scopeId_idx (scopeId=?)"],
    },
    Lookup {
        source: TRANSACTION,
        sql: "SELECT 1 FROM ConflictPart p JOIN Conflict c ON c.id = p.conflictId WHERE p.recordId = ?1 AND (?2 OR c.state <> 'resolved')",
        uses: &["INDEX ConflictPart_recordId_idx (recordId=?)"],
    },
    // The waiting changes, once for each received set.
    Lookup {
        source: RECEIVE,
        sql: r#"SELECT d.deviceId, c.seq, c.id FROM "Change" c JOIN Device d ON d.localId = c.device
              WHERE c.status = 'waiting'"#,
        uses: &[WAITING],
    },
];

/// A statement as one line, without the escapes of a Rust string.
fn one_line(text: &str) -> String {
    text.replace('\\', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn touch_and_agreed_order_lookups_stay_on_their_indexes() {
    // The app never runs ANALYZE, so the plans depend only on the schema.
    let database = Replica::new_install();
    for lookup in LOOKUPS {
        let sql = one_line(lookup.sql);
        assert!(
            one_line(lookup.source).contains(&sql),
            "the app no longer reads this way; update the test: {sql}"
        );
        let mut statement = database
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let unbound = vec![rusqlite::types::Null; statement.parameter_count()];
        let plan: Vec<String> = statement
            .query_map(rusqlite::params_from_iter(unbound), |row| row.get("detail"))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for wanted in lookup.uses {
            assert!(
                plan.iter().any(|step| step.contains(wanted)),
                "{sql}\nmust use {wanted}, but its plan is {plan:?}"
            );
        }
        // No table is read in full without an index, and the log is never sorted as a whole.
        let ordered_by_clock = lookup.uses.contains(&IN_AGREED_ORDER);
        for step in &plan {
            let full_scan = step.starts_with("SCAN ")
                && step != "SCAN CONSTANT ROW"
                && !step.contains(" USING ");
            let full_sort = ordered_by_clock && step == "USE TEMP B-TREE FOR ORDER BY";
            assert!(!full_scan && !full_sort, "{sql}\nhas the plan {plan:?}");
        }
    }
}
