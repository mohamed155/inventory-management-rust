//! Spec 012 T028: one case for every row of "Every type and choice" in the format contract (SC-001,
//! SC-002, SC-007). Each case previews and saves on database 0, delivers the changes of three
//! databases in every order, and compares the data, the `Decision` rows, the history, and what the
//! preview said with what is stored.
//!
//! Spec 012 T068 and T076: the module `assistant` runs every case again for an assistant (SC-007),
//! both asking this device and sending the decision. Who may is written out here, row by row.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use common::sync::{
    assert_converged, assert_invariants, assert_nothing_unlisted, assert_stored, converge,
    envelope, exchange, now_ms, records, snapshot, tick, Built, Replica, Shop, World, PRICE,
};
use inventory_management::conflicts::effects::{Choice, CoverInput, FieldValue, LineInput};
use inventory_management::conflicts::history;
use inventory_management::conflicts::view::{details, preview, save};
use inventory_management::conflicts::{FigureChange, ResolutionPreview};
use inventory_management::error::ErrorCode;
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::sales::{write as sales, SaleInput, SaleLineInput, SalePaymentInput};
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::users::password;

const CONTRACT: &str = "../specs/012-resolve-conflicts/contracts/resolution-format.md";

/// The rows of the two tables of the section, one name each.
fn contract_rows() -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(CONTRACT);
    let text = std::fs::read_to_string(path).unwrap();
    let section = text
        .split("## Every type and choice")
        .nth(1)
        .unwrap()
        .split("\n## ")
        .next()
        .unwrap();
    let (mut rows, mut parts, mut record_type) = (Vec::new(), false, String::new());
    for line in section.lines().filter(|line| line.starts_with('|')) {
        let cells: Vec<String> = line
            .trim_matches('|')
            .split('|')
            .map(|cell| cell.trim().replace('`', ""))
            .collect();
        match cells[0].as_str() {
            "Type" => parts = false,
            "how" => parts = true,
            first if first.starts_with("---") => {}
            first if parts => rows.push(format!("cover | {first}")),
            first => {
                if !first.is_empty() {
                    first.clone_into(&mut record_type);
                }
                let (class, kind) = (&cells[1], &cells[2]);
                // Two rows confirm, told apart by who may.
                rows.push(if kind == "confirm" {
                    format!("{record_type} | {kind} | {class}")
                } else {
                    format!("{record_type} | {kind}")
                });
            }
        }
    }
    rows
}

// ---- running a case ------------------------------------------------------------------------------

type Check = Box<dyn Fn(&Replica)>;

/// A conflict on three databases that agree, the decision for it, and what must hold afterwards.
struct Case {
    world: World,
    built: Built,
    choice: Choice,
    /// The `choice.kind` that the `Decision` row must hold.
    kind: &'static str,
    /// What the data must be on every database: a decision that changes nothing but closes its
    /// conflict would pass everything else.
    check: Check,
}

fn case(
    world: World,
    built: Built,
    kind: &'static str,
    choice: Choice,
    check: impl Fn(&Replica) + 'static,
) -> Case {
    Case {
        world,
        built,
        choice,
        kind,
        check: Box::new(check),
    }
}

fn admin(replica: &Replica, id: &str) -> Actor {
    acting_user(replica, id).unwrap()
}

