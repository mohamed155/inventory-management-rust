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
    assert_converged, assert_invariants, converge, db_time, envelope, lines_of, now_ms, set_of,
    snapshot, Replica, Shop, DAY_MS, INVENTORY, STOCK,
};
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
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::conflicts::{
    conflicts, resolve, ConflictFilter, FieldChoice, Resolution,
};
use inventory_management::sync::format::stored_bytes;
use inventory_management::users::repo as users;
use proptest::collection::vec;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use rusqlite::types::Value;
use rusqlite::{params, OptionalExtension};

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

fn history<S: Strategy<Value = Save>>(save: fn() -> S) -> impl Strategy<Value = History> {
    (3..=5usize).prop_flat_map(move |databases| {
        (
            vec(-1..=1i64, databases),
            vec(step(save), 1..=MAX_STEPS),
            any::<u64>(),
        )
            .prop_map(|(clocks, steps, newcomer_seed)| History {
                clocks,
                steps,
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
    let cases = run_histories(any_save, false, &reached);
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
    if run_histories(trading_save, true, &reached) >= LONG_RUN_CASES {
        assert!(reached.saves_beside_conflicts.get() > 0, "no save replayed");
    }
}

/// Runs `PROPTEST_CASES` histories made of `save`, and returns how many. With `shared`, the databases
/// first exchange what they were set up with, so no customer or user arrives during a history.
fn run_histories<S: Strategy<Value = Save>>(
    save: fn() -> S,
    shared: bool,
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
    let result = runner.run(&history(save), |history| {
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
