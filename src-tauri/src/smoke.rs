use std::fs;
use std::path::Path;

use chrono::{Local, SecondsFormat, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use specta::Type;
#[cfg(all(mobile, feature = "mobile-smoke"))]
use tauri::Manager;

use crate::customers::{self, CustomerInput};
use crate::db::Db;
use crate::inventories;
use crate::providers::{self, ProviderInput};
use crate::purchases::{self, PurchaseInput, PurchaseLineInput};
use crate::sales::{self, SaleInput, SaleLineInput, SalePaymentInput};
use crate::users;
use crate::users::repo::NewUser;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SmokeReport {
    pub steps: Vec<String>,
    pub backend_local_utc_offset: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SmokeError {
    pub step: &'static str,
}

impl std::fmt::Display for SmokeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "mobile smoke failed at {}", self.step)
    }
}

impl std::error::Error for SmokeError {}

fn fail(step: &'static str) -> SmokeError {
    SmokeError { step }
}

fn step<T>(result: Result<T, impl std::fmt::Debug>, name: &'static str) -> Result<T, SmokeError> {
    result.map_err(|_| fail(name))
}

fn database(path: &Path) -> Result<Db, SmokeError> {
    if path.exists() {
        return Err(fail("create_database"));
    }
    if let Some(parent) = path.parent() {
        step(fs::create_dir_all(parent), "create_database")?;
    }
    let connection = step(Connection::open(path), "create_database")?;
    step(
        crate::startup::migrate::ensure_bookkeeping(&connection),
        "migrations",
    )?;
    step(
        crate::startup::migrate::apply_pending(&connection),
        "migrations",
    )?;
    drop(connection);
    step(Db::open_existing(path), "open_database")
}