/// An admin that the database still has.
fn any_admin(replica: &Replica) -> Actor {
    let id: String = replica
        .query_row(
            "SELECT id FROM User WHERE role = 'admin' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    admin(replica, &id)
}

/// Previews and saves `choice` as the first admin of database `database`.
fn decide_on(world: &World, database: usize, conflict: &str, choice: &Choice) -> Decided {
    decide_as(world, database, database, conflict, choice)
}

fn decide_as(
    world: &World,
    database: usize,
    by: usize,
    conflict: &str,
    choice: &Choice,
) -> Decided {
    let replica = &world.dbs[database];
    let actor = admin(replica, &world.admins[by]);
    let token = details(replica, &actor, conflict)
        .unwrap_or_else(|error| panic!("details: {error:?}"))
        .token;
    let shown = preview(replica, &actor, conflict, &token, choice)
        .unwrap_or_else(|error| panic!("preview: {:?} {:?}", error.code, error.internal_detail()));
    assert!(shown.problems.is_empty(), "{:?}", shown.problems);
    let entry = save(replica, &actor, conflict, &shown.token, choice)
        .unwrap_or_else(|error| panic!("save: {:?} {:?}", error.code, error.internal_detail()));
    Decided { shown, entry }
}

struct Decided {
    shown: ResolutionPreview,
    entry: inventory_management::conflicts::HistoryDetails,
}

const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn run(case: Case) {
    let Case {
        world,
        built,
        choice,
        kind,
        check,
    } = case;
    // Changes the deciding database doesn't know of, so that the order of arrival can matter.
    for database in [1, 2] {
        let name = format!("meanwhile-{database}");
        tick();
        world.dbs[database].user_at(now_ms(), &world.admins[database], &name, "assistant");
    }
    tick();
    let before = records(&world.dbs[0]);

    let Decided { shown, entry } = decide_on(&world, 0, &built.id, &choice);

    assert_eq!(
        sorted(&entry.changes),
        sorted(&shown.changes),
        "the entry and the preview"
    );
    assert_eq!(entry.deletes, shown.deletes);

    // Every pair order, from the same starting point.
    let pairs = [(0, 1), (0, 2), (1, 2)];
    let mut first: Option<Vec<String>> = None;
    for order in ORDERS {
        let copies: Vec<Replica> = world.dbs.iter().map(Replica::copy).collect();
        for at in order {
            let (one, other) = pairs[at];
            exchange(&copies[one], &copies[other]);
        }
        let all: Vec<&Replica> = copies.iter().collect();
        converge(&all);
        assert_converged(&all);
        let found = snapshot(&copies[0]);
        match &first {
            Some(first) => assert!(*first == found, "exchange order {order:?}"),
            None => first = Some(found),
        }
    }
    let all: Vec<&Replica> = world.dbs.iter().collect();
    converge(&all);
    assert_converged(&all);
    assert!(
        first == Some(snapshot(all[0])),
        "the copies and the databases"
    );

    // Each device's changes arriving in every order at a database that has none.
    let lines = all[0].lines();
    let devices: Vec<String> = all.iter().map(|one| one.device_id()).collect();
    for order in ORDERS {
        let fresh = Replica::new_install();
        for at in order {
            // A device that is none of the three (the replaced one of `below`) goes with the first.
            let own: Vec<Vec<u8>> = lines
                .iter()
                .filter(|line| {
                    let device = envelope(line)["device"].clone();
                    device == devices[at].as_str()
                        || (at == 0 && devices.iter().all(|one| device != one.as_str()))
                })
                .cloned()
                .collect();
            fresh.receive_lines(all[0], &own);
        }
        assert_invariants(&fresh);
        let (expected, found) = (first.as_ref().unwrap(), snapshot(&fresh));
        assert!(
            *expected == found,
            "arrival order {order:?}\nexpected only: {:#?}\nfound only: {:#?}",
            expected
                .iter()
                .filter(|line| !found.contains(line))
                .collect::<Vec<_>>(),
            found
                .iter()
                .filter(|line| !expected.contains(line))
                .collect::<Vec<_>>(),
        );
    }

    for replica in all {
        check(replica);
        assert_stored(replica, &shown.changes);
        assert_nothing_unlisted(&before, &records(replica), &shown);

        let state: String = replica.value("Conflict", &built.id, "state");
        assert_eq!(state, "resolved");
        let kinds: Vec<String> = replica
            .prepare("SELECT choice FROM Decision WHERE conflictId = ?1 AND state = 'applied'")
            .unwrap()
            .query_map([&built.id], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(kinds.iter().any(|one| one == kind), "applied: {kinds:?}");

        let seen = history::details(replica, &any_admin(replica), &entry.item.id)
            .unwrap_or_else(|error| panic!("history: {error:?}"));
        assert_eq!(sorted(&seen.changes), sorted(&entry.changes), "history");
        assert_eq!(seen.values, entry.values, "history");
        assert_eq!(seen.deletes, entry.deletes, "history");
        assert_eq!(seen.item.choice, entry.item.choice, "history");
    }
}

// ---- an assistant --------------------------------------------------------------------------------

/// What an assistant may do about the conflict of a case (research R5).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Assistant {
    /// Contact and product text.
    Decides,
    /// Everything else but users.
    Looks,
    /// Users.
    Sees,
}

/// The `(state, diagnostics)` of one decision: what replay said of it, and whether it noted it.
fn judged(replica: &Replica, write: &(String, i64)) -> (String, i64) {
    let state = replica
        .query_row(
            "SELECT x.state FROM Decision x JOIN Device d ON d.localId = x.device
             WHERE d.deviceId = ?1 AND x.seq = ?2",
            rusqlite::params![write.0, write.1],
            |row| row.get(0),
        )
        .unwrap();
    let noted = replica
        .query_row(
            "SELECT COUNT(*) FROM SyncDiagnostic s JOIN Device d ON d.localId = s.device
             WHERE d.deviceId = ?1 AND s.seq = ?2 AND s.code = 'RESOLUTION_NOT_ALLOWED'",
            rusqlite::params![write.0, write.1],
            |row| row.get(0),
        )
        .unwrap();
    (state, noted)
}

fn state_of(replica: &Replica, conflict: &str) -> String {
    replica.value("Conflict", conflict, "state")
}

/// The assistant asks this device.
fn ask(case: &Case, may: Assistant) {
    let Case {
        world,
        built,
        choice,
        check,
        ..
    } = case;
    let replica = world.dbs[0].copy();
    let assistant = admin(&replica, &world.assistants[0]);
    if may == Assistant::Decides {
        let token = details(&replica, &assistant, &built.id).unwrap().token;
        let shown = preview(&replica, &assistant, &built.id, &token, choice)
            .unwrap_or_else(|error| panic!("preview: {:?}", error.code));
        save(&replica, &assistant, &built.id, &shown.token, choice)
            .unwrap_or_else(|error| panic!("save: {:?}", error.code));
        assert_eq!(state_of(&replica, &built.id), "resolved");
        check(&replica);
        assert_stored(&replica, &shown.changes);
        return;
    }

    let refused = match may {
        Assistant::Sees => ErrorCode::NotFound,
        _ => ErrorCode::ResolutionNotAllowed,
    };
    // The token an admin's dialog holds, so that only who asks is left to refuse.
    let first = admin(&replica, &world.admins[0]);
    let token = details(&replica, &first, &built.id).unwrap().token;
    let before = snapshot(&replica);
    let answer = preview(&replica, &assistant, &built.id, &token, choice);
    assert_eq!(answer.map(drop).map_err(|error| error.code), Err(refused));
    let shown = preview(&replica, &first, &built.id, &token, choice)
        .unwrap_or_else(|error| panic!("preview: {:?}", error.code));
    for token in [&token, &shown.token] {
        let answer = save(&replica, &assistant, &built.id, token, choice);
        assert_eq!(answer.map(drop).map_err(|error| error.code), Err(refused));
    }
    assert!(before == snapshot(&replica), "a refused decision wrote");
    match details(&replica, &assistant, &built.id) {
        Ok(found) => {
            assert_eq!(may, Assistant::Looks);
            assert!(found.choices.is_empty(), "{:?}", found.choices);
        }
        Err(error) => assert_eq!((may, error.code), (Assistant::Sees, ErrorCode::NotFound)),
    }
}

/// The decision arrives, made by the assistant: the change an admin's device writes, under the
/// assistant's name. Its IDs and checks don't depend on who decided, so only replay can refuse it.
fn send(case: &Case, may: Assistant) {
    let Case {
        world,
        built,
        choice,
        check,
        ..
    } = case;
    let maker = world.dbs[0].copy();
    let receivers = [world.dbs[1].copy(), world.dbs[2].copy()];
    let fresh = Replica::new_install();
    let actor = admin(&maker, &world.admins[0]);
    let token = details(&maker, &actor, &built.id).unwrap().token;
    let shown = preview(&maker, &actor, &built.id, &token, choice)
        .unwrap_or_else(|error| panic!("preview: {:?}", error.code));
    save(&maker, &actor, &built.id, &shown.token, choice)
        .unwrap_or_else(|error| panic!("save: {:?}", error.code));

    let mut forged = envelope(&maker.own_lines().pop().unwrap());
    let assistant = &world.assistants[0];
    let name = admin(&world.dbs[0], assistant).user_name;
    forged["user"] = serde_json::json!({"id": assistant, "name": name});
    let write = (maker.device_id(), forged["seq"].as_i64().unwrap());
    let forged = serde_json::to_vec(&forged).unwrap();
    let mut lines = maker.lines();
    let own = lines
        .iter()
        .position(|line| {
            let change = envelope(line);
            change["device"] == write.0.as_str() && change["seq"] == write.1
        })
        .unwrap();
    lines[own] = forged.clone();

    for (at, receiver) in receivers.iter().chain([&fresh]).enumerate() {
        let new_install = at == receivers.len();
        let before = records(receiver);
        let was = (!new_install).then(|| state_of(receiver, &built.id));
        let report = if new_install {
            receiver.receive_lines(&maker, &lines)
        } else {
            receiver.receive_lines(&maker, std::slice::from_ref(&forged))
        };
        assert_eq!((report.rejected, report.waiting), (0, 0), "{report:?}");
        if !new_install {
            assert_eq!(report.applied, 1);
        }
        assert_invariants(receiver);
        let (state, noted) = judged(receiver, &write);
        if may == Assistant::Decides {
            assert_eq!((state.as_str(), noted), ("applied", 0));
            assert_eq!(state_of(receiver, &built.id), "resolved");
            check(receiver);
        } else {
            assert_eq!((state.as_str(), noted), ("not_allowed", 1));
            if let Some(was) = was {
                assert_eq!(state_of(receiver, &built.id), was);
                assert!(before == records(receiver), "it had an effect");
            } else {
                let after = state_of(receiver, &built.id);
                assert!(after == "open" || after == "needs_review", "{after}");
            }
        }
    }
}

fn run_as_assistant(case: Case, may: Assistant) {
    ask(&case, may);
    send(&case, may);
}

// ---- preview against history ---------------------------------------------------------------------

fn sorted(changes: &[FigureChange]) -> Vec<String> {
    let mut found: Vec<String> = changes.iter().map(|change| format!("{change:?}")).collect();
    found.sort();
    found
}

// ---- what the data must be ------------------------------------------------------------------------

fn text(replica: &Replica, table: &str, id: &str, column: &str) -> Option<String> {
    replica.value(table, id, column)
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

fn quantity(replica: &Replica, batch: &str) -> i64 {
    replica.value("ProductBatch", batch, "quantity")
}

fn paid(replica: &Replica, sale: &str) -> f64 {
    replica.value("Sale", sale, "paidAmount")
}

fn discount(replica: &Replica, sale: &str) -> f64 {
    replica.value("Sale", sale, "discount")
}

fn sold(replica: &Replica, sale: &str) -> i64 {
    replica
        .query_row(
            "SELECT COALESCE(SUM(quantity), 0) FROM SaleItem WHERE saleId = ?1",
            [sale],
            |row| row.get(0),
        )
        .unwrap()
}

fn one(replica: &Replica, sql: &str, id: &str) -> String {
    replica.query_row(sql, [id], |row| row.get(0)).unwrap()
}

/// The side that database `database` wrote.
fn side_of(world: &World, conflict: &str, database: usize) -> String {
    let device = world.dbs[database].device_id();
    let actor = admin(&world.dbs[0], &world.admins[0]);
    details(&world.dbs[0], &actor, conflict)
        .unwrap()
        .sides
        .into_iter()
        .map(|side| side.key)
        .find(|key| key.starts_with(&device))
        .expect("a side of that database")
}

/// The records of a conflict's sides.
fn side_records(world: &World, conflict: &str) -> Vec<String> {
    world.dbs[0]
        .prepare(
            "SELECT DISTINCT recordId FROM ConflictPart
             WHERE conflictId = ?1 AND role <> 'involved' ORDER BY recordId",
        )
        .unwrap()
        .query_map([conflict], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

// ---- choices --------------------------------------------------------------------------------------

fn value(value: &str) -> Choice {
    Choice::Value {
        value: Some(FieldValue::Text(value.to_owned())),
        side: None,
        password: None,
    }
}

fn keep_side(world: &World, built: &Built, database: usize) -> Choice {
    Choice::KeepSide {
        side: side_of(world, &built.id, database),
        also: None,
    }
}

fn edit(replica: &Replica, sale: &str, quantity: i32, discount: f64) -> Choice {
    let product = one(
        replica,
        "SELECT productId FROM SaleItem WHERE saleId = ?1",
        sale,
    );
    Choice::Edit {
        lines: vec![LineInput {
            name: None,
            product_id: product,
            quantity,
            unit_price: PRICE,
            is_expirable: None,
            production_date: None,
            expiration_date: None,
        }],
        discount,
        also: None,
    }
}

fn cover(part: CoverInput) -> Choice {
    Choice::Cover {
        parts: vec![part],
        also: None,
    }
}

fn three() -> World {
    World::new(3)
}

// ---- field, edit and delete -----------------------------------------------------------------------

fn field_value() -> Case {
    let world = three();
    let built = world.field(0);
    let choice = Choice::Value {
        value: None,
        side: Some(side_of(&world, &built.id, 1)),
        password: None,
    };
    let customer = built.scope_id.clone();
    case(world, built, "value", choice, move |replica| {
        let address = text(replica, "Customer", &customer, "address");
        assert_eq!(address.as_deref(), Some("Port Rd"));
    })
}

/// The same row for a password, which is typed anew.
fn field_password() -> Case {
    let world = three();
    let user = world.assistants[0].clone();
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
    let id = one(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE scopeId = ?1 AND field = 'password'",
        &user,
    );
    let built = Built {
        id,
        kind: "field",
        record_type: "User",
        scope_id: user.clone(),
        inventory_id: None,
    };
    let choice = Choice::Value {
        value: None,
        side: None,
        password: Some("typed secret".to_owned()),
    };
    case(world, built, "value", choice, move |replica| {
        let hash = text(replica, "User", &user, "password").unwrap();
        assert!(password::verify("typed secret", &hash).unwrap());
    })
}

/// The same row for a price, which only admins decide.
fn field_price() -> Case {
    let world = three();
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
    let id = one(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE scopeId = ?1 AND field = 'unitPrice'",
        &shop.product,
    );
    let built = Built {
        id,
        kind: "field",
        record_type: "Product",
        scope_id: shop.product.clone(),
        inventory_id: Some(world.inventories[0].clone()),
    };
    let choice = Choice::Value {
        value: Some(FieldValue::Number(5.0)),
        side: None,
        password: None,
    };
    case(world, built, "value", choice, move |replica| {
        let price: f64 = replica.value("Product", &shop.product, "unitPrice");
        assert_eq!(price, 5.0);
    })
}

fn edit_delete(choice: Choice, kind: &'static str, kept: bool) -> Case {
    let world = three();
    let built = world.edit_delete(0);
    let customer = built.scope_id.clone();
    case(world, built, kind, choice, move |replica| {
        assert_eq!(exists(replica, "Customer", &customer), kept);
    })
}

// ---- sales, counts and money ----------------------------------------------------------------------

fn items_keep_side() -> Case {
    let world = three();
    let built = world.items(0);
    let choice = keep_side(&world, &built, 1);
    let sale = built.scope_id.clone();
    case(world, built, "keep_side", choice, move |replica| {
        assert_eq!(sold(replica, &sale), 2);
    })
}

fn items_edit() -> Case {
    let world = three();
    let built = world.items(0);
    let sale = built.scope_id.clone();
    let choice = edit(&world.dbs[0], &sale, 4, 0.5);
    case(world, built, "edit", choice, move |replica| {
        assert_eq!((sold(replica, &sale), discount(replica, &sale)), (4, 0.5));
    })
}

fn count_keep_side() -> Case {
    let world = three();
    let built = world.count_correction(0);
    let choice = keep_side(&world, &built, 1);
    let batch = built.scope_id.clone();
    case(world, built, "keep_side", choice, move |replica| {
        assert_eq!(quantity(replica, &batch), 80);
    })
}

fn count_count() -> Case {
    let world = three();
    let built = world.count_correction(0);
    let batch = built.scope_id.clone();
    case(
        world,
        built,
        "count",
        Choice::Count { count: 42 },
        move |replica| assert_eq!(quantity(replica, &batch), 42),
    )
}

fn paid_keep_side() -> Case {
    let world = three();
    let built = world.paid_correction(0);
    let choice = keep_side(&world, &built, 1);
    let sale = built.scope_id.clone();
    case(world, built, "keep_side", choice, move |replica| {
        assert_eq!(paid(replica, &sale), 5.0);
    })
}

fn paid_amount() -> Case {
    let world = three();
    let built = world.paid_correction(0);
    let sale = built.scope_id.clone();
    case(
        world,
        built,
        "amount",
        Choice::Amount { amount: 1.0 },
        move |replica| assert_eq!(paid(replica, &sale), 1.0),
    )
}

fn combined_keep() -> Case {
    let world = three();
    let built = world.combined_rule(0);
    let sale = built.scope_id.clone();
    let held = (sold(&world.dbs[0], &sale), discount(&world.dbs[0], &sale));
    case(world, built, "keep", Choice::Keep {}, move |replica| {
        assert_eq!((sold(replica, &sale), discount(replica, &sale)), held);
    })
}

fn combined_edit() -> Case {
    let world = three();
    let built = world.combined_rule(0);
    let sale = built.scope_id.clone();
    let choice = edit(&world.dbs[0], &sale, 3, 0.0);
    case(world, built, "edit", choice, move |replica| {
        assert_eq!((sold(replica, &sale), discount(replica, &sale)), (3, 0.0));
    })
}

// ---- duplicates -----------------------------------------------------------------------------------

fn phone_assign() -> Case {
    let world = three();
    let built = world.duplicate_phone(0);
    let ids = side_records(&world, &built.id);
    let (keeper, other) = (ids[1].clone(), ids[0].clone());
    let phone = text(&world.dbs[0], "Customer", &keeper, "phone")
        .or_else(|| text(&world.dbs[0], "Customer", &other, "phone"))
        .unwrap();
    let choice = Choice::Assign {
        keeper: keeper.clone(),
        others: BTreeMap::from([(other.clone(), None)]),
    };
    case(world, built, "assign", choice, move |replica| {
        assert_eq!(
            text(replica, "Customer", &keeper, "phone"),
            Some(phone.clone())
        );
        assert_eq!(text(replica, "Customer", &other, "phone"), None);
    })
}

fn username_assign() -> Case {
    let world = three();
    let built = world.duplicate_username();
    let ids = side_records(&world, &built.id);
    let (keeper, other) = (ids[1].clone(), ids[0].clone());
    let claimed = one(
        &world.dbs[0],
        "SELECT claimed FROM SignInBlock WHERE reason = ?1",
        "username_held",
    );
    let choice = Choice::Assign {
        keeper: keeper.clone(),
        others: BTreeMap::from([(other.clone(), Some("someone-else".to_owned()))]),
    };
    case(world, built, "assign", choice, move |replica| {
        assert_eq!(
            text(replica, "User", &keeper, "username"),
            Some(claimed.clone())
        );
        assert_eq!(
            text(replica, "User", &other, "username").as_deref(),
            Some("someone-else")
        );
    })
}

// ---- the last admin and inventory -----------------------------------------------------------------

fn role(replica: &Replica, user: &str) -> String {
    replica.value("User", user, "role")
}

fn admin_keep() -> Case {
    let world = three();
    let built = world.last_admin();
    // Database 1 demoted the first admin later, so that demotion is held.
    let (first, second) = (world.admins[0].clone(), world.admins[1].clone());
    case(world, built, "keep", Choice::Keep {}, move |replica| {
        assert_eq!(role(replica, &first), "admin");
        assert_eq!(role(replica, &second), "assistant");
    })
}

fn admin_promote() -> Case {
    let world = three();
    let built = world.last_admin();
    let (held, new) = (world.admins[0].clone(), world.assistants[0].clone());
    let choice = Choice::Promote {
        admin: new.clone(),
        user: held.clone(),
    };
    case(world, built, "promote", choice, move |replica| {
        assert_eq!(role(replica, &new), "admin");
        assert_eq!(role(replica, &held), "assistant");
    })
}

/// The built-in inventory is deleted and the branch, whose delete is held, is kept.
fn inventory_keep() -> Case {
    let world = three();
    let built = world.last_inventory();
    let [gone, held] = world.inventories.clone();
    case(world, built, "keep", Choice::Keep {}, move |replica| {
        assert!(!exists(replica, "Inventory", &gone));
        assert!(exists(replica, "Inventory", &held));
    })
}

fn inventory_swap() -> Case {
    let world = three();
    let built = world.last_inventory();
    let [gone, held] = world.inventories.clone();
    let choice = Choice::Swap {
        inventory: gone.clone(),
    };
    case(world, built, "swap", choice, move |replica| {
        assert!(exists(replica, "Inventory", &gone));
        assert!(!exists(replica, "Inventory", &held));
    })
}

fn inventory_delete() -> Case {
    let world = three();
    let built = world.last_inventory();
    let held = world.inventories[1].clone();
    let other = inventories::create(&world.dbs[0], "Later", None, &world.admins[0])
        .unwrap()
        .id;
    world.merge();
    case(world, built, "delete", Choice::Delete {}, move |replica| {
        assert!(exists(replica, "Inventory", &other));
        assert!(!exists(replica, "Inventory", &held));
    })
}

// ---- payments out of range ------------------------------------------------------------------------

fn payment_of(replica: &Replica, sale: &str, cents: i64) -> String {
    replica
        .query_row(
            "SELECT id FROM Payment WHERE saleId = ?1 AND amountCents = ?2",
            rusqlite::params![sale, cents],
            |row| row.get(0),
        )
        .unwrap()
}

/// 5 paid for a total of 2.
fn above(kind: &'static str, choice: fn(&Replica, &str) -> Choice, now: f64) -> Case {
    let world = three();
    let built = world.payment_range(0);
    let sale = built.scope_id.clone();
    let choice = choice(&world.dbs[0], &sale);
    case(world, built, kind, choice, move |replica| {
        assert_eq!(paid(replica, &sale), now);
    })
}

fn sale_input(shop: &Shop, user: &str, paid_amount: f64) -> SaleInput {
    SaleInput {
        user_id: user.to_owned(),
        paid_amount,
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
            quantity: 3,
            unit_price: PRICE,
        }],
    }
}

/// A sale paid -1.00: the paid amount of 1 is corrected to 0 on database 0, while a payment of
/// database 1 arrives as -1, as `resolution_effects.rs` makes it. Database 1 is then replaced,
/// because its own log holds the unaltered payment.
fn below(kind: &'static str, choice: fn(&Replica, &str) -> Choice, now: f64) -> Case {
    let mut world = three();
    let place = world.inventories[0].clone();
    let shop = world.product(0);
    let sale = sales::create(
        &world.dbs[0],
        &place,
        &sale_input(&shop, &world.admins[0], 1.0),
    )
    .unwrap()
    .id;
    world.merge();
    let [a, b, c] = [&world.dbs[0], &world.dbs[1], &world.dbs[2]];
    let input = sale_input(&shop, &world.admins[0], 0.0);
    sales::update_with_items(a, &place, &sale, &input).unwrap();
    tick();
    let before = b.lines();
    let payment = SalePaymentInput {
        user_id: world.admins[1].clone(),
        amount: 1.0,
        pay_due_date: "2026-12-31T00:00:00.000Z".to_owned(),
    };
    sales::update_payment(b, &sale, &payment).unwrap();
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
            payment["cents"] = serde_json::json!(-100);
            payment["kind"] = serde_json::json!("before_upgrade");
            serde_json::to_vec(&change).unwrap()
        })
        .collect();
    assert_eq!(a.receive_lines(b, &altered).applied, 1);
    converge(&[a, c]);
    tick();
    assert_eq!(paid(a, &sale), -1.0);
    let fresh = Replica::new_install();
    fresh.pull(a);
    world.dbs[1] = fresh;
    world.merge();
    let id = one(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE type = 'payment_range' AND scopeId = ?1",
        &sale,
    );
    let built = Built {
        id,
        kind: "payment_range",
        record_type: "Sale",
        scope_id: sale.clone(),
        inventory_id: Some(place),
    };
    let choice = choice(&world.dbs[0], &sale);
    case(world, built, kind, choice, move |replica| {
        assert_eq!(paid(replica, &sale), now);
    })
}

