#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 012 T049: the choices of every conflict type, their targets, and why one isn't available.

mod common;

use common::sync::{envelope, tick, Built, Replica, Shop, World, INVENTORY};
use inventory_management::conflicts::choices::{options, side_key};
use inventory_management::conflicts::{ChoiceOption, ChoiceTarget};
use inventory_management::customers::repo as customers;
use inventory_management::error::ErrorCode;
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::sales::{
    write as sale_write, SaleInput, SaleLineInput, SalePaymentInput,
};
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::conflicts::conflict;
use serde_json::json;

fn choices_of(replica: &Replica, user: &str, id: &str) -> Vec<ChoiceOption> {
    options(
        replica,
        &conflict(replica, id).expect("conflict"),
        &acting_user(replica, user).expect("user"),
    )
    .expect("choices")
}

fn admin(world: &World, built: &Built) -> Vec<ChoiceOption> {
    choices_of(&world.dbs[0], &world.admins[0], &built.id)
}

/// Kind, why it is unavailable, and whether it needs a confirmation.
type Listed = (&'static str, Option<ErrorCode>, bool);

/// [`Listed`] of every choice.
fn summary(choices: &[ChoiceOption]) -> Vec<(&str, Option<ErrorCode>, bool)> {
    choices
        .iter()
        .map(|choice| {
            assert_eq!(choice.available, choice.reason.is_none(), "{}", choice.kind);
            (choice.kind.as_str(), choice.reason, choice.confirm)
        })
        .collect()
}

fn targets<'a>(choices: &'a [ChoiceOption], kind: &str) -> &'a [ChoiceTarget] {
    &choices
        .iter()
        .find(|choice| choice.kind == kind)
        .unwrap_or_else(|| panic!("no choice {kind}"))
        .options
}

fn ids<'a>(targets: &'a [ChoiceTarget], record_type: &str) -> Vec<&'a str> {
    let mut ids: Vec<&str> = targets
        .iter()
        .filter(|target| target.record_type == record_type)
        .map(|target| target.id.as_str())
        .collect();
    ids.sort_unstable();
    ids
}