/// Runs a small end-to-end business workflow against a new scratch database.
pub fn run(db_path: &Path) -> Result<SmokeReport, SmokeError> {
    let db = database(db_path)?;
    let connection = db.0.lock().map_err(|_| fail("lock_database"))?;
    let mut steps = vec!["migrations".to_owned()];
    let timestamp = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);

    let user = step(
        users::repo::create(
            &connection,
            NewUser {
                firstname: "Smoke".to_owned(),
                lastname: "Check".to_owned(),
                username: format!("smoke-{}", uuid::Uuid::new_v4()),
                password: "smoke-test-password".to_owned(),
                role: Some("admin".to_owned()),
            },
            None,
        ),
        "create_user",
    )?;
    steps.push("create_user".to_owned());

    let inventory = step(
        inventories::repo::create(&connection, "Smoke inventory", None, &user.id),
        "create_inventory",
    )?;
    steps.push("create_inventory".to_owned());
    let provider = step(
        providers::repo::create(
            &connection,
            &inventory.id,
            &ProviderInput {
                name: "Smoke provider".to_owned(),
                phone: None,
                address: None,
            },
            &user.id,
        ),
        "create_provider",
    )?;
    steps.push("create_provider".to_owned());
    let customer = step(
        customers::repo::create(
            &connection,
            &inventory.id,
            &CustomerInput {
                firstname: "Smoke".to_owned(),
                lastname: "Customer".to_owned(),
                phone: None,
                address: None,
            },
            &user.id,
        ),
        "create_customer",
    )?;
    steps.push("create_customer".to_owned());
    let customer_id = customer.id.clone();

    let purchase = step(
        purchases::write::create(
            &connection,
            &inventory.id,
            &PurchaseInput {
                user_id: user.id.clone(),
                paid_amount: 0.0,
                discount: Some(0.0),
                date: timestamp.clone(),
                pay_due_date: timestamp.clone(),
                provider_id: Some(provider.id),
                provider_name: None,
                provider_phone: None,
                provider_address: None,
                products: vec![PurchaseLineInput {
                    id: None,
                    name: Some("Smoke product".to_owned()),
                    is_expirable: Some(false),
                    quantity: 5,
                    unit_price: 3.0,
                    production_date: None,
                    expiration_date: None,
                }],
            },
        ),
        "create_purchase",
    )?;
    steps.push("create_purchase".to_owned());
    let product_id = step(
        connection.query_row(
            "SELECT productId FROM PurchaseItem WHERE purchaseId = ?1 ORDER BY rowid LIMIT 1",
            [&purchase.id],
            |row| row.get::<_, String>(0),
        ),
        "find_product",
    )?;
    let initial_stock: i64 = step(
        connection.query_row(
            "SELECT sum(quantity) FROM ProductBatch WHERE productId = ?1",
            [&product_id],
            |row| row.get(0),
        ),
        "verify_purchase_stock",
    )?;
    if initial_stock != 5 {
        return Err(fail("verify_purchase_stock"));
    }
    steps.push("create_product_batch".to_owned());

    let sale = step(
        sales::write::create(
            &connection,
            &inventory.id,
            &SaleInput {
                user_id: user.id.clone(),
                paid_amount: 0.0,
                discount: Some(0.0),
                date: timestamp.clone(),
                pay_due_date: timestamp.clone(),
                customer_id: Some(customer_id.clone()),
                customer_firstname: None,
                customer_lastname: None,
                customer_phone: None,
                customer_address: None,
                products: vec![SaleLineInput {
                    id: product_id.clone(),
                    quantity: 2,
                    unit_price: 5.0,
                }],
            },
        ),
        "create_sale",
    )?;
    steps.push("create_sale".to_owned());
    step(
        sales::write::update_payment(
            &connection,
            &sale.id,
            &SalePaymentInput {
                user_id: user.id.clone(),
                amount: 2.0,
                pay_due_date: timestamp.clone(),
            },
        ),
        "record_payment",
    )?;
    steps.push("record_payment".to_owned());
    let sale_total: f64 = step(
        connection.query_row(
            "SELECT sum(quantity * unitPrice) FROM SaleItem WHERE saleId = ?1",
            [&sale.id],
            |row| row.get(0),
        ),
        "verify_totals",
    )?;
    let sale_paid: f64 = step(
        connection.query_row(
            "SELECT paidAmount FROM Sale WHERE id = ?1",
            [&sale.id],
            |row| row.get(0),
        ),
        "verify_totals",
    )?;
    if sale_total != 10.0 || sale_paid != 2.0 {
        return Err(fail("verify_totals"));
    }
    // An edit that changes the paid amount records one correction payment; the earlier payment stays.
    step(
        sales::write::update_with_items(
            &connection,
            &inventory.id,
            &sale.id,
            &SaleInput {
                user_id: user.id.clone(),
                paid_amount: 4.0,
                discount: Some(0.0),
                date: timestamp.clone(),
                pay_due_date: timestamp.clone(),
                customer_id: Some(customer_id.clone()),
                customer_firstname: None,
                customer_lastname: None,
                customer_phone: None,
                customer_address: None,
                products: vec![SaleLineInput {
                    id: product_id.clone(),
                    quantity: 2,
                    unit_price: 5.0,
                }],
            },
        ),
        "record_correction",
    )?;
    steps.push("record_correction".to_owned());
    let (paid, ledger_cents, corrections): (f64, i64, i64) = step(
        connection.query_row(
            "SELECT s.paidAmount, \
                COALESCE((SELECT SUM(p.amountCents) FROM Payment p WHERE p.saleId = s.id), 0), \
                COALESCE((SELECT COUNT(*) FROM Payment p WHERE p.saleId = s.id AND p.kind = 'correction'), 0) \
             FROM Sale s WHERE s.id = ?1",
            [&sale.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ),
        "verify_payments",
    )?;
    // The paid amount is the sum of the payment records: 2.00 payment plus 2.00 correction.
    if paid != 4.0 || ledger_cents != 400 || corrections != 1 {
        return Err(fail("verify_payments"));
    }
    steps.push("verify_payments".to_owned());
    step(
        sales::write::delete(&connection, &sale.id, &user.id),
        "delete_sale",
    )?;
    steps.push("delete_sale".to_owned());

    let stock: i64 = step(
        connection.query_row(
            "SELECT sum(quantity) FROM ProductBatch WHERE productId = ?1",
            [&product_id],
            |row| row.get(0),
        ),
        "verify_totals",
    )?;
    let purchase_count: i64 = step(
        connection.query_row(
            "SELECT count(*) FROM Purchase WHERE id = ?1",
            [&purchase.id],
            |row| row.get(0),
        ),
        "verify_totals",
    )?;
    let sale_count: i64 = step(
        connection.query_row(
            "SELECT count(*) FROM Sale WHERE id = ?1",
            [&sale.id],
            |row| row.get(0),
        ),
        "verify_totals",
    )?;
    let purchase_total: f64 = step(
        connection.query_row(
            "SELECT sum(quantity * unitPrice) FROM PurchaseItem WHERE purchaseId = ?1",
            [&purchase.id],
            |row| row.get(0),
        ),
        "verify_totals",
    )?;
    if stock != 5 || purchase_count != 1 || sale_count != 0 || purchase_total != 15.0 {
        return Err(fail("verify_totals"));
    }
    steps.push("verify_totals".to_owned());

    Ok(SmokeReport {
        steps,
        backend_local_utc_offset: format_offset(Local::now().offset().local_minus_utc()),
    })
}

