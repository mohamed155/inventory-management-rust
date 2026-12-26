//! `sync::resolve::run` (spec 012 T050, research R6), with small effects written here.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::sync::{assert_converged, converge, snapshot, Built, World};
use inventory_management::conflicts::ProblemCode;
use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::error::{AppError, ErrorCode};
use inventory_management::ledger::movements::{record_covering, Purpose};
use inventory_management::ledger::OnProblem;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::sales::write as sales;
use inventory_management::sales::{SaleInput, SaleLineInput};
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::sync::format::v2::{Choice, ChoiceLine, Cover, Op};
use inventory_management::sync::format::WriteRef;
use inventory_management::sync::replay::replays;
use inventory_management::sync::resolve::{self, Context, Effects, FieldSet, Mode, Outcome};
use inventory_management::sync::transaction::LoggedTransaction;

fn actor(world: &World, database: usize) -> Actor {
    acting_user(&world.dbs[database], &world.admins[database]).unwrap()
}

fn token(world: &World, conflict: &str) -> String {
    resolve::token(&world.dbs[0], &actor(world, 0), conflict).unwrap()
}

fn code<T: std::fmt::Debug>(result: Result<T, AppError>) -> ErrorCode {
    result.expect_err("refused").code
}

/// The address of the customer is chosen: `value`, or what applies now.
fn address(value: Option<&str>) -> impl FnOnce(&Context) -> Result<Effects, AppError> + '_ {
    move |context| {
        let id = context.conflict.scope_id.clone();
        let input: CustomerInput = context.transaction.query_row(
            "SELECT firstname, lastname, phone, address FROM Customer WHERE id = ?1",
            [&id],
            |row| {
                Ok(CustomerInput {
                    firstname: row.get(0)?,
                    lastname: row.get(1)?,
                    phone: row.get(2)?,
                    address: row.get(3)?,
                })
            },
        )?;
        let chosen = value.map(str::to_owned).or_else(|| input.address.clone());
        let input = CustomerInput {
            address: chosen.clone(),
            ..input
        };
        customers::update_in(context.transaction, &id, &input)?;
        let mut effects = Effects::new(Choice::Value {
            value: Some(chosen.clone().into()),
            write: None,
        });
        effects.sets.push(FieldSet {
            record_type: "Customer".to_owned(),
            id,
            field: "address".to_owned(),
            value: chosen.into(),
        });
        Ok(effects)
    }
}

fn address_of(world: &World, database: usize, id: &str) -> Option<String> {
    world.dbs[database].value("Customer", id, "address")
}

fn state_of(world: &World, database: usize, conflict: &str) -> String {
    world.dbs[database].value("Conflict", conflict, "state")
}

fn everything(world: &World) -> (Vec<String>, i64, i64, i64, String) {
    let replica = &world.dbs[0];
    (
        snapshot(replica),
        replica.count("Change"),
        replica.count("PendingOp"),
        replica
            .query_row("SELECT lastSeq FROM DeviceSelf", [], |row| row.get(0))
            .unwrap(),
        replica
            .query_row("SELECT mode FROM SyncState", [], |row| row.get(0))
            .unwrap(),
    )
}

fn save(world: &World, built: &Built, value: Option<&str>) -> (Outcome, Outcome) {
    let actor = actor(world, 0);
    let seen = token(world, &built.id);
    let before = everything(world);
    let preview = resolve::run(
        &world.dbs[0],
        &actor,
        &built.id,
        &seen,
        Mode::Preview,
        address(value),
    )
    .unwrap();
    assert_eq!(everything(world), before, "a preview changes nothing");
    assert!(preview.entry.is_none());
    let saved = resolve::run(
        &world.dbs[0],
        &actor,
        &built.id,
        &preview.token,
        Mode::Save,
        address(value),
    )
    .unwrap();
    (preview, saved)
}

/// Plan R7: the preview keeps what it would record, so a save need not make its figures first.
#[test]
fn a_save_after_its_preview_replays_no_more_than_the_preview() {
    let world = World::new(2);
    let built = world.field(0);
    let actor = actor(&world, 0);
    let run = |token: &str, mode| {
        replays::take();
        let outcome = resolve::run(
            &world.dbs[0],
            &actor,
            &built.id,
            token,
            mode,
            address(Some("3 New Street")),
        )
        .unwrap();
        (outcome, replays::take())
    };

    let (shown, preview) = run(&token(&world, &built.id), Mode::Preview);
    let (saved, save) = run(&shown.token, Mode::Save);

    assert_eq!(save, preview);
    assert_eq!(preview.0 + preview.1, 1);
    assert_eq!(saved.changes, shown.changes);
    world.merge();
}

