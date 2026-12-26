#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T037: random histories on 3 to 5 databases (research R15).
//!
//! A history mixes local saves of customers, products, sales, purchases, payments and their edits and
//! deletes, users, inventories and resolutions of open conflicts, with clocks that may be a day wrong,
//! and deliveries: any subset of one database's changes, in any order, split into sets, repeated, cut off
//! or failing part-way. After every step the database that changed is checked: applied amounts make up
//! the quantities, none is below zero, and a full rebuild changes nothing. At the end all databases
//! exchange everything and must hold the same data, conflicts and log, as must a new install that gets
//! the changes in another order, and no change may be missing.
//!
//! After a local save "a full rebuild changes nothing" checks the replay of the records a save touches
//! (research R5), and after `receive` the replay of the records its changes affect (T041).
//!
//! A longer run: `PROPTEST_CASES=5000 cargo test --release --test sync_properties`.

mod common;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use common::sync::{
    assert_converged, assert_invariants, assert_nothing_unlisted, assert_stored, converge, db_time,
    envelope, lines_of, now_ms, records, set_of, snapshot, tick, Replica, Resolving, Shop, World,
    DAY_MS, INVENTORY, PRICE, STOCK,
};
use inventory_management::conflicts::effects::{Choice, CoverInput, FieldValue, LineInput};
use inventory_management::conflicts::view::{
    details, preview, save as save_choice, uncovered_units,
};
use inventory_management::conflicts::{ChoiceOption, ChoiceTarget, FigureChange};
use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::error::{AppError, ErrorCode};
use inventory_management::inventories::repo as inventories;
use inventory_management::ledger::movements::{record_movement, MovementLink};
use inventory_management::ledger::MovementType;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::providers::{repo as providers, ProviderInput};
use inventory_management::purchases::write as purchase_write;
use inventory_management::purchases::{PurchaseInput, PurchaseLineInput, PurchasePaymentInput};
use inventory_management::sales::write as sale_write;
use inventory_management::sales::{SaleInput, SaleLineInput, SalePaymentInput};
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::sync::conflicts::{
    conflicts, resolve, ConflictFilter, FieldChoice, Resolution,
};
use inventory_management::sync::format::{stored_bytes, v2};
#[cfg(debug_assertions)]
use inventory_management::sync::replay::replays;
use inventory_management::users::repo as users;
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use rusqlite::types::Value;
use rusqlite::{params, OptionalExtension};
use serde_json::json;

const DEFAULT_CASES: u32 = 24;
const LONG_RUN_CASES: u32 = 200;
const MAX_STEPS: usize = 30;
/// Enough that concurrent corrections and sales run a batch short.
const MAX_DECREASE: i32 = STOCK / 3;

// ---- a history ----------------------------------------------------------------------------------

/// One local save. A target is an index into the records the database holds, so it means something
/// whatever happened before. A step without a target does nothing.
#[derive(Clone, Debug)]
enum Save {
    AddCustomer,
    EditCustomer {
        target: u8,
        column: u8,
    },
    DeleteCustomer {
        target: u8,
    },
    AddProduct,
    AddBatch {
        product: u8,
    },
    EditProduct {
        target: u8,
        column: u8,
    },
    EditBatch {
        target: u8,
    },
    /// A stock count correction.
    Correct {
        target: u8,
        delta: i32,
    },
    DeleteBatch {
        target: u8,
    },
    /// Through the app's own writes from here on; one it refuses saves nothing.
    Sell {
        customer: u8,
        product: u8,
        quantity: u8,
        paid: bool,
    },
    Buy {
        product: u8,
        quantity: u8,
        paid: bool,
    },
    /// New quantity, discount and paid amount; a changed paid amount is a paid correction.
    EditSale {
        target: u8,
        quantity: u8,
        discount: u8,
        paid: u8,
    },
    EditPurchase {
        target: u8,
        quantity: u8,
        discount: u8,
        paid: u8,
    },
    PaySale {
        target: u8,
        amount: u8,
    },
    PayPurchase {
        target: u8,
        amount: u8,
    },
    DeleteSale {
        target: u8,
    },
    DeletePurchase {
        target: u8,
    },
    /// A phone from a small pool, so that two records claim one.
    SharePhone {
        target: u8,
        phone: u8,
    },
    AddUser {
        name: u8,
        admin: bool,
    },
    /// The name, username, password or role. The shop's own user keeps acting, so only others are
    /// deleted.
    EditUser {
        target: u8,
        column: u8,
    },
    DeleteUser {
        target: u8,
    },
    AddInventory,
    /// A customer of another inventory than the built-in one.
    AddCustomerElsewhere {
        inventory: u8,
    },
    EditInventory {
        target: u8,
    },
    DeleteInventory {
        target: u8,
    },
    /// Settles an open conflict, keeping what applies or writing a new name.
    Resolve {
        target: u8,
        rewrite: bool,
    },
}

fn business() -> impl Strategy<Value = Save> {
    let quantity = 1..=(STOCK / 2) as u8;
    prop_oneof![
        4 => (target(), target(), quantity.clone(), any::<bool>()).prop_map(
            |(customer, product, quantity, paid)| Save::Sell { customer, product, quantity, paid }
        ),
        2 => (target(), quantity.clone(), any::<bool>())
            .prop_map(|(product, quantity, paid)| Save::Buy { product, quantity, paid }),
        3 => (target(), quantity.clone(), 0..3u8, 0..3u8).prop_map(
            |(target, quantity, discount, paid)| Save::EditSale { target, quantity, discount, paid }
        ),
        2 => (target(), quantity, 0..3u8, 0..3u8).prop_map(
            |(target, quantity, discount, paid)| {
                Save::EditPurchase { target, quantity, discount, paid }
            }
        ),
        2 => (target(), 1..=4u8).prop_map(|(target, amount)| Save::PaySale { target, amount }),
        1 => (target(), 1..=4u8).prop_map(|(target, amount)| Save::PayPurchase { target, amount }),
        2 => target().prop_map(|target| Save::DeleteSale { target }),
        1 => target().prop_map(|target| Save::DeletePurchase { target }),
        1 => (target(), 0..2u8).prop_map(|(target, phone)| Save::SharePhone { target, phone }),
        1 => (0..3u8, any::<bool>()).prop_map(|(name, admin)| Save::AddUser { name, admin }),
        2 => (target(), 0..4u8).prop_map(|(target, column)| Save::EditUser { target, column }),
        1 => target().prop_map(|target| Save::DeleteUser { target }),
        1 => Just(Save::AddInventory),
        1 => target().prop_map(|inventory| Save::AddCustomerElsewhere { inventory }),
        1 => target().prop_map(|target| Save::EditInventory { target }),
        1 => target().prop_map(|target| Save::DeleteInventory { target }),
        3 => (any::<u8>(), any::<bool>())
            .prop_map(|(target, rewrite)| Save::Resolve { target, rewrite }),
    ]
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    /// The set loses its last line on the way.
    Cut,
    /// Storing fails after this many new changes.
    Storing(u8),
    /// Applying fails, after everything is stored.
    Applying,
}

#[derive(Clone, Debug)]
enum Step {
    Save {
        device: u8,
        save: Save,
    },
    Deliver {
        from: u8,
        to: u8,
        /// Picks which changes go, and in which order.
        seed: u64,
        /// Out of 4: how many of the sender's changes go.
        share: u8,
        set_size: u8,
        repeat: bool,
        fault: Fault,
    },
}

#[derive(Debug)]
struct History {
    /// One per database: the error of its clock, in days.
    clocks: Vec<i64>,
    steps: Vec<Step>,
    /// The order in which a new install gets everything at the end.
    newcomer_seed: u64,
}

/// Mostly the oldest records, which every database holds, so that two often change the same one.
fn target() -> impl Strategy<Value = u8> {
    prop_oneof![3 => 0..2u8, 1 => any::<u8>()]
}

fn save() -> impl Strategy<Value = Save> {
    prop_oneof![
        Just(Save::AddCustomer),
        (target(), 0..4u8).prop_map(|(target, column)| Save::EditCustomer { target, column }),
        target().prop_map(|target| Save::DeleteCustomer { target }),
        Just(Save::AddProduct),
        target().prop_map(|product| Save::AddBatch { product }),
        (target(), 0..3u8).prop_map(|(target, column)| Save::EditProduct { target, column }),
        target().prop_map(|target| Save::EditBatch { target }),
        (target(), -MAX_DECREASE..=5).prop_map(|(target, delta)| Save::Correct { target, delta }),
        target().prop_map(|target| Save::DeleteBatch { target }),
    ]
}

fn any_save() -> impl Strategy<Value = Save> {
    prop_oneof![2 => save(), 3 => business()]
}

/// Only what T041 replays in part: sales, purchases, payments, batches and product edits. Anything about
/// users, customers, providers or inventories, and any resolution, replays the whole log, so the mixed
/// histories rarely take the part.
fn trading_save() -> impl Strategy<Value = Save> {
    let quantity = 1..=(STOCK / 2) as u8;
    prop_oneof![
        4 => (target(), target(), quantity.clone(), any::<bool>()).prop_map(
            |(customer, product, quantity, paid)| Save::Sell { customer, product, quantity, paid }
        ),
        2 => (target(), quantity.clone(), any::<bool>())
            .prop_map(|(product, quantity, paid)| Save::Buy { product, quantity, paid }),
        3 => (target(), quantity.clone(), 0..3u8, 0..3u8).prop_map(
            |(target, quantity, discount, paid)| Save::EditSale { target, quantity, discount, paid }
        ),
        2 => (target(), quantity, 0..3u8, 0..3u8).prop_map(
            |(target, quantity, discount, paid)| {
                Save::EditPurchase { target, quantity, discount, paid }
            }
        ),
        2 => (target(), 1..=4u8).prop_map(|(target, amount)| Save::PaySale { target, amount }),
        1 => (target(), 1..=4u8).prop_map(|(target, amount)| Save::PayPurchase { target, amount }),
        2 => target().prop_map(|target| Save::DeleteSale { target }),
        1 => target().prop_map(|target| Save::DeletePurchase { target }),
        2 => (target(), -MAX_DECREASE..=5).prop_map(|(target, delta)| Save::Correct { target, delta }),
        1 => target().prop_map(|product| Save::AddBatch { product }),
        1 => target().prop_map(|target| Save::EditBatch { target }),
        1 => (target(), 0..3u8).prop_map(|(target, column)| Save::EditProduct { target, column }),
        1 => target().prop_map(|target| Save::DeleteInventory { target }),
    ]
}

fn step<S: Strategy<Value = Save>>(save: fn() -> S) -> impl Strategy<Value = Step> {
    let fault = prop_oneof![
        7 => Just(Fault::None),
        1 => Just(Fault::Cut),
        1 => (0..3u8).prop_map(Fault::Storing),
        1 => Just(Fault::Applying),
    ];
    prop_oneof![
        3 => (any::<u8>(), save()).prop_map(|(device, save)| Step::Save { device, save }),
        2 => (any::<u8>(), any::<u8>(), any::<u64>(), 1..=4u8, 1..=4u8, any::<bool>(), fault)
            .prop_map(|(from, to, seed, share, set_size, repeat, fault)| Step::Deliver {
                from,
                to,
                seed,
                share,
                set_size,
                repeat,
                fault,
            }),
    ]
}

/// Two databases change one field of a customer without seeing each other, one gets everything the
/// other has and settles an open conflict. Single random steps seldom leave a conflict open where a
/// `Resolve` falls, so a long run could otherwise have no resolution at all.
fn dispute() -> impl Strategy<Value = Vec<Step>> {
    (
        0..5u8,
        0..4u8,
        any::<u64>(),
        1..=4u8,
        any::<u8>(),
        any::<bool>(),
    )
        .prop_map(|(from, column, seed, set_size, target, rewrite)| {
            // Neighbours, so they are two databases however many there are.
            let to = from + 1;
            let edit = |device| Step::Save {
                device,
                // The oldest customer, which every database holds unless it was deleted.
                save: Save::EditCustomer { target: 0, column },
            };
            vec![
                edit(from),
                edit(to),
                Step::Deliver {
                    from,
                    to,
                    seed,
                    share: 4,
                    set_size,
                    repeat: false,
                    fault: Fault::None,
                },
                Step::Save {
                    device: to,
                    save: Save::Resolve { target, rewrite },
                },
            ]
        })
}

/// With `disputes`, a few of the random steps are a `dispute` instead.
fn history<S: Strategy<Value = Save> + 'static>(
    save: fn() -> S,
    disputes: bool,
) -> impl Strategy<Value = History> {
    (3..=5usize).prop_flat_map(move |databases| {
        let one = step(save).prop_map(|step| vec![step]);
        let steps = if disputes {
            prop_oneof![29 => one, 1 => dispute()].boxed()
        } else {
            one.boxed()
        };
        (
            vec(-1..=1i64, databases),
            vec(steps, 1..=MAX_STEPS),
            any::<u64>(),
        )
            .prop_map(|(clocks, steps, newcomer_seed)| History {
                clocks,
                steps: steps.into_iter().flatten().collect(),
                newcomer_seed,
            })
    })
}

/// SplitMix64: a fixed order and choice from one seed.
fn mix(seed: u64, index: usize) -> u64 {
    let mut value = seed.wrapping_add((index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

// ---- what must be true at the end ---------------------------------------------------------------

/// How often the runs reached the cases the test is for, so that it cannot pass by doing nothing.
#[derive(Default)]
struct Reached {
    waiting: Cell<usize>,
    repeated: Cell<usize>,
    cut: Cell<usize>,
    failed_storing: Cell<usize>,
    failed_applying: Cell<usize>,
    concurrent_edits: Cell<usize>,
    concurrent_deletes: Cell<usize>,
    concurrent_corrections: Cell<usize>,
    sales: Cell<usize>,
    sale_edits: Cell<usize>,
    purchase_edits: Cell<usize>,
    payments: Cell<usize>,
    trade_deletes: Cell<usize>,
    resolved: Cell<usize>,
    /// Local saves made while a conflict or a partly applied amount was there.
    saves_beside_conflicts: Cell<usize>,
    refused: Cell<usize>,
}

fn add(counter: &Cell<usize>) {
    counter.set(counter.get() + 1);
}

/// A table, a record id and a column.
type Field = (&'static str, String, &'static str);

/// The values written to one field.
#[derive(Default)]
struct Writes {
    values: Vec<Value>,
    /// The databases that wrote it, each with the `seq` of its latest write.
    writers: BTreeMap<usize, i64>,
}

/// What the test itself knows was saved, kept apart from the databases.
#[derive(Default)]
struct Made {
    /// Every change's exact bytes, as its database stored it.
    changes: BTreeSet<Vec<u8>>,
    /// Records by table, in the order they were created.
    records: BTreeMap<&'static str, Vec<String>>,
    deleted: BTreeSet<String>,
    fields: BTreeMap<Field, Writes>,
    /// Fields that were written without having seen another database's write.
    forked_fields: BTreeSet<Field>,
    /// By batch, the databases that corrected it, each with the `seq` of its latest correction.
    corrections: BTreeMap<String, BTreeMap<usize, i64>>,
    /// Batches corrected without having seen another database's correction.
    forked_batches: BTreeSet<String>,
    /// The starting stock plus every correction, by batch.
    quantities: BTreeMap<String, i64>,
    names: u32,
    /// Batches a sale or purchase moved: their quantity is not the sum of the corrections.
    traded: BTreeSet<String>,
    /// Fields whose value a unique rule may replace.
    shared: BTreeSet<Field>,
}

impl Made {
    /// A value no other write has, so phones never collide: two devices giving one phone to two
    /// records needs the uniqueness rules of T052.
    fn name(&mut self) -> String {
        self.names += 1;
        format!("n{}", self.names)
    }

    /// The records of `table` that `replica` holds, picked by `target`.
    fn pick(&self, replica: &Replica, table: &'static str, target: u8) -> Option<String> {
        let held: Vec<&String> = self
            .records
            .get(table)?
            .iter()
            .filter(|id| {
                replica
                    .query_row(
                        &format!("SELECT 1 FROM \"{table}\" WHERE id = ?1"),
                        [id],
                        |_| Ok(()),
                    )
                    .optional()
                    .unwrap()
                    .is_some()
            })
            .collect();
        (!held.is_empty()).then(|| held[usize::from(target) % held.len()].clone())
    }

    fn created(&mut self, table: &'static str, id: &str) {
        self.records.entry(table).or_default().push(id.to_owned());
    }

    fn wrote(&mut self, device: usize, seq: i64, field: Field, value: Value) {
        let writes = self.fields.entry(field).or_default();
        writes.values.push(value);
        writes.writers.insert(device, seq);
    }
}

/// The newest change `replica` made itself.
fn newest_own(replica: &Replica) -> (i64, Vec<u8>) {
    replica
        .query_row(
            "SELECT c.seq, c.payload FROM \"Change\" c JOIN DeviceSelf s ON s.device = c.device
             ORDER BY c.seq DESC LIMIT 1",
            [],
            |row| {
                let stored: Vec<u8> = row.get(1)?;
                Ok((row.get(0)?, stored_bytes(&stored).unwrap()))
            },
        )
        .unwrap()
}

/// Whether `replica` holds the change `seq` of `writer`.
fn holds(replica: &Replica, writer: &str, seq: i64) -> bool {
    replica
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE d.deviceId = ?1 AND c.seq = ?2 AND c.status = 'ready')",
            params![writer, seq],
            |row| row.get(0),
        )
        .unwrap()
}

/// Whether another database wrote one of these fields and `replica` has not applied that write.
fn unseen_write(
    replicas: &[Replica],
    device: usize,
    made: &Made,
    table: &str,
    id: &str,
    column: Option<&str>,
) -> bool {
    made.fields
        .iter()
        .filter(|(field, _)| {
            field.0 == table && field.1 == id && column.is_none_or(|column| field.2 == column)
        })
        .flat_map(|(_, writes)| &writes.writers)
        .any(|(&writer, &seq)| {
            writer != device && !holds(&replicas[device], &replicas[writer].device_id(), seq)
        })
}

// ---- running ------------------------------------------------------------------------------------

struct Run<'a> {
    replicas: Vec<Replica>,
    shop: Shop,
    made: Made,
    clocks: &'a [i64],
    reached: &'a Reached,
    start_ms: i64,
}