// ---- added to a deleted record --------------------------------------------------------------------

fn added_keep() -> Case {
    let world = three();
    let built = world.add_delete(0);
    let customer = built.scope_id.clone();
    case(world, built, "keep", Choice::Keep {}, move |replica| {
        assert!(exists(replica, "Customer", &customer));
    })
}

fn added_move() -> Case {
    let world = three();
    let built = world.add_delete(0);
    let customer = built.scope_id.clone();
    let taker = world.shops[0].customer.clone();
    let sale = one(
        &world.dbs[0],
        "SELECT id FROM Sale WHERE customerId = ?1",
        &customer,
    );
    let choice = Choice::Move { to: taker.clone() };
    case(world, built, "move", choice, move |replica| {
        assert!(!exists(replica, "Customer", &customer));
        assert_eq!(
            text(replica, "Sale", &sale, "customerId"),
            Some(taker.clone())
        );
    })
}

/// An inventory that gets a customer on one database while another deletes it.
fn added_delete() -> Case {
    let world = three();
    let place = inventories::create(&world.dbs[0], "Third", None, &world.admins[0])
        .unwrap()
        .id;
    world.merge();
    inventories::delete(&world.dbs[0], &place, &world.admins[0]).unwrap();
    tick();
    let customer = world.dbs[1].customer_in(&place, now_ms(), &world.admins[1], None);
    world.merge();
    let id = one(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE type = 'add_delete' AND scopeId = ?1",
        &place,
    );
    let built = Built {
        id,
        kind: "add_delete",
        record_type: "Inventory",
        scope_id: place.clone(),
        inventory_id: Some(place.clone()),
    };
    case(world, built, "delete", Choice::Delete {}, move |replica| {
        assert!(!exists(replica, "Inventory", &place));
        assert!(!exists(replica, "Customer", &customer));
    })
}