/// The save makes its figures again when what the preview kept is of another database state.
#[test]
fn a_save_whose_preview_is_no_longer_kept_still_saves() {
    let world = World::new(2);
    let built = world.field(0);
    let actor = actor(&world, 0);
    let run = |conflict: &str, token: &str, mode| {
        resolve::run(
            &world.dbs[0],
            &actor,
            conflict,
            token,
            mode,
            address(Some("3 New Street")),
        )
        .unwrap()
    };
    let shown = run(&built.id, &token(&world, &built.id), Mode::Preview);
    // More previews than are kept, of other conflicts.
    for other in (0..20).map(|at| world.field(at % 2)) {
        run(&other.id, &token(&world, &other.id), Mode::Preview);
    }

    let saved = run(&built.id, &shown.token, Mode::Save);

    assert_eq!(saved.changes, shown.changes);
    assert!(saved.entry.is_some());
    world.merge();
}

#[test]
fn another_value_is_previewed_saved_and_reaches_the_others() {
    let world = World::new(2);
    let built = world.field(0);

    let (preview, saved) = save(&world, &built, Some("3 New Street"));

    assert_eq!(preview.changes, saved.changes);
    assert!(preview.problems.is_empty());
    assert!(preview
        .changes
        .iter()
        .any(|change| change.field == "address"));
    assert!(saved.entry.is_some());
    assert_eq!(
        address_of(&world, 0, &built.scope_id).as_deref(),
        Some("3 New Street")
    );
    assert_eq!(state_of(&world, 0, &built.id), "resolved");
    let replicas: Vec<_> = world.dbs.iter().collect();
    converge(&replicas);
    assert_converged(&replicas);
}

#[test]
fn the_value_that_already_applies_can_be_chosen() {
    let world = World::new(2);
    let built = world.field(0);
    let applied = address_of(&world, 0, &built.scope_id);

    let (preview, _) = save(&world, &built, None);

    assert!(preview.changes.is_empty(), "{:?}", preview.changes);
    assert_eq!(address_of(&world, 0, &built.scope_id), applied);
    assert_eq!(state_of(&world, 0, &built.id), "resolved");
}

#[test]
fn a_stale_token_saves_nothing_and_a_closed_conflict_says_so() {
    let world = World::new(2);
    let built = world.field(0);
    let actor = actor(&world, 0);
    let run = |token: &str, mode, value| {
        resolve::run(
            &world.dbs[0],
            &actor,
            &built.id,
            token,
            mode,
            address(Some(value)),
        )
    };
    let seen = token(&world, &built.id);
    let preview = run(&seen, Mode::Preview, "one").unwrap();
    let before = everything(&world);

    assert_eq!(
        code(run("nothing", Mode::Preview, "one")),
        ErrorCode::ConflictChanged
    );
    // Saving needs the preview of this very choice.
    assert_eq!(
        code(run(&seen, Mode::Save, "one")),
        ErrorCode::ConflictChanged
    );
    assert_eq!(
        code(run(&preview.token, Mode::Save, "two")),
        ErrorCode::ConflictChanged
    );
    assert_eq!(everything(&world), before);

    run(&preview.token, Mode::Save, "one").unwrap();
    assert_eq!(
        code(run(&preview.token, Mode::Save, "one")),
        ErrorCode::ConflictClosed
    );
}

#[test]
fn an_assistant_can_not_decide_about_money() {
    let world = World::new(2);
    let built = world.items(0);
    let assistant = acting_user(&world.dbs[0], &world.assistants[0]).unwrap();

    let refused = resolve::run(
        &world.dbs[0],
        &assistant,
        &built.id,
        "any",
        Mode::Preview,
        |_| Ok(Effects::new(Choice::Keep {})),
    );

    assert_eq!(code(refused), ErrorCode::ResolutionNotAllowed);
}

#[test]
fn a_very_large_record_is_cut_from_what_is_shown_and_still_saves() {
    let world = World::new(2);
    let built = world.field(0);
    let long = "a".repeat(270 * 1024);

    let (preview, _) = save(&world, &built, Some(&long));

    assert!(!preview.changes.is_empty());
    let cut: i64 = world.dbs[0]
        .prepare("SELECT payload FROM \"Change\" ORDER BY id DESC LIMIT 1")
        .unwrap()
        .query_row([], |row| row.get::<_, Vec<u8>>(0))
        .map(|payload| {
            let change = inventory_management::sync::format::Change::from_stored(&payload).unwrap();
            change.envelope.body["ops"][0]["shown"]["cut"]
                .as_i64()
                .unwrap()
        })
        .unwrap();
    assert!(cut > 0);
}