/// Spec 011 SC-005: how long a phone takes to apply many received changes, one set at a time, and
/// whether a read command answers between the sets. Never in release builds.
#[cfg(feature = "sync-testing")]
pub mod benchmark {
    use std::fs;
    use std::path::Path;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use chrono::{SecondsFormat, Utc};
    use rusqlite::Connection;

    use super::{database, fail, step, SmokeError};
    use crate::customers::{self, CustomerInput};
    use crate::db::Db;
    use crate::inventories;
    use crate::providers::{self, ProviderInput};
    use crate::purchases::{self, PurchaseInput, PurchaseLineInput};
    use crate::sales::{self, SaleInput, SaleLineInput, SalePaymentInput};
    use crate::sync::receive::{missing_for, receive, Summary};
    use crate::users;
    use crate::users::repo::NewUser;

    /// The sales are spread over this many products, as a shop's are.
    const PRODUCTS: usize = 100;

    /// Longer than any read should wait; past it the benchmark gives up.
    const READ_LIMIT: Duration = Duration::from_secs(60);

    #[derive(Clone, Debug)]
    pub struct BenchmarkReport {
        pub changes: usize,
        pub sets: usize,
        pub total: Duration,
        pub longest_set: Duration,
        /// From asking while a set was being applied to the answer.
        pub longest_read: Duration,
        pub reads: usize,
    }

    fn changes_in(connection: &Connection) -> Result<usize, SmokeError> {
        let count = step(
            connection.query_row("SELECT count(*) FROM \"Change\"", [], |row| {
                row.get::<_, i64>(0)
            }),
            "count_changes",
        )?;
        step(usize::try_from(count), "count_changes")
    }

    /// Makes `changes` changes with the app's own save functions: a sale, a payment on it and a new
    /// customer in turn, which is the mix that costs a receiver the most per change.
    pub(super) fn make_changes(connection: &Connection, changes: usize) -> Result<(), SmokeError> {
        let timestamp = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let user = step(
            users::repo::create(
                connection,
                NewUser {
                    firstname: "Benchmark".to_owned(),
                    lastname: "Run".to_owned(),
                    username: "benchmark".to_owned(),
                    password: "benchmark-password".to_owned(),
                    role: Some("admin".to_owned()),
                },
                None,
            ),
            "create_user",
        )?;
        let inventory = step(
            inventories::repo::create(connection, "Benchmark", None, &user.id),
            "create_inventory",
        )?;
        let provider = step(
            providers::repo::create(
                connection,
                &inventory.id,
                &ProviderInput {
                    name: "Benchmark".to_owned(),
                    phone: None,
                    address: None,
                },
                &user.id,
            ),
            "create_provider",
        )?;
        let purchase = step(
            purchases::write::create(
                connection,
                &inventory.id,
                &PurchaseInput {
                    user_id: user.id.clone(),
                    paid_amount: 0.0,
                    discount: Some(0.0),
                    date: timestamp.clone(),
                    pay_due_date: timestamp.clone(),
                    provider_id: Some(provider.id),
                    provider_name: None,
                    provider_phone: None,
                    provider_address: None,
                    products: (0..PRODUCTS)
                        .map(|number| PurchaseLineInput {
                            id: None,
                            name: Some(format!("Benchmark {number}")),
                            is_expirable: Some(false),
                            quantity: 10_000,
                            unit_price: 1.0,
                            production_date: None,
                            expiration_date: None,
                        })
                        .collect(),
                },
            ),
            "create_purchase",
        )?;
        let product_ids = step(
            connection
                .prepare("SELECT productId FROM PurchaseItem WHERE purchaseId = ?1 ORDER BY rowid")
                .and_then(|mut statement| {
                    statement
                        .query_map([&purchase.id], |row| row.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()
                }),
            "find_product",
        )?;
        let mut products = product_ids.iter().cycle();

        let mut made = changes_in(connection)?;
        let mut customer_id: Option<String> = None;
        let mut sale_id: Option<String> = None;
        while made < changes {
            if let Some(sale) = sale_id.take() {
                step(
                    sales::write::update_payment(
                        connection,
                        &sale,
                        &SalePaymentInput {
                            user_id: user.id.clone(),
                            amount: 1.0,
                            pay_due_date: timestamp.clone(),
                        },
                    ),
                    "record_payment",
                )?;
            } else if let Some(customer) = customer_id.take() {
                let product_id = products.next().ok_or_else(|| fail("find_product"))?;
                let sale = step(
                    sales::write::create(
                        connection,
                        &inventory.id,
                        &SaleInput {
                            user_id: user.id.clone(),
                            paid_amount: 0.0,
                            discount: Some(0.0),
                            date: timestamp.clone(),
                            pay_due_date: timestamp.clone(),
                            customer_id: Some(customer),
                            customer_firstname: None,
                            customer_lastname: None,
                            customer_phone: None,
                            customer_address: None,
                            products: vec![SaleLineInput {
                                id: product_id.clone(),
                                quantity: 1,
                                unit_price: 2.0,
                            }],
                        },
                    ),
                    "create_sale",
                )?;
                sale_id = Some(sale.id);
            } else {
                let customer = step(
                    customers::repo::create(
                        connection,
                        &inventory.id,
                        &CustomerInput {
                            firstname: "Benchmark".to_owned(),
                            lastname: made.to_string(),
                            phone: None,
                            address: None,
                        },
                        &user.id,
                    ),
                    "create_customer",
                )?;
                customer_id = Some(customer.id);
            }
            made += 1;
        }
        Ok(())
    }

    /// Makes `changes` changes in one new database in `directory`, then receives them all into another.
    /// A second thread asks for a read while each set is being applied, and the next set starts only
    /// after its answer.
    pub fn run(directory: &Path, changes: usize) -> Result<BenchmarkReport, SmokeError> {
        step(fs::create_dir_all(directory), "create_database")?;
        for name in ["source.db", "target.db"] {
            for suffix in ["", "-wal", "-shm"] {
                match fs::remove_file(directory.join(format!("{name}{suffix}"))) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return Err(fail("prepare_scratch_database")),
                }
            }
        }
        let (made, sets) = {
            let source = database(&directory.join("source.db"))?;
            let connection = source.0.lock().map_err(|_| fail("lock_database"))?;
            make_changes(&connection, changes)?;
            (
                changes_in(&connection)?,
                step(
                    missing_for(&connection, &Summary::default()),
                    "collect_changes",
                )?,
            )
        };
        let target = database(&directory.join("target.db"))?;
        apply(&target, made, &sets)
    }