/// The keys of the sides that take part.
fn sides(replica: &Replica, id: &str) -> Vec<String> {
    let mut keys: Vec<String> = conflict(replica, id)
        .expect("conflict")
        .parts
        .iter()
        .filter(|part| part.role != "involved")
        .map(|part| side_key(&part.device_id, part.seq))
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

const OK: Option<ErrorCode> = None;
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

#[test]
fn every_type_lists_its_choices_with_one_available_to_an_admin() {
    let world = World::new(2);
    let cases: Vec<(Built, Vec<Listed>)> = vec![
        (world.field(0), vec![("value", OK, false)]),
        (
            world.edit_delete(0),
            vec![("keep", OK, false), ("delete", OK, true)],
        ),
        (
            world.items(0),
            vec![("keep_side", OK, false), ("edit", OK, false)],
        ),
        (
            world.count_correction(0),
            vec![("keep_side", OK, false), ("count", OK, false)],
        ),
        (
            world.paid_correction(0),
            vec![("keep_side", OK, false), ("amount", OK, false)],
        ),
        (
            world.payment_range(0),
            vec![
                ("remove", OK, true),
                ("returned", OK, false),
                ("edit", OK, false),
            ],
        ),
        (
            world.combined_rule(0),
            vec![("keep", OK, false), ("edit", OK, false)],
        ),
        (world.shortage(0), vec![("cover", OK, true)]),
        (
            world.add_delete(0),
            vec![("keep", OK, false), ("move", OK, true)],
        ),
        (world.duplicate_phone(0), vec![("assign", OK, false)]),
        (world.duplicate_username(), vec![("assign", OK, false)]),
    ];
    for (built, expected) in cases {
        assert_eq!(summary(&admin(&world, &built)), expected, "{}", built.kind);
    }
}

#[test]
fn sides_and_current_figures_are_the_targets() {
    let world = World::new(2);
    let first = &world.dbs[0];

    let field = world.field(0);
    let choices = admin(&world, &field);
    assert_eq!(
        ids(targets(&choices, "value"), "Side"),
        sides(first, &field.id)
    );
    assert_eq!(targets(&choices, "value").len(), 2);

    let items = world.items(0);
    let choices = admin(&world, &items);
    for kind in ["keep_side", "edit"] {
        assert_eq!(
            ids(targets(&choices, kind), "Side"),
            sides(first, &items.id)
        );
    }

    let count = world.count_correction(0);
    let choices = admin(&world, &count);
    let [batch] = targets(&choices, "count") else {
        panic!("one batch");
    };
    assert_eq!(
        (batch.id.as_str(), batch.amount),
        (
            count.scope_id.as_str(),
            Some(f64::from(first.value::<i32>(
                "ProductBatch",
                &count.scope_id,
                "quantity"
            )))
        )
    );

    let paid = world.paid_correction(0);
    let choices = admin(&world, &paid);
    let [sale] = targets(&choices, "amount") else {
        panic!("one sale");
    };
    assert_eq!(
        sale.amount,
        Some(first.value::<f64>("Sale", &paid.scope_id, "paidAmount"))
    );

    let phone = world.duplicate_phone(0);
    let choices = admin(&world, &phone);
    assert_eq!(ids(targets(&choices, "assign"), "Customer").len(), 2);
}

#[test]
fn money_above_the_total_offers_the_payments_and_the_extra() {
    let world = World::new(2);
    let built = world.payment_range(0);
    let first = &world.dbs[0];
    let choices = admin(&world, &built);

    // Sale of 1 unit, paid 3 first and then 4 more.
    let amounts: Vec<Option<f64>> = {
        let mut amounts: Vec<_> = targets(&choices, "remove")
            .iter()
            .map(|target| target.amount)
            .collect();
        amounts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        amounts
    };
    assert_eq!(amounts.len(), 2);
    // Each payment says when it was made, as the app writes dates.
    for payment in targets(&choices, "remove") {
        let made: String = first
            .query_row(
                "SELECT createdAt FROM Payment WHERE id = ?1",
                [&payment.id],
                |row| row.get(0),
            )
            .unwrap();
        let shown = payment.date.as_deref().expect("a date");
        assert_eq!(&shown[..10], &made[..10]);
    }
    let paid = first.value::<f64>("Sale", &built.scope_id, "paidAmount");
    let total: f64 = first
        .query_row(
            "SELECT SUM(quantity * unitPrice) FROM SaleItem WHERE saleId = ?1",
            [&built.scope_id],
            |row| row.get(0),
        )
        .unwrap();
    let [extra] = targets(&choices, "returned") else {
        panic!("one sale");
    };
    assert_eq!(extra.amount, Some(paid - total));
}

#[test]
fn money_below_zero_offers_the_corrections_and_a_new_amount() {
    let [a, b]: [Replica; 2] = std::array::from_fn(|_| Replica::new_install());
    let shop = Shop::open(&a, "owner");
    b.pull(&a);
    tick();
    let sale = a.sell(&shop, 3);
    b.pull(&a);
    let line = |paid_amount| SaleInput {
        user_id: shop.user.clone(),
        paid_amount,
        discount: None,
        date: DUE_DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        customer_id: Some(shop.customer.clone()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: shop.product.clone(),
            quantity: 3,
            unit_price: common::sync::PRICE,
        }],
    };
    sale_write::update_with_items(&a, INVENTORY, &sale, &line(0.0)).unwrap();
    tick();
    let before = b.lines();
    let payment = SalePaymentInput {
        user_id: shop.user.clone(),
        amount: 1.0,
        pay_due_date: DUE_DATE.to_owned(),
    };
    sale_write::update_payment(&b, &sale, &payment).unwrap();
    // Two amounts that each leave the sale paid at least 0, and together take it below.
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
            payment["cents"] = json!(-500);
            payment["kind"] = json!("before_upgrade");
            serde_json::to_vec(&change).unwrap()
        })
        .collect();
    assert_eq!(a.receive_lines(&b, &altered).applied, 1);
    let id: String = a
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'payment_range'",
            [],
            |row| row.get(0),
        )
        .unwrap();

    let choices = choices_of(&a, &shop.user, &id);

    assert_eq!(
        summary(&choices),
        vec![("remove", OK, true), ("amount", OK, false)]
    );
    assert!(targets(&choices, "remove")
        .iter()
        .all(|target| target.amount.is_some_and(|amount| amount < 0.0)));
    assert!(!targets(&choices, "remove").is_empty());
}

