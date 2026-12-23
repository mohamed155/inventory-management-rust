//! Makes the "typical shop, one year" database that the change-log measurements use (spec 011,
//! research R13, quickstart section 5).
//!
//! Usage: `make_typical_year <new-database-path> [scale-percent]`
//!
//! The file must not exist yet. Every row is written by the app's own repository functions, never by
//! an INSERT. Values and dates come from loop indexes, so two runs at the same scale write the same
//! data. Ids are random, because the app makes them.
//!
//! At 100 percent: 15,000 sales of 3 lines, 1,000 purchases of 10 lines, 3,000 payments on sales, and
//! 2,000 other edits (half sale edits, half stock corrections), spread over 365 days of 2026.
//! Sales are unpaid when created; the payments go to every fifth sale, and the edits only go to sales
//! that have no payment, so each paid amount stays as the payments made it.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

use chrono::{Days, NaiveDate};
use inventory_management::customers::{self, CustomerInput};
use inventory_management::db::Db;
use inventory_management::inventories;
use inventory_management::products::repo as products;
use inventory_management::products::ProductBatchInput;
use inventory_management::providers::{self, ProviderInput};
use inventory_management::purchases::{self, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::{self, SaleInput, SaleLineInput, SalePaymentInput};
use inventory_management::startup::migrate;
use inventory_management::users::repo::{self as users, NewUser};
use rusqlite::{Connection, OptionalExtension};

const USAGE: &str = "usage: make_typical_year <new-database-path> [scale-percent]";
const SALES: u64 = 15_000;
const SALE_LINES: u64 = 3;
const PURCHASES: u64 = 1_000;
const PURCHASE_LINES: u64 = 10;
const PAYMENTS: u64 = 3_000;
const EDITS: u64 = 2_000;
const DAYS: u64 = 365;
const CUSTOMERS: u64 = 200;
const PROVIDERS: u64 = 50;
// Large enough that the first products, which exist for most of the year, are not sold out.
const PURCHASE_QUANTITY: i32 = 200;

/// Maps a repository or database error to the text printed on exit.
fn ok<T, E: std::fmt::Debug>(result: Result<T, E>) -> Result<T, String> {
    result.map_err(|error| format!("{error:?}"))
}

/// A count at the given scale. The base counts are multiples of 100, so this is exact.
fn scaled(count: u64, percent: u64) -> u64 {
    count * percent / 100
}

/// How many of `total` items are due by the end of `day`, spread evenly over the year.
fn due_by(total: u64, day: u64) -> u64 {
    total * (day + 1) / DAYS
}

/// The calendar date `day` days after 1 January 2026, as `YYYY-MM-DD`.
fn date_of_day(day: u64) -> Result<String, String> {
    let start = NaiveDate::from_ymd_opt(2026, 1, 1).ok_or("invalid start date")?;
    let date = start
        .checked_add_days(Days::new(day))
        .ok_or("date out of range")?;
    Ok(date.format("%Y-%m-%d").to_string())
}

/// A timestamp on `day_date`, at an hour and minute derived from `serial`.
fn stamp(day_date: &str, serial: u64) -> String {
    format!(
        "{day_date}T{:02}:{:02}:00.000Z",
        8 + serial % 10,
        (serial * 13) % 60
    )
}

/// A product's batch and prices, as the purchase that stocked it made them.
struct Stocked {
    product_id: String,
    batch_id: String,
    sale_price: f64,
}

/// A sale as it was saved, kept so that a later edit can send the same header and lines.
struct SaleRecord {
    id: String,
    input: SaleInput,
}

#[derive(Default)]
struct Totals {
    purchases: u64,
    sales: u64,
    payments: u64,
    sale_edits: u64,
    stock_corrections: u64,
}

struct Shop<'a> {
    connection: &'a Connection,
    inventory: String,
    users: Vec<String>,
    customers: Vec<String>,
    providers: Vec<String>,
    stocked: Vec<Stocked>,
    sales: Vec<SaleRecord>,
    totals: Totals,
}