// ---- shortages ------------------------------------------------------------------------------------

/// The sales of the two databases that sold 60 of 100 units.
fn short_sales(replica: &Replica, batch: &str) -> Vec<String> {
    replica
        .prepare("SELECT saleId FROM SaleItem WHERE batchId = ?1 ORDER BY saleId")
        .unwrap()
        .query_map([batch], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn second_batch(world: &World, built: &Built, quantity: i32) -> String {
    let replica = &world.dbs[0];
    let product = one(
        replica,
        "SELECT productId FROM ProductBatch WHERE id = ?1",
        &built.scope_id,
    );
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
    let id = products::create(replica, &world.inventories[0], &input)
        .unwrap()
        .id;
    world.merge();
    id
}

fn covered(how: &'static str) -> Case {
    let world = three();
    let built = world.shortage(0);
    let batch = built.scope_id.clone();
    let sales = short_sales(&world.dbs[0], &batch);
    let sale = sales[0].clone();
    // 20 units are missing.
    let (part, left, of_sale, spare) = match how {
        "handed_over" => (
            CoverInput::HandedOver {
                batch_id: batch.clone(),
                units: 20,
            },
            0,
            Some(60),
            None,
        ),
        "other_batch" => {
            let other = second_batch(&world, &built, 30);
            (
                CoverInput::OtherBatch {
                    batch_id: batch.clone(),
                    other_batch_id: other.clone(),
                    units: 20,
                },
                0,
                Some(60),
                Some(other),
            )
        }
        "reduce" => (
            CoverInput::Reduce {
                sale_id: sale.clone(),
                batch_id: batch.clone(),
                units: 20,
            },
            0,
            Some(40),
            None,
        ),
        _ => (
            CoverInput::Cancel {
                sale_id: sale.clone(),
            },
            40,
            None,
            None,
        ),
    };
    case(world, built, "cover", cover(part), move |replica| {
        assert_eq!(quantity(replica, &batch), left);
        assert_eq!(exists(replica, "Sale", &sale), of_sale.is_some());
        if let Some(units) = of_sale {
            assert_eq!(sold(replica, &sale), units);
        }
        if let Some(spare) = &spare {
            assert_eq!(quantity(replica, spare), 10);
        }
    })
}

// ---- two decisions --------------------------------------------------------------------------------

/// Databases 0 and 1 decide `original` differently, database 1 later. Returns the dispute.
fn dispute(world: &World, original: &Built, choices: [Choice; 2]) -> Built {
    dispute_by(world, original, choices, [0, 1])
}

/// [`dispute`], naming the admin who decides on each of the two databases.
fn dispute_by(world: &World, original: &Built, choices: [Choice; 2], admins: [usize; 2]) -> Built {
    for (database, choice) in choices.into_iter().enumerate() {
        decide_as(world, database, admins[database], &original.id, &choice);
        tick();
        let name = format!("later-{database}");
        world.dbs[database].user_at(now_ms(), &world.admins[database], &name, "assistant");
        tick();
    }
    world.merge();
    let id = one(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE type = 'resolution' AND state = ?1",
        "open",
    );
    Built {
        id,
        kind: "resolution",
        ..original.clone()
    }
}

fn adopt() -> Case {
    let world = three();
    let original = world.field(0);
    let built = dispute(&world, &original, [value("First St"), value("Second St")]);
    let held = one(
        &world.dbs[0],
        "SELECT d.deviceId || ':' || p.seq FROM ConflictPart p
         JOIN Device d ON d.localId = p.device WHERE p.conflictId = ?1 AND p.role = 'held'",
        &built.id,
    );
    let choice = Choice::Adopt {
        side: held,
        also: None,
    };
    let customer = original.scope_id;
    case(world, built, "adopt", choice, move |replica| {
        let address = text(replica, "Customer", &customer, "address");
        assert_eq!(address.as_deref(), Some("Second St"));
    })
}

fn dispute_value() -> Case {
    let world = three();
    let original = world.field(0);
    let built = dispute(&world, &original, [value("First St"), value("Second St")]);
    let customer = original.scope_id;
    case(world, built, "value", value("Third St"), move |replica| {
        let address = text(replica, "Customer", &customer, "address");
        assert_eq!(address.as_deref(), Some("Third St"));
    })
}

fn dispute_count() -> Case {
    let world = three();
    let original = world.count_correction(0);
    let counts = [70, 60].map(|count| Choice::Count { count });
    let built = dispute(&world, &original, counts);
    let batch = original.scope_id;
    case(
        world,
        built,
        "count",
        Choice::Count { count: 50 },
        move |replica| assert_eq!(quantity(replica, &batch), 50),
    )
}

fn dispute_amount() -> Case {
    let world = three();
    let original = world.paid_correction(0);
    let amounts = [4.0, 2.0].map(|amount| Choice::Amount { amount });
    let built = dispute(&world, &original, amounts);
    let sale = original.scope_id;
    case(
        world,
        built,
        "amount",
        Choice::Amount { amount: 5.0 },
        move |replica| assert_eq!(paid(replica, &sale), 5.0),
    )
}

// ---- a new decision on a dispute ------------------------------------------------------------------

/// The decisions dispute an edit against a delete, and a new one of either kind replaces both.
fn dispute_edit_delete(first: Choice, again: Choice, kind: &'static str, kept: bool) -> Case {
    let world = three();
    let original = world.edit_delete(0);
    let second = match first {
        Choice::Keep {} => Choice::Delete {},
        _ => Choice::Keep {},
    };
    let built = dispute(&world, &original, [first, second]);
    let customer = original.scope_id;
    case(world, built, kind, again, move |replica| {
        assert_eq!(exists(replica, "Customer", &customer), kept);
    })
}

fn dispute_keep_side() -> Case {
    let world = three();
    let original = world.count_correction(0);
    let again = keep_side(&world, &original, 1);
    let counts = [70, 60].map(|count| Choice::Count { count });
    let built = dispute(&world, &original, counts);
    let batch = original.scope_id;
    case(world, built, "keep_side", again, move |replica| {
        assert_eq!(quantity(replica, &batch), 80)
    })
}

fn dispute_edit() -> Case {
    let world = three();
    let original = world.items(0);
    let sides = [0, 1].map(|side| keep_side(&world, &original, side));
    let built = dispute(&world, &original, sides);
    let sale = original.scope_id;
    let again = edit(&world.dbs[0], &sale, 4, 0.5);
    case(world, built, "edit", again, move |replica| {
        assert_eq!((sold(replica, &sale), discount(replica, &sale)), (4, 0.5));
    })
}

fn dispute_assign() -> Case {
    let world = three();
    let original = world.duplicate_phone(0);
    let ids = side_records(&world, &original.id);
    let assign = |keeper: usize| Choice::Assign {
        keeper: ids[keeper].clone(),
        others: BTreeMap::from([(ids[1 - keeper].clone(), None)]),
    };
    let phone = text(&world.dbs[0], "Customer", &ids[0], "phone")
        .or_else(|| text(&world.dbs[0], "Customer", &ids[1], "phone"));
    let built = dispute(&world, &original, [assign(0), assign(1)]);
    let again = Choice::Assign {
        keeper: ids[1].clone(),
        others: BTreeMap::from([(ids[0].clone(), Some("0100000001".to_owned()))]),
    };
    case(world, built, "assign", again, move |replica| {
        assert_eq!(text(replica, "Customer", &ids[1], "phone"), phone);
        let other = text(replica, "Customer", &ids[0], "phone");
        assert_eq!(other.as_deref(), Some("0100000001"));
    })
}

fn dispute_cover() -> Case {
    let world = three();
    let original = world.shortage(0);
    let batch = original.scope_id.clone();
    let sales = short_sales(&world.dbs[0], &batch);
    let handed_over = cover(CoverInput::HandedOver {
        batch_id: batch.clone(),
        units: 20,
    });
    let cancel = cover(CoverInput::Cancel {
        sale_id: sales[1].clone(),
    });
    let built = dispute(&world, &original, [handed_over, cancel]);
    let reduced = sales[0].clone();
    let other = sales[1].clone();
    let again = cover(CoverInput::Reduce {
        sale_id: reduced.clone(),
        batch_id: batch.clone(),
        units: 20,
    });
    case(world, built, "cover", again, move |replica| {
        assert_eq!(quantity(replica, &batch), 0);
        assert_eq!(sold(replica, &reduced), 40);
        assert!(exists(replica, "Sale", &other));
    })
}

fn dispute_cover_over_a_cancel() -> Case {
    let world = three();
    let original = world.shortage(0);
    let batch = original.scope_id.clone();
    let sales = short_sales(&world.dbs[0], &batch);
    let handed_over = cover(CoverInput::HandedOver {
        batch_id: batch.clone(),
        units: 20,
    });
    let cancel = cover(CoverInput::Cancel {
        sale_id: sales[1].clone(),
    });
    let built = dispute(&world, &original, [cancel, handed_over]);
    let reduced = sales[0].clone();
    let other = sales[1].clone();
    let again = cover(CoverInput::Reduce {
        sale_id: reduced.clone(),
        batch_id: batch.clone(),
        units: 20,
    });
    case(world, built, "cover", again, move |replica| {
        assert_eq!(quantity(replica, &batch), 0);
        assert_eq!(sold(replica, &reduced), 40);
        assert!(exists(replica, "Sale", &other));
    })
}

/// The same kinds where the disputed decisions removed what the new one names again.
fn dispute_swap() -> Case {
    let world = three();
    let original = world.last_inventory();
    let [gone, held] = world.inventories.clone();
    let swap = Choice::Swap {
        inventory: gone.clone(),
    };
    let built = dispute(&world, &original, [swap.clone(), Choice::Keep {}]);
    case(world, built, "swap", swap, move |replica| {
        assert!(exists(replica, "Inventory", &gone));
        assert!(!exists(replica, "Inventory", &held));
    })
}

fn dispute_move() -> Case {
    let world = three();
    let original = world.add_delete(0);
    let customer = original.scope_id.clone();
    let taker = world.shops[0].customer.clone();
    let sale = one(
        &world.dbs[0],
        "SELECT id FROM Sale WHERE customerId = ?1",
        &customer,
    );
    let moved = Choice::Move { to: taker.clone() };
    let built = dispute(&world, &original, [moved.clone(), Choice::Keep {}]);
    case(world, built, "move", moved, move |replica| {
        assert!(!exists(replica, "Customer", &customer));
        assert_eq!(
            text(replica, "Sale", &sale, "customerId"),
            Some(taker.clone())
        );
    })
}

/// One decision keeps the admin, the other promotes someone; the new one promotes someone else.
/// Only the first admin is left to decide on either database.
fn dispute_promote() -> Case {
    let world = three();
    let original = world.last_admin();
    let held = world.admins[0].clone();
    let promote = |at: usize| Choice::Promote {
        admin: world.assistants[at].clone(),
        user: held.clone(),
    };
    let choices = [Choice::Keep {}, promote(1)];
    let again = promote(2);
    let (new, other) = (world.assistants[2].clone(), world.assistants[1].clone());
    let built = dispute_by(&world, &original, choices, [0, 0]);
    case(world, built, "promote", again, move |replica| {
        assert_eq!(role(replica, &new), "admin");
        assert_eq!(role(replica, &other), "assistant");
        assert_eq!(role(replica, &held), "assistant");
    })
}

fn dispute_above(kind: &'static str, now: f64) -> Case {
    let world = three();
    let original = world.payment_range(0);
    let sale = original.scope_id.clone();
    let remove = Choice::Remove {
        payments: vec![payment_of(&world.dbs[0], &sale, 400)],
    };
    let choices = match kind {
        "remove" => [remove.clone(), Choice::Returned {}],
        _ => [Choice::Returned {}, remove.clone()],
    };
    let again = choices[0].clone();
    let built = dispute(&world, &original, choices);
    case(world, built, kind, again, move |replica| {
        assert_eq!(paid(replica, &sale), now);
    })
}

// ---- checked again --------------------------------------------------------------------------------

/// The decision for a last inventory turns out about nothing: database 2 had made a third one, so
/// neither delete was of the last.
fn confirm_other() -> Case {
    let world = three();
    let third = inventories::create(&world.dbs[2], "Third", None, &world.admins[2])
        .unwrap()
        .id;
    tick();
    for database in [0, 1] {
        inventories::delete(
            &world.dbs[database],
            &world.inventories[database],
            &world.admins[database],
        )
        .unwrap();
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let id = one(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE type = ?1",
        "last_inventory",
    );
    let built = Built {
        id,
        kind: "last_inventory",
        record_type: "Inventory",
        scope_id: "Inventory".to_owned(),
        inventory_id: Some(world.inventories[1].clone()),
    };
    decide_on(&world, 0, &built.id, &Choice::Keep {});
    world.merge();
    let state: String = world.dbs[0].value("Conflict", &built.id, "state");
    assert_eq!(state, "needs_review");
    let gone = world.inventories.clone();
    case(
        world,
        built,
        "confirm",
        Choice::Confirm {
            counts: BTreeMap::new(),
        },
        move |replica| {
            assert!(exists(replica, "Inventory", &third));
            for inventory in &gone {
                assert!(!exists(replica, "Inventory", inventory));
            }
        },
    )
}

/// A shortage that the purchase database 2 had made explains, so it is checked again with real counts.
fn confirm_shortage() -> Case {
    let world = three();
    let place = world.inventories[0].clone();
    let shop = world.product(0);
    world.dbs[2].buy(&shop, 50);
    tick();
    for database in [0, 1] {
        let shop = shop.as_user(&world.admins[database]);
        world.dbs[database].sell_in(&place, &shop, &shop.customer, 60);
        tick();
    }
    converge(&[&world.dbs[0], &world.dbs[1]]);
    let batch = shop.batch.clone();
    let id = one(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE type = 'shortage' AND scopeId = ?1",
        &batch,
    );
    let built = Built {
        id,
        kind: "shortage",
        record_type: "ProductBatch",
        scope_id: batch.clone(),
        inventory_id: Some(place),
    };
    let part = CoverInput::HandedOver {
        batch_id: batch.clone(),
        units: 20,
    };
    decide_on(&world, 0, &built.id, &cover(part));
    world.merge();
    let state: String = world.dbs[0].value("Conflict", &built.id, "state");
    assert_eq!(state, "needs_review");
    let counted = i32::try_from(quantity(&world.dbs[0], &batch)).unwrap() - 4;
    let choice = Choice::Confirm {
        counts: BTreeMap::from([(batch.clone(), counted)]),
    };
    case(world, built, "confirm", choice, move |replica| {
        assert_eq!(quantity(replica, &batch), i64::from(counted));
    })
}

// ---- counted numbers (spec 012 T111) --------------------------------------------------------------

// The validator does not hold a counted number against the recount's units: the quantity counted
// over is a result of replay that the change doesn't carry, and it can be below 0.

/// The data of `sync_stock.rs`: an old database with a batch at -2.
const NEGATIVE: &str = "
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('prov-nile', 'Nile Supplies', NULL, NULL, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('prod-sugar', 'Sugar', NULL, 2.0, 'default', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-neg', 'prod-sugar', NULL, NULL, -2, '2026-01-02T03:04:05.000+00:00');
";

/// A batch that was negative before the upgrade can be left below 0 by two counts made at once, and
/// the number counted then is less than what the recount adds.
#[test]
fn a_batch_below_zero_can_be_counted() {
    // The batch of `NEGATIVE`, further down, so that the counts can leave it below 0.
    let a = Replica::upgraded(&NEGATIVE.replace("NULL, NULL, -2,", "NULL, NULL, -6,"));
    let b = Replica::new_install();
    b.pull(&a);
    tick();
    let count_to = |replica: &Replica, quantity: i32| {
        let input = ProductBatchInput {
            id: Some("batch-neg".to_owned()),
            product_id: Some("prod-sugar".to_owned()),
            name: None,
            description: None,
            unit_price: None,
            is_expirable: None,
            quantity,
            production_date: None,
            expiration_date: None,
            user_id: "user-ada".to_owned(),
            note: None,
        };
        products::update(replica, "batch-neg", &input).unwrap();
        tick();
    };
    count_to(&a, -5);
    count_to(&b, -4);
    a.pull(&b);
    b.pull(&a);
    let conflict: String = a
        .query_row(
            "SELECT id FROM Conflict WHERE type = 'count_correction' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(quantity(&a, "batch-neg"), -5, "the earlier count");
    let actor = admin(&a, "user-ada");
    let token = details(&a, &actor, &conflict).unwrap().token;
    let choice = Choice::Count { count: 5 };
    let shown = preview(&a, &actor, &conflict, &token, &choice).unwrap();
    save(&a, &actor, &conflict, &shown.token, &choice).unwrap();
    b.pull(&a);
    assert_eq!(quantity(&a, "batch-neg"), 5);
    assert_eq!(quantity(&b, "batch-neg"), 5);
}

// ---- the rows --------------------------------------------------------------------------------------

/// A test for each case, and the list of the rows they are for.
macro_rules! cases {
    ($($(#[$attribute:meta])* $test:ident: $row:literal, $may:ident => $case:expr;)*) => {
        const CASES: &[&str] = &[$($row),*];
        $(
            $(#[$attribute])*
            #[test]
            fn $test() {
                run($case);
            }
        )*

        /// Each case once more, for an assistant.
        mod assistant {
            use super::*;

            $(
                $(#[$attribute])*
                #[test]
                fn $test() {
                    run_as_assistant($case, Assistant::$may);
                }
            )*
        }
    };
}

cases! {
    row_field: "field | value", Decides => field_value();
    row_field_price: "field | value", Looks => field_price();
    row_field_password: "field | value", Sees => field_password();
    row_edit_delete_keep: "edit_delete | keep", Looks => edit_delete(Choice::Keep {}, "keep", true);
    row_edit_delete_delete: "edit_delete | delete", Looks => edit_delete(Choice::Delete {}, "delete", false);
    row_items_keep_side: "items | keep_side", Looks => items_keep_side();
    row_items_edit: "items | edit", Looks => items_edit();
    row_count_keep_side: "count_correction | keep_side", Looks => count_keep_side();
    row_count_count: "count_correction | count", Looks => count_count();
    row_paid_keep_side: "paid_correction | keep_side", Looks => paid_keep_side();
    row_paid_amount: "paid_correction | amount", Looks => paid_amount();
    row_combined_keep: "combined_rule | keep", Looks => combined_keep();
    row_combined_edit: "combined_rule | edit", Looks => combined_edit();
    row_duplicate_phone: "duplicate_phone | assign", Decides => phone_assign();
    row_duplicate_username: "duplicate_username | assign", Sees => username_assign();
    row_last_admin_keep: "last_admin | keep", Sees => admin_keep();
    row_last_admin_promote: "last_admin | promote", Sees => admin_promote();
    row_last_inventory_keep: "last_inventory | keep", Looks => inventory_keep();
    row_last_inventory_swap: "last_inventory | swap", Looks => inventory_swap();
    row_last_inventory_delete: "last_inventory | delete", Looks => inventory_delete();
    row_above_remove: "payment_range, above the total | remove", Looks => above(
        "remove",
        |replica, sale| Choice::Remove { payments: vec![payment_of(replica, sale, 400)] },
        1.0,
    );
    row_above_returned: "payment_range, above the total | returned", Looks => above(
        "returned",
        |_, _| Choice::Returned {},
        2.0,
    );
    row_above_edit: "payment_range, above the total | edit", Looks => above(
        "edit",
        |replica, sale| edit(replica, sale, 3, 0.0),
        5.0,
    );
    row_below_remove: "payment_range, below 0 | remove", Looks => below(
        "remove",
        |replica, sale| Choice::Remove { payments: vec![payment_of(replica, sale, -100)
        ] },
        0.0,
    );
    row_below_amount: "payment_range, below 0 | amount", Looks => below(
        "amount",
        |_, _| Choice::Amount { amount: 1.0 },
        1.0,
    );
    row_add_delete_keep: "add_delete | keep", Looks => added_keep();
    row_add_delete_move: "add_delete | move", Looks => added_move();
    row_add_delete_delete: "add_delete | delete", Looks => added_delete();
    row_shortage_cover: "shortage | cover", Looks => covered("handed_over");
    row_cover_handed_over: "cover | handed_over", Looks => covered("handed_over");
    row_cover_other_batch: "cover | other_batch", Looks => covered("other_batch");
    row_cover_reduce: "cover | reduce", Looks => covered("reduce");
    row_cover_cancel: "cover | cancel", Looks => covered("cancel");
    row_adopt: "resolution | adopt", Decides => adopt();
    row_dispute_value: "resolution | any kind of the original type", Decides => dispute_value();
    row_dispute_count: "resolution | any kind of the original type", Looks => dispute_count();
    row_dispute_amount: "resolution | any kind of the original type", Looks => dispute_amount();
    row_dispute_keep: "resolution | any kind of the original type", Looks =>
        dispute_edit_delete(Choice::Delete {}, Choice::Keep {}, "keep", true);
    row_dispute_delete: "resolution | any kind of the original type", Looks =>
        dispute_edit_delete(Choice::Keep {}, Choice::Delete {}, "delete", false);
    row_dispute_keep_side: "resolution | any kind of the original type", Looks => dispute_keep_side();
    row_dispute_edit: "resolution | any kind of the original type", Looks => dispute_edit();
    row_dispute_assign: "resolution | any kind of the original type", Decides => dispute_assign();
    row_dispute_cover: "resolution | any kind of the original type", Looks => dispute_cover();
    row_dispute_cover_over_a_cancel: "resolution | any kind of the original type", Looks =>
        dispute_cover_over_a_cancel();
    row_dispute_swap: "resolution | any kind of the original type", Looks => dispute_swap();
    row_dispute_move: "resolution | any kind of the original type", Looks => dispute_move();
    row_dispute_promote: "resolution | any kind of the original type", Sees =>
        dispute_promote();
    row_dispute_remove: "resolution | any kind of the original type", Looks =>
        dispute_above("remove", 1.0);
    row_dispute_returned: "resolution | any kind of the original type", Looks =>
        dispute_above("returned", 2.0);
    row_confirm: "any type, state needs_review | confirm | the original's", Looks => confirm_other();
    row_confirm_shortage: "any type, state needs_review | confirm | shortage only: A", Looks => confirm_shortage();
}

#[test]
fn every_row_of_the_contract_has_a_case() {
    let rows = contract_rows();
    assert_eq!(rows.len(), 35, "{rows:#?}");
    let rows: BTreeSet<&str> = rows.iter().map(String::as_str).collect();
    assert_eq!(rows.len(), 35, "two rows have one name");
    let cases: BTreeSet<&str> = CASES.iter().copied().collect();

    let missing: Vec<_> = rows.difference(&cases).collect();
    let unknown: Vec<_> = cases.difference(&rows).collect();
    assert!(missing.is_empty(), "rows without a case: {missing:#?}");
    assert!(unknown.is_empty(), "cases without a row: {unknown:#?}");
}