fn units(context: &Context) -> i64 {
    context.conflict.units.unwrap()
}

fn handed_over(context: &Context) -> Result<Effects, AppError> {
    let batch = context.conflict.scope_id.clone();
    let units = units(context);
    record_covering(
        context.transaction,
        context.actor,
        &batch,
        units,
        Purpose::HandedOver,
        &context.conflict.id,
    )?;
    let mut effects = Effects::new(Choice::Cover {
        parts: vec![Cover::HandedOver {
            batch_id: batch.clone(),
            units,
        }],
        also: None,
    });
    effects.covers.insert(batch, units);
    Ok(effects)
}

#[test]
fn goods_handed_over_keep_the_quantity_and_close_the_shortage() {
    let world = World::new(2);
    let built = world.shortage(0);
    let actor = actor(&world, 0);
    let quantity: i64 = world.dbs[0].value("ProductBatch", &built.scope_id, "quantity");
    let seen = token(&world, &built.id);

    let preview = resolve::run(
        &world.dbs[0],
        &actor,
        &built.id,
        &seen,
        Mode::Preview,
        handed_over,
    )
    .unwrap();
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);
    resolve::run(
        &world.dbs[0],
        &actor,
        &built.id,
        &preview.token,
        Mode::Save,
        handed_over,
    )
    .unwrap();

    assert_eq!(
        world.dbs[0].value::<i64>("ProductBatch", &built.scope_id, "quantity"),
        quantity
    );
    assert_eq!(state_of(&world, 0, &built.id), "resolved");
    let replicas: Vec<_> = world.dbs.iter().collect();
    converge(&replicas);
    assert_converged(&replicas);
}

/// The first sale of the shortage is cancelled, which alone returns more than is missing, and `more`
/// units are said to be handed over as well.
fn cancel_and_hand_over(more: bool) -> impl FnOnce(&Context) -> Result<Effects, AppError> {
    move |context| {
        let batch = context.conflict.scope_id.clone();
        let sale = context
            .conflict
            .parts
            .iter()
            .find(|part| part.record_type == "Sale")
            .unwrap()
            .record_id
            .clone();
        let missing = units(context);
        sales::delete_in(context.transaction, context.actor, &sale)?;
        let mut parts = vec![Cover::Cancel { sale_id: sale }];
        if more {
            record_covering(
                context.transaction,
                context.actor,
                &batch,
                missing,
                Purpose::HandedOver,
                &context.conflict.id,
            )?;
            parts.push(Cover::HandedOver {
                batch_id: batch.clone(),
                units: missing,
            });
        }
        let mut effects = Effects::new(Choice::Cover { parts, also: None });
        effects.covers.insert(batch, missing);
        Ok(effects)
    }
}

#[test]
fn goods_handed_over_cover_no_more_than_a_cancel_leaves() {
    let world = World::new(2);
    let built = world.shortage(0);
    let actor = actor(&world, 0);
    let seen = token(&world, &built.id);
    let run = |more| {
        resolve::run(
            &world.dbs[0],
            &actor,
            &built.id,
            &seen,
            Mode::Preview,
            cancel_and_hand_over(more),
        )
    };

    assert_eq!(code(run(true)), ErrorCode::ChoiceNotAvailable);
    let cancelled = run(false).unwrap();
    assert!(cancelled.removed_payments >= 0.0);
}

#[test]
fn too_few_units_covered_are_incomplete() {
    let world = World::new(2);
    let built = world.shortage(0);
    let actor = actor(&world, 0);
    let seen = token(&world, &built.id);

    let refused = resolve::run(
        &world.dbs[0],
        &actor,
        &built.id,
        &seen,
        Mode::Preview,
        |context| {
            let batch = context.conflict.scope_id.clone();
            record_covering(
                context.transaction,
                context.actor,
                &batch,
                1,
                Purpose::HandedOver,
                &context.conflict.id,
            )?;
            let mut effects = Effects::new(Choice::Cover {
                parts: vec![Cover::HandedOver {
                    batch_id: batch.clone(),
                    units: 1,
                }],
                also: None,
            });
            effects.covers.insert(batch, units(context));
            Ok(effects)
        },
    );

    assert_eq!(code(refused), ErrorCode::ChoiceIncomplete);
}