impl<'a> Shop<'a> {
    /// Creates the inventory, two users (an owner and a clerk), customers and providers.
    fn open(connection: &'a Connection) -> Result<Self, String> {
        let mut user_ids: Vec<String> = Vec::new();
        for (role, username) in [("admin", "owner"), ("assistant", "clerk")] {
            let user = ok(users::create(
                connection,
                NewUser {
                    firstname: "Measure".to_owned(),
                    lastname: username.to_owned(),
                    username: username.to_owned(),
                    password: "measure-only-password".to_owned(),
                    role: Some(role.to_owned()),
                },
                user_ids.first().map(String::as_str),
            ))?;
            user_ids.push(user.id);
        }
        let owner = user_ids.first().ok_or("no owner")?;
        let inventory = ok(inventories::repo::create(
            connection,
            "Typical shop",
            None,
            owner,
        ))?
        .id;
        let mut customer_ids = Vec::new();
        for number in 0..CUSTOMERS {
            let customer = ok(customers::repo::create(
                connection,
                &inventory,
                &CustomerInput {
                    firstname: format!("Customer {number:03}"),
                    lastname: "Measure".to_owned(),
                    phone: None,
                    address: None,
                },
                &user_ids[0],
            ))?;
            customer_ids.push(customer.id);
        }
        let mut provider_ids = Vec::new();
        for number in 0..PROVIDERS {
            let provider = ok(providers::repo::create(
                connection,
                &inventory,
                &ProviderInput {
                    name: format!("Provider {number:02}"),
                    phone: None,
                    address: None,
                },
                &user_ids[0],
            ))?;
            provider_ids.push(provider.id);
        }
        Ok(Self {
            connection,
            inventory,
            users: user_ids,
            customers: customer_ids,
            providers: provider_ids,
            stocked: Vec::new(),
            sales: Vec::new(),
            totals: Totals::default(),
        })
    }

    /// Runs the year: each day gets its share of purchases and sales, then the payments and edits.
    fn run(&mut self, percent: u64) -> Result<(), String> {
        let purchases_total = scaled(PURCHASES, percent);
        let sales_total = scaled(SALES, percent);
        let payments_total = scaled(PAYMENTS, percent);
        let edits_total = scaled(EDITS, percent);
        let corrections_total = edits_total / 2;
        let sale_edits_total = edits_total - corrections_total;

        for day in 0..DAYS {
            let day_date = date_of_day(day)?;
            while self.totals.purchases < due_by(purchases_total, day) {
                self.purchase(&day_date)?;
            }
            // A sale needs stock, so a day with no purchase yet leaves its sales for later.
            while (self.sales.len() as u64) < due_by(sales_total, day) && !self.stocked.is_empty() {
                self.sale(&day_date)?;
            }
        }
        let last_day = date_of_day(DAYS - 1)?;
        while (self.sales.len() as u64) < sales_total {
            self.sale(&last_day)?;
        }

        for number in 0..payments_total {
            self.pay(number)?;
        }

        // Sales 1, 6, 11, ... never get a payment, so editing them keeps their paid amount.
        let edit_targets = sales_total / 5;
        if edit_targets == 0 && sale_edits_total > 0 {
            return Err("scale too small for sale edits".to_owned());
        }
        for number in 0..sale_edits_total {
            self.edit_sale((5 * (number % edit_targets) + 1) as usize)?;
        }
        for number in 0..corrections_total {
            self.correct_stock(number)?;
        }
        Ok(())
    }