impl Run<'_> {
    fn save(&mut self, step: usize, device: usize, save: &Save) {
        // A second per step, so real time does not decide the order, and each clock's own error.
        let at = self.start_ms + step as i64 * 1_000 + self.clocks[device] * DAY_MS;
        let replica = &self.replicas[device];
        let user = self.shop.user.as_str();
        let made = &mut self.made;
        let now = db_time(at);
        let id = uuid::Uuid::new_v4().to_string();
        match *save {
            Save::AddCustomer => {
                let (name, phone) = (made.name(), made.name());
                replica.write_at(at, user, |transaction, _| {
                    transaction
                        .execute(
                            "INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt)
                             VALUES (?1, ?2, 'Test', ?3, NULL, ?4, ?5, ?5)",
                            params![id, name, phone, INVENTORY, now],
                        )
                        .unwrap();
                });
                let (seq, change) = newest_own(replica);
                made.changes.insert(change);
                made.created("Customer", &id);
                for (column, value) in [
                    ("firstname", Value::Text(name)),
                    ("lastname", Value::Text("Test".to_owned())),
                    ("phone", Value::Text(phone)),
                    ("address", Value::Null),
                ] {
                    made.wrote(device, seq, ("Customer", id.clone(), column), value);
                }
            }
            Save::EditCustomer { target, column } => {
                let Some(customer) = made.pick(replica, "Customer", target) else {
                    return;
                };
                let column = ["firstname", "lastname", "phone", "address"][usize::from(column)];
                let value = made.name();
                if unseen_write(
                    &self.replicas,
                    device,
                    made,
                    "Customer",
                    &customer,
                    Some(column),
                ) {
                    add(&self.reached.concurrent_edits);
                    made.forked_fields
                        .insert(("Customer", customer.clone(), column));
                }
                replica.edit_at(at, user, "Customer", &customer, column, &value);
                let (seq, change) = newest_own(replica);
                made.changes.insert(change);
                made.wrote(
                    device,
                    seq,
                    ("Customer", customer, column),
                    Value::Text(value),
                );
            }
            Save::DeleteCustomer { target } => {
                let Some(customer) = made.pick(replica, "Customer", target) else {
                    return;
                };
                let unseen =
                    unseen_write(&self.replicas, device, made, "Customer", &customer, None);
                // Refused while a sale names the customer.
                let deleted = replica.write_at(at, user, |transaction, _| {
                    transaction
                        .execute("DELETE FROM Customer WHERE id = ?1", [&customer])
                        .is_ok()
                });
                if !deleted {
                    return;
                }
                if unseen {
                    add(&self.reached.concurrent_deletes);
                }
                made.changes.insert(newest_own(replica).1);
                made.deleted.insert(customer);
            }
            Save::AddProduct => {
                let name = made.name();
                let batch = uuid::Uuid::new_v4().to_string();
                replica.write_at(at, user, |transaction, actor| {
                    transaction
                        .execute(
                            "INSERT INTO Product (id, name, description, unitPrice, isExpirable, inventoryId, createdAt, updatedAt)
                             VALUES (?1, ?2, NULL, 2.0, 0, ?3, ?4, ?4)",
                            params![id, name, INVENTORY, now],
                        )
                        .unwrap();
                    insert_batch(transaction, actor, &batch, &id, &now);
                });
                let (seq, change) = newest_own(replica);
                made.changes.insert(change);
                made.created("Product", &id);
                made.created("ProductBatch", &batch);
                made.quantities.insert(batch, i64::from(STOCK));
                for (column, value) in [
                    ("name", Value::Text(name)),
                    ("description", Value::Null),
                    ("unitPrice", Value::Real(2.0)),
                ] {
                    made.wrote(device, seq, ("Product", id.clone(), column), value);
                }
            }
            Save::AddBatch { product } => {
                let Some(product) = made.pick(replica, "Product", product) else {
                    return;
                };
                replica.write_at(at, user, |transaction, actor| {
                    insert_batch(transaction, actor, &id, &product, &now);
                });
                made.changes.insert(newest_own(replica).1);
                made.created("ProductBatch", &id);
                made.quantities.insert(id, i64::from(STOCK));
            }
            Save::EditProduct { target, column } => {
                let Some(product) = made.pick(replica, "Product", target) else {
                    return;
                };
                let column = ["name", "description", "unitPrice"][usize::from(column)];
                let value = if column == "unitPrice" {
                    made.names += 1;
                    Value::Real(f64::from(made.names) + 0.5)
                } else {
                    Value::Text(made.name())
                };
                if unseen_write(
                    &self.replicas,
                    device,
                    made,
                    "Product",
                    &product,
                    Some(column),
                ) {
                    add(&self.reached.concurrent_edits);
                    made.forked_fields
                        .insert(("Product", product.clone(), column));
                }
                replica.edit_at(at, user, "Product", &product, column, &value);
                let (seq, change) = newest_own(replica);
                made.changes.insert(change);
                made.wrote(device, seq, ("Product", product, column), value);
            }
            Save::EditBatch { target } => {
                let Some(batch) = made.pick(replica, "ProductBatch", target) else {
                    return;
                };
                let value = db_time(at + 30 * DAY_MS + i64::from(made.names));
                made.names += 1;
                if unseen_write(
                    &self.replicas,
                    device,
                    made,
                    "ProductBatch",
                    &batch,
                    Some("expirationDate"),
                ) {
                    add(&self.reached.concurrent_edits);
                    made.forked_fields
                        .insert(("ProductBatch", batch.clone(), "expirationDate"));
                }
                replica.write_at(at, user, |transaction, _| {
                    transaction
                        .execute(
                            "UPDATE ProductBatch SET expirationDate = ?1 WHERE id = ?2",
                            params![value, batch],
                        )
                        .unwrap();
                });
                let (seq, change) = newest_own(replica);
                made.changes.insert(change);
                made.wrote(
                    device,
                    seq,
                    ("ProductBatch", batch, "expirationDate"),
                    Value::Text(value),
                );
            }
            Save::Correct { target, delta } => {
                let Some(batch) = made.pick(replica, "ProductBatch", target) else {
                    return;
                };
                if delta == 0 {
                    return;
                }
                let writers = made.corrections.entry(batch.clone()).or_default();
                let unseen = writers.iter().any(|(&writer, &seq)| {
                    writer != device && !holds(replica, &self.replicas[writer].device_id(), seq)
                });
                // Refused when the batch holds less than the decrease.
                let counted = replica.write_at(at, user, |transaction, actor| {
                    record_movement(
                        transaction,
                        actor,
                        &batch,
                        i64::from(delta),
                        MovementType::StockCorrection,
                        None,
                        MovementLink::None,
                    )
                    .is_ok()
                });
                if !counted {
                    return;
                }
                if unseen {
                    add(&self.reached.concurrent_corrections);
                    made.forked_batches.insert(batch.clone());
                }
                let (seq, change) = newest_own(replica);
                made.changes.insert(change);
                writers.insert(device, seq);
                *made.quantities.get_mut(&batch).unwrap() += i64::from(delta);
            }
            Save::DeleteBatch { target } => {
                let Some(batch) = made.pick(replica, "ProductBatch", target) else {
                    return;
                };
                let unseen =
                    unseen_write(&self.replicas, device, made, "ProductBatch", &batch, None);
                // Refused while a sale or purchase has lines of the batch.
                let deleted = replica.write_at(at, user, |transaction, _| {
                    transaction
                        .execute("DELETE FROM ProductBatch WHERE id = ?1", [&batch])
                        .is_ok()
                });
                if !deleted {
                    return;
                }
                if unseen {
                    add(&self.reached.concurrent_deletes);
                }
                made.changes.insert(newest_own(replica).1);
                made.deleted.insert(batch);
            }
            _ => self.business(at, device, save),
        }
        let replica = &self.replicas[device];
        if replica.count("Conflict") + replica.count("AppliedAmount") > 0 {
            add(&self.reached.saves_beside_conflicts);
        }
        assert_invariants(replica);
    }

    /// A save through the app's own write functions.
    fn business(&mut self, at: i64, device: usize, save: &Save) {
        let replica = &self.replicas[device];
        let shop_user = self.shop.user.clone();
        let made = &mut self.made;
        let before: BTreeSet<Vec<u8>> = replica.own_lines().into_iter().collect();
        // A purchase sets its products' price, a write like any other.
        let prices_before = prices(replica);
        // An internal error is a change this app cannot make or replay; other errors are its rules.
        let accepted = |result: Result<(), AppError>| match result {
            Ok(()) => true,
            Err(error) => {
                assert_ne!(error.code, ErrorCode::Internal, "{error:?}");
                add(&self.reached.refused);
                false
            }
        };
        let pick = |sql: &str, target: u8| -> Option<String> {
            let ids: Vec<String> = replica
                .prepare(sql)
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            (!ids.is_empty()).then(|| ids[usize::from(target) % ids.len()].clone())
        };
        let sale = |target| pick("SELECT id FROM Sale ORDER BY rowid", target);
        let purchase = |target| pick("SELECT id FROM Purchase ORDER BY rowid", target);

        match *save {
            Save::Sell {
                customer,
                product,
                quantity,
                paid,
            } => {
                let Some(product) = pick("SELECT id FROM Product ORDER BY rowid", product) else {
                    return;
                };
                let inventory: String = replica.value("Product", &product, "inventoryId");
                let customers = format!(
                    "SELECT id FROM Customer WHERE inventoryId = '{inventory}' ORDER BY rowid"
                );
                let Some(customer) = pick(&customers, customer) else {
                    return;
                };
                let input = SaleInput {
                    user_id: shop_user,
                    paid_amount: if paid { 1.0 } else { 0.0 },
                    discount: None,
                    date: DATE.to_owned(),
                    pay_due_date: DUE_DATE.to_owned(),
                    customer_id: Some(customer),
                    customer_firstname: None,
                    customer_lastname: None,
                    customer_phone: None,
                    customer_address: None,
                    products: vec![SaleLineInput {
                        id: product,
                        quantity: i32::from(quantity),
                        unit_price: 2.0,
                    }],
                };
                if accepted(sale_write::create(replica, &inventory, &input).map(drop)) {
                    add(&self.reached.sales);
                }
            }
            Save::Buy {
                product,
                quantity,
                paid,
            } => {
                let Some(product) = pick("SELECT id FROM Product ORDER BY rowid", product) else {
                    return;
                };
                let inventory: String = replica.value("Product", &product, "inventoryId");
                let providers = format!(
                    "SELECT id FROM Provider WHERE inventoryId = '{inventory}' ORDER BY rowid"
                );
                let Some(provider) = pick(&providers, 0) else {
                    return;
                };
                let input = PurchaseInput {
                    user_id: shop_user,
                    paid_amount: if paid { 1.0 } else { 0.0 },
                    discount: None,
                    date: DATE.to_owned(),
                    pay_due_date: DUE_DATE.to_owned(),
                    provider_id: Some(provider),
                    provider_name: None,
                    provider_phone: None,
                    provider_address: None,
                    products: vec![PurchaseLineInput {
                        id: Some(product),
                        name: None,
                        is_expirable: None,
                        quantity: i32::from(quantity),
                        unit_price: 2.0,
                        production_date: None,
                        expiration_date: None,
                    }],
                };
                accepted(purchase_write::create(replica, &inventory, &input).map(drop));
            }
            Save::EditSale {
                target,
                quantity,
                discount,
                paid,
            } => {
                let Some(id) = sale(target) else {
                    return;
                };
                let Some((customer, stored_paid, date, due)) =
                    header(replica, "Sale", "customerId", &id)
                else {
                    return;
                };
                let products = replica
                    .prepare("SELECT productId, unitPrice FROM SaleItem WHERE saleId = ?1 GROUP BY productId")
                    .unwrap()
                    .query_map([&id], |row| {
                        Ok(SaleLineInput {
                            id: row.get(0)?,
                            quantity: i32::from(quantity),
                            unit_price: row.get(1)?,
                        })
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap();
                let input = SaleInput {
                    user_id: shop_user,
                    paid_amount: new_paid(stored_paid, paid),
                    discount: Some(f64::from(discount)),
                    date,
                    pay_due_date: due,
                    customer_id: customer,
                    customer_firstname: None,
                    customer_lastname: None,
                    customer_phone: None,
                    customer_address: None,
                    products,
                };
                let inventory: String = replica.value("Sale", &id, "inventoryId");
                if accepted(
                    sale_write::update_with_items(replica, &inventory, &id, &input).map(drop),
                ) {
                    add(&self.reached.sale_edits);
                }
            }
            Save::EditPurchase {
                target,
                quantity,
                discount,
                paid,
            } => {
                let Some(id) = purchase(target) else {
                    return;
                };
                let Some((provider, stored_paid, date, due)) =
                    header(replica, "Purchase", "providerId", &id)
                else {
                    return;
                };
                let products = replica
                    .prepare(
                        "SELECT i.productId, i.unitPrice, b.productionDate, b.expirationDate
                         FROM PurchaseItem i JOIN ProductBatch b ON b.id = i.batchId
                         WHERE i.purchaseId = ?1
                         GROUP BY i.productId, b.productionDate, b.expirationDate",
                    )
                    .unwrap()
                    .query_map([&id], |row| {
                        Ok(PurchaseLineInput {
                            id: Some(row.get(0)?),
                            name: None,
                            is_expirable: None,
                            quantity: i32::from(quantity),
                            unit_price: row.get(1)?,
                            production_date: row.get(2)?,
                            expiration_date: row.get(3)?,
                        })
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap();
                let input = PurchaseInput {
                    user_id: shop_user,
                    paid_amount: new_paid(stored_paid, paid),
                    discount: Some(f64::from(discount)),
                    date,
                    pay_due_date: due,
                    provider_id: provider,
                    provider_name: None,
                    provider_phone: None,
                    provider_address: None,
                    products,
                };
                let inventory: String = replica.value("Purchase", &id, "inventoryId");
                if accepted(
                    purchase_write::update_with_items(replica, &inventory, &id, &input).map(drop),
                ) {
                    add(&self.reached.purchase_edits);
                }
            }
            Save::PaySale { target, amount } => {
                let Some(id) = sale(target) else {
                    return;
                };
                let input = SalePaymentInput {
                    user_id: shop_user,
                    amount: f64::from(amount),
                    pay_due_date: DUE_DATE.to_owned(),
                };
                if accepted(sale_write::update_payment(replica, &id, &input).map(drop)) {
                    add(&self.reached.payments);
                }
            }
            Save::PayPurchase { target, amount } => {
                let Some(id) = purchase(target) else {
                    return;
                };
                let input = PurchasePaymentInput {
                    user_id: shop_user,
                    amount: f64::from(amount),
                    pay_due_date: DUE_DATE.to_owned(),
                };
                if accepted(purchase_write::update_payment(replica, &id, &input).map(drop)) {
                    add(&self.reached.payments);
                }
            }
            Save::DeleteSale { target } => {
                let Some(id) = sale(target) else {
                    return;
                };
                if accepted(sale_write::delete(replica, &id, &shop_user).map(drop)) {
                    add(&self.reached.trade_deletes);
                }
            }
            Save::DeletePurchase { target } => {
                let Some(id) = purchase(target) else {
                    return;
                };
                if accepted(purchase_write::delete(replica, &id, &shop_user).map(drop)) {
                    add(&self.reached.trade_deletes);
                }
            }
            Save::SharePhone { target, phone } => {
                let Some(customer) = made.pick(replica, "Customer", target) else {
                    return;
                };
                let value = format!("shared-{phone}");
                let set = replica.write_at(at, &shop_user, |transaction, _| {
                    transaction
                        .execute(
                            "UPDATE Customer SET phone = ?1, updatedAt = ?2 WHERE id = ?3",
                            params![value, db_time(at), customer],
                        )
                        .is_ok()
                });
                if set {
                    made.shared.insert(("Customer", customer, "phone"));
                }
            }
            Save::AddUser { name, admin } => {
                let username = format!("user-{name}");
                let taken: i64 = replica
                    .query_row(
                        "SELECT COUNT(*) FROM User WHERE username = ?1",
                        [&username],
                        |row| row.get(0),
                    )
                    .unwrap();
                if taken == 0 {
                    let role = if admin { "admin" } else { "assistant" };
                    replica.user_at(at, &shop_user, &username, role);
                }
            }
            Save::EditUser { target, column } => {
                let Some(id) = pick("SELECT id FROM User ORDER BY rowid", target) else {
                    return;
                };
                let column = ["firstname", "username", "password", "role"][usize::from(column)];
                made.names += 1;
                let value = match column {
                    "username" => format!("user-{}", made.names % 3),
                    "role" => ["admin", "assistant"][made.names as usize % 2].to_owned(),
                    _ => format!("n{}", made.names),
                };
                // Through the app, which refuses a taken username and demoting the last admin. A
                // password is set directly, since hashing one is slow.
                if column == "password" {
                    replica.edit_at(at, &shop_user, "User", &id, column, &value);
                } else {
                    let changes = users::UserUpdate {
                        firstname: (column == "firstname").then(|| value.clone()),
                        username: (column == "username").then(|| value.clone()),
                        role: (column == "role").then(|| value.clone()),
                        ..users::UserUpdate::default()
                    };
                    accepted(users::update(replica, &id, changes, &shop_user).map(drop));
                }
            }
            Save::DeleteUser { target } => {
                let others =
                    format!("SELECT id FROM User WHERE id <> '{shop_user}' ORDER BY rowid");
                let Some(id) = pick(&others, target) else {
                    return;
                };
                accepted(users::delete(replica, &id, &shop_user).map(drop));
            }
            Save::AddInventory => {
                made.names += 1;
                let name = format!("n{}", made.names);
                accepted(inventories::create(replica, &name, None, &shop_user).map(drop));
            }
            Save::AddCustomerElsewhere { inventory } => {
                let others =
                    format!("SELECT id FROM Inventory WHERE id <> '{INVENTORY}' ORDER BY rowid");
                let Some(inventory) = pick(&others, inventory) else {
                    return;
                };
                let id = uuid::Uuid::new_v4().to_string();
                replica.write_at(at, &shop_user, |transaction, _| {
                    transaction
                        .execute(
                            "INSERT INTO Customer (id, firstname, lastname, inventoryId, createdAt, updatedAt)
                             VALUES (?1, 'Else', 'Test', ?2, ?3, ?3)",
                            params![id, inventory, db_time(at)],
                        )
                        .unwrap();
                });
            }
            Save::EditInventory { target } => {
                let Some(id) = pick("SELECT id FROM Inventory ORDER BY rowid", target) else {
                    return;
                };
                made.names += 1;
                let name = format!("n{}", made.names);
                accepted(
                    inventories::update(replica, &id, Some(&name), None, &shop_user).map(drop),
                );
            }
            Save::DeleteInventory { target } => {
                // The built-in one holds the records the other saves work on.
                let others =
                    format!("SELECT id FROM Inventory WHERE id <> '{INVENTORY}' ORDER BY rowid");
                let Some(id) = pick(&others, target) else {
                    return;
                };
                accepted(inventories::delete(replica, &id, &shop_user));
            }
            Save::Resolve { target, rewrite } => {
                let open = conflicts(
                    replica,
                    &ConflictFilter {
                        state: Some("open".to_owned()),
                        scope_id: None,
                    },
                )
                .unwrap();
                if open.is_empty() {
                    return;
                }
                let chosen = &open[usize::from(target) % open.len()];
                let mut resolution = Resolution::default();
                let column = chosen.field.as_deref().filter(|column| {
                    chosen.conflict_type == "field"
                        && ["firstname", "lastname", "address", "name", "description"]
                            .contains(column)
                });
                if let (true, Some(column), Some(part)) = (rewrite, column, chosen.parts.first()) {
                    made.names += 1;
                    let value = format!("n{}", made.names);
                    if let Some(writes) = made
                        .fields
                        .iter_mut()
                        .find(|(field, _)| field.1 == part.record_id && field.2 == column)
                    {
                        writes.1.values.push(Value::Text(value.clone()));
                    }
                    resolution.writes.push(FieldChoice {
                        record_type: part.record_type.clone(),
                        id: part.record_id.clone(),
                        column: column.to_owned(),
                        value: serde_json::Value::String(value),
                    });
                }
                let Ok(actor) = acting_user(replica, &shop_user) else {
                    return;
                };
                if accepted(resolve(replica, &actor, &chosen.id, &resolution)) {
                    add(&self.reached.resolved);
                }
            }
            _ => unreachable!("the other saves are made directly"),
        }

        for line in replica.own_lines() {
            if before.contains(&line) {
                continue;
            }
            for touch in envelope(&line)["touches"].as_array().unwrap() {
                let (table, id) = (touch[0].as_str().unwrap(), touch[1].as_str().unwrap());
                let changes = envelope(&line)["body"].to_string();
                if table == "ProductBatch"
                    && (changes.contains("sale")
                        || changes.contains("Sale")
                        || changes.contains("urchase"))
                {
                    made.traded.insert(id.to_owned());
                }
            }
            made.changes.insert(line);
        }
        for (product, price) in prices(replica) {
            if prices_before.get(&product).is_none_or(|old| *old == price) {
                continue;
            }
            let field = ("Product", product.clone(), "unitPrice");
            if unseen_write(
                &self.replicas,
                device,
                made,
                "Product",
                &product,
                Some("unitPrice"),
            ) {
                made.forked_fields.insert(field.clone());
            }
            let seq = newest_own(&self.replicas[device]).0;
            made.wrote(device, seq, field, Value::Real(f64::from_bits(price)));
        }
    }

    // The parts of one `Step::Deliver`.
    #[allow(clippy::too_many_arguments)]
    fn deliver(
        &self,
        from: usize,
        to: usize,
        seed: u64,
        share: u8,
        set_size: u8,
        repeat: bool,
        fault: Fault,
    ) {
        if from == to {
            return;
        }
        let receiver = &self.replicas[to];
        let mut lines: Vec<(u64, Vec<u8>)> = self.replicas[from]
            .lines()
            .into_iter()
            .enumerate()
            .filter(|(index, _)| mix(!seed, *index) % 4 < u64::from(share))
            .map(|(index, line)| (mix(seed, index), line))
            .collect();
        lines.sort();
        let lines: Vec<Vec<u8>> = lines.into_iter().map(|(_, line)| line).collect();
        for chunk in lines.chunks(usize::from(set_size)) {
            // Only new installs here, so there is no dataset ID.
            let set = set_of(None, chunk);
            self.interrupt(receiver, &set, fault);
            let report = receiver.receive(&set);
            assert_eq!(
                (report.rejected, report.needs_update, report.not_stored),
                (0, 0, 0),
                "a good change was not accepted"
            );
            if report.waiting > 0 {
                add(&self.reached.waiting);
            }
            if repeat {
                let before = common::dump(&receiver.path()).unwrap();
                let again = receiver.receive(&set);
                assert_eq!((again.known, again.applied), (lines_of(&set).len(), 0));
                assert_eq!(common::dump(&receiver.path()).unwrap(), before);
                add(&self.reached.repeated);
            }
        }
        assert_invariants(receiver);
    }

    /// Delivers `set` with a fault. A delivery that fails must leave the database unchanged.
    fn interrupt(&self, receiver: &Replica, set: &[u8], fault: Fault) {
        let trigger = match fault {
            Fault::None => return,
            Fault::Cut => {
                let lines = lines_of(set);
                let mut cut = set_of(None, &lines);
                cut.truncate(cut.len() - lines.last().map_or(0, |line| line.len() + 1));
                let before = common::dump(&receiver.path()).unwrap();
                let error = receiver.try_receive(&cut).expect_err("a cut set");
                assert_eq!(error.code, ErrorCode::SetMalformed);
                assert_eq!(common::dump(&receiver.path()).unwrap(), before);
                add(&self.reached.cut);
                return;
            }
            Fault::Storing(after) => format!(
                "BEFORE INSERT ON \"Change\" WHEN (SELECT COUNT(*) FROM \"Change\") >= {}",
                receiver.count("Change") + i64::from(after)
            ),
            Fault::Applying => "BEFORE UPDATE ON SyncState WHEN NEW.mode = 'apply'".to_owned(),
        };
        receiver
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER interrupt {trigger} BEGIN SELECT RAISE(ABORT, 'interrupted'); END;"
            ))
            .unwrap();
        let before = common::dump(&receiver.path()).unwrap();
        // A set with nothing new for the trigger to stop succeeds, and is delivered again after.
        if receiver.try_receive(set).is_err() {
            assert_eq!(
                common::dump(&receiver.path()).unwrap(),
                before,
                "a failed delivery left something behind"
            );
            add(match fault {
                Fault::Storing(_) => &self.reached.failed_storing,
                _ => &self.reached.failed_applying,
            });
        }
        receiver
            .execute_batch("DROP TRIGGER temp.interrupt;")
            .unwrap();
    }

    /// Exchanges everything, then looks for anything lost.
    fn finish(self, newcomer_seed: u64) {
        let all: Vec<&Replica> = self.replicas.iter().collect();
        converge(&all);
        assert_converged(&all);

        // Equal databases could all have lost the same change, so compare with what was made.
        for replica in &all {
            let held: BTreeSet<Vec<u8>> = replica.lines().into_iter().collect();
            assert_eq!(
                (held.len(), held.difference(&self.made.changes).count()),
                (self.made.changes.len(), 0),
                "the log differs from the changes made"
            );
            assert_eq!(
                replica
                    .query_row(
                        "SELECT COUNT(*) FROM \"Change\" WHERE status <> 'ready'",
                        [],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap(),
                0,
                "a change was not applied"
            );
        }
        self.assert_data(all[0]);

        let newcomer = Replica::new_install();
        let mut lines: Vec<(u64, Vec<u8>)> = all[0]
            .lines()
            .into_iter()
            .enumerate()
            .map(|(index, line)| (mix(newcomer_seed, index), line))
            .collect();
        lines.sort();
        for chunk in lines.chunks(1 + (newcomer_seed % 7) as usize) {
            let chunk: Vec<Vec<u8>> = chunk.iter().map(|(_, line)| line.clone()).collect();
            newcomer.receive(&set_of(None, &chunk));
        }
        assert_eq!(
            snapshot(&newcomer),
            snapshot(all[0]),
            "a new install differs"
        );
        assert_invariants(&newcomer);
    }

    /// What holds whatever the conflict rules decide. A record someone deleted may be gone, or kept
    /// because its delete is held, so only the others are checked. A field written concurrently has
    /// whichever side applies, so it only has to be one that was written. Concurrent corrections of a
    /// batch all count today, but one side will be held (T053), so their sum is not checked.
    fn assert_data(&self, replica: &Replica) {
        for (table, ids) in &self.made.records {
            for id in ids.iter().filter(|id| !self.made.deleted.contains(*id)) {
                let found: i64 = replica
                    .query_row(
                        &format!("SELECT COUNT(*) FROM \"{table}\" WHERE id = ?1"),
                        [id],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(found, 1, "a {table} record is missing");
            }
        }
        for (batch, quantity) in &self.made.quantities {
            if !self.made.deleted.contains(batch)
                && !self.made.forked_batches.contains(batch)
                && !self.made.traded.contains(batch)
            {
                let held: i64 = replica.value("ProductBatch", batch, "quantity");
                assert_eq!(held, *quantity, "a stock correction was lost");
            }
        }
        for (field, writes) in &self.made.fields {
            let (table, id, column) = field;
            if self.made.deleted.contains(id) || self.made.shared.contains(field) {
                continue;
            }
            let held: Value = replica.value(table, id, column);
            assert!(
                writes.values.contains(&held),
                "{table}.{column} holds a value nobody wrote"
            );
            // Writes that each saw the one before are one chain, so the last applies, whatever the
            // clocks said.
            if !self.made.forked_fields.contains(field) {
                assert_eq!(
                    Some(&held),
                    writes.values.last(),
                    "{table}.{column} lost its latest value"
                );
            }
        }
    }
}

/// The price of every product, by its bits.
fn prices(replica: &Replica) -> BTreeMap<String, u64> {
    replica
        .prepare("SELECT id, unitPrice FROM Product")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get::<_, f64>(1)?.to_bits())))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

/// The customer or provider, paid amount, date and due date of a sale or purchase.
fn header(
    replica: &Replica,
    table: &str,
    contact: &str,
    id: &str,
) -> Option<(Option<String>, f64, String, String)> {
    replica
        .query_row(
            &format!("SELECT {contact}, paidAmount, date, payDueDate FROM {table} WHERE id = ?1"),
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .unwrap()
}

/// The paid amount an edit asks for: the same, one more, or nothing.
fn new_paid(stored: f64, choice: u8) -> f64 {
    match choice {
        0 => stored,
        1 => stored + 1.0,
        _ => 0.0,
    }
}

/// Another inventory than the built-in one, with a customer, a provider and a stocked product, for
/// the saves that trade and the one that deletes it. Returns it, the customer and the product.
fn second_inventory(replica: &Replica, user: &str) -> (String, String, String) {
    let inventory = inventories::create(replica, "second", None, user)
        .unwrap()
        .id;
    let customer = customers::create(
        replica,
        &inventory,
        &CustomerInput {
            firstname: "second".to_owned(),
            lastname: "Test".to_owned(),
            phone: None,
            address: None,
        },
        user,
    )
    .unwrap()
    .id;
    providers::create(
        replica,
        &inventory,
        &ProviderInput {
            name: "second".to_owned(),
            phone: None,
            address: None,
        },
        user,
    )
    .unwrap();
    let batch = products::create(
        replica,
        &inventory,
        &ProductBatchInput {
            id: None,
            product_id: None,
            name: Some("second-rice".to_owned()),
            description: None,
            unit_price: Some(2.0),
            is_expirable: Some(false),
            quantity: STOCK,
            production_date: None,
            expiration_date: None,
            user_id: user.to_owned(),
            note: None,
        },
    )
    .unwrap();
    (inventory, customer, batch.product_id)
}

fn insert_batch(
    transaction: &inventory_management::sync::transaction::LoggedTransaction<'_>,
    actor: &inventory_management::sync::actor::Actor,
    batch: &str,
    product: &str,
    now: &str,
) {
    transaction
        .execute(
            "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt)
             VALUES (?1, ?2, NULL, NULL, 0, ?3)",
            params![batch, product, now],
        )
        .unwrap();
    record_movement(
        transaction,
        actor,
        batch,
        i64::from(STOCK),
        MovementType::StartingQuantity,
        None,
        MovementLink::None,
    )
    .unwrap();
}

/// Databases that share a shop, each with one change of its own.
fn open<'a>(clocks: &'a [i64], reached: &'a Reached) -> Run<'a> {
    let replicas: Vec<Replica> = clocks.iter().map(|_| Replica::new_install()).collect();
    for replica in &replicas {
        // An interruption here is a failed statement, never a lost process.
        replica.pragma_update(None, "synchronous", "OFF").unwrap();
    }
    let shop = Shop::open(&replicas[0], "owner");
    second_inventory(&replicas[0], &shop.user);
    let mut made = Made::default();
    made.changes.extend(replicas[0].lines());
    made.created("Customer", &shop.customer);
    made.created("Product", &shop.product);
    made.created("ProductBatch", &shop.batch);
    made.quantities.insert(shop.batch.clone(), i64::from(STOCK));
    for other in &replicas[1..] {
        other.pull(&replicas[0]);
    }
    let mut run = Run {
        replicas,
        shop,
        made,
        clocks,
        reached,
        start_ms: now_ms(),
    };
    // Gives every database its device ID.
    for device in 0..run.replicas.len() {
        run.save(0, device, &Save::AddCustomer);
    }
    // Device IDs are random and break clock ties, so number the databases by them: a history then
    // runs the same way again.
    let mut order: Vec<usize> = (0..run.replicas.len()).collect();
    order.sort_by_key(|&index| run.replicas[index].device_id());
    let mut replicas: Vec<Option<Replica>> = run.replicas.drain(..).map(Some).collect();
    run.replicas = order
        .iter()
        .map(|&index| replicas[index].take().unwrap())
        .collect();
    for writes in run.made.fields.values_mut() {
        writes.writers = writes
            .writers
            .iter()
            .map(|(&writer, &seq)| {
                let now = order.iter().position(|&index| index == writer).unwrap();
                (now, seq)
            })
            .collect();
    }
    run
}

#[test]
fn random_histories_converge_without_losing_a_change() {
    let reached = Reached::default();
    let cases = run_histories(any_save, false, true, &reached);
    if cases < DEFAULT_CASES {
        return;
    }
    // The last five come up only a few times in a default run, so requiring them there would fail now
    // and then for nothing.
    let often = [
        ("a change waiting", &reached.waiting),
        ("a repeated set", &reached.repeated),
        ("a cut set", &reached.cut),
    ];
    let seldom = [
        ("a failure while storing", &reached.failed_storing),
        ("a failure while applying", &reached.failed_applying),
        ("concurrent edits of one field", &reached.concurrent_edits),
        (
            "a delete beside an unseen write",
            &reached.concurrent_deletes,
        ),
        (
            "concurrent corrections of one batch",
            &reached.concurrent_corrections,
        ),
        ("a sale", &reached.sales),
        ("a sale edited", &reached.sale_edits),
        ("a purchase edited", &reached.purchase_edits),
        ("a payment", &reached.payments),
        ("a sale or purchase deleted", &reached.trade_deletes),
        ("a resolution", &reached.resolved),
        ("a save beside a conflict", &reached.saves_beside_conflicts),
    ];
    let long = if cases >= LONG_RUN_CASES {
        seldom.len()
    } else {
        0
    };
    for (what, count) in often.into_iter().chain(seldom.into_iter().take(long)) {
        assert!(count.get() > 0, "no run had {what}");
    }
}

/// Trading only, so that most replays read part of the log (T041).
#[test]
fn trading_histories_converge_without_losing_a_change() {
    let reached = Reached::default();
    if run_histories(trading_save, true, false, &reached) >= LONG_RUN_CASES {
        assert!(reached.saves_beside_conflicts.get() > 0, "no save replayed");
    }
}

/// Runs `PROPTEST_CASES` histories made of `save`, and returns how many. With `shared`, the databases
/// first exchange what they were set up with, so no customer or user arrives during a history. With
/// `disputes`, the histories have `dispute` blocks.
fn run_histories<S: Strategy<Value = Save> + 'static>(
    save: fn() -> S,
    shared: bool,
    disputes: bool,
    reached: &Reached,
) -> u32 {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|cases| cases.parse().ok())
        .unwrap_or(DEFAULT_CASES);
    let mut runner = TestRunner::new(Config {
        cases,
        max_shrink_iters: 300,
        // No regression files in the repository.
        failure_persistence: None,
        ..Config::default()
    });
    let result = runner.run(&history(save, disputes), |history| {
        let mut run = open(&history.clocks, reached);
        let databases = run.replicas.len();
        if shared {
            converge(&run.replicas.iter().collect::<Vec<_>>());
        }
        for (index, step) in history.steps.iter().enumerate() {
            match step {
                Step::Save { device, save } => {
                    run.save(index + 1, usize::from(*device) % databases, save);
                }
                &Step::Deliver {
                    from,
                    to,
                    seed,
                    share,
                    set_size,
                    repeat,
                    fault,
                } => run.deliver(
                    usize::from(from) % databases,
                    usize::from(to) % databases,
                    seed,
                    share,
                    set_size,
                    repeat,
                    fault,
                ),
            }
        }
        run.finish(history.newcomer_seed);
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }
    cases
}

/// The inventory's delete is held by the first sale that did not see it. A later one is part of that
/// conflict too, which a replay of only the sale and its batch would miss.
#[test]
fn a_later_sale_joins_the_conflict_of_a_held_inventory_delete() {
    let a = Replica::new_install();
    let shop = Shop::open(&a, "owner");
    let (inventory, customer, product) = second_inventory(&a, &shop.user);
    let [b, c] = [Replica::new_install(), Replica::new_install()];
    b.pull(&a);
    c.pull(&a);
    inventories::delete(&a, &inventory, &shop.user).unwrap();
    for replica in [&b, &c] {
        let input = SaleInput {
            user_id: shop.user.clone(),
            paid_amount: 0.0,
            discount: None,
            date: DATE.to_owned(),
            pay_due_date: DUE_DATE.to_owned(),
            customer_id: Some(customer.clone()),
            customer_firstname: None,
            customer_lastname: None,
            customer_phone: None,
            customer_address: None,
            products: vec![SaleLineInput {
                id: product.clone(),
                quantity: 1,
                unit_price: 2.0,
            }],
        };
        sale_write::create(replica, &inventory, &input).unwrap();
    }

    a.pull(&b);
    assert_invariants(&a);
    a.pull(&c);
    assert_invariants(&a);
}

/// A phone moves from one customer to another, and both edits arrive together. Rows are updated in the
/// order the records were created, so the earlier one may take the phone before the later one gave it up.
#[test]
fn a_phone_handed_to_an_earlier_customer_arrives() {
    let [a, b] = [Replica::new_install(), Replica::new_install()];
    let shop = Shop::open(&a, "owner");
    let earlier = a.add_customer(&shop, "Earlier", Some("0201"));
    let later = a.add_customer(&shop, "Later", Some("0202"));
    b.pull(&a);
    let at = now_ms();
    a.edit_at(at, &shop.user, "Customer", &later, "phone", "0203");
    a.edit_at(
        at + 1_000,
        &shop.user,
        "Customer",
        &earlier,
        "phone",
        "0202",
    );

    converge(&[&a, &b]);

    assert_converged(&[&a, &b]);
}

// ---- unique values (T052, research R8) ----------------------------------------------------------

/// Two installs of one shop, and a time after everything in it.
fn pair() -> (Replica, Replica, Shop, i64) {
    let [a, b] = [Replica::new_install(), Replica::new_install()];
    let shop = Shop::open(&a, "owner");
    b.pull(&a);
    (a, b, shop, now_ms() + 1_000)
}

fn phone(replica: &Replica, table: &str, id: &str) -> Option<String> {
    replica.value(table, id, "phone")
}

fn username(replica: &Replica, id: &str) -> String {
    replica.value("User", id, "username")
}

fn placeholder(name: &str, id: &str) -> String {
    format!("{name}#{}", &id[..8])
}

/// Every database holds `value` for this column after they exchanged everything.
fn everywhere(replicas: &[&Replica], table: &str, id: &str, column: &str, value: Option<&str>) {
    for replica in replicas {
        let held: Option<String> = replica.value(table, id, column);
        assert_eq!(held.as_deref(), value, "{table}.{column}");
    }
}

#[test]
fn a_provider_phone_handed_to_an_earlier_provider_arrives() {
    let (a, b, shop, at) = pair();
    let earlier = a.provider_at(at, &shop.user, "0201");
    let later = a.provider_at(at + 1, &shop.user, "0202");
    b.pull(&a);
    a.edit_at(at + 2, &shop.user, "Provider", &later, "phone", "0203");
    a.edit_at(at + 3, &shop.user, "Provider", &earlier, "phone", "0202");

    converge(&[&a, &b]);

    assert_converged(&[&a, &b]);
    assert_eq!(phone(&b, "Provider", &earlier).as_deref(), Some("0202"));
    assert_eq!(phone(&b, "Provider", &later).as_deref(), Some("0203"));
}

#[test]
fn a_username_handed_to_an_earlier_user_arrives() {
    let (a, b, shop, at) = pair();
    let earlier = a.user_at(at, &shop.user, "mona", "assistant");
    let later = a.user_at(at + 1, &shop.user, "sara", "assistant");
    b.pull(&a);
    a.edit_at(at + 2, &shop.user, "User", &later, "username", "sara-2");
    a.edit_at(at + 3, &shop.user, "User", &earlier, "username", "sara");

    converge(&[&a, &b]);

    assert_converged(&[&a, &b]);
    assert_eq!(username(&b, &earlier), "sara");
    assert_eq!(username(&b, &later), "sara-2");
}

/// Both values are cleared before either is set, or the unique index refuses the first one.
#[test]
fn swapped_phones_and_usernames_arrive() {
    let (a, b, shop, at) = pair();
    let one = a.customer_at(at, &shop.user, "0201");
    let two = a.customer_at(at + 1, &shop.user, "0202");
    let mona = a.user_at(at + 2, &shop.user, "mona", "assistant");
    let sara = a.user_at(at + 3, &shop.user, "sara", "assistant");
    b.pull(&a);
    for (table, column, first, second, old, new) in [
        ("Customer", "phone", &one, &two, "0201", "0202"),
        ("User", "username", &mona, &sara, "mona", "sara"),
    ] {
        a.edit_at(at + 4, &shop.user, table, first, column, "in-between");
        a.edit_at(at + 5, &shop.user, table, second, column, old);
        a.edit_at(at + 6, &shop.user, table, first, column, new);
    }

    converge(&[&a, &b]);

    assert_converged(&[&a, &b]);
    assert_eq!(phone(&b, "Customer", &one).as_deref(), Some("0202"));
    assert_eq!(phone(&b, "Customer", &two).as_deref(), Some("0201"));
    assert_eq!(username(&b, &mona), "sara");
    assert_eq!(username(&b, &sara), "mona");
}

/// The later record in agreed order holds the value, whichever database made it.
#[test]
fn a_phone_two_devices_gave_out_stays_with_the_earlier_record() {
    for (first_ms, second_ms) in [(0, 1), (1, 0)] {
        let (a, b, shop, at) = pair();
        let on_a = a.customer_at(at + first_ms, &shop.user, "0300");
        let on_b = b.customer_at(at + second_ms, &shop.user, "0300");
        let mill_a = a.provider_at(at + 2 + first_ms, &shop.user, "0400");
        let mill_b = b.provider_at(at + 2 + second_ms, &shop.user, "0400");

        converge(&[&a, &b]);

        assert_converged(&[&a, &b]);
        for (table, value, first, second) in [
            ("Customer", "0300", &on_a, &on_b),
            ("Provider", "0400", &mill_a, &mill_b),
        ] {
            let (kept, held) = if first_ms < second_ms {
                (first, second)
            } else {
                (second, first)
            };
            everywhere(&[&a, &b], table, kept, "phone", Some(value));
            everywhere(&[&a, &b], table, held, "phone", None);
        }
    }
}

#[test]
fn an_edited_record_keeps_its_previous_phone_and_username() {
    let (a, b, shop, at) = pair();
    let customer = a.customer_at(at, &shop.user, "0201");
    let user = a.user_at(at + 1, &shop.user, "mona", "assistant");
    b.pull(&a);
    let taker = a.customer_at(at + 2, &shop.user, "0300");
    let admin = a.user_at(at + 3, &shop.user, "sara", "assistant");
    b.edit_at(at + 4, &shop.user, "Customer", &customer, "phone", "0300");
    b.edit_at(at + 5, &shop.user, "User", &user, "username", "sara");

    converge(&[&a, &b]);

    assert_converged(&[&a, &b]);
    everywhere(&[&a, &b], "Customer", &taker, "phone", Some("0300"));
    everywhere(&[&a, &b], "Customer", &customer, "phone", Some("0201"));
    everywhere(&[&a, &b], "User", &admin, "username", Some("sara"));
    everywhere(&[&a, &b], "User", &user, "username", Some("mona"));
}

#[test]
fn a_new_user_with_a_taken_username_gets_a_placeholder() {
    for somebody_has_it in [false, true] {
        let (a, b, shop, at) = pair();
        let first = a.user_at(at, &shop.user, "sara", "assistant");
        let second = b.user_at(at + 1, &shop.user, "sara", "assistant");
        // Somebody may really be called like the placeholder; then the whole id is used.
        let expected = if somebody_has_it {
            a.user_at(
                at + 2,
                &shop.user,
                &placeholder("sara", &second),
                "assistant",
            );
            format!("sara#{second}")
        } else {
            placeholder("sara", &second)
        };

        converge(&[&a, &b]);

        assert_converged(&[&a, &b]);
        everywhere(&[&a, &b], "User", &first, "username", Some("sara"));
        everywhere(&[&a, &b], "User", &second, "username", Some(&expected));
    }
}

/// The previous username went to somebody else in the meantime, even if they gave it up again.
#[test]
fn a_previous_username_that_was_taken_is_not_taken_back() {
    let (a, b, shop, at) = pair();
    let user = a.user_at(at, &shop.user, "mona", "assistant");
    b.pull(&a);
    a.user_at(at + 1, &shop.user, "sara", "assistant");
    b.edit_at(at + 2, &shop.user, "User", &user, "username", "sara");
    let next = b.user_at(at + 3, &shop.user, "mona", "assistant");

    converge(&[&a, &b]);
    assert_converged(&[&a, &b]);
    everywhere(&[&a, &b], "User", &next, "username", Some("mona"));
    everywhere(
        &[&a, &b],
        "User",
        &user,
        "username",
        Some(&placeholder("sara", &user)),
    );

    a.edit_at(at + 4, &shop.user, "User", &next, "username", "mona-2");
    assert_invariants(&a);
    converge(&[&a, &b]);
    assert_converged(&[&a, &b]);
    everywhere(
        &[&a, &b],
        "User",
        &user,
        "username",
        Some(&placeholder("sara", &user)),
    );
}

/// FR-044: the first owner gives the phone up, or is deleted, after seeing the duplicate.
#[test]
fn a_held_phone_stays_held_after_the_owner_saw_the_duplicate() {
    for delete in [false, true] {
        let (a, b, shop, at) = pair();
        let owner = a.customer_at(at, &shop.user, "0300");
        let held = b.customer_at(at + 1, &shop.user, "0300");
        converge(&[&a, &b]);

        if delete {
            a.write_at(at + 2, &shop.user, |transaction, _| {
                transaction
                    .execute("DELETE FROM Customer WHERE id = ?1", [&owner])
                    .unwrap();
            });
        } else {
            a.edit_at(at + 2, &shop.user, "Customer", &owner, "phone", "0301");
        }
        assert_invariants(&a);
        converge(&[&a, &b]);

        assert_converged(&[&a, &b]);
        everywhere(&[&a, &b], "Customer", &held, "phone", None);
        // The phone is free again for a save that sees all this.
        let third = b.customer_at(at + 3, &shop.user, "0300");
        converge(&[&a, &b]);
        assert_converged(&[&a, &b]);
        everywhere(&[&a, &b], "Customer", &third, "phone", Some("0300"));
    }
}

/// The owner had given the phone up before hearing of the other record: there never was a duplicate
/// left to settle, in whatever order the changes arrive.
#[test]
fn a_phone_given_up_without_seeing_the_duplicate_is_free() {
    for delete in [false, true] {
        let (a, b, shop, at) = pair();
        let owner = a.customer_at(at, &shop.user, "0300");
        let other = b.customer_at(at + 1, &shop.user, "0300");
        let late = Replica::new_install();
        late.pull(&b);
        if delete {
            a.write_at(at + 2, &shop.user, |transaction, _| {
                transaction
                    .execute("DELETE FROM Customer WHERE id = ?1", [&owner])
                    .unwrap();
            });
        } else {
            a.edit_at(at + 2, &shop.user, "Customer", &owner, "phone", "0301");
        }

        converge(&[&a, &b, &late]);

        assert_converged(&[&a, &b, &late]);
        everywhere(&[&a, &b, &late], "Customer", &other, "phone", Some("0300"));
    }
}

/// A held delete releases nothing: the phone its customer's record was reused on is a duplicate.
#[test]
fn a_held_delete_keeps_the_phone() {
    let (a, b, shop, at) = pair();
    let kept = a.customer_at(at, &shop.user, "0300");
    b.pull(&a);
    a.write_at(at + 1, &shop.user, |transaction, _| {
        transaction
            .execute("DELETE FROM Customer WHERE id = ?1", [&kept])
            .unwrap();
    });
    let reused = a.customer_at(at + 2, &shop.user, "0300");
    b.edit_at(at + 3, &shop.user, "Customer", &kept, "address", "Nile St");

    converge(&[&a, &b]);

    assert_converged(&[&a, &b]);
    everywhere(&[&a, &b], "Customer", &kept, "phone", Some("0300"));
    everywhere(&[&a, &b], "Customer", &reused, "phone", None);
}

#[test]
fn a_phone_is_unique_only_within_one_table_and_inventory() {
    let (a, b, shop, at) = pair();
    let customer = a.customer_at(at, &shop.user, "0300");
    let provider = b.provider_at(at + 1, &shop.user, "0300");

    converge(&[&a, &b]);

    assert_converged(&[&a, &b]);
    everywhere(&[&a, &b], "Customer", &customer, "phone", Some("0300"));
    everywhere(&[&a, &b], "Provider", &provider, "phone", Some("0300"));
}

/// Two devices give the phone up with the same first edit. One of them had not seen the duplicate, so
/// nothing is left to settle.
#[test]
fn the_same_first_edit_on_two_devices_counts_whoever_had_not_seen() {
    let (a, b, shop, at) = pair();
    let owner = a.customer_at(at, &shop.user, "0300");
    let c = Replica::new_install();
    c.pull(&a);
    let other = b.customer_at(at + 1, &shop.user, "0300");
    a.pull(&b);
    a.edit_at(at + 2, &shop.user, "Customer", &owner, "phone", "0301");
    c.edit_at(at + 3, &shop.user, "Customer", &owner, "phone", "0301");

    converge(&[&a, &b, &c]);

    assert_converged(&[&a, &b, &c]);
    everywhere(&[&a, &b, &c], "Customer", &other, "phone", Some("0300"));
}

// ---- version 2 resolutions (spec 012 T045) ------------------------------------------------------

#[derive(Clone, Debug)]
enum Decided {
    Sell {
        db: usize,
        batch: usize,
        quantity: i32,
    },
    Count {
        db: usize,
        batch: usize,
        quantity: i32,
    },
    DeleteSale {
        db: usize,
        pick: usize,
    },
    Address {
        db: usize,
        value: u8,
    },
    Exchange {
        from: usize,
        to: usize,
    },
    Resolve {
        db: usize,
        pick: usize,
        cancel: bool,
    },
}

fn decided() -> impl Strategy<Value = Decided> {
    let db = 0..3_usize;
    let batch = 0..2_usize;
    prop_oneof![
        5 => (db.clone(), batch.clone(), 1..=STOCK * 2 / 3)
            .prop_map(|(db, batch, quantity)| Decided::Sell { db, batch, quantity }),
        2 => (db.clone(), batch, 0..STOCK)
            .prop_map(|(db, batch, quantity)| Decided::Count { db, batch, quantity }),
        1 => (db.clone(), 0..8_usize).prop_map(|(db, pick)| Decided::DeleteSale { db, pick }),
        2 => (db.clone(), 0..3_u8).prop_map(|(db, value)| Decided::Address { db, value }),
        5 => (db.clone(), 1..3_usize)
            .prop_map(|(from, step)| Decided::Exchange { from, to: (from + step) % 3 }),
        4 => (db, 0..8_usize, any::<bool>())
            .prop_map(|(db, pick, cancel)| Decided::Resolve { db, pick, cancel }),
    ]
}

fn ids(replica: &Replica, sql: &str, of: &str) -> Vec<String> {
    replica
        .prepare(sql)
        .unwrap()
        .query_map([of], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// The decision about the open conflict, built from what `replica` holds. `None` for a type this
/// test doesn't decide, or one whose figures don't allow it.
fn decision(replica: &Replica, conflict: &str, cancel: bool) -> Option<(Resolving, String)> {
    let (kind, scope, units): (String, String, Option<i64>) = replica
        .query_row(
            "SELECT type, scopeId, units FROM Conflict WHERE id = ?1",
            [conflict],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let mut resolving = Resolving::of(replica, conflict, json!({"kind": "keep"}));
    resolving.round = replica
        .query_row(
            "SELECT COALESCE(MAX(round), 0) + 1 FROM Decision WHERE conflictId = ?1",
            [conflict],
            |row| row.get::<_, i64>(0),
        )
        .unwrap() as u64;
    let writes = resolving.side_writes(None);
    match kind.as_str() {
        "field" => {
            let column: String = replica
                .query_row(
                    "SELECT field FROM Conflict WHERE id = ?1",
                    [conflict],
                    |row| row.get(0),
                )
                .unwrap();
            if column != "address" {
                return None;
            }
            resolving.choice = json!({"kind": "value", "value": "Decided St"});
            resolving.ops = vec![json!({"op": "set", "type": "Customer", "id": scope,
                "fields": {"address": {"value": "Decided St", "replaces": writes}}})];
        }
        "count_correction" => {
            let side = writes.first()?.clone();
            resolving.choice = json!({"kind": "keep_side", "write": side});
            resolving.ops = vec![json!({"op": "pick", "type": "ProductBatch", "id": scope,
                "field": "count_correction", "write": side})];
        }
        "shortage" => {
            let units = units?;
            resolving.covers = json!({ scope.clone(): units });
            let short_sale = resolving.sides["parts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|part| part[3] == "Sale" && part[2] == "held")
                .and_then(|part| part[4].as_str())
                .map(str::to_owned);
            let lines: Vec<(String, i64)> = short_sale.as_ref().map_or_else(Vec::new, |sale| {
                replica
                    .prepare("SELECT batchId, quantity FROM SaleItem WHERE saleId = ?1")
                    .unwrap()
                    .query_map([sale], |row| Ok((row.get(0)?, row.get(1)?)))
                    .unwrap()
                    .collect::<rusqlite::Result<_>>()
                    .unwrap()
            });
            let returned: i64 = lines
                .iter()
                .filter(|line| line.0 == scope)
                .map(|line| line.1)
                .sum();
            // Another batch of the product with the stock, when the short sale has the units here.
            let other: Option<String> = replica
                .query_row(
                    "SELECT b.id FROM ProductBatch b JOIN ProductBatch s ON s.productId = b.productId
                     WHERE s.id = ?1 AND b.id <> s.id AND b.quantity >= ?2 ORDER BY b.id LIMIT 1",
                    params![scope, units],
                    |row| row.get(0),
                )
                .optional()
                .unwrap();
            match short_sale {
                Some(sale) if !cancel && returned >= units && other.is_some() => {
                    let other = other?;
                    let (product, price): (String, f64) = replica
                        .query_row(
                            "SELECT productId, unitPrice FROM SaleItem WHERE saleId = ?1 LIMIT 1",
                            [&sale],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .unwrap();
                    let mut moved: BTreeMap<String, i64> = BTreeMap::new();
                    for (batch, quantity) in &lines {
                        *moved.entry(batch.clone()).or_default() += quantity;
                    }
                    *moved.entry(scope.clone()).or_default() -= units;
                    *moved.entry(other.clone()).or_default() += units;
                    let new_lines: Vec<_> = moved
                        .iter()
                        .filter(|(_, &quantity)| quantity > 0)
                        .map(|(batch, quantity)| {
                            json!({"id": "", "productId": product, "batchId": batch,
                                "quantity": quantity, "unitPrice": price})
                        })
                        .collect();
                    let movements: Vec<_> = [(&scope, units), (&other, -units)]
                        .iter()
                        .map(|(batch, change)| {
                            json!({"id": "", "batchId": batch, "change": change,
                                "kind": "sale_edited", "saleId": sale,
                                "createdAt": DATE, "beforeUpgrade": false})
                        })
                        .collect();
                    let creation = replica
                        .lines()
                        .iter()
                        .map(|line| envelope(line))
                        .find(|change| {
                            change["body"]["ops"].as_array().is_some_and(|ops| {
                                ops.iter()
                                    .any(|op| op["op"] == "create" && op["id"] == sale.as_str())
                            })
                        })
                        .map(|change| json!([change["device"], change["seq"]]))?;
                    resolving.choice = json!({"kind": "cover", "parts": [{"how": "other_batch",
                        "batchId": scope, "otherBatchId": other, "units": units}]});
                    resolving.ops = vec![json!({"op": "items", "type": "Sale", "id": sale,
                        "lines": new_lines, "movements": movements, "replaces": [creation]})];
                    return Some((resolving, "other_batch".to_owned()));
                }
                Some(sale) if cancel && returned >= units => {
                    let movements: Vec<_> = lines
                        .iter()
                        .map(|(batch, quantity)| {
                            json!({"id": "", "batchId": batch, "change": quantity,
                                "kind": "sale_deleted", "saleId": sale,
                                "createdAt": DATE, "beforeUpgrade": false})
                        })
                        .collect();
                    resolving.choice =
                        json!({"kind": "cover", "parts": [{"how": "cancel", "saleId": sale}]});
                    resolving.ops = vec![json!({"op": "delete", "type": "Sale", "id": sale,
                        "movements": movements})];
                }
                _ => {
                    resolving.choice = json!({"kind": "cover", "parts": [
                        {"how": "handed_over", "batchId": scope, "units": units}]});
                    resolving.ops = vec![json!({"op": "movement", "id": "", "batchId": scope,
                        "change": units, "kind": "stock_correction", "purpose": "handed_over",
                        "createdAt": DATE, "beforeUpgrade": false})];
                }
            }
        }
        // The held decision or the applied one, taken as it is.
        "resolution" => {
            let role = if cancel { "held" } else { "applied" };
            let write = resolving.sides["parts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|part| part[2] == role)
                .map(|part| json!([part[0], part[1]]))?;
            resolving.choice = json!({"kind": "adopt", "write": write});
            resolving.ops = vec![json!({"op": "adopt", "write": write})];
            return Some((resolving, "adopt".to_owned()));
        }
        _ => return None,
    }
    Some((resolving, kind))
}

/// Decisions made one after another, among sales, counts and exchanges: replaying part of the log
/// gives what replaying all of it does, and no batch goes below 0 (SC-004).
#[test]
fn version_2_decisions_replay_the_same_in_part_and_in_full() {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|cases| cases.parse().ok())
        .unwrap_or(DEFAULT_CASES);
    let mut runner = TestRunner::new(Config {
        cases,
        max_shrink_iters: 300,
        failure_persistence: None,
        ..Config::default()
    });
    let made: std::cell::RefCell<BTreeMap<String, usize>> = Default::default();
    let result = runner.run(&vec(decided(), 10..40), |steps| {
        let world = World::new(3);
        let shop = world.product(0);
        let second = products::create(
            &world.dbs[0],
            &world.inventories[0],
            &ProductBatchInput {
                id: None,
                product_id: Some(shop.product.clone()),
                name: None,
                description: None,
                unit_price: Some(PRICE),
                is_expirable: Some(false),
                quantity: STOCK,
                production_date: None,
                expiration_date: None,
                user_id: world.admins[0].clone(),
                note: None,
            },
        )
        .unwrap()
        .id;
        world.merge();
        let batches = [shop.batch.clone(), second];
        let shop_of = |db: usize, batch: usize| Shop {
            batch: batches[batch].clone(),
            ..shop.as_user(&world.admins[db])
        };
        let quantity = |db: usize, batch: usize| -> i64 {
            world.dbs[db].value("ProductBatch", &batches[batch], "quantity")
        };
        // The helper needs a change of its own on the database that decides.
        world.dbs[2].edit_at(
            now_ms(),
            &world.admins[2],
            "Customer",
            &shop.customer,
            "address",
            "First St",
        );
        // Every case starts from a shortage, so that there is something to decide.
        for db in [0, 1] {
            world.dbs[db].sell_in(
                &world.inventories[0],
                &shop_of(db, 0),
                &shop.customer,
                STOCK,
            );
            tick();
        }
        world.merge();

        for step in &steps {
            #[cfg(debug_assertions)]
            replays::take();
            let changed = match *step {
                Decided::Sell {
                    db,
                    batch,
                    quantity: wanted,
                } => {
                    if quantity(db, batch) >= i64::from(wanted) {
                        let shop = shop_of(db, batch);
                        world.dbs[db].sell_in(&world.inventories[0], &shop, &shop.customer, wanted);
                    }
                    db
                }
                Decided::Count {
                    db,
                    batch,
                    quantity: counted,
                } => {
                    let shop = shop_of(db, batch);
                    let input = ProductBatchInput {
                        id: Some(shop.batch.clone()),
                        product_id: Some(shop.product.clone()),
                        name: None,
                        description: None,
                        unit_price: Some(PRICE),
                        is_expirable: Some(false),
                        quantity: counted,
                        production_date: None,
                        expiration_date: None,
                        user_id: shop.user.clone(),
                        note: None,
                    };
                    products::update(&world.dbs[db], &shop.batch, &input).unwrap();
                    db
                }
                Decided::DeleteSale { db, pick } => {
                    let sales = ids(
                        &world.dbs[db],
                        "SELECT id FROM Sale WHERE inventoryId = ?1 ORDER BY id",
                        &world.inventories[0],
                    );
                    if let Some(sale) = sales.get(pick % sales.len().max(1)) {
                        world.dbs[db].delete_sale(&shop_of(db, 0), sale);
                    }
                    db
                }
                Decided::Address { db, value } => {
                    world.dbs[db].edit_at(
                        now_ms(),
                        &world.admins[db],
                        "Customer",
                        &shop.customer,
                        "address",
                        format!("Street {value}"),
                    );
                    db
                }
                Decided::Exchange { from, to } => {
                    world.dbs[to].pull(&world.dbs[from]);
                    to
                }
                Decided::Resolve { db, pick, cancel } => {
                    let replica = &world.dbs[db];
                    let open = ids(
                        replica,
                        "SELECT id FROM Conflict WHERE state = 'open' AND ?1 = '' ORDER BY id",
                        "",
                    );
                    if let Some(conflict) = open.get(pick % open.len().max(1)) {
                        if let Some((resolving, kind)) = decision(replica, conflict, cancel) {
                            let admin = &world.admins[db];
                            if resolving.check(replica, admin).is_ok() {
                                resolving.store(replica, admin);
                                *made.borrow_mut().entry(kind).or_default() += 1;
                            }
                        }
                    }
                    db
                }
            };
            // Without this, the comparison below could be of full replays only.
            #[cfg(debug_assertions)]
            if replays::take() == (0, 1) && made.borrow().contains_key("shortage") {
                *made.borrow_mut().entry("partial".to_owned()).or_default() += 1;
            }
            tick();
            // A full rebuild changes nothing.
            assert_invariants(&world.dbs[changed]);
            let below: i64 = world.dbs[changed]
                .query_row(
                    "SELECT COUNT(*) FROM ProductBatch WHERE quantity < 0",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            prop_assert_eq!(below, 0);
        }
        let all: Vec<&Replica> = world.dbs.iter().collect();
        converge(&all);
        assert_converged(&all);
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }
    let made = made.into_inner();
    println!("{made:?}");
    #[cfg(debug_assertions)]
    assert!(
        cases < DEFAULT_CASES || made.contains_key("partial"),
        "no partial replay after a decision: {made:?}"
    );
    // Every case starts with a shortage. The others come up only a few times in a default run, so
    // requiring them there would fail now and then for nothing.
    let required = [
        ("shortage", DEFAULT_CASES),
        ("field", LONG_RUN_CASES),
        ("count_correction", LONG_RUN_CASES),
        ("other_batch", LONG_RUN_CASES),
        ("adopt", LONG_RUN_CASES),
    ];
    for (kind, from) in required {
        assert!(
            cases < from || made.contains_key(kind),
            "no {kind} decision in {made:?}"
        );
    }
}

// ---- who may decide (spec 012 T067) -------------------------------------------------------------

#[derive(Clone, Debug)]
enum Judged {
    Address {
        db: usize,
        value: u8,
    },
    Price {
        db: usize,
        value: u8,
    },
    Role {
        db: usize,
        user: usize,
        admin: bool,
    },
    Exchange {
        from: usize,
        to: usize,
    },
    Decide {
        db: usize,
        pick: usize,
        assistant: bool,
        side: bool,
    },
}

fn judged() -> impl Strategy<Value = Judged> {
    let db = 0..3_usize;
    prop_oneof![
        2 => (db.clone(), 0..3_u8).prop_map(|(db, value)| Judged::Address { db, value }),
        2 => (db.clone(), 1..4_u8).prop_map(|(db, value)| Judged::Price { db, value }),
        2 => (db.clone(), 0..6_usize, any::<bool>())
            .prop_map(|(db, user, admin)| Judged::Role { db, user, admin }),
        5 => (db.clone(), 1..3_usize)
            .prop_map(|(from, step)| Judged::Exchange { from, to: (from + step) % 3 }),
        4 => (db, 0..8_usize, any::<bool>(), any::<bool>()).prop_map(
            |(db, pick, assistant, side)| Judged::Decide { db, pick, assistant, side }
        ),
    ]
}

/// Previews and saves the choice of one side of `conflict`, as the dialog would. `false` when the
/// device refuses it.
fn decide_by_command(replica: &Replica, user: &str, conflict: &str, side: bool) -> bool {
    let Ok(actor) = acting_user(replica, user) else {
        return false;
    };
    let Ok(shown) = details(replica, &actor, conflict) else {
        return false;
    };
    let kind: String = replica.value("Conflict", conflict, "type");
    let sides = ids(
        replica,
        "SELECT d.deviceId || ':' || p.seq FROM ConflictPart p
         JOIN Device d ON d.localId = p.device
         WHERE p.conflictId = ?1 AND p.role <> 'involved' ORDER BY 1",
        conflict,
    );
    let Some(chosen) = sides.get(usize::from(side) % sides.len().max(1)).cloned() else {
        return false;
    };
    let choice = match kind.as_str() {
        "field" => Choice::Value {
            value: None,
            side: Some(chosen),
            password: None,
        },
        "resolution" => Choice::Adopt {
            side: chosen,
            also: None,
        },
        _ => return false,
    };
    let Ok(seen) = preview(replica, &actor, conflict, &shown.token, &choice) else {
        return false;
    };
    save_choice(replica, &actor, conflict, &seen.token, &choice).is_ok()
}

/// Admins and assistants decide while roles change on other devices: what a device saves, every
/// device accepts (FR-033).
#[test]
fn a_decision_accepted_here_is_accepted_everywhere() {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|cases| cases.parse().ok())
        .unwrap_or(DEFAULT_CASES);
    let mut runner = TestRunner::new(Config {
        cases,
        max_shrink_iters: 300,
        failure_persistence: None,
        ..Config::default()
    });
    let reached: std::cell::RefCell<BTreeMap<&str, usize>> = Default::default();
    let result = runner.run(&vec(judged(), 10..40), |steps| {
        let world = World::new(3);
        let shop = world.product(0);
        let users: Vec<&String> = world.admins.iter().chain(&world.assistants).collect();
        for step in &steps {
            let changed = match *step {
                Judged::Address { db, value } => {
                    world.dbs[db].edit_at(
                        now_ms(),
                        &world.admins[db],
                        "Customer",
                        &shop.customer,
                        "address",
                        format!("Street {value}"),
                    );
                    db
                }
                Judged::Price { db, value } => {
                    world.dbs[db].edit_at(
                        now_ms(),
                        &world.admins[db],
                        "Product",
                        &shop.product,
                        "unitPrice",
                        f64::from(value),
                    );
                    db
                }
                Judged::Role { db, user, admin } => {
                    let role = if admin { "admin" } else { "assistant" };
                    world.dbs[db].edit_at(
                        now_ms(),
                        &world.admins[db],
                        "User",
                        users[user % users.len()],
                        "role",
                        role,
                    );
                    db
                }
                Judged::Exchange { from, to } => {
                    world.dbs[to].pull(&world.dbs[from]);
                    to
                }
                Judged::Decide {
                    db,
                    pick,
                    assistant,
                    side,
                } => {
                    let replica = &world.dbs[db];
                    let open = ids(
                        replica,
                        "SELECT id FROM Conflict WHERE state = 'open' AND ?1 = '' ORDER BY id",
                        "",
                    );
                    if let Some(conflict) = open.get(pick % open.len().max(1)) {
                        let user = if assistant {
                            &world.assistants[db]
                        } else {
                            &world.admins[db]
                        };
                        let saved = decide_by_command(replica, user, conflict, side);
                        let outcome = if saved { "saved" } else { "refused" };
                        *reached.borrow_mut().entry(outcome).or_default() += 1;
                    }
                    db
                }
            };
            tick();
            assert_invariants(&world.dbs[changed]);
        }
        let all: Vec<&Replica> = world.dbs.iter().collect();
        converge(&all);
        assert_converged(&all);
        for replica in &all {
            let refused: i64 = replica
                .query_row(
                    "SELECT COUNT(*) FROM Decision WHERE state = 'not_allowed'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            prop_assert_eq!(refused, 0);
        }
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }
    let reached = reached.into_inner();
    println!("{reached:?}");
    assert!(reached.contains_key("saved"), "{reached:?}");
}

// ---- every kind of choice, through the commands (spec 012 T055) ---------------------------------

/// The conflicts a case can start from. Those about users and inventories change what the other
/// builders rely on, so at most one of them comes, and last.
#[derive(Clone, Copy, Debug)]
enum Seed {
    Field,
    Price,
    EditDelete,
    Items,
    Count,
    Paid,
    PaymentRange,
    CombinedRule,
    Shortage,
    AddDelete,
    DuplicatePhone,
    /// A shortage settled before the purchase that explains it arrived, so it is checked again.
    Reviewed,
}

#[derive(Clone, Copy, Debug)]
enum Global {
    DuplicateUsername,
    LastAdmin,
    LastInventory,
}

#[derive(Clone, Copy, Debug)]
struct Pick {
    conflict: usize,
    kind: usize,
    value: u64,
}

#[derive(Clone, Debug)]
enum Turn {
    Decide { db: usize, pick: Pick },
    Exchange { from: usize, to: usize },
}

fn seed() -> impl Strategy<Value = Seed> {
    prop_oneof![
        1 => Just(Seed::Field),
        1 => Just(Seed::Price),
        1 => Just(Seed::EditDelete),
        1 => Just(Seed::Items),
        1 => Just(Seed::Count),
        1 => Just(Seed::Paid),
        1 => Just(Seed::PaymentRange),
        1 => Just(Seed::CombinedRule),
        3 => Just(Seed::Shortage),
        1 => Just(Seed::AddDelete),
        1 => Just(Seed::DuplicatePhone),
        1 => Just(Seed::Reviewed),
    ]
}

fn global() -> impl Strategy<Value = Option<Global>> {
    prop_oneof![
        3 => Just(None),
        1 => Just(Some(Global::DuplicateUsername)),
        1 => Just(Some(Global::LastAdmin)),
        1 => Just(Some(Global::LastInventory)),
    ]
}

fn pick() -> impl Strategy<Value = Pick> {
    (0..8_usize, 0..8_usize, any::<u64>()).prop_map(|(conflict, kind, value)| Pick {
        conflict,
        kind,
        value,
    })
}

fn turn() -> impl Strategy<Value = Turn> {
    prop_oneof![
        5 => (0..3_usize, pick()).prop_map(|(db, pick)| Turn::Decide { db, pick }),
        2 => (0..3_usize, 1..3_usize)
            .prop_map(|(from, step)| Turn::Exchange { from, to: (from + step) % 3 }),
    ]
}

/// The newest open conflict about `scope`.
fn open_about(replica: &Replica, kind: &str, scope: &str) -> String {
    replica
        .query_row(
            "SELECT id FROM Conflict WHERE type = ?1 AND scopeId = ?2 AND state = 'open'",
            [kind, scope],
            |row| row.get(0),
        )
        .unwrap()
}

/// Makes the conflict of `seed` on databases that agree again afterwards.
fn make(world: &World, seed: Seed) {
    match seed {
        Seed::Field => drop(world.field(0)),
        Seed::Price => {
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
        }
        Seed::EditDelete => drop(world.edit_delete(0)),
        Seed::Items => drop(world.items(0)),
        Seed::Count => drop(world.count_correction(0)),
        Seed::Paid => drop(world.paid_correction(0)),
        Seed::PaymentRange => drop(world.payment_range(0)),
        Seed::CombinedRule => drop(world.combined_rule(0)),
        Seed::Shortage => drop(world.shortage(0)),
        Seed::AddDelete => drop(world.add_delete(0)),
        Seed::DuplicatePhone => drop(world.duplicate_phone(0)),
        Seed::Reviewed => {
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
            let conflict = open_about(&world.dbs[0], "shortage", &shop.batch);
            let part = CoverInput::HandedOver {
                batch_id: shop.batch.clone(),
                units: 20,
            };
            let choice = Choice::Cover {
                parts: vec![part],
                also: None,
            };
            let replica = &world.dbs[0];
            let actor = acting_user(replica, &world.admins[0]).unwrap();
            let token = details(replica, &actor, &conflict).unwrap().token;
            let shown = preview(replica, &actor, &conflict, &token, &choice).unwrap();
            save_choice(replica, &actor, &conflict, &shown.token, &choice).unwrap();
            world.merge();
        }
    }
}

fn make_global(world: &World, global: Global) {
    match global {
        Global::DuplicateUsername => drop(world.duplicate_username()),
        Global::LastAdmin => drop(world.last_admin()),
        Global::LastInventory => drop(world.last_inventory()),
    }
}

/// The lines of a sale or purchase as the edit form sends them, with another quantity.
fn edited(replica: &Replica, table: &str, id: &str, value: u64) -> Option<Choice> {
    let column = table.to_ascii_lowercase();
    let lines: Vec<LineInput> = replica
        .prepare(&format!(
            "SELECT productId, MAX(unitPrice) FROM \"{table}Item\" WHERE \"{column}Id\" = ?1
             GROUP BY productId ORDER BY productId"
        ))
        .ok()?
        .query_map([id], |row| {
            Ok(LineInput {
                product_id: row.get(0)?,
                name: None,
                quantity: 1 + (value % 4) as i32,
                unit_price: row.get(1)?,
                is_expirable: None,
                production_date: None,
                expiration_date: None,
            })
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    (!lines.is_empty()).then_some(Choice::Edit {
        lines,
        discount: 0.0,
        also: None,
    })
}

/// One of the choices the dialog offers for `conflict`, filled in from `value`.
fn offered_choice(
    replica: &Replica,
    actor: &Actor,
    conflict: &str,
    kind: usize,
    value: u64,
) -> Option<(String, Choice)> {
    let found = details(replica, actor, conflict).ok()?;
    let offered: Vec<&ChoiceOption> = found.choices.iter().filter(|one| one.available).collect();
    let option = offered.get(kind % offered.len().max(1))?;
    let targets = &option.options;
    let target = |at: u64| -> Option<&ChoiceTarget> {
        targets.get(usize::try_from(at).ok()? % targets.len().max(1))
    };
    let of = |record_type: &str| -> Vec<&ChoiceTarget> {
        targets
            .iter()
            .filter(|one| one.record_type == record_type)
            .collect()
    };
    let (scope, record_type): (String, String) = replica
        .query_row(
            "SELECT scopeId, recordType FROM Conflict WHERE id = ?1",
            [conflict],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let choice = match option.kind.as_str() {
        "keep" => Choice::Keep {},
        "delete" => Choice::Delete {},
        "returned" => Choice::Returned {},
        "keep_side" => Choice::KeepSide {
            side: target(value)?.id.clone(),
            also: None,
        },
        "adopt" => Choice::Adopt {
            side: target(value)?.id.clone(),
            also: None,
        },
        "count" => Choice::Count {
            count: (value % 120) as i32,
        },
        "amount" => Choice::Amount {
            amount: (value % 7) as f64,
        },
        "edit" => edited(replica, &record_type, &scope, value)?,
        "value" => {
            // For a dispute, the field is that of what was disputed.
            let field: Option<String> = replica
                .query_row(
                    "WITH RECURSIVE chain(field, originalId, depth) AS (
                         SELECT field, originalId, 1 FROM Conflict WHERE id = ?1
                         UNION ALL
                         SELECT o.field, o.originalId, chain.depth + 1
                         FROM chain JOIN Conflict o ON o.id = chain.originalId
                         WHERE chain.depth < 9
                     )
                     SELECT field FROM chain ORDER BY depth DESC LIMIT 1",
                    [conflict],
                    |row| row.get(0),
                )
                .unwrap();
            let field = field?;
            let (side, new, password) = match (field.as_str(), value % 3) {
                ("password", _) => (None, None, Some(format!("secret {value}"))),
                (_, 0) => (Some(target(value / 3)?.id.clone()), None, None),
                ("unitPrice", _) => (None, Some(FieldValue::Number((value % 9) as f64)), None),
                ("isExpirable", _) => (None, Some(FieldValue::Flag(value.is_multiple_of(2))), None),
                ("role", _) => (None, Some(FieldValue::Text("assistant".to_owned())), None),
                _ => (
                    None,
                    Some(FieldValue::Text(format!("v{}", value % 1000))),
                    None,
                ),
            };
            Choice::Value {
                value: new,
                side,
                password,
            }
        }
        "assign" => {
            let keeper = target(value)?.id.clone();
            let phone = record_type != "User";
            let others = targets
                .iter()
                .filter(|one| one.id != keeper)
                .enumerate()
                .map(|(at, one)| {
                    let new = if phone {
                        value
                            .is_multiple_of(2)
                            .then(|| format!("0{}{at}", value % 100_000))
                    } else {
                        Some(format!("user{}-{at}", value % 100_000))
                    };
                    (one.id.clone(), new)
                })
                .collect();
            Choice::Assign { keeper, others }
        }
        "promote" => {
            let (candidates, held) = (of("User"), of("HeldUser"));
            Choice::Promote {
                admin: candidates
                    .get(value as usize % candidates.len().max(1))?
                    .id
                    .clone(),
                user: held.first()?.id.clone(),
            }
        }
        "swap" => Choice::Swap {
            inventory: target(value)?.id.clone(),
        },
        "move" => Choice::Move {
            to: target(value)?.id.clone(),
        },
        "remove" => Choice::Remove {
            payments: vec![target(value)?.id.clone()],
        },
        "cover" => {
            let nothing = Choice::Cover {
                parts: Vec::new(),
                also: None,
            };
            let missing = uncovered_units(replica, actor, conflict, &nothing).ok()?;
            let handed_over = CoverInput::HandedOver {
                batch_id: scope.clone(),
                units: missing,
            };
            let sales = of("Sale");
            let other = of("ProductBatch")
                .into_iter()
                .find(|one| one.id != scope && one.amount.unwrap_or(0.0) >= f64::from(missing));
            let sale = sales.get((value / 4) as usize % sales.len().max(1));
            let part = match (value % 4, sale, other) {
                (1, Some(sale), _) => CoverInput::Cancel {
                    sale_id: sale.id.clone(),
                },
                (2, Some(sale), _) => CoverInput::Reduce {
                    sale_id: sale.id.clone(),
                    batch_id: scope.clone(),
                    units: missing.min(sale.amount.unwrap_or(0.0) as i32),
                },
                (3, _, Some(other)) => CoverInput::OtherBatch {
                    batch_id: scope.clone(),
                    other_batch_id: other.id.clone(),
                    units: missing,
                },
                _ => handed_over,
            };
            Choice::Cover {
                parts: vec![part],
                also: None,
            }
        }
        "confirm" => Choice::Confirm {
            counts: of("ProductBatch")
                .into_iter()
                .map(|batch| (batch.id.clone(), (value % 90) as i32))
                .collect(),
        },
        other => panic!("a kind this test doesn't know: {other}"),
    };
    Some((option.kind.clone(), choice))
}

/// An admin that the database still has.
fn an_admin(replica: &Replica) -> Actor {
    let id: String = replica
        .query_row(
            "SELECT id FROM User WHERE role = 'admin' ORDER BY id LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    acting_user(replica, &id).unwrap()
}

/// The conflicts a user could decide.
fn undecided(replica: &Replica) -> Vec<String> {
    ids(
        replica,
        "SELECT id FROM Conflict WHERE state IN ('open', 'needs_review') AND ?1 = '' ORDER BY id",
        "",
    )
}

fn sorted_changes(changes: &[FigureChange]) -> Vec<String> {
    let mut found: Vec<String> = changes.iter().map(|change| format!("{change:?}")).collect();
    found.sort();
    found
}

/// What each decision of a run came to.
type Tally = std::cell::RefCell<BTreeMap<String, usize>>;

fn counted(tally: &Tally, what: impl Into<String>) {
    *tally.borrow_mut().entry(what.into()).or_default() += 1;
}

/// Previews and saves one offered choice. What is saved is what the preview said; a preview with
/// problems saves nothing.
fn decide_one(replica: &Replica, conflict: &str, at: Pick, tally: &Tally) {
    let actor = an_admin(replica);
    let Some((kind, choice)) = offered_choice(replica, &actor, conflict, at.kind, at.value) else {
        return;
    };
    let token = details(replica, &actor, conflict).unwrap().token;
    let shown = match preview(replica, &actor, conflict, &token, &choice) {
        Ok(shown) => shown,
        Err(error) => {
            assert!(
                !error.code.is_reported() && error.code != ErrorCode::ChoiceNotAvailable,
                "preview of {kind}: {:?} {:?}",
                error.code,
                error.internal_detail()
            );
            counted(tally, format!("refused {kind} {:?}", error.code));
            return;
        }
    };
    let before = records(replica);
    let unchanged = snapshot(replica);
    if !shown.problems.is_empty() {
        let saved = save_choice(replica, &actor, conflict, &shown.token, &choice);
        assert_eq!(
            saved.map(drop).map_err(|error| error.code),
            Err(ErrorCode::ChoiceIncomplete),
            "{kind} with {:?}",
            shown.problems
        );
        assert!(unchanged == snapshot(replica), "{kind}: a problem wrote");
        counted(tally, format!("incomplete {kind}"));
        return;
    }
    #[cfg(debug_assertions)]
    replays::take();
    let entry =
        save_choice(replica, &actor, conflict, &shown.token, &choice).unwrap_or_else(|error| {
            panic!(
                "save of {kind}: {:?} {:?}",
                error.code,
                error.internal_detail()
            )
        });
    #[cfg(debug_assertions)]
    {
        // A save replays twice; only one that never replays in full was compared below.
        let (full, partial) = replays::take();
        if full == 0 && partial > 0 {
            counted(tally, "partial");
        }
    }
    assert_eq!(
        sorted_changes(&entry.changes),
        sorted_changes(&shown.changes),
        "{kind}: the entry and the preview"
    );
    assert_eq!(entry.deletes, shown.deletes, "{kind}");
    assert_stored(replica, &shown.changes);
    assert_nothing_unlisted(&before, &records(replica), &shown);
    counted(tally, format!("saved {kind}"));
}

fn no_batch_below_zero(replica: &Replica) {
    let below: i64 = replica
        .query_row(
            "SELECT COUNT(*) FROM ProductBatch WHERE quantity < 0",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(below, 0, "a batch below 0");
}

/// Decisions of every kind, one after another, among exchanges: each is stored as its preview said,
/// and replaying part of the log gives what replaying all of it does (SC-004).
#[test]
fn decisions_of_every_kind_are_stored_as_previewed() {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|cases| cases.parse().ok())
        .unwrap_or(DEFAULT_CASES);
    let mut runner = TestRunner::new(Config {
        cases,
        max_shrink_iters: 200,
        failure_persistence: None,
        ..Config::default()
    });
    let tally = Tally::default();
    let strategy = (vec(seed(), 0..=4), global(), vec(turn(), 6..20));
    let result = runner.run(&strategy, |(seeds, last, turns)| {
        let world = World::new(3);
        for &one in &seeds {
            make(&world, one);
        }
        if let Some(last) = last {
            make_global(&world, last);
        }
        for turn in &turns {
            let changed = match *turn {
                Turn::Decide { db, pick } => {
                    let replica = &world.dbs[db];
                    let open = undecided(replica);
                    if let Some(conflict) = open.get(pick.conflict % open.len().max(1)) {
                        decide_one(replica, conflict, pick, &tally);
                    }
                    db
                }
                Turn::Exchange { from, to } => {
                    world.dbs[to].pull(&world.dbs[from]);
                    to
                }
            };
            tick();
            // A full rebuild changes nothing.
            assert_invariants(&world.dbs[changed]);
            no_batch_below_zero(&world.dbs[changed]);
        }
        let all: Vec<&Replica> = world.dbs.iter().collect();
        converge(&all);
        assert_converged(&all);
        no_batch_below_zero(all[0]);
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }
    let tally = tally.into_inner();
    println!("{tally:#?}");
    assert!(
        tally.keys().any(|key| key.starts_with("saved ")),
        "{tally:?}"
    );
    if cases >= LONG_RUN_CASES {
        let kinds = [
            "value",
            "keep",
            "delete",
            "keep_side",
            "edit",
            "count",
            "amount",
            "assign",
            "promote",
            "swap",
            "move",
            "remove",
            "returned",
            "cover",
            "adopt",
            "confirm",
        ];
        for kind in kinds {
            assert!(
                tally.contains_key(&format!("saved {kind}")),
                "no {kind} was saved: {tally:#?}"
            );
        }
        #[cfg(debug_assertions)]
        assert!(tally.contains_key("partial"), "{tally:#?}");
    }
}

// ---- decisions made at the same time (spec 012 T076) --------------------------------------------

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AtOnce {
    Equal,
    Different,
    NotAllowed { first: bool },
}

fn at_once() -> impl Strategy<Value = AtOnce> {
    prop_oneof![
        Just(AtOnce::Equal),
        Just(AtOnce::Different),
        any::<bool>().prop_map(|first| AtOnce::NotAllowed { first }),
    ]
}

/// Saves the offered choice as `user`. `false` when the figures don't allow it, and nothing was
/// saved.
fn decided_as(replica: &Replica, user: &str, conflict: &str, at: Pick) -> bool {
    let actor = acting_user(replica, user).unwrap();
    let Some((_, choice)) = offered_choice(replica, &actor, conflict, at.kind, at.value) else {
        return false;
    };
    let token = details(replica, &actor, conflict).unwrap().token;
    let Ok(shown) = preview(replica, &actor, conflict, &token, &choice) else {
        return false;
    };
    if !shown.problems.is_empty() {
        return false;
    }
    save_choice(replica, &actor, conflict, &shown.token, &choice)
        .unwrap_or_else(|error| panic!("save: {:?} {:?}", error.code, error.internal_detail()));
    true
}

/// The decision key of the latest change `replica` made, which is a resolution.
fn key_of(replica: &Replica) -> String {
    let change = envelope(replica.own_lines().last().unwrap());
    let mut op = change["body"]["ops"][0].clone();
    op.as_object_mut().unwrap().remove("op");
    let resolve: v2::Resolve = serde_json::from_value(op).unwrap();
    let conflict = resolve.about.conflict_id().unwrap();
    v2::decision_key(&conflict, resolve.round, &resolve.choice, &resolve.ops).unwrap()
}

/// The states of the decisions about `conflict`, sorted.
fn states_of(replica: &Replica, conflict: &str) -> Vec<String> {
    ids(
        replica,
        "SELECT state FROM Decision WHERE conflictId = ?1 ORDER BY state",
        conflict,
    )
}

fn disputes(replica: &Replica) -> i64 {
    replica
        .query_row(
            "SELECT COUNT(*) FROM Conflict WHERE type = 'resolution' AND state = 'open'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

/// What a decision can change: the records, and the stock and payment entries.
fn data(replica: &Replica) -> Vec<String> {
    snapshot(replica)
        .into_iter()
        .filter(|line| {
            ![
                "Change ",
                "ChangeTouch ",
                "Conflict ",
                "ConflictPart ",
                "Decision ",
                "FieldHead ",
            ]
            .iter()
            .any(|table| line.starts_with(table))
        })
        .collect()
}

/// Two databases that agree decide one conflict at the same time: equal decisions count once,
/// different ones are a dispute, and one that isn't allowed changes nothing (SC-002, SC-007).
#[test]
fn decisions_made_at_the_same_time_count_once_dispute_or_change_nothing() {
    let cases = std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|cases| cases.parse().ok())
        .unwrap_or(DEFAULT_CASES);
    let mut runner = TestRunner::new(Config {
        cases,
        max_shrink_iters: 200,
        failure_persistence: None,
        ..Config::default()
    });
    let tally = Tally::default();
    let strategy = (seed(), global(), at_once(), pick(), pick());
    let result = runner.run(&strategy, |(seed, global, mode, one, other)| {
        let world = World::new(3);
        match global {
            Some(global) => make_global(&world, global),
            None => make(&world, seed),
        }
        let open = undecided(&world.dbs[0]);
        let Some(conflict) = open.get(one.conflict % open.len().max(1)).cloned() else {
            return Ok(());
        };
        let admin = an_admin(&world.dbs[0]).id;
        // A conflict to check again already has the decision that is checked.
        let earlier = states_of(&world.dbs[0], &conflict);
        let after = |new: [&str; 2]| {
            let mut all = earlier.clone();
            all.extend(new.map(str::to_owned));
            all.sort();
            all
        };
        match mode {
            AtOnce::Equal | AtOnce::Different => {
                let second = if mode == AtOnce::Equal { one } else { other };
                if !decided_as(&world.dbs[0], &admin, &conflict, one) {
                    return Ok(());
                }
                let once = data(&world.dbs[0]);
                tick();
                if !decided_as(&world.dbs[1], &admin, &conflict, second) {
                    return Ok(());
                }
                let same = key_of(&world.dbs[0]) == key_of(&world.dbs[1]);
                // A new password is hashed with its own salt, so typing it twice differs.
                if mode == AtOnce::Equal && !same {
                    let field: Option<String> = world.dbs[0].value("Conflict", &conflict, "field");
                    prop_assert_eq!(field.as_deref(), Some("password"), "equal choices");
                }
                world.merge();
                for replica in &world.dbs {
                    if same {
                        prop_assert_eq!(states_of(replica, &conflict), after(["applied", "same"]));
                        prop_assert_eq!(disputes(replica), 0);
                    } else {
                        prop_assert_eq!(states_of(replica, &conflict), after(["applied", "held"]));
                        prop_assert_eq!(disputes(replica), 1);
                    }
                    // The second adds nothing. A held one keeps its stock and payment rows, with
                    // nothing applied of them (format contract, "Replay" 2).
                    let found = data(replica);
                    let gone: Vec<_> = once.iter().filter(|line| !found.contains(line)).collect();
                    prop_assert!(gone.is_empty(), "gone: {:#?}", gone);
                    for line in found.iter().filter(|line| !once.contains(line)) {
                        let kept = !same
                            && (line.starts_with("StockMovement ")
                                || line.starts_with("Payment ")
                                || (line.starts_with("AppliedAmount ")
                                    && line.contains(r#""applied": "Integer(0)""#)));
                        prop_assert!(kept, "added: {}", line);
                    }
                }
                counted(&tally, if same { "equal" } else { "different" });
            }
            AtOnce::NotAllowed { first } => {
                // Everyone decides contact and product text.
                let text = replica_text(&world.dbs[0], &conflict);
                if text {
                    return Ok(());
                }
                // The forger is a copy, whose own decision is never exchanged.
                let forger = world.dbs[2].copy();
                let assistant = world.assistants[2].clone();
                let forge = |forger: &Replica| -> Option<Vec<u8>> {
                    if !decided_as(forger, &admin, &conflict, other) {
                        return None;
                    }
                    let mut change = envelope(forger.own_lines().last().unwrap());
                    let name = acting_user(&world.dbs[0], &assistant).unwrap().user_name;
                    change["user"] = json!({"id": assistant, "name": name});
                    Some(serde_json::to_vec(&change).unwrap())
                };
                let mut forged = None;
                if first {
                    forged = forge(&forger);
                    tick();
                }
                if !decided_as(&world.dbs[0], &admin, &conflict, one) {
                    return Ok(());
                }
                if !first {
                    tick();
                    forged = forge(&forger);
                }
                let Some(forged) = forged else {
                    return Ok(());
                };
                let once = data(&world.dbs[0]);
                for receiver in &world.dbs[..2] {
                    let report = receiver.receive_lines(&forger, std::slice::from_ref(&forged));
                    prop_assert_eq!((report.applied, report.rejected), (1, 0));
                }
                let both = [&world.dbs[0], &world.dbs[1]];
                converge(&both);
                assert_converged(&both);
                for replica in both {
                    assert_invariants(replica);
                    prop_assert_eq!(
                        states_of(replica, &conflict),
                        after(["applied", "not_allowed"])
                    );
                    prop_assert_eq!(disputes(replica), 0);
                    prop_assert_eq!(data(replica), once.clone());
                }
                counted(&tally, "not allowed");
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }
    let tally = tally.into_inner();
    println!("{tally:?}");
    for (what, from) in [
        ("equal", DEFAULT_CASES),
        ("different", LONG_RUN_CASES),
        ("not allowed", LONG_RUN_CASES),
    ] {
        assert!(
            cases < from || tally.contains_key(what),
            "no {what}: {tally:?}"
        );
    }
}

/// Whether everyone may decide `conflict`: contact and product text, and duplicate phones.
fn replica_text(replica: &Replica, conflict: &str) -> bool {
    replica
        .query_row(
            "SELECT type = 'duplicate_phone' OR (type = 'field' AND recordType <> 'User'
                 AND field <> 'unitPrice') FROM Conflict WHERE id = ?1",
            [conflict],
            |row| row.get(0),
        )
        .unwrap()
}

// ---- what once failed ---------------------------------------------------------------------------

/// Databases 0 and 1 decide `conflict` in the two ways, and the dispute is returned.
fn disputed(world: &World, conflict: &str, choices: [&Choice; 2]) -> String {
    for (database, choice) in choices.into_iter().enumerate() {
        let replica = &world.dbs[database];
        let actor = acting_user(replica, &world.admins[0]).unwrap();
        let token = details(replica, &actor, conflict).unwrap().token;
        let shown = preview(replica, &actor, conflict, &token, choice).unwrap();
        save_choice(replica, &actor, conflict, &shown.token, choice).unwrap();
        tick();
    }
    world.merge();
    ids(
        &world.dbs[0],
        "SELECT id FROM Conflict WHERE type = 'resolution' AND state = 'open' AND ?1 = ''",
        "",
    )
    .remove(0)
}

fn assert_previews(world: &World, conflict: &str, choice: &Choice) {
    let replica = &world.dbs[0];
    let actor = acting_user(replica, &world.admins[0]).unwrap();
    let token = details(replica, &actor, conflict).unwrap().token;
    if let Err(error) = preview(replica, &actor, conflict, &token, choice) {
        panic!("preview: {:?} {:?}", error.code, error.internal_detail());
    }
}

#[test]
fn a_new_edit_on_a_dispute_that_raises_a_quantity() {
    let world = World::new(2);
    let built = world.combined_rule(0);
    let sale = built.scope_id.clone();
    let lines = |quantity: i32| {
        let Some(Choice::Edit { mut lines, .. }) = edited(&world.dbs[0], "Sale", &sale, 0) else {
            panic!("no lines");
        };
        lines[0].quantity = quantity;
        Choice::Edit {
            lines,
            discount: 0.0,
            also: None,
        }
    };
    let dispute = disputed(&world, &built.id, [&lines(2), &Choice::Keep {}]);
    assert_previews(&world, &dispute, &lines(2));
}

#[test]
fn repeating_the_counting_reduction_on_a_dispute_is_possible() {
    let world = World::new(2);
    let built = world.shortage(0);
    let batch = built.scope_id.clone();
    let sale = ids(
        &world.dbs[0],
        "SELECT saleId FROM SaleItem WHERE batchId = ?1 ORDER BY saleId",
        &batch,
    )
    .remove(0);
    let cover = |part: CoverInput| Choice::Cover {
        parts: vec![part],
        also: None,
    };
    let reduce = cover(CoverInput::Reduce {
        sale_id: sale,
        batch_id: batch.clone(),
        units: 20,
    });
    let handed_over = cover(CoverInput::HandedOver {
        batch_id: batch,
        units: 20,
    });
    let dispute = disputed(&world, &built.id, [&reduce, &handed_over]);
    assert_previews(&world, &dispute, &reduce);
}

#[test]
fn a_shortage_whose_batch_is_gone_can_still_be_confirmed() {
    let world = World::new(3);
    make(&world, Seed::Reviewed);
    let conflict = undecided(&world.dbs[0]).remove(0);
    inventories::delete(&world.dbs[0], &world.inventories[0], &world.admins[0]).unwrap();
    let choice = Choice::Confirm {
        counts: BTreeMap::new(),
    };
    assert_previews(&world, &conflict, &choice);
}

#[test]
fn a_new_decision_on_a_last_admin_dispute_previews_every_role() {
    let world = World::new(3);
    let built = world.last_admin();
    let promote = Choice::Promote {
        admin: world.assistants[0].clone(),
        user: world.admins[0].clone(),
    };
    let dispute = disputed(&world, &built.id, [&promote, &Choice::Keep {}]);
    let replica = &world.dbs[0];
    // The counting decision made the first assistant the admin.
    let actor = acting_user(replica, &world.assistants[0]).unwrap();
    let token = details(replica, &actor, &dispute).unwrap().token;
    let shown = preview(replica, &actor, &dispute, &token, &Choice::Keep {}).unwrap();
    let before = records(replica);
    save_choice(replica, &actor, &dispute, &shown.token, &Choice::Keep {}).unwrap();
    assert_nothing_unlisted(&before, &records(replica), &shown);
}

#[test]
fn an_inventory_with_an_open_conflict_can_be_brought_back() {
    for held in [Seed::Field, Seed::Shortage, Seed::PaymentRange] {
        let world = World::new(3);
        make(&world, held);
        make_global(&world, Global::LastInventory);
        let conflict: String = world.dbs[0]
            .query_row(
                "SELECT id FROM Conflict WHERE type = 'last_inventory'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let choice = Choice::Swap {
            inventory: world.inventories[0].clone(),
        };
        let replica = &world.dbs[0];
        let actor = acting_user(replica, &world.admins[0]).unwrap();
        let token = details(replica, &actor, &conflict).unwrap().token;
        let shown = preview(replica, &actor, &conflict, &token, &choice)
            .unwrap_or_else(|error| panic!("preview with {held:?}: {:?}", error.code));
        assert!(shown.problems.is_empty(), "{held:?}: {:?}", shown.problems);
        save_choice(replica, &actor, &conflict, &shown.token, &choice).unwrap();
        // What the inventory held is open again.
        let kind = match held {
            Seed::Field => "field",
            Seed::Shortage => "shortage",
            _ => "payment_range",
        };
        let open: i64 = replica
            .query_row(
                "SELECT COUNT(*) FROM Conflict WHERE type = ?1 AND state = 'open'",
                [kind],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(open, 1, "{held:?}");
        assert_invariants(replica);
    }
}

#[test]
fn a_new_decision_on_a_last_inventory_dispute_previews_what_goes() {
    let world = World::new(3);
    let built = world.last_inventory();
    let swap = Choice::Swap {
        inventory: world.inventories[0].clone(),
    };
    let dispute = disputed(&world, &built.id, [&swap, &Choice::Keep {}]);
    let replica = &world.dbs[0];
    let actor = acting_user(replica, &world.admins[0]).unwrap();
    let token = details(replica, &actor, &dispute).unwrap().token;
    let shown = preview(replica, &actor, &dispute, &token, &Choice::Keep {}).unwrap();
    let before = records(replica);
    save_choice(replica, &actor, &dispute, &shown.token, &Choice::Keep {}).unwrap();
    assert_nothing_unlisted(&before, &records(replica), &shown);
}

#[test]
fn deciding_one_phone_dispute_leaves_the_other_one_in_place() {
    let world = World::new(3);
    let records = |conflict: &str| {
        ids(
            &world.dbs[0],
            "SELECT DISTINCT recordId FROM ConflictPart
             WHERE conflictId = ?1 AND role <> 'involved' ORDER BY 1",
            conflict,
        )
    };
    let assign = |records: &[String], keeper: usize| Choice::Assign {
        keeper: records[keeper].clone(),
        others: BTreeMap::from([(records[1 - keeper].clone(), None)]),
    };
    let mut disputes: Vec<(String, Vec<String>)> = Vec::new();
    for _ in 0..2 {
        let built = world.duplicate_phone(0);
        let sides = records(&built.id);
        for (database, keeper) in [(0, 0), (1, 1)] {
            let replica = &world.dbs[database];
            let actor = acting_user(replica, &world.admins[0]).unwrap();
            let token = details(replica, &actor, &built.id).unwrap().token;
            let choice = assign(&sides, keeper);
            let shown = preview(replica, &actor, &built.id, &token, &choice).unwrap();
            save_choice(replica, &actor, &built.id, &shown.token, &choice).unwrap();
            tick();
        }
        world.merge();
        let dispute = ids(
            &world.dbs[0],
            "SELECT id FROM Conflict WHERE type = 'resolution' AND originalId = ?1",
            &built.id,
        )
        .remove(0);
        disputes.push((dispute, sides));
    }
    let replica = &world.dbs[0];
    let actor = acting_user(replica, &world.admins[0]).unwrap();
    let (dispute, sides) = &disputes[0];
    let token = details(replica, &actor, dispute).unwrap().token;
    let choice = assign(sides, 0);
    let shown = preview(replica, &actor, dispute, &token, &choice).unwrap();
    save_choice(replica, &actor, dispute, &shown.token, &choice).unwrap();
    assert_invariants(replica);
}

#[test]
fn demoting_every_admin_on_one_device_holds_the_last_one() {
    let world = World::new(3);
    world.product(0);
    for admin in &world.admins {
        world.dbs[2].edit_at(
            now_ms(),
            &world.admins[2],
            "User",
            admin,
            "role",
            "assistant",
        );
        tick();
    }
    assert_invariants(&world.dbs[2]);
}

/// As the admins above: the app refuses to delete the last inventory, so the log is written directly.
/// Makes the `kind` choice for the undecided conflict of type `ctype`, and saves it.
fn decide_saved(replica: &Replica, ctype: &str, kind: &str) {
    let actor = an_admin(replica);
    let found = undecided(replica).into_iter().find_map(|conflict| {
        if replica.value::<String>("Conflict", &conflict, "type") != ctype {
            return None;
        }
        (0..8).find_map(|at| {
            offered_choice(replica, &actor, &conflict, at, 0)
                .filter(|(found, _)| *found == kind)
                .map(|_| (conflict.clone(), at))
        })
    });
    let (conflict, at) = found.unwrap_or_else(|| panic!("no {kind} for a {ctype} conflict"));
    let tally = Tally::default();
    let pick = Pick {
        conflict: 0,
        kind: at,
        value: 0,
    };
    decide_one(replica, &conflict, pick, &tally);
    assert_eq!(
        tally.borrow().get(&format!("saved {kind}")),
        Some(&1),
        "{:?}",
        tally.borrow()
    );
    tick();
}

/// An earlier swap removed the inventory the rule had held, so the dispute offers to bring that
/// one back in place of the one that is left.
#[test]
fn a_dispute_can_swap_back_the_inventory_the_rule_held() {
    let world = World::new(3);
    world.last_inventory();
    let [first, second, third] = [0, 1, 2].map(|at| &world.dbs[at]);
    second.pull(third);
    decide_saved(first, "last_inventory", "keep");
    decide_saved(second, "last_inventory", "swap");
    decide_saved(third, "last_inventory", "swap");
    first.pull(third);
    second.pull(first);
    decide_saved(first, "resolution", "swap");
    second.pull(first);
    third.pull(first);
    decide_saved(second, "resolution", "swap");
    assert_invariants(second);
}

/// Two devices confirm the same count, one with nothing to move and one with a movement to get
/// there. The first decision counts and the other adds no row, also where it already had one
/// (research R3).
#[test]
fn the_rows_of_a_decision_that_is_the_same_as_another_go() {
    let world = World::new(3);
    make(&world, Seed::Reviewed);
    let [first, second] = [0, 1].map(|at| &world.dbs[at]);
    let conflict = undecided(first).remove(0);
    let batch: String = first.value("Conflict", &conflict, "scopeId");
    let count: i32 = first.value("ProductBatch", &batch, "quantity");
    second.write_at(now_ms(), &world.admins[1], |transaction, actor| {
        record_movement(
            transaction,
            actor,
            &batch,
            5,
            MovementType::StockCorrection,
            None,
            MovementLink::None,
        )
        .unwrap();
    });
    tick();
    let choice = Choice::Confirm {
        counts: BTreeMap::from([(batch.clone(), count)]),
    };
    for (database, admin) in [(first, &world.admins[0]), (second, &world.admins[1])] {
        let actor = acting_user(database, admin).unwrap();
        let token = details(database, &actor, &conflict).unwrap().token;
        let shown = preview(database, &actor, &conflict, &token, &choice).unwrap();
        save_choice(database, &actor, &conflict, &shown.token, &choice).unwrap();
        tick();
    }
    second.pull(first);
    assert_invariants(second);
    converge(&[first, second]);
    assert_converged(&[first, second]);
}

/// The same for money: one device is already at the amount and writes no payment, the other writes
/// a correction to get there.
#[test]
fn the_payment_of_a_decision_that_is_the_same_as_another_goes() {
    let world = World::new(3);
    let built = world.paid_correction(0);
    let [first, second] = [0, 1].map(|at| &world.dbs[at]);
    let sale = &built.scope_id;
    let amount: f64 = first.value("Sale", sale, "paidAmount");
    let payment = SalePaymentInput {
        user_id: world.admins[1].clone(),
        amount: 1.0,
        pay_due_date: "2026-12-31T00:00:00.000Z".to_owned(),
    };
    sale_write::update_payment(second, sale, &payment).unwrap();
    tick();
    let choice = Choice::Amount { amount };
    for (database, admin) in [(first, &world.admins[0]), (second, &world.admins[1])] {
        let actor = acting_user(database, admin).unwrap();
        let token = details(database, &actor, &built.id).unwrap().token;
        let shown = preview(database, &actor, &built.id, &token, &choice).unwrap();
        save_choice(database, &actor, &built.id, &shown.token, &choice).unwrap();
        tick();
    }
    second.pull(first);
    assert_invariants(second);
    converge(&[first, second]);
    assert_converged(&[first, second]);
}

#[test]
fn deleting_every_inventory_on_one_device_holds_the_last_one() {
    let world = World::new(3);
    let inventories = ids(
        &world.dbs[2],
        "SELECT id FROM Inventory WHERE ?1 = '' ORDER BY id",
        "",
    );
    for inventory in &inventories {
        world.dbs[2].write_at(now_ms(), &world.admins[2], |transaction, _| {
            transaction
                .execute("DELETE FROM Inventory WHERE id = ?1", [inventory])
                .unwrap();
        });
        tick();
    }
    assert_invariants(&world.dbs[2]);
    let held: i64 = world.dbs[2]
        .query_row(
            "SELECT COUNT(*) FROM Conflict WHERE type = 'last_inventory'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(held, 1);
}
