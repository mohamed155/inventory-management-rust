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
        inventories::repo::create(&connection, "Smoke inventory", &user.id),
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

fn format_offset(offset_seconds: i32) -> String {
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let absolute_minutes = offset_seconds.unsigned_abs() / 60;
    format!(
        "{sign}{:02}:{:02}",
        absolute_minutes / 60,
        absolute_minutes % 60
    )
}

/// Runs the mobile-only startup smoke scenario against a cache-local scratch database.
#[cfg(all(mobile, feature = "mobile-smoke"))]
pub fn run_on_startup(app: &tauri::AppHandle) {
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