    fn apply(target: &Db, changes: usize, sets: &[Vec<u8>]) -> Result<BenchmarkReport, SmokeError> {
        let mut report = BenchmarkReport {
            changes,
            sets: sets.len(),
            total: Duration::ZERO,
            longest_set: Duration::ZERO,
            longest_read: Duration::ZERO,
            reads: 0,
        };
        let (ask, asked) = mpsc::channel::<Instant>();
        let (answer, answered) = mpsc::channel::<Option<Duration>>();
        thread::scope(|scope| {
            scope.spawn(move || {
                for since in asked {
                    // What a screen does: wait for the connection, then read.
                    let read = target
                        .0
                        .lock()
                        .ok()
                        .and_then(|connection| inventories::repo::get_all(&connection).ok());
                    if answer.send(read.map(|_| since.elapsed())).is_err() {
                        break;
                    }
                }
            });
            // Moved in, so the reader stops when this closure returns.
            let ask = ask;
            let started = Instant::now();
            for set in sets {
                let set_started = Instant::now();
                {
                    let connection = target.0.lock().map_err(|_| fail("lock_database"))?;
                    step(ask.send(Instant::now()), "read_between_sets")?;
                    let applied = step(receive(&connection, set), "receive_changes")?;
                    if applied.rejected + applied.waiting + applied.needs_update > 0 {
                        return Err(fail("receive_changes"));
                    }
                }
                report.longest_set = report.longest_set.max(set_started.elapsed());
                let read = step(answered.recv_timeout(READ_LIMIT), "read_between_sets")?
                    .ok_or_else(|| fail("read_between_sets"))?;
                report.longest_read = report.longest_read.max(read);
                report.reads += 1;
            }
            report.total = started.elapsed();
            Ok(report)
        })
    }
}

/// Spec 012 T093 (SC-006): what listing, previewing and selling cost with many conflicts. Never in
/// release builds.
#[cfg(feature = "sync-testing")]
pub mod conflict_benchmark {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use chrono::{SecondsFormat, Utc};
    use rusqlite::{params, Connection};
    use serde_json::{json, Value};

    use super::benchmark::make_changes;
    use super::{database, fail, step, SmokeError};
    use crate::conflicts::effects::Choice;
    use crate::conflicts::{view, ConflictDetails, ConflictFilter};
    use crate::customers::{self, CustomerInput};
    use crate::purchases::{self, PurchaseInput, PurchaseLineInput};
    use crate::sales::{self, SaleInput, SaleLineInput};
    use crate::sync::actor::{acting_user, Actor};
    use crate::sync::receive::{missing_for, receive, summary};
    use crate::users;
    use crate::users::repo::NewUser;

    /// The units bought of the product that both sides oversell.
    const BOUGHT: i32 = 100;
    /// The sales timed for each of the two sale figures; the median is reported.
    const SALES: usize = 5;