#[test]
fn a_shortage_offers_other_batches_with_stock_and_the_linked_sales() {
    let world = World::new(2);
    let built = world.shortage(0);
    let first = &world.dbs[0];
    let without = admin(&world, &built);
    assert!(ids(targets(&without, "cover"), "ProductBatch").is_empty());
    let sales: Vec<Option<f64>> = targets(&without, "cover")
        .iter()
        .filter(|target| target.record_type == "Sale")
        .map(|target| target.amount)
        .collect();
    assert_eq!(sales, vec![Some(60.0), Some(60.0)]);

    let product: String = first.value("ProductBatch", &built.scope_id, "productId");
    let batch = |id: &str, quantity| {
        let input = ProductBatchInput {
            id: Some(id.to_owned()),
            product_id: Some(product.clone()),
            name: None,
            description: None,
            unit_price: None,
            is_expirable: None,
            quantity,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        };
        products::create(first, INVENTORY, &input).unwrap();
    };
    let stocked = "ba7c0000-0000-4000-8000-0000000000f1";
    batch(stocked, 5);
    batch("ba7c0000-0000-4000-8000-0000000000f2", 0);

    let with = admin(&world, &built);

    assert_eq!(ids(targets(&with, "cover"), "ProductBatch"), vec![stocked]);
}