/// Previews, saves and exchanges one decision of the first database's admin.
fn decide(
    world: &World,
    built: &Built,
    effects: impl Fn(&Context) -> Result<Effects, AppError>,
) -> Outcome {
    let actor = actor(world, 0);
    let run = |token: &str, mode| {
        resolve::run(&world.dbs[0], &actor, &built.id, token, mode, &effects).unwrap()
    };
    let preview = run(&token(world, &built.id), Mode::Preview);
    assert!(preview.problems.is_empty(), "{:?}", preview.problems);
    let saved = run(&preview.token, Mode::Save);
    assert_eq!(preview.changes, saved.changes);
    assert_eq!(state_of(world, 0, &built.id), "resolved");
    let replicas: Vec<_> = world.dbs.iter().collect();
    converge(&replicas);
    assert_converged(&replicas);
    saved
}

/// The sale of the conflict gets `quantity` of its product, and `paid` as its paid amount. Returns the
/// lines it has then.
fn sale_edit(context: &Context, quantity: i32, paid: Option<f64>) -> Result<Effects, AppError> {
    sale_edit_with(context, quantity, paid, 0.0)
}

fn sale_edit_with(
    context: &Context,
    quantity: i32,
    paid: Option<f64>,
    discount: f64,
) -> Result<Effects, AppError> {
    let id = context.conflict.scope_id.clone();
    let (inventory, customer, date, due, was_paid): (String, String, String, String, f64) =
        context.transaction.query_row(
            "SELECT inventoryId, customerId, date, payDueDate, paidAmount FROM Sale WHERE id = ?1",
            [&id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )?;
    let (product, price): (String, f64) = context.transaction.query_row(
        "SELECT productId, unitPrice FROM SaleItem WHERE saleId = ?1",
        [&id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let input = SaleInput {
        user_id: context.actor.id.clone(),
        paid_amount: paid.unwrap_or(was_paid),
        discount: Some(discount),
        date,
        pay_due_date: due,
        customer_id: Some(customer),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: product,
            quantity,
            unit_price: price,
        }],
    };
    let (_, problems) = sales::update_with_items_in(
        context.transaction,
        context.actor,
        &inventory,
        &id,
        &input,
        OnProblem::Report,
    )?;
    let lines = context
        .transaction
        .prepare("SELECT productId, batchId, quantity, unitPrice FROM SaleItem WHERE saleId = ?1")?
        .query_map([&id], |row| {
            Ok(ChoiceLine {
                product_id: row.get(0)?,
                batch_id: row.get(1)?,
                quantity: row.get(2)?,
                unit_price: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut effects = Effects::new(Choice::Edit {
        lines,
        discount,
        also: None,
    });
    if discount != 0.0 {
        effects.sets.push(FieldSet {
            record_type: "Sale".to_owned(),
            id,
            field: "discount".to_owned(),
            value: discount.into(),
        });
    }
    effects.problems = problems;
    Ok(effects)
}

#[test]
fn new_lines_for_a_sale_are_saved_and_reach_the_others() {
    let world = World::new(2);
    let built = world.items(0);

    let saved = decide(&world, &built, |context| sale_edit(context, 4, None));

    assert!(saved.changes.iter().any(|change| change.field == "items"));
}

#[test]
fn lines_beyond_the_stock_are_a_problem_that_stops_the_save() {
    let world = World::new(2);
    let built = world.items(0);
    let actor = actor(&world, 0);
    let run = |token: &str, mode| {
        resolve::run(&world.dbs[0], &actor, &built.id, token, mode, |context| {
            sale_edit(context, 500, None)
        })
    };
    let before = everything(&world);

    let preview = run(&token(&world, &built.id), Mode::Preview).unwrap();

    assert!(
        preview
            .problems
            .iter()
            .any(|problem| problem.code == ProblemCode::MissingUnits && problem.amount > 0.0),
        "{:?}",
        preview.problems
    );
    assert_eq!(
        code(run(&preview.token, Mode::Save)),
        ErrorCode::ChoiceIncomplete
    );
    assert_eq!(everything(&world), before);
}

#[test]
fn another_paid_amount_is_one_correction() {
    let world = World::new(2);
    let built = world.paid_correction(0);

    decide(&world, &built, |context| {
        let id = context.conflict.scope_id.clone();
        let quantity: i32 = context.transaction.query_row(
            "SELECT quantity FROM SaleItem WHERE saleId = ?1",
            [&id],
            |row| row.get(0),
        )?;
        let mut effects = sale_edit(context, quantity, Some(2.0))?;
        effects.choice = Choice::Amount { cents: 200 };
        Ok(effects)
    });

    assert_eq!(
        world.dbs[0].value::<f64>("Sale", &built.scope_id, "paidAmount"),
        2.0
    );
}

#[test]
fn another_count_is_one_recount() {
    let world = World::new(2);
    let built = world.count_correction(0);

    decide(&world, &built, |context| {
        let batch = context.conflict.scope_id.clone();
        let (product, price): (String, f64) = context.transaction.query_row(
            "SELECT p.id, p.unitPrice FROM ProductBatch b JOIN Product p ON p.id = b.productId
             WHERE b.id = ?1",
            [&batch],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let input = ProductBatchInput {
            id: Some(batch.clone()),
            product_id: Some(product),
            name: None,
            description: None,
            unit_price: Some(price),
            is_expirable: Some(false),
            quantity: 70,
            production_date: None,
            expiration_date: None,
            user_id: context.actor.id.clone(),
            note: None,
        };
        products::update_in(context.transaction, context.actor, &batch, &input)?;
        Ok(Effects::new(Choice::Count { count: 70 }))
    });

    assert_eq!(
        world.dbs[0].value::<i64>("ProductBatch", &built.scope_id, "quantity"),
        70
    );
}

#[test]
fn the_held_delete_can_be_made() {
    let world = World::new(2);
    let built = world.edit_delete(0);

    decide(&world, &built, |context| {
        customers::delete_in(context.transaction, &context.conflict.scope_id)?;
        Ok(Effects::new(Choice::Delete {}))
    });

    let left: i64 = world.dbs[0]
        .query_row(
            "SELECT COUNT(*) FROM Customer WHERE id = ?1",
            [&built.scope_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_total_below_the_paid_amount_is_a_problem() {
    let world = World::new(2);
    let built = world.items(0);
    let actor = actor(&world, 0);
    let (quantity, price): (i32, f64) = world.dbs[0]
        .query_row(
            "SELECT quantity, unitPrice FROM SaleItem WHERE saleId = ?1",
            [&built.scope_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    // The total becomes 0.5, under the 1 that is paid.
    let discount = f64::from(quantity) * price - 0.5;

    let preview = resolve::run(
        &world.dbs[0],
        &actor,
        &built.id,
        &token(&world, &built.id),
        Mode::Preview,
        |context| sale_edit_with(context, quantity, None, discount),
    )
    .unwrap();

    assert!(
        preview
            .problems
            .iter()
            .any(|problem| problem.code == ProblemCode::ExtraMoney && problem.amount == 0.5),
        "{:?}",
        preview.problems
    );
}

#[test]
fn keeping_the_other_side_shows_its_stock_and_later_edits_stay_clean() {
    let world = World::new(2);
    let built = world.items(0);
    let (device, seq): (String, i64) = world.dbs[0]
        .query_row(
            "SELECT d.deviceId, p.seq FROM ConflictPart p JOIN Device d ON d.localId = p.device
             WHERE p.conflictId = ?1 AND p.role = 'held'",
            [&built.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let write = WriteRef(device, u64::try_from(seq).unwrap());

    let saved = decide(&world, &built, |context| {
        let mut effects = Effects::new(Choice::KeepSide {
            write: write.clone(),
            also: None,
        });
        effects.direct.push(Op::Pick {
            record_type: "Sale".to_owned(),
            id: context.conflict.scope_id.clone(),
            field: "items".to_owned(),
            write: write.clone(),
        });
        Ok(effects)
    });

    assert!(
        saved
            .changes
            .iter()
            .any(|change| change.record_type == "ProductBatch" && change.field == "quantity"),
        "{:?}",
        saved.changes
    );
    let actor = actor(&world, 0);
    let inventory: String = world.dbs[0].value("Sale", &built.scope_id, "inventoryId");
    let transaction = LoggedTransaction::begin(&world.dbs[0], &actor).unwrap();
    let context_input: (String, String, String, String, f64) = transaction
        .query_row(
            "SELECT s.customerId, i.productId, s.date, s.payDueDate, i.unitPrice
             FROM Sale s JOIN SaleItem i ON i.saleId = s.id WHERE s.id = ?1",
            [&built.scope_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    let (customer, product, date, due, price) = context_input;
    let input = SaleInput {
        user_id: actor.id.clone(),
        paid_amount: 1.0,
        discount: None,
        date,
        pay_due_date: due,
        customer_id: Some(customer),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: product,
            quantity: 7,
            unit_price: price,
        }],
    };
    sales::update_with_items_in(
        &transaction,
        &actor,
        &inventory,
        &built.scope_id,
        &input,
        OnProblem::Refuse,
    )
    .unwrap();
    transaction.commit().unwrap();

    let replicas: Vec<_> = world.dbs.iter().collect();
    converge(&replicas);
    assert_converged(&replicas);
    for replica in replicas {
        let open: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM Conflict WHERE state = 'open'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(open, 0);
    }
}