    #[derive(Clone, Debug)]
    pub struct ConflictReport {
        /// Unresolved conflicts when the list was timed.
        pub open: usize,
        /// Conflicts settled before the previews and the second sale were timed.
        pub settled: usize,
        pub list: Duration,
        pub shortage_preview: Duration,
        pub full_replay_preview: Duration,
        /// A sale before there is any conflict.
        pub baseline_sale: Duration,
        /// The same sale once the conflicts are settled, to a customer of one of them.
        pub settled_sale: Duration,
        /// Replays of the whole log and of part of it made by the sales of each figure; `None` in
        /// a release build.
        pub baseline_sale_replays: Option<(usize, usize)>,
        pub settled_sale_replays: Option<(usize, usize)>,
        /// Replays of the whole log made by each preview; `None` in a release build, which does
        /// not count them.
        pub shortage_full_replays: Option<usize>,
        pub full_preview_full_replays: Option<usize>,
    }

    /// The records the measurements work on.
    struct Shop {
        admin: String,
        inventory: String,
        customers: Vec<String>,
        /// Sold by both sides beyond its stock.
        short_product: String,
        short_batch: String,
        /// With stock to spare, for the timed sales.
        product: String,
    }

    fn timestamp() -> String {
        Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
    }

    fn address(value: &str) -> CustomerInput {
        CustomerInput {
            firstname: "Benchmark".to_owned(),
            lastname: "Customer".to_owned(),
            phone: None,
            address: Some(value.to_owned()),
        }
    }

    fn sale(shop: &Shop, product: &str, quantity: i32) -> SaleInput {
        SaleInput {
            user_id: shop.admin.clone(),
            paid_amount: 0.0,
            discount: Some(0.0),
            date: timestamp(),
            pay_due_date: timestamp(),
            customer_id: shop.customers.first().cloned(),
            customer_firstname: None,
            customer_lastname: None,
            customer_phone: None,
            customer_address: None,
            products: vec![SaleLineInput {
                id: product.to_owned(),
                quantity,
                unit_price: 2.0,
            }],
        }
    }

    fn text(connection: &Connection, sql: &str, value: &str) -> Result<String, SmokeError> {
        step(
            connection.query_row(sql, [value], |row| row.get(0)),
            "find_record",
        )
    }