/// FR-021 and US3: what tells batches and sales apart comes with the choice.
#[test]
fn a_shortage_shows_the_dates_of_its_batches_and_the_date_and_total_of_its_sales() {
    let world = World::new(2);
    let built = world.shortage(0);
    let first = &world.dbs[0];
    let product: String = first.value("ProductBatch", &built.scope_id, "productId");
    let batch = |id: &str, date: Option<&str>| {
        let input = ProductBatchInput {
            id: Some(id.to_owned()),
            product_id: Some(product.clone()),
            name: None,
            description: None,
            unit_price: None,
            is_expirable: None,
            quantity: 5,
            production_date: date.map(|_| "2026-01-05T00:00:00.000Z".to_owned()),
            expiration_date: date.map(str::to_owned),
            user_id: world.admins[0].clone(),
            note: None,
        };
        products::create(first, INVENTORY, &input).unwrap();
    };
    let dated = "ba7c0000-0000-4000-8000-0000000000f1";
    let undated = "ba7c0000-0000-4000-8000-0000000000f2";
    batch(dated, Some("2027-03-01T00:00:00.000Z"));
    tick();
    batch(undated, None);

    let choices = admin(&world, &built);
    let found = targets(&choices, "cover");

    let dates = |id: &str| {
        let one = found.iter().find(|target| target.id == id).unwrap();
        (
            one.production_date.as_deref(),
            one.expiration_date.as_deref(),
        )
    };
    assert_eq!(
        dates(dated),
        (
            Some("2026-01-05T00:00:00.000Z"),
            Some("2027-03-01T00:00:00.000Z")
        )
    );
    assert_eq!(dates(undated), (None, None));
    let sales: Vec<_> = found
        .iter()
        .filter(|target| target.record_type == "Sale")
        .collect();
    assert_eq!(sales.len(), 2);
    for sale in sales {
        let total: f64 = first
            .query_row(
                "SELECT (SELECT SUM(quantity * unitPrice) FROM SaleItem WHERE saleId = s.id)
                     - COALESCE(s.discount, 0) FROM Sale s WHERE s.id = ?1",
                [&sale.id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(total > 0.0);
        assert_eq!(sale.total, Some(total));
        assert_eq!(sale.date.as_deref(), Some("2026-06-10T20:30:00.000Z"));
    }
}

#[test]
fn a_delete_that_normal_rules_forbid_says_why() {
    let world = World::new(2);
    let built = world.edit_delete(0);
    let shop = world.product(0);
    // The database that edited the customer, and never saw the delete, holds no sale of it yet.
    assert_eq!(
        summary(&admin(&world, &built)),
        vec![("keep", OK, false), ("delete", OK, true)]
    );
    world.dbs[0].sell_to(&shop, &built.scope_id, 1);

    assert_eq!(
        summary(&admin(&world, &built)),
        vec![
            ("keep", OK, false),
            ("delete", Some(ErrorCode::CustomerHasSales), true)
        ]
    );
}

#[test]
fn a_deleted_record_with_nowhere_to_move_its_sales_offers_only_to_keep_it() {
    let world = World::new(2);
    let built = world.add_delete(0);
    // Every other customer of the inventory has no sales, so it can go.
    let others: Vec<String> = world.dbs[0]
        .prepare("SELECT id FROM Customer WHERE inventoryId = ?1 AND id <> ?2")
        .unwrap()
        .query_map([INVENTORY, built.scope_id.as_str()], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    for other in &others {
        customers::delete(&world.dbs[0], other, &world.admins[0]).unwrap();
    }
    let left: i64 = world.dbs[0]
        .query_row(
            "SELECT COUNT(*) FROM Customer WHERE inventoryId = ?1 AND id <> ?2",
            [INVENTORY, built.scope_id.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);

    let choices = admin(&world, &built);

    assert!(targets(&choices, "move").is_empty());
    assert_eq!(
        summary(&choices),
        vec![
            ("keep", OK, false),
            ("move", Some(ErrorCode::ChoiceNotAvailable), true)
        ]
    );
}

#[test]
fn the_last_admin_can_be_kept_or_another_user_made_admin() {
    let world = World::new(2);
    let built = world.last_admin();
    let first = &world.dbs[0];
    let kept: String = first
        .query_row("SELECT id FROM User WHERE role = 'admin'", [], |row| {
            row.get(0)
        })
        .unwrap();

    let choices = choices_of(first, &kept, &built.id);

    assert_eq!(
        summary(&choices),
        vec![("keep", OK, false), ("promote", OK, false)]
    );
    let promote = targets(&choices, "promote");
    assert_eq!(ids(promote, "HeldUser"), vec![kept.as_str()]);
    let others: i64 = first
        .query_row("SELECT COUNT(*) FROM User WHERE id <> ?1", [&kept], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(ids(promote, "User").len() as i64, others);
}

#[test]
fn the_last_inventory_can_be_swapped_and_deleted_only_beside_another() {
    let world = World::new(2);
    let built = world.last_inventory();
    let first = &world.dbs[0];
    let [kept, gone] = [&world.inventories[1], &world.inventories[0]];

    let choices = admin(&world, &built);

    assert_eq!(
        summary(&choices),
        vec![
            ("keep", OK, false),
            ("swap", OK, true),
            ("delete", Some(ErrorCode::LastInventory), true),
        ]
    );
    assert_eq!(
        ids(targets(&choices, "swap"), "Inventory"),
        vec![gone.as_str()]
    );

    inventories::create(first, "Third", None, &world.admins[0]).unwrap();
    let choices = admin(&world, &built);
    assert_eq!(summary(&choices)[2], ("delete", OK, true));
    assert_eq!(
        ids(targets(&choices, "delete"), "Inventory"),
        vec![kept.as_str()]
    );
}

#[test]
fn two_decisions_offer_each_of_them_and_the_original_choices() {
    let world = World::new(2);
    let original = world.field(0);
    let dispute = world.resolution(&original);

    let choices = admin(&world, &dispute);

    assert_eq!(
        summary(&choices),
        vec![("adopt", OK, false), ("value", OK, false)]
    );
    assert_eq!(
        ids(targets(&choices, "adopt"), "Side"),
        sides(&world.dbs[0], &dispute.id)
    );
    assert_eq!(
        ids(targets(&choices, "value"), "Side"),
        sides(&world.dbs[0], &original.id)
    );
}

#[test]
fn a_decision_to_check_again_can_be_confirmed() {
    let world = World::new(2);
    let field = world.field(0);
    let shortage = world.shortage(0);
    for built in [&field, &shortage] {
        world.dbs[0]
            .execute(
                "UPDATE Conflict SET state = 'needs_review' WHERE id = ?1",
                [&built.id],
            )
            .unwrap();
        assert_eq!(summary(&admin(&world, built)), vec![("confirm", OK, false)]);
    }
    let choices = admin(&world, &shortage);
    assert_eq!(
        ids(targets(&choices, "confirm"), "ProductBatch"),
        vec![shortage.scope_id.as_str()]
    );
}

#[test]
fn an_assistant_gets_choices_only_for_contact_and_product_text() {
    let world = World::new(2);
    let text = [world.field(0), world.duplicate_phone(0)];
    let other = [world.shortage(0), world.duplicate_username()];
    let assistant = &world.assistants[0];

    for built in &text {
        assert!(!choices_of(&world.dbs[0], assistant, &built.id).is_empty());
    }
    for built in &other {
        assert!(choices_of(&world.dbs[0], assistant, &built.id).is_empty());
    }
}

#[test]
fn a_type_the_app_does_not_know_has_no_choice() {
    let world = World::new(2);
    let built = world.field(0);
    let mut newer = conflict(&world.dbs[0], &built.id).unwrap();
    newer.conflict_type = "from_a_newer_app".to_owned();
    let actor = acting_user(&world.dbs[0], &world.admins[0]).unwrap();

    assert!(options(&world.dbs[0], &newer, &actor).unwrap().is_empty());
}

#[test]
fn a_user_who_cannot_sign_in_is_not_offered_as_the_new_admin() {
    let world = World::new(2);
    let built = world.last_admin();
    let first = &world.dbs[0];
    let kept: String = first
        .query_row("SELECT id FROM User WHERE role = 'admin'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let [blocked, held] = [&world.assistants[0], &world.assistants[1]];
    for (user, reason) in [(blocked, "password_conflict"), (held, "username_held")] {
        first
            .execute(
                "INSERT INTO SignInBlock (userId, reason) VALUES (?1, ?2)",
                [user.as_str(), reason],
            )
            .unwrap();
    }

    let choices = choices_of(first, &kept, &built.id);

    let offered = ids(targets(&choices, "promote"), "User");
    assert!(!offered.contains(&blocked.as_str()));
    // A held username signs in under the name it claimed.
    assert!(offered.contains(&held.as_str()));
}

#[test]
fn records_that_nothing_refers_to_any_more_cannot_be_moved() {
    let world = World::new(2);
    let built = world.add_delete(0);
    assert_eq!(summary(&admin(&world, &built))[1], ("move", OK, true));
    // Written as a migration writes, past the log: the conflict is still there when they are gone.
    world.dbs[0]
        .execute("UPDATE SyncState SET mode = 'apply'", [])
        .unwrap();
    world.dbs[0]
        .execute("DELETE FROM Sale WHERE customerId = ?1", [&built.scope_id])
        .unwrap();

    assert_eq!(
        summary(&admin(&world, &built))[1],
        ("move", Some(ErrorCode::ChoiceNotAvailable), true)
    );
}

#[test]
fn an_inventory_to_bring_back_is_named() {
    let world = World::new(2);
    let [main, branch] = &world.inventories;
    // The branch goes first, so the built-in inventory, deleted later, is kept.
    for (database, inventory) in [(0, branch), (1, main)] {
        inventories::delete(&world.dbs[database], inventory, &world.admins[database]).unwrap();
        tick();
    }
    world.merge();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'last_inventory'",
            [],
            |row| row.get(0),
        )
        .unwrap();

    let choices = choices_of(&world.dbs[0], &world.admins[0], &id);

    let [gone] = targets(&choices, "swap") else {
        panic!("one inventory");
    };
    assert_eq!(
        (gone.id.as_str(), gone.title.as_str()),
        (branch.as_str(), "Branch")
    );
}

/// Until replay stops counting the earlier decisions (T073), only a choice that says the whole new
/// value can be made on top of them.
#[test]
fn a_dispute_offers_every_choice_of_its_original() {
    let world = World::new(2);
    for (original, expected) in [
        (
            world.count_correction(0),
            vec![
                ("adopt", OK, false),
                ("keep_side", OK, false),
                ("count", OK, false),
            ],
        ),
        (
            world.edit_delete(0),
            vec![
                // Adopting the other decision can delete, so it is confirmed (FR-028).
                ("adopt", OK, true),
                ("keep", OK, false),
                ("delete", OK, true),
            ],
        ),
    ] {
        let dispute = disputed(&world, &original);

        assert_eq!(summary(&admin(&world, &dispute)), expected);
    }
}

/// `original`, decided differently on two databases.
fn disputed(world: &World, original: &Built) -> Built {
    for database in [0, 1] {
        let replica = &world.dbs[database];
        let choice = json!({"kind": "count", "count": 40 + database});
        let mut resolving = common::sync::Resolving::of(replica, &original.id, choice);
        if original.kind == "count_correction" {
            let now: i64 = replica.value("ProductBatch", &original.scope_id, "quantity");
            resolving.ops = vec![json!({
                "op": "movement", "id": "", "batchId": original.scope_id,
                "change": 40 + database as i64 - now, "kind": "stock_correction",
                "createdAt": "2026-06-10T20:30:00.000Z", "beforeUpgrade": false,
                "purpose": "recount", "replaces": resolving.side_writes(None),
            })];
        } else {
            resolving.choice = json!({"kind": if database == 0 { "keep" } else { "delete" }});
            if database == 1 {
                resolving.ops = vec![json!({"op": "delete", "type": original.record_type,
                    "id": original.scope_id, "movements": []})];
            }
        }
        let admin = &world.admins[0];
        resolving.check(replica, admin).expect("a valid resolution");
        resolving.store(replica, admin);
        tick();
        // So that database 1 decides later in agreed order: database 0's decision is the one that
        // applies. Were a delete to apply over `keep`, replay would drop the dispute.
        let later = uuid::Uuid::new_v4().to_string();
        world.dbs[1].user_at(common::sync::now_ms(), admin, &later, "assistant");
    }
    world.merge();
    let id: String = world.dbs[0]
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open'
                 AND scopeId = ?1",
            [&original.scope_id],
            |row| row.get(0),
        )
        .unwrap();
    Built {
        id,
        kind: "resolution",
        ..original.clone()
    }
}

/// FR-047a: the check of a shortage counts every batch that the decision touched.
#[test]
fn checking_a_shortage_again_lists_every_batch_the_decision_touched() {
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
            unit_price: Some(common::sync::PRICE),
            is_expirable: Some(false),
            quantity: 5,
            production_date: None,
            expiration_date: None,
            user_id: world.admins[0].clone(),
            note: None,
        },
    )
    .expect("second batch")
    .id;
    world.merge();
    world.dbs[2].buy(&shop, 10);
    tick();
    let sales = [0, 1].map(|database| {
        let shop = shop.as_user(&world.admins[database]);
        let sale = world.dbs[database].sell_in(&place, &shop, &shop.customer, 3);
        tick();
        sale
    });
    common::sync::converge(&[&world.dbs[0], &world.dbs[1]]);
    let replica = &world.dbs[0];
    let id: String = replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
            [&shop.batch],
            |row| row.get(0),
        )
        .unwrap();
    let choice = json!({"kind": "cover", "parts": [{"how": "other_batch", "batchId": shop.batch,
        "otherBatchId": second, "units": 3}]});
    let mut resolving = common::sync::Resolving::of(replica, &id, choice);
    resolving.covers = json!({ shop.batch.clone(): 3 });
    let product = &shop.product;
    let lines: Vec<_> = [&second]
        .iter()
        .map(|batch| {
            json!({"id": "", "productId": product, "batchId": batch, "quantity": 3,
                   "unitPrice": common::sync::PRICE})
        })
        .collect();
    let movements: Vec<_> = [(&shop.batch, 3), (&second, -3)]
        .iter()
        .map(|(batch, change)| {
            json!({"id": "", "batchId": batch, "change": change, "kind": "sale_edited",
                   "createdAt": "2026-06-10T20:30:00.000Z", "beforeUpgrade": false,
                   "saleId": sales[1]})
        })
        .collect();
    let replaces = resolving.side_writes(Some(&sales[1]));
    resolving.ops = vec![
        json!({"op": "items", "type": "Sale", "id": sales[1], "lines": lines,
        "movements": movements, "replaces": replaces}),
    ];
    let admin = &world.admins[0];
    resolving.check(replica, admin).expect("a valid resolution");
    resolving.store(replica, admin);
    world.merge();
    // Dated only now: a dated batch would have been sold first.
    let dates = ProductBatchInput {
        id: None,
        product_id: Some(shop.product.clone()),
        name: None,
        description: None,
        unit_price: Some(common::sync::PRICE),
        is_expirable: Some(false),
        quantity: world.dbs[0].value("ProductBatch", &second, "quantity"),
        production_date: Some("2026-01-05T00:00:00.000Z".to_owned()),
        expiration_date: Some("2027-03-01T00:00:00.000Z".to_owned()),
        user_id: admin.clone(),
        note: None,
    };
    products::update(&world.dbs[0], &second, &dates).expect("dated");

    let choices = choices_of(&world.dbs[0], admin, &id);

    assert_eq!(summary(&choices), vec![("confirm", OK, false)]);
    let mut both = vec![shop.batch.as_str(), second.as_str()];
    both.sort_unstable();
    assert_eq!(ids(targets(&choices, "confirm"), "ProductBatch"), both);
    assert_eq!(targets(&choices, "confirm")[0].id, shop.batch);
    let dated = targets(&choices, "confirm")
        .iter()
        .find(|target| target.id == second)
        .unwrap();
    assert_eq!(
        dated.expiration_date.as_deref(),
        Some("2027-03-01T00:00:00.000Z")
    );
    assert_eq!(
        dated.production_date.as_deref(),
        Some("2026-01-05T00:00:00.000Z")
    );
}