    fn purchase(&mut self, day_date: &str) -> Result<(), String> {
        let serial = self.totals.purchases;
        let lines: Vec<PurchaseLineInput> = (0..PURCHASE_LINES)
            .map(|line| {
                let item = serial * PURCHASE_LINES + line;
                PurchaseLineInput {
                    id: None,
                    name: Some(format!("Item {item:05}")),
                    is_expirable: Some(false),
                    quantity: PURCHASE_QUANTITY,
                    unit_price: 2.0 + (item % 40) as f64 * 0.25,
                    production_date: None,
                    expiration_date: None,
                }
            })
            .collect();
        let provider_id = self
            .providers
            .get(serial as usize % self.providers.len())
            .ok_or("no provider")?
            .clone();
        let input = PurchaseInput {
            user_id: self.user_for(serial).to_owned(),
            paid_amount: 0.0,
            discount: Some(0.0),
            date: stamp(day_date, serial),
            pay_due_date: stamp(day_date, serial),
            provider_id: Some(provider_id),
            provider_name: None,
            provider_phone: None,
            provider_address: None,
            products: lines,
        };
        let purchase = ok(purchases::write::create(
            self.connection,
            &self.inventory,
            &input,
        ))?;
        let batches = self.purchase_batches(&purchase.id)?;
        for (line, (product_id, batch_id)) in batches.into_iter().enumerate() {
            let item = serial * PURCHASE_LINES + line as u64;
            self.stocked.push(Stocked {
                product_id,
                batch_id,
                sale_price: 3.0 + (item % 30) as f64 * 0.5,
            });
        }
        self.totals.purchases += 1;
        Ok(())
    }

    /// The (product id, batch id) pairs of a purchase, in line order.
    fn purchase_batches(&self, purchase_id: &str) -> Result<Vec<(String, String)>, String> {
        let mut statement = ok(self.connection.prepare(
            "SELECT productId, batchId FROM PurchaseItem WHERE purchaseId = ?1 ORDER BY rowid",
        ))?;
        let rows = ok(statement.query_map([purchase_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }))?;
        let mut pairs = Vec::new();
        for row in rows {
            pairs.push(ok(row)?);
        }
        Ok(pairs)
    }

    fn sale(&mut self, day_date: &str) -> Result<(), String> {
        let serial = self.sales.len() as u64;
        let count = self.stocked.len();
        if count == 0 {
            return Err("a sale needs stock from a purchase first".to_owned());
        }
        let mut lines: Vec<SaleLineInput> = Vec::new();
        let mut chosen: Vec<usize> = Vec::new();
        for line in 0..SALE_LINES {
            let item = serial * SALE_LINES + line;
            let mut position = ((item * 7919) % count as u64) as usize;
            // Keep each product to one line per sale.
            while chosen.contains(&position) {
                position = (position + 1) % count;
            }
            chosen.push(position);
            let stock = self.stocked.get(position).ok_or("no stock")?;
            lines.push(SaleLineInput {
                id: stock.product_id.clone(),
                quantity: 1 + (item % 3) as i32,
                unit_price: stock.sale_price,
            });
        }
        let customer = self
            .customers
            .get(serial as usize % self.customers.len())
            .ok_or("no customer")?
            .clone();
        let input = SaleInput {
            user_id: self.user_for(serial).to_owned(),
            paid_amount: 0.0,
            discount: Some(0.0),
            date: stamp(day_date, serial),
            pay_due_date: stamp(day_date, serial),
            customer_id: Some(customer),
            customer_firstname: None,
            customer_lastname: None,
            customer_phone: None,
            customer_address: None,
            products: lines,
        };
        let sale = ok(sales::write::create(
            self.connection,
            &self.inventory,
            &input,
        ))?;
        self.sales.push(SaleRecord { id: sale.id, input });
        self.totals.sales += 1;
        Ok(())
    }

    /// One payment of 1.00 on sale `number * 5`, recorded by the owner or the clerk in turn.
    fn pay(&mut self, number: u64) -> Result<(), String> {
        let record = self
            .sales
            .get((number * 5) as usize)
            .ok_or("no sale for this payment")?;
        let input = SalePaymentInput {
            user_id: self.user_for(number).to_owned(),
            amount: 1.0,
            pay_due_date: record.input.pay_due_date.clone(),
        };
        ok(sales::write::update_payment(
            self.connection,
            &record.id,
            &input,
        ))?;
        self.totals.payments += 1;
        Ok(())
    }