    /// The history of an ordinary shop, then the records that the conflicts are about.
    fn prepare(
        connection: &Connection,
        history: usize,
        conflicts: usize,
    ) -> Result<Shop, SmokeError> {
        make_changes(connection, history)?;
        let admin = text(
            connection,
            "SELECT id FROM \"User\" WHERE username = ?1",
            "benchmark",
        )?;
        let inventory = text(
            connection,
            "SELECT id FROM Inventory WHERE name = ?1",
            "Benchmark",
        )?;
        let customers = (0..conflicts)
            .map(|_| {
                step(
                    customers::repo::create(connection, &inventory, &address("Start"), &admin),
                    "create_customer",
                )
                .map(|customer| customer.id)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let lines = ["Benchmark short", "Benchmark spare"]
            .into_iter()
            .zip([BOUGHT, 10_000])
            .map(|(name, quantity)| PurchaseLineInput {
                id: None,
                name: Some(name.to_owned()),
                is_expirable: Some(false),
                quantity,
                unit_price: 1.0,
                production_date: None,
                expiration_date: None,
            })
            .collect();
        step(
            purchases::write::create(
                connection,
                &inventory,
                &PurchaseInput {
                    user_id: admin.clone(),
                    paid_amount: 0.0,
                    discount: Some(0.0),
                    date: timestamp(),
                    pay_due_date: timestamp(),
                    provider_id: None,
                    provider_name: Some("Benchmark supplier".to_owned()),
                    provider_phone: None,
                    provider_address: None,
                    products: lines,
                },
            ),
            "create_purchase",
        )?;
        let by_name = "SELECT id FROM Product WHERE name = ?1";
        let short_product = text(connection, by_name, "Benchmark short")?;
        let product = text(connection, by_name, "Benchmark spare")?;
        let short_batch = text(
            connection,
            "SELECT id FROM ProductBatch WHERE productId = ?1",
            &short_product,
        )?;
        Ok(Shop {
            admin,
            inventory,
            customers,
            short_product,
            short_batch,
            product,
        })
    }

    /// Gives `target` every change of `source` that it lacks.
    fn send(source: &Connection, target: &Connection) -> Result<(), SmokeError> {
        let has = step(summary(target), "summarize_changes")?;
        for set in step(missing_for(source, &has), "collect_changes")? {
            let applied = step(receive(target, &set), "receive_changes")?;
            if applied.rejected + applied.waiting + applied.needs_update > 0 {
                return Err(fail("receive_changes"));
            }
        }
        Ok(())
    }

    /// The same edits on one side: every customer's address, an oversale and a user of one name.
    fn diverge(connection: &Connection, shop: &Shop, side: &str) -> Result<(), SmokeError> {
        for customer in &shop.customers {
            step(
                customers::repo::update(connection, customer, &address(side), &shop.admin),
                "update_customer",
            )?;
        }
        step(
            sales::write::create(
                connection,
                &shop.inventory,
                &sale(shop, &shop.short_product, BOUGHT * 3 / 5),
            ),
            "create_sale",
        )?;
        step(
            users::repo::create(
                connection,
                NewUser {
                    firstname: "Benchmark".to_owned(),
                    lastname: side.to_owned(),
                    username: "twin".to_owned(),
                    password: "benchmark-password".to_owned(),
                    role: Some("assistant".to_owned()),
                },
                Some(&shop.admin),
            ),
            "create_user",
        )?;
        Ok(())
    }

    fn count(connection: &Connection, state: &str) -> Result<usize, SmokeError> {
        let found: i64 = step(
            connection.query_row(
                "SELECT COUNT(*) FROM Conflict WHERE state = ?1",
                [state],
                |row| row.get(0),
            ),
            "count_conflicts",
        )?;
        step(usize::try_from(found), "count_conflicts")
    }

    fn details(
        connection: &Connection,
        actor: &Actor,
        conflict_type: &str,
    ) -> Result<ConflictDetails, SmokeError> {
        let id = text(
            connection,
            "SELECT id FROM Conflict WHERE state = 'open' AND type = ?1 ORDER BY id LIMIT 1",
            conflict_type,
        )?;
        step(view::details(connection, actor, &id), "read_conflict")
    }

    fn choice(value: Value) -> Result<Choice, SmokeError> {
        step(serde_json::from_value(value), "make_choice")
    }

    /// The replays of the whole log and of part of it since the last call.
    fn replays() -> Option<(usize, usize)> {
        #[cfg(debug_assertions)]
        {
            Some(crate::sync::replay::replays::take())
        }
        #[cfg(not(debug_assertions))]
        {
            None
        }
    }

    /// How long a preview takes, and how often it replayed the whole log.
    fn timed_preview(
        connection: &Connection,
        actor: &Actor,
        conflict: &ConflictDetails,
        choice: &Choice,
    ) -> Result<(Duration, Option<usize>), SmokeError> {
        replays();
        let started = Instant::now();
        step(
            view::preview(
                connection,
                actor,
                &conflict.item.id,
                &conflict.token,
                choice,
            ),
            "preview",
        )?;
        Ok((started.elapsed(), replays().map(|made| made.0)))
    }

    /// The median time of a sale, and the replays all of them made.
    fn timed_sale(
        connection: &Connection,
        shop: &Shop,
    ) -> Result<(Duration, Option<(usize, usize)>), SmokeError> {
        let input = sale(shop, &shop.product, 1);
        let mut times = Vec::with_capacity(SALES);
        replays();
        for _ in 0..SALES {
            let started = Instant::now();
            step(
                sales::write::create(connection, &shop.inventory, &input),
                "create_sale",
            )?;
            times.push(started.elapsed());
        }
        let made = replays();
        times.sort();
        let median = times
            .get(SALES / 2)
            .copied()
            .ok_or_else(|| fail("create_sale"))?;
        Ok((median, made))
    }

    /// Keeps the first address of every customer, as an admin would, one decision at a time.
    fn settle(connection: &Connection, actor: &Actor) -> Result<usize, SmokeError> {
        let ids = step(
            connection
                .prepare(
                    "SELECT id FROM Conflict WHERE state = 'open' AND type = 'field' ORDER BY id",
                )
                .and_then(|mut statement| {
                    statement
                        .query_map(params![], |row| row.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()
                }),
            "find_conflicts",
        )?;
        for id in &ids {
            let conflict = step(view::details(connection, actor, id), "read_conflict")?;
            let keep = choice(json!({"kind": "value", "value": "Start"}))?;
            let shown = step(
                view::preview(connection, actor, id, &conflict.token, &keep),
                "preview",
            )?;
            step(
                view::save(connection, actor, id, &shown.token, &keep),
                "save_decision",
            )?;
        }
        Ok(ids.len())
    }

    /// Makes `history` ordinary changes and `conflicts` conflicts, a shortage and a duplicate
    /// username between two new databases in `directory`, and times the screens' work.
    pub fn run(
        directory: &Path,
        history: usize,
        conflicts: usize,
    ) -> Result<ConflictReport, SmokeError> {
        step(fs::create_dir_all(directory), "create_database")?;
        for name in ["here.db", "there.db"] {
            for suffix in ["", "-wal", "-shm"] {
                match fs::remove_file(directory.join(format!("{name}{suffix}"))) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return Err(fail("prepare_scratch_database")),
                }
            }
        }
        let here = database(&directory.join("here.db"))?;
        let there = database(&directory.join("there.db"))?;
        let here = here.0.lock().map_err(|_| fail("lock_database"))?;
        let there = there.0.lock().map_err(|_| fail("lock_database"))?;

        let shop = prepare(&here, history, conflicts)?;
        send(&here, &there)?;
        let (baseline_sale, baseline_sale_replays) = timed_sale(&here, &shop)?;
        diverge(&here, &shop, "Here")?;
        diverge(&there, &shop, "There")?;
        send(&there, &here)?;

        let actor = step(acting_user(&here, &shop.admin), "find_user")?;
        let started = Instant::now();
        let listed = step(
            view::list(&here, &actor, &ConflictFilter::default()),
            "list_conflicts",
        )?;
        let list = started.elapsed();
        let settled = settle(&here, &actor)?;
        if settled != conflicts || count(&here, "resolved")? != conflicts {
            return Err(fail("settle_conflicts"));
        }
        let (settled_sale, settled_sale_replays) = timed_sale(&here, &shop)?;

        // With the settled decisions in the log, which is the most a preview has to read.
        let shortage = details(&here, &actor, "shortage")?;
        let handed_over = choice(json!({"kind": "cover", "parts": [{
            "how": "handed_over", "batchId": shop.short_batch,
            "units": shortage.item.units,
        }]}))?;
        let (shortage_preview, shortage_full_replays) =
            timed_preview(&here, &actor, &shortage, &handed_over)?;
        // A decision about users replays the whole log (research R7).
        let twins = details(&here, &actor, "duplicate_username")?;
        let users = step(
            here.prepare(
                "SELECT recordId FROM ConflictPart WHERE conflictId = ?1 GROUP BY recordId",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([&twins.item.id], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            }),
            "find_users",
        )?;
        let [keeper, other] = users.as_slice() else {
            return Err(fail("find_users"));
        };
        let assign = choice(json!({
            "kind": "assign", "keeper": keeper, "others": { other: "twin-2" },
        }))?;
        let (full_replay_preview, full_preview_full_replays) =
            timed_preview(&here, &actor, &twins, &assign)?;

        Ok(ConflictReport {
            open: listed.len(),
            settled,
            list,
            shortage_preview,
            full_replay_preview,
            baseline_sale,
            settled_sale,
            baseline_sale_replays,
            settled_sale_replays,
            shortage_full_replays,
            full_preview_full_replays,
        })
    }
}

fn format_offset(offset_seconds: i32) -> String {
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let absolute_minutes = offset_seconds.unsigned_abs() / 60;
    format!(
        "{sign}{:02}:{:02}",
        absolute_minutes / 60,
        absolute_minutes % 60
    )
}

/// Counts and milliseconds only.
#[cfg(all(mobile, feature = "mobile-smoke", feature = "sync-testing"))]
fn conflict_line(report: &conflict_benchmark::ConflictReport) -> String {
    format!(
        "CONFLICT BENCH DONE open={} settled={} list_ms={} shortage_preview_ms={} \
         full_replay_preview_ms={} baseline_sale_ms={} settled_sale_ms={}",
        report.open,
        report.settled,
        report.list.as_millis(),
        report.shortage_preview.as_millis(),
        report.full_replay_preview.as_millis(),
        report.baseline_sale.as_millis(),
        report.settled_sale.as_millis(),
    )
}

/// Spec 011 SC-005: with `mobile-smoke` and `sync-testing`, also applies 10,000 received changes, on a
/// thread of its own so the app starts meanwhile, and writes the times to `sync-benchmark.log`.
#[cfg(all(mobile, feature = "mobile-smoke", feature = "sync-testing"))]
fn run_benchmark_on_startup(app: &tauri::AppHandle) {
    let Ok(cache) = app.path().app_cache_dir() else {
        eprintln!("SYNC BENCH FAIL cache_directory");
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("sync-benchmark".to_owned())
        .spawn(move || {
            let line = match benchmark::run(&cache.join("sync-benchmark"), 10_000) {
                Ok(report) => format!(
                    "SYNC BENCH DONE changes={} sets={} total_ms={} longest_set_ms={} longest_read_ms={}",
                    report.changes,
                    report.sets,
                    report.total.as_millis(),
                    report.longest_set.as_millis(),
                    report.longest_read.as_millis(),
                ),
                Err(error) => format!("SYNC BENCH FAIL {}", error.step),
            };
            eprintln!("{line}");
            let _ = fs::write(cache.join("sync-benchmark.log"), line);
            // After the other, so that neither slows the other.
            let line = match conflict_benchmark::run(&cache.join("conflict-benchmark"), 10_000, 500)
            {
                Ok(report) => conflict_line(&report),
                Err(error) => format!("CONFLICT BENCH FAIL {}", error.step),
            };
            eprintln!("{line}");
            let _ = fs::write(cache.join("conflict-benchmark.log"), line);
        });
    if spawned.is_err() {
        eprintln!("SYNC BENCH FAIL thread");
    }
}

/// Runs the mobile-only startup smoke scenario against a cache-local scratch database.
#[cfg(all(mobile, feature = "mobile-smoke"))]
pub fn run_on_startup(app: &tauri::AppHandle) {
    #[cfg(feature = "sync-testing")]
    run_benchmark_on_startup(app);
    let outcome = (|| {
        let cache = app
            .path()
            .app_cache_dir()
            .map_err(|_| fail("cache_directory"))?;
        fs::create_dir_all(&cache).map_err(|_| fail("cache_directory"))?;
        let database = cache.join("mobile-smoke.db");
        for path in [
            database.clone(),
            database.with_extension("db-wal"),
            database.with_extension("db-shm"),
        ] {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(fail("prepare_scratch_database")),
            }
        }
        run(&database).map_err(|error| fail(error.step))
    })();
    let cache = app.path().app_cache_dir().ok();
    match outcome {
        Ok(report) => {
            let line = format!(
                "SMOKE PASS backend_utc_offset={}",
                report.backend_local_utc_offset
            );
            eprintln!("{line}");
            if let Some(cache) = cache {
                let _ = fs::write(cache.join("mobile-smoke.log"), line);
            }
        }
        Err(error) => {
            let line = format!("SMOKE FAIL {}", error.step);
            eprintln!("{line}");
            if let Some(cache) = cache {
                let _ = fs::write(cache.join("mobile-smoke.log"), line);
            }
        }
    }
}

#[cfg(not(all(mobile, feature = "mobile-smoke")))]
pub fn run_on_startup(_app: &tauri::AppHandle) {}

#[cfg(all(test, feature = "sync-testing"))]
mod tests {
    #[test]
    fn received_changes_apply_set_by_set_with_a_read_answered_after_each() -> Result<(), String> {
        let directory =
            std::env::temp_dir().join(format!("im-benchmark-test-{}", uuid::Uuid::new_v4()));

        let report = super::benchmark::run(&directory, 600);
        let removed = std::fs::remove_dir_all(&directory);

        let report = report.map_err(|error| error.to_string())?;
        removed.map_err(|error| error.to_string())?;
        assert_eq!(report.changes, 600);
        // 500 changes fill one set.
        assert_eq!(report.sets, 2);
        assert_eq!(report.reads, report.sets);
        Ok(())
    }

    #[test]
    fn the_conflict_times_are_taken_with_the_conflicts_open_and_then_settled() -> Result<(), String>
    {
        let directory =
            std::env::temp_dir().join(format!("im-conflict-bench-{}", uuid::Uuid::new_v4()));

        let report = super::conflict_benchmark::run(&directory, 60, 6);
        let removed = std::fs::remove_dir_all(&directory);

        let report = report.map_err(|error| error.to_string())?;
        removed.map_err(|error| error.to_string())?;
        // The shortage and the duplicate username stay open beside the six.
        assert_eq!((report.open, report.settled), (8, 6));
        assert!(report.list > std::time::Duration::ZERO);
        if cfg!(debug_assertions) {
            assert_eq!(report.baseline_sale_replays, Some((0, 0)));
            assert_eq!(report.settled_sale_replays, Some((0, 0)));
            assert_eq!(report.shortage_full_replays, Some(0));
            assert!(report
                .full_preview_full_replays
                .is_some_and(|made| made > 0));
        }
        Ok(())
    }

    /// The full size, for figures on this machine; the phone's come from its own run.
    #[test]
    #[ignore = "takes minutes; run with --release --ignored --nocapture"]
    fn the_conflict_times_at_full_size() -> Result<(), String> {
        let directory =
            std::env::temp_dir().join(format!("im-conflict-bench-{}", uuid::Uuid::new_v4()));

        let report = super::conflict_benchmark::run(&directory, 10_000, 500);
        let removed = std::fs::remove_dir_all(&directory);

        println!("{:?}", report.map_err(|error| error.to_string())?);
        removed.map_err(|error| error.to_string())
    }
}