    /// Adds one unit to the first line of sale `index`, which is unpaid.
    fn edit_sale(&mut self, index: usize) -> Result<(), String> {
        let connection = self.connection;
        let record = self.sales.get_mut(index).ok_or("no sale to edit")?;
        let mut input = record.input.clone();
        let line = input.products.first_mut().ok_or("sale has no lines")?;
        line.quantity += 1;
        ok(sales::write::update_with_items(
            connection,
            &self.inventory,
            &record.id,
            &input,
        ))?;
        record.input = input;
        self.totals.sale_edits += 1;
        Ok(())
    }

    /// Raises one batch by one unit as a stock correction with a note.
    fn correct_stock(&mut self, number: u64) -> Result<(), String> {
        if self.stocked.is_empty() {
            return Err("no stock to correct".to_owned());
        }
        let index = number as usize % self.stocked.len();
        let stock = self.stocked.get(index).ok_or("no stock to correct")?;
        let quantity: i32 = ok(self.connection.query_row(
            "SELECT quantity FROM ProductBatch WHERE id = ?1",
            [&stock.batch_id],
            |row| row.get(0),
        ))?;
        // The update writes the product's price too, so pass the price it already has.
        let unit_price: Option<f64> = ok(self
            .connection
            .query_row(
                "SELECT unitPrice FROM Product WHERE id = ?1",
                [&stock.product_id],
                |row| row.get(0),
            )
            .optional())?;
        ok(products::update(
            self.connection,
            &stock.batch_id,
            &ProductBatchInput {
                id: None,
                product_id: Some(stock.product_id.clone()),
                name: None,
                description: None,
                unit_price,
                is_expirable: None,
                quantity: quantity + 1,
                production_date: None,
                expiration_date: None,
                user_id: self.user_for(number).to_owned(),
                note: Some(format!("Recount {number}")),
            },
        ))?;
        self.totals.stock_corrections += 1;
        Ok(())
    }

    fn user_for(&self, serial: u64) -> &str {
        &self.users[serial as usize % self.users.len()]
    }
}

/// Creates the database with every migration, the way the app's startup does, and opens it.
fn create_database(path: &Path) -> Result<Db, String> {
    let connection = ok(Connection::open(path))?;
    ok(migrate::ensure_bookkeeping(&connection))?;
    ok(migrate::apply_pending(&connection))?;
    drop(connection);
    ok(Db::open_existing(path))
}

fn build(path: &Path, percent: u64) -> Result<Totals, String> {
    let db = create_database(path)?;
    let connection =
        db.0.lock()
            .map_err(|_| "database lock poisoned".to_owned())?;
    let mut shop = Shop::open(&connection)?;
    shop.run(percent)?;
    let totals = std::mem::take(&mut shop.totals);
    drop(shop);
    drop(connection);
    Ok(totals)
}

fn run() -> Result<(), String> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if arguments.is_empty() || arguments.len() > 2 {
        return Err(USAGE.to_owned());
    }
    let percent: u64 = match arguments.get(1) {
        Some(text) => text.parse().map_err(|_| USAGE.to_owned())?,
        None => 100,
    };
    if !(1..=1000).contains(&percent) {
        return Err("scale-percent must be from 1 to 1000".to_owned());
    }
    let path = PathBuf::from(&arguments[0]);
    if path.exists() {
        return Err(format!(
            "{} already exists; choose a new file name",
            path.display()
        ));
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        ok(fs::create_dir_all(parent))?;
    }
    let totals = build(&path, percent)?;
    let bytes = ok(fs::metadata(&path))?.len();
    println!(
        "wrote {} at {percent}% scale: {} purchases, {} sales, {} sale payments, {} sale edits, {} stock corrections, {bytes} bytes",
        path.display(),
        totals.purchases,
        totals.sales,
        totals.payments,
        totals.sale_edits,
        totals.stock_corrections,
    );
    Ok(())
}

fn main() {
    if let Err(message) = run() {
        eprintln!("{message}");
        process::exit(1);
    }
}
