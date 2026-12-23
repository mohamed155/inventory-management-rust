#![allow(dead_code)]

pub mod sync;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, Utc};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use inventory_management::dashboard::{figures, LocalClock};
use inventory_management::db::Db;
use inventory_management::purchases::{self, PurchaseFilter, PurchaseListParams};
use inventory_management::sales::{self, SaleFilter, SaleListParams};
use inventory_management::sync::transaction::LoggedTransaction;
use inventory_management::{products, startup::migrate, time};

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Deserialize)]
pub struct Credential {
    pub username: String,
    pub password: String,
    pub role: String,
}

// contacts-golden.json schema: inventoryA/inventoryB, then customers/providers with list `cases`
// (inventoryId, closed params {page, sort, direction, filter}, ordered expectedIds, total),
// per-inventory `pickers` (ordered ids), and existing/missing `lookups`. Params and expectations
// deserialize only to plain strings, numbers, arrays and nulls for use by later domain tests.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGolden {
    pub inventory_a: String,
    pub inventory_b: String,
    pub customers: ContactsGoldenDomain,
    pub providers: ContactsGoldenDomain,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenDomain {
    pub cases: Vec<ContactsGoldenCase>,
    pub pickers: Vec<ContactsGoldenPicker>,
    pub lookups: Vec<ContactsGoldenLookup>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenCase {
    pub inventory_id: String,
    pub params: ContactsGoldenParams,
    pub expected_ids: Vec<String>,
    pub total: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenParams {
    pub page: u32,
    pub sort: Option<String>,
    pub direction: Option<String>,
    pub filter: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenPicker {
    pub inventory_id: String,
    pub expected_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenLookup {
    pub id: String,
    pub expected_id: Option<String>,
}

// products-golden.json schema: inventories (id/name); cases (inventoryId, closed `params` JSON,
// ordered expectedRows with id/totalQuantity, total); per-inventory pickers (ordered productIds and
// batchIds); and dateText containing the exact stored productionDate, expirationDate and createdAt
// text for every batch. Params remain JSON values so product domain tests define their own IPC types.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductsGolden {
    pub inventories: Vec<ProductsGoldenInventory>,
    pub cases: Vec<ProductsGoldenCase>,
    pub pickers: Vec<ProductsGoldenPicker>,
    pub date_text: Vec<ProductsGoldenDateText>,
}

#[derive(Debug, Deserialize)]
pub struct ProductsGoldenInventory {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductsGoldenCase {
    pub inventory_id: String,
    pub params: Value,
    pub expected_rows: Vec<ProductsGoldenRow>,
    pub total: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductsGoldenRow {
    pub id: String,
    pub total_quantity: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductsGoldenPicker {
    pub inventory_id: String,
    pub product_ids: Vec<String>,
    pub batch_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductsGoldenDateText {
    pub id: String,
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
    pub created_at: String,
}

// Purchases golden write-operation script. Read-path golden structures live with that lane.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchasesGoldenOperations {
    pub operations: Vec<PurchasesGoldenOperation>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchasesGoldenOperation {
    pub operation: PurchaseGoldenOperationInput,
    pub product_batches: Vec<PurchaseGoldenBatch>,
    pub purchase_items: Vec<PurchaseGoldenItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseGoldenOperationInput {
    pub action: PurchaseGoldenAction,
    pub purchase_ref: String,
    pub input: Value,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PurchaseGoldenAction {
    Create,
    Edit,
    Delete,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseGoldenBatch {
    pub id: String,
    pub product_id: String,
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
    pub quantity: i32,
    pub created_at: String,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PurchaseGoldenItem {
    pub id: String,
    pub purchase_id: String,
    pub product_id: String,
    pub batch_id: String,
    pub quantity: i32,
    pub unit_price: f64,
}

#[derive(Debug, PartialEq)]
pub struct PurchasesSnapshot {
    pub providers: Vec<Vec<rusqlite::types::Value>>,
    pub products: Vec<Vec<rusqlite::types::Value>>,
    pub batches: Vec<Vec<rusqlite::types::Value>>,
    pub purchases: Vec<Vec<rusqlite::types::Value>>,
    pub items: Vec<Vec<rusqlite::types::Value>>,
}

#[derive(Clone, Copy)]
pub enum PurchaseFixtureTable {
    Provider,
    Product,
    ProductBatch,
    Purchase,
    PurchaseItem,
}

#[derive(Clone, Copy)]
pub enum PurchaseFixtureWrite {
    Insert,
    Update,
    Delete,
}

/// Applies the pending migrations (the upgrade of spec 010 included) to a copy of an Electron fixture,
/// as the app does at startup. Already-applied migrations are skipped.
fn migrate_copy(path: &Path) -> Result<(), String> {
    let connection = Connection::open(path).map_err(|error| error.to_string())?;
    migrate::ensure_bookkeeping(&connection).map_err(|error| error.to_string())?;
    migrate::apply_pending(&connection).map_err(|error| format!("{error:?}"))?;
    Ok(())
}

pub fn purchases_fixture() -> Result<(PathBuf, Db), String> {
    let path = copy_fixture("electron-purchases.db").map_err(|error| error.to_string())?;
    migrate_copy(&path)?;
    let db = Db::open_existing(&path).map_err(|error| format!("{error:?}"))?;
    Ok((path, db))
}

pub fn purchases_golden_operations() -> io::Result<PurchasesGoldenOperations> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("purchases-golden.json");
    let contents = fs::read(path)?;
    serde_json::from_slice(&contents).map_err(io::Error::other)
}

fn snapshot_table(
    connection: &Connection,
    table: &str,
) -> rusqlite::Result<Vec<Vec<rusqlite::types::Value>>> {
    snapshot_columns(connection, table, "*")
}

fn snapshot_columns(
    connection: &Connection,
    table: &str,
    columns: &str,
) -> rusqlite::Result<Vec<Vec<rusqlite::types::Value>>> {
    let mut statement =
        connection.prepare(&format!("SELECT {columns} FROM {table} ORDER BY rowid"))?;
    let column_count = statement.column_count();
    let rows = statement
        .query_map([], |row| {
            (0..column_count)
                .map(|index| row.get(index))
                .collect::<rusqlite::Result<Vec<_>>>()
        })?
        .collect();
    rows
}

pub fn purchases_snapshot(connection: &Connection) -> rusqlite::Result<PurchasesSnapshot> {
    Ok(PurchasesSnapshot {
        providers: snapshot_table(connection, "Provider")?,
        products: snapshot_table(connection, "Product")?,
        batches: snapshot_table(connection, "ProductBatch")?,
        purchases: snapshot_table(connection, "Purchase")?,
        items: snapshot_table(connection, "PurchaseItem")?,
    })
}

pub fn install_purchases_failure_trigger(
    connection: &Connection,
    table: PurchaseFixtureTable,
    operation: PurchaseFixtureWrite,
) -> rusqlite::Result<()> {
    let (table_name, table_key) = match table {
        PurchaseFixtureTable::Provider => ("Provider", "provider"),
        PurchaseFixtureTable::Product => ("Product", "product"),
        PurchaseFixtureTable::ProductBatch => ("ProductBatch", "batch"),
        PurchaseFixtureTable::Purchase => ("Purchase", "purchase"),
        PurchaseFixtureTable::PurchaseItem => ("PurchaseItem", "item"),
    };
    let (operation_name, operation_key) = match operation {
        PurchaseFixtureWrite::Insert => ("INSERT", "insert"),
        PurchaseFixtureWrite::Update => ("UPDATE", "update"),
        PurchaseFixtureWrite::Delete => ("DELETE", "delete"),
    };
    connection.execute_batch(&format!(
        "CREATE TEMP TRIGGER fail_{table_key}_{operation_key} BEFORE {operation_name} ON {table_name} BEGIN SELECT RAISE(ABORT, 'forced purchase fixture failure'); END;"
    ))
}

// Sales (spec 005) fixture helpers. Lanes deserialize the parts of the golden JSON they replay.
#[derive(Debug, PartialEq)]
pub struct SalesSnapshot {
    pub customers: Vec<Vec<rusqlite::types::Value>>,
    pub batches: Vec<Vec<rusqlite::types::Value>>,
    pub sales: Vec<Vec<rusqlite::types::Value>>,
    pub items: Vec<Vec<rusqlite::types::Value>>,
    pub products: Vec<Vec<rusqlite::types::Value>>,
}

#[derive(Clone, Copy)]
pub enum SaleFixtureTable {
    Customer,
    ProductBatch,
    Sale,
    SaleItem,
}

pub fn sales_fixture() -> Result<(PathBuf, Db), String> {
    let path = copy_fixture("electron-sales.db").map_err(|error| error.to_string())?;
    migrate_copy(&path)?;
    let db = Db::open_existing(&path).map_err(|error| format!("{error:?}"))?;
    Ok((path, db))
}

pub fn sales_golden() -> io::Result<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sales-golden.json");
    let contents = fs::read(path)?;
    serde_json::from_slice(&contents).map_err(io::Error::other)
}

// Dashboard (spec 006) helpers. The golden format stays as Value so fixture changes do not
// require test-helper schema edits while the dashboard lanes are being built.
#[derive(Clone, Copy, Debug)]
pub enum DashboardDateForm {
    UtcOffset,
    Zulu,
    SqliteText,
    IntegerMilliseconds,
}

#[derive(Clone, Copy, Debug)]
pub struct DashboardItem<'a> {
    pub id: &'a str,
    pub product_id: &'a str,
    pub batch_id: &'a str,
    pub quantity: i32,
    pub unit_price: f64,
}

const DASHBOARD_TEST_TIME: &str = "2026-01-02T03:04:05.000+00:00";

pub fn dashboard_fresh_db() -> Result<(PathBuf, Db), String> {
    let path = temp_dir()
        .map_err(|error| error.to_string())?
        .join("dashboard-empty.db");
    let connection = Connection::open(&path).map_err(|error| error.to_string())?;
    migrate::ensure_bookkeeping(&connection).map_err(|error| error.to_string())?;
    migrate::apply_pending(&connection).map_err(|error| format!("{error:?}"))?;
    drop(connection);
    let db = Db::open_existing(&path).map_err(|error| format!("{error:?}"))?;
    Ok((path, db))
}

pub fn dashboard_fixture() -> Result<(PathBuf, Db), String> {
    let path = copy_fixture("electron-dashboard.db").map_err(|error| error.to_string())?;
    migrate_copy(&path)?;
    let db = Db::open_existing(&path).map_err(|error| format!("{error:?}"))?;
    Ok((path, db))
}

pub fn dashboard_golden() -> io::Result<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("dashboard-golden.json");
    let contents = fs::read(path)?;
    serde_json::from_slice(&contents).map_err(io::Error::other)
}

pub fn dashboard_clock_with_offset(today: NaiveDate, offset_seconds: i32) -> LocalClock {
    let offset = FixedOffset::east_opt(offset_seconds);
    LocalClock::new(today, move |instant| match offset {
        Some(offset) => instant.with_timezone(&offset),
        None => instant.fixed_offset(),
    })
}

pub fn dashboard_clock_two_season(today: NaiveDate) -> LocalClock {
    LocalClock::new(today, |instant| {
        let offset_seconds = if (4..=10).contains(&instant.month()) {
            3 * 60 * 60
        } else {
            2 * 60 * 60
        };
        match FixedOffset::east_opt(offset_seconds) {
            Some(offset) => instant.with_timezone(&offset),
            None => instant.fixed_offset(),
        }
    })
}

pub fn dashboard_date_value(instant: DateTime<Utc>, form: DashboardDateForm) -> SqlValue {
    match form {
        DashboardDateForm::UtcOffset => SqlValue::Text(time::now_db(instant)),
        DashboardDateForm::Zulu => SqlValue::Text(time::to_bridge(instant)),
        DashboardDateForm::SqliteText => {
            SqlValue::Text(instant.format("%Y-%m-%d %H:%M:%S%.3f").to_string())
        }
        DashboardDateForm::IntegerMilliseconds => SqlValue::Integer(instant.timestamp_millis()),
    }
}

/// Runs a test's setup writes as one logged change (spec 011, research R15). An error from `write`
/// rolls everything back and is returned unchanged.
///
/// The change is marked as a starting one, as for data from before the upgrade. Readable ids and old
/// values pass only while the database holds no ordinary change (a leading starting change); a later
/// seed needs UUIDs and current values.
///
/// The connection must be idle, migrated and in capture mode `none`.
pub fn seed<T>(
    connection: &Connection,
    write: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    let failed = |error| rusqlite::Error::ToSqlConversionFailure(format!("{error:?}").into());
    let transaction = LoggedTransaction::begin_before_upgrade(connection).map_err(failed)?;
    let value = write(&transaction)?;
    transaction.commit().map_err(failed)?;
    Ok(value)
}

/// [`seed`] for the `seed_dashboard_*` helpers. Some tests call them where no change can be started:
/// inside their own transaction, with the capture mode already set, or on a database from before the
/// change log. There the writes run directly, under whatever the test set up.
fn seed_where_possible(
    connection: &Connection,
    write: impl FnOnce(&Connection) -> rusqlite::Result<()>,
) -> rusqlite::Result<()> {
    let has_change_log = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'SyncState')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    let idle = connection.is_autocommit()
        && has_change_log
        && connection.query_row("SELECT mode = 'none' FROM SyncState", [], |row| {
            row.get::<_, bool>(0)
        })?;
    if idle {
        seed(connection, write)
    } else {
        write(connection)
    }
}

pub fn seed_dashboard_inventory(
    connection: &Connection,
    id: &str,
    name: &str,
) -> rusqlite::Result<()> {
    seed_where_possible(connection, |connection| {
        connection.execute(
        "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?3) ON CONFLICT(id) DO UPDATE SET name=excluded.name, updatedAt=excluded.updatedAt",
        params![id, name, DASHBOARD_TEST_TIME],
    )?;
        Ok(())
    })
}

pub fn seed_dashboard_user(connection: &Connection, id: &str) -> rusqlite::Result<()> {
    seed_where_possible(connection, |connection| {
        connection.execute(
        "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, 'Dashboard', 'Test User', ?1, 'fixture-only', 'admin', ?2, ?2) ON CONFLICT(id) DO NOTHING",
        params![id, DASHBOARD_TEST_TIME],
    )?;
        Ok(())
    })
}

pub fn seed_dashboard_product(
    connection: &Connection,
    id: &str,
    name: &str,
    inventory_id: &str,
    unit_price: f64,
) -> rusqlite::Result<()> {
    seed_where_possible(connection, |connection| {
        connection.execute(
        "INSERT INTO Product (id, name, description, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, NULL, ?3, 1, ?4, ?5, ?5)",
        params![id, name, unit_price, inventory_id, DASHBOARD_TEST_TIME],
    )?;
        Ok(())
    })
}

pub fn seed_dashboard_batch(
    connection: &Connection,
    id: &str,
    product_id: &str,
    expiration: Option<(DateTime<Utc>, DashboardDateForm)>,
    quantity: i32,
) -> rusqlite::Result<()> {
    let expiration = expiration.map(|(date, form)| dashboard_date_value(date, form));
    seed_where_possible(connection, |connection| {
        connection.execute(
        "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES (?1, ?2, NULL, ?3, ?4, ?5)",
        params![id, product_id, expiration, quantity, DASHBOARD_TEST_TIME],
    )?;
        Ok(())
    })
}

pub fn seed_dashboard_customer(
    connection: &Connection,
    id: &str,
    inventory_id: &str,
    firstname: &str,
    lastname: &str,
    phone: Option<&str>,
) -> rusqlite::Result<()> {
    seed_where_possible(connection, |connection| {
        connection.execute(
        "INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?6)",
        params![id, firstname, lastname, phone, inventory_id, DASHBOARD_TEST_TIME],
    )?;
        Ok(())
    })
}

pub fn seed_dashboard_provider(
    connection: &Connection,
    id: &str,
    inventory_id: &str,
    name: &str,
    phone: Option<&str>,
) -> rusqlite::Result<()> {
    seed_where_possible(connection, |connection| {
        connection.execute(
        "INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?5)",
        params![id, name, phone, inventory_id, DASHBOARD_TEST_TIME],
    )?;
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
pub fn seed_dashboard_purchase(
    connection: &Connection,
    id: &str,
    user_id: &str,
    provider_id: &str,
    inventory_id: &str,
    date: DateTime<Utc>,
    date_form: DashboardDateForm,
    pay_due_date: DateTime<Utc>,
    pay_due_date_form: DashboardDateForm,
    paid_amount: f64,
    discount: f64,
    items: &[DashboardItem<'_>],
) -> rusqlite::Result<()> {
    seed_where_possible(connection, |connection| {
        connection.execute(
        "INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![id, user_id, provider_id, inventory_id, paid_amount, discount, dashboard_date_value(date, date_form), dashboard_date_value(pay_due_date, pay_due_date_form), DASHBOARD_TEST_TIME],
    )?;
        for item in items {
            connection.execute(
            "INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![item.id, id, item.product_id, item.batch_id, item.quantity, item.unit_price],
        )?;
        }
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
pub fn seed_dashboard_sale(
    connection: &Connection,
    id: &str,
    user_id: &str,
    customer_id: &str,
    inventory_id: &str,
    date: DateTime<Utc>,
    date_form: DashboardDateForm,
    pay_due_date: DateTime<Utc>,
    pay_due_date_form: DashboardDateForm,
    paid_amount: f64,
    discount: f64,
    items: &[DashboardItem<'_>],
) -> rusqlite::Result<()> {
    seed_where_possible(connection, |connection| {
        connection.execute(
        "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![id, user_id, customer_id, inventory_id, paid_amount, discount, dashboard_date_value(date, date_form), dashboard_date_value(pay_due_date, pay_due_date_form), DASHBOARD_TEST_TIME],
    )?;
        for item in items {
            connection.execute(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![item.id, id, item.product_id, item.batch_id, item.quantity, item.unit_price],
        )?;
        }
        Ok(())
    })
}

pub fn sales_snapshot(connection: &Connection) -> rusqlite::Result<SalesSnapshot> {
    Ok(SalesSnapshot {
        customers: snapshot_table(connection, "Customer")?,
        batches: snapshot_table(connection, "ProductBatch")?,
        sales: snapshot_table(connection, "Sale")?,
        items: snapshot_table(connection, "SaleItem")?,
        products: snapshot_table(connection, "Product")?,
    })
}

pub fn install_sales_failure_trigger(
    connection: &Connection,
    table: SaleFixtureTable,
    operation: PurchaseFixtureWrite,
) -> rusqlite::Result<()> {
    let (table_name, table_key) = match table {
        SaleFixtureTable::Customer => ("Customer", "customer"),
        SaleFixtureTable::ProductBatch => ("ProductBatch", "batch"),
        SaleFixtureTable::Sale => ("Sale", "sale"),
        SaleFixtureTable::SaleItem => ("SaleItem", "item"),
    };
    let (operation_name, operation_key) = match operation {
        PurchaseFixtureWrite::Insert => ("INSERT", "insert"),
        PurchaseFixtureWrite::Update => ("UPDATE", "update"),
        PurchaseFixtureWrite::Delete => ("DELETE", "delete"),
    };
    connection.execute_batch(&format!(
        "CREATE TEMP TRIGGER fail_sale_{table_key}_{operation_key} BEFORE {operation_name} ON {table_name} BEGIN SELECT RAISE(ABORT, 'forced sales fixture failure'); END;"
    ))
}

#[derive(Clone, Copy)]
pub enum ProductFixtureTable {
    Product,
    ProductBatch,
}

#[derive(Clone, Copy)]
pub enum ProductFixtureWrite {
    Insert,
    Update,
}

pub fn products_fixture() -> Result<(PathBuf, Db), String> {
    let path = copy_fixture("electron-products.db").map_err(|error| error.to_string())?;
    migrate_copy(&path)?;
    let db = Db::open_existing(&path).map_err(|error| format!("{error:?}"))?;
    Ok((path, db))
}

pub fn products_golden() -> io::Result<ProductsGolden> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("products-golden.json");
    let contents = fs::read(path)?;
    serde_json::from_slice(&contents).map_err(io::Error::other)
}

pub fn install_products_failure_trigger(
    connection: &Connection,
    table: ProductFixtureTable,
    operation: ProductFixtureWrite,
) -> rusqlite::Result<()> {
    let (table_name, operation_name, trigger_name) = match (table, operation) {
        (ProductFixtureTable::Product, ProductFixtureWrite::Insert) => {
            ("Product", "INSERT", "fail_product_insert")
        }
        (ProductFixtureTable::Product, ProductFixtureWrite::Update) => {
            ("Product", "UPDATE", "fail_product_update")
        }
        (ProductFixtureTable::ProductBatch, ProductFixtureWrite::Insert) => {
            ("ProductBatch", "INSERT", "fail_batch_insert")
        }
        (ProductFixtureTable::ProductBatch, ProductFixtureWrite::Update) => {
            ("ProductBatch", "UPDATE", "fail_batch_update")
        }
    };
    connection.execute_batch(&format!(
        "CREATE TEMP TRIGGER {trigger_name} BEFORE {operation_name} ON {table_name} BEGIN SELECT RAISE(ABORT, 'forced fixture failure'); END;"
    ))
}

pub fn contacts_fixture() -> Result<(PathBuf, Db), String> {
    let path = copy_fixture("electron-contacts.db").map_err(|error| error.to_string())?;
    migrate_copy(&path)?;
    let db = Db::open_existing(&path).map_err(|error| format!("{error:?}"))?;
    Ok((path, db))
}

pub fn contacts_golden() -> io::Result<ContactsGolden> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("contacts-golden.json");
    let contents = fs::read(path)?;
    serde_json::from_slice(&contents).map_err(io::Error::other)
}

pub fn temp_dir() -> io::Result<PathBuf> {
    let root = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    loop {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!(
            "inventory-management-tests-{}-{nanos}-{counter}",
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

pub fn copy_fixture(name: &str) -> io::Result<PathBuf> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name);
    let destination = temp_dir()?.join(name);
    fs::copy(source, &destination)?;
    Ok(destination)
}

pub fn sha256(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub fn dump(path: &Path) -> rusqlite::Result<String> {
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut schema =
        connection.prepare("SELECT name, type, sql FROM sqlite_master ORDER BY name, type, sql")?;
    let schema_rows = schema
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut output = String::new();
    for (name, object_type, sql) in schema_rows {
        output.push_str(&format!("SCHEMA {name} | {object_type} | {sql:?}\n"));
    }

    let mut tables = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let names = tables
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for table in names {
        output.push_str(&format!("TABLE {table}\n"));
        let sql = format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""));
        let mut statement = connection.prepare(&sql)?;
        let column_count = statement.column_count();
        let rows = statement.query_map([], |row| {
            let values = (0..column_count)
                .map(|index| row.get::<_, rusqlite::types::Value>(index))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(format!("{values:?}"))
        })?;
        for row in rows {
            output.push_str(&row?);
            output.push('\n');
        }
    }
    Ok(output)
}

pub fn table_counts(path: &Path) -> rusqlite::Result<BTreeMap<String, i64>> {
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut tables = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let names = tables
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    names
        .into_iter()
        .map(|table| {
            let sql = format!("SELECT count(*) FROM \"{}\"", table.replace('"', "\"\""));
            let count = connection.query_row(&sql, [], |row| row.get(0))?;
            Ok((table, count))
        })
        .collect()
}

pub fn credentials() -> io::Result<Vec<Credential>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("credentials.json");
    let contents = fs::read(path)?;
    serde_json::from_slice(&contents).map_err(io::Error::other)
}

/// One row of an append-only ledger (`StockMovement` or `Payment`), with the parent it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct LedgerRecord {
    /// `ProductBatch` for a movement; `Sale` or `Purchase` for a payment.
    pub parent_table: &'static str,
    pub parent_id: String,
    /// Every column in table order, so any edit to the row shows up as a difference.
    pub values: Vec<SqlValue>,
}

/// Every stock movement and payment row by id, as it was when the snapshot was taken.
#[derive(Clone, Debug, PartialEq)]
pub struct LedgerSnapshot {
    pub movements: BTreeMap<String, LedgerRecord>,
    pub payments: BTreeMap<String, LedgerRecord>,
}

type LedgerParentOf = fn(&rusqlite::Row<'_>) -> rusqlite::Result<(&'static str, String)>;

fn ledger_rows(
    connection: &Connection,
    table: &str,
    parent_of: LedgerParentOf,
) -> rusqlite::Result<BTreeMap<String, LedgerRecord>> {
    let mut statement = connection.prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"))?;
    let column_count = statement.column_count();
    let rows = statement.query_map([], |row| {
        let id: String = row.get("id")?;
        let (parent_table, parent_id) = parent_of(row)?;
        let values = (0..column_count)
            .map(|index| row.get::<_, SqlValue>(index))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((
            id,
            LedgerRecord {
                parent_table,
                parent_id,
                values,
            },
        ))
    })?;
    rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()
}

/// Snapshots every `StockMovement` and `Payment` row, for a later [`assert_ledger_append_only`].
pub fn ledger_snapshot(connection: &Connection) -> rusqlite::Result<LedgerSnapshot> {
    Ok(LedgerSnapshot {
        movements: ledger_rows(connection, "StockMovement", |row| {
            Ok(("ProductBatch", row.get::<_, String>("batchId")?))
        })?,
        payments: ledger_rows(connection, "Payment", |row| {
            let sale_id: Option<String> = row.get("saleId")?;
            match sale_id {
                Some(id) => Ok(("Sale", id)),
                None => Ok(("Purchase", row.get::<_, String>("purchaseId")?)),
            }
        })?,
    })
}

fn parent_exists(connection: &Connection, table: &str, id: &str) -> rusqlite::Result<bool> {
    connection.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM \"{table}\" WHERE id = ?1)"),
        [id],
        |row| row.get(0),
    )
}

fn assert_rows_kept(
    connection: &Connection,
    label: &str,
    before: &BTreeMap<String, LedgerRecord>,
    after: &BTreeMap<String, LedgerRecord>,
) -> rusqlite::Result<()> {
    for (id, record) in before {
        match after.get(id) {
            Some(current) => assert_eq!(current, record, "{label} {id} was changed"),
            None => assert!(
                !parent_exists(connection, record.parent_table, &record.parent_id)?,
                "{label} {id} was deleted while its {} still exists",
                record.parent_table
            ),
        }
    }
    Ok(())
}

/// Invariant 4 (data-model.md): every movement and payment that was in `before` is still there
/// and unchanged, unless its batch, sale or purchase was deleted (which cascades to it). New rows
/// may be added.
pub fn assert_ledger_append_only(
    connection: &Connection,
    before: &LedgerSnapshot,
) -> rusqlite::Result<()> {
    let after = ledger_snapshot(connection)?;
    assert_rows_kept(
        connection,
        "StockMovement",
        &before.movements,
        &after.movements,
    )?;
    assert_rows_kept(connection, "Payment", &before.payments, &after.payments)
}

/// Checks the invariants of data-model.md ("Invariants") against the current database:
/// 1. each batch's quantity equals the sum of its stock movements;
/// 2. each sale's and purchase's `round(paidAmount * 100)` equals the sum of its payment cents;
/// 3. no batch is below 0 unless it has an open `negative_stock` issue, and such a batch never went
///    lower than its value after the upgrade (the balance of its `beforeUpgrade` movements).
///
/// Invariant 4 (append-only) needs an earlier snapshot; see [`assert_ledger_append_only`].
/// Database read errors are returned; a broken invariant panics with the record that broke it.
pub fn assert_ledger_consistent(connection: &Connection) -> rusqlite::Result<()> {
    let batches = connection
        .prepare(
            "SELECT b.id, b.quantity,
                    COALESCE((SELECT SUM(m.change) FROM StockMovement m WHERE m.batchId = b.id), 0)
             FROM ProductBatch b ORDER BY b.id",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, quantity, ledger_sum) in &batches {
        assert_eq!(
            quantity, ledger_sum,
            "batch {id}: quantity must equal the sum of its stock movements"
        );
    }

    for (table, column) in [("Sale", "saleId"), ("Purchase", "purchaseId")] {
        let sql = format!(
            "SELECT t.id, CAST(ROUND(t.paidAmount * 100) AS INTEGER),
                    COALESCE((SELECT SUM(p.amountCents) FROM Payment p WHERE p.{column} = t.id), 0)
             FROM \"{table}\" t ORDER BY t.id"
        );
        let rows = connection
            .prepare(&sql)?
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, paid_cents, payment_sum) in &rows {
            assert_eq!(
                paid_cents, payment_sum,
                "{table} {id}: round(paidAmount * 100) must equal the sum of its payments"
            );
        }
    }

    let uncovered = connection
        .prepare(
            "SELECT b.id, b.quantity FROM ProductBatch b
             WHERE b.quantity < 0 AND NOT EXISTS (
                 SELECT 1 FROM DataIssue d
                 WHERE d.kind = 'negative_stock' AND d.batchId = b.id AND d.resolvedAt IS NULL)",
        )?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert!(
        uncovered.is_empty(),
        "batches below 0 without an open negative_stock issue: {uncovered:?}"
    );

    let mut movements_by_batch: BTreeMap<String, Vec<(i64, bool)>> = BTreeMap::new();
    let rows = connection
        .prepare(
            "SELECT batchId, change, beforeUpgrade FROM StockMovement
             WHERE batchId IN (
                 SELECT batchId FROM DataIssue WHERE kind = 'negative_stock' AND resolvedAt IS NULL)
             ORDER BY batchId, rowid",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (batch_id, change, before_upgrade) in rows {
        movements_by_batch
            .entry(batch_id)
            .or_default()
            .push((change, before_upgrade));
    }
    for (batch_id, movements) in &movements_by_batch {
        let value_after_upgrade: i64 = movements
            .iter()
            .filter(|(_, before_upgrade)| *before_upgrade)
            .map(|(change, _)| change)
            .sum();
        let mut balance = 0;
        for (change, before_upgrade) in movements {
            balance += change;
            if !before_upgrade {
                assert!(
                    balance >= value_after_upgrade,
                    "batch {batch_id} went to {balance}, below its value after the upgrade ({value_after_upgrade})"
                );
            }
        }
    }
    Ok(())
}

// Spec 010 story 4: the upgrade must leave every stored figure unchanged. These helpers bring a copy
// to the state an existing database is in before the upgrade, snapshot what must not change, and
// compare the snapshots after the upgrade.

/// The spec 010 migration, the last embedded one (research R8).
pub const STOCK_PAYMENT_MIGRATION: &str = "20261221000000_stock_payment_history";

/// Tables the upgrade must not change at all: its backfill only adds rows to the new tables.
const UPGRADE_TABLES: [&str; 10] = [
    "Inventory",
    "User",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Sale",
    "SaleItem",
    "Purchase",
    "PurchaseItem",
];

fn app_error<E: std::fmt::Debug>(error: E) -> String {
    format!("{error:?}")
}

/// Applies every embedded migration before spec 010's, after the recovery rule startup applies, so
/// the copy is in the state an existing user's database is in before the upgrade.
pub fn migrate_to_before_upgrade(connection: &Connection) -> Result<(), String> {
    migrate::ensure_bookkeeping(connection).map_err(app_error)?;
    migrate::apply_recovery_rule(connection).map_err(app_error)?;
    for (name, sql) in migrate::MIGRATIONS {
        if *name == STOCK_PAYMENT_MIGRATION {
            break;
        }
        if migrate::pending(connection)
            .map_err(app_error)?
            .contains(name)
        {
            migrate::apply_migration(connection, name, sql).map_err(app_error)?;
        }
    }
    Ok(())
}

/// Applies the pending migrations to a copy prepared by [`migrate_to_before_upgrade`], as startup
/// does, and checks that spec 010's is the first of them.
pub fn apply_stock_payment_upgrade(connection: &Connection) -> Result<(), String> {
    let pending = migrate::pending(connection).map_err(app_error)?;
    if pending.first() != Some(&STOCK_PAYMENT_MIGRATION) {
        return Err(format!(
            "expected the upgrade to be pending first, found {pending:?}"
        ));
    }
    migrate::apply_pending(connection).map_err(app_error)
}

/// What an upgrade must not change: the raw rows of every existing table, and the figures computed
/// from them (dashboard, overdue and low-stock lists, every page of the sales and purchases lists,
/// and the batch list). Compared as JSON so a difference prints readably.
#[derive(Debug, PartialEq)]
pub struct UpgradeFigures {
    pub tables: BTreeMap<&'static str, Vec<Vec<SqlValue>>>,
    pub figures: Value,
}

/// Fixed "today" for the overdue and upcoming figures, so both snapshots use the same clock.
const UPGRADE_CHECK_DATE: (i32, u32, u32) = (2026, 12, 21);

/// Reads the figures of an upgrade check, before or after the upgrade.
///
/// Before the upgrade there is no `DataIssue` table, but the list queries read it for their
/// `hasIssue` flag. A temporary view of the same name with no rows answers those reads with "no
/// issue" for the duration of this call, and the flag is removed from every row anyway, so the
/// figures are read exactly as they are on the old schema.
pub fn upgrade_figures(connection: &Connection) -> Result<UpgradeFigures, String> {
    let has_table: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'DataIssue'",
            [],
            |row| row.get(0),
        )
        .map_err(app_error)?;
    if has_table == 1 {
        return upgrade_figures_inner(connection);
    }
    connection
        .execute_batch(
            "CREATE TEMP VIEW DataIssue AS SELECT NULL AS kind, NULL AS batchId, NULL AS saleId, \
             NULL AS purchaseId, NULL AS resolvedAt WHERE 0",
        )
        .map_err(app_error)?;
    let figures = upgrade_figures_inner(connection);
    connection
        .execute_batch("DROP VIEW temp.DataIssue")
        .map_err(app_error)?;
    figures
}

fn upgrade_figures_inner(connection: &Connection) -> Result<UpgradeFigures, String> {
    let mut tables = BTreeMap::new();
    for table in UPGRADE_TABLES {
        // Spec 011 adds an empty `Inventory.currency` column; the columns that existed before are compared.
        let columns = if table == "Inventory" {
            "id, name, createdAt, updatedAt"
        } else {
            "*"
        };
        tables.insert(
            table,
            snapshot_columns(connection, table, columns).map_err(app_error)?,
        );
    }
    let (year, month, day) = UPGRADE_CHECK_DATE;
    let today = NaiveDate::from_ymd_opt(year, month, day).expect("fixed check date is valid");
    let clock = dashboard_clock_with_offset(today, 0);

    let inventory_ids = connection
        .prepare("SELECT id FROM Inventory ORDER BY id")
        .map_err(app_error)?
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(app_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(app_error)?;

    let mut inventories = Vec::new();
    for id in &inventory_ids {
        inventories.push(json!({
            "inventory": id,
            "totalSales": figures::total_sales_amount(connection, id).map_err(app_error)?,
            "totalPurchases": figures::total_purchases_amount(connection, id).map_err(app_error)?,
            "totalProfit": figures::total_profit(connection, id).map_err(app_error)?,
            "dueFromCustomers": figures::due_from_customers(connection, id).map_err(app_error)?,
            "dueToProviders": figures::due_to_providers(connection, id).map_err(app_error)?,
            "lowStock": figures::low_stock_products(connection, id, 5.0).map_err(app_error)?,
            "overdue": figures::all_overdue_payments(connection, id, &clock).map_err(app_error)?,
            "upcomingCustomers": figures::top_upcoming_paying_customers(connection, id, &clock).map_err(app_error)?,
            "upcomingProviders": figures::top_upcoming_paying_providers(connection, id, &clock).map_err(app_error)?,
            "sales": all_sale_pages(connection, id)?,
            "purchases": all_purchase_pages(connection, id)?,
            "batches": products::repo::list_batches(connection, id)
                .map_err(app_error)?
                .into_iter()
                .map(list_row_figures)
                .collect::<Result<Vec<Value>, String>>()?,
        }));
    }
    Ok(UpgradeFigures {
        tables,
        figures: json!({ "inventories": inventories }),
    })
}

fn all_sale_pages(connection: &Connection, inventory_id: &str) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    let mut page = 1;
    loop {
        let params = SaleListParams {
            page,
            sort: None,
            direction: None,
            filter: SaleFilter::default(),
        };
        let result =
            sales::list::list_paginated(connection, inventory_id, &params).map_err(app_error)?;
        let fetched = result.data.len();
        for row in result.data {
            rows.push(list_row_figures(row)?);
        }
        if fetched == 0 || rows.len() >= usize::try_from(result.total).unwrap_or(0) {
            return Ok(rows);
        }
        page += 1;
    }
}

/// A list row as JSON, without `hasIssue` (spec 010 story 4, T043): a flag about data issues, not a
/// stored or displayed figure, so the upgrade comparison ignores it.
fn list_row_figures(row: impl serde::Serialize) -> Result<Value, String> {
    let mut value = serde_json::to_value(row).map_err(app_error)?;
    if let Value::Object(fields) = &mut value {
        fields.remove("hasIssue");
    }
    Ok(value)
}

fn all_purchase_pages(connection: &Connection, inventory_id: &str) -> Result<Vec<Value>, String> {
    let mut rows = Vec::new();
    let mut page = 1;
    loop {
        let params = PurchaseListParams {
            page,
            sort: None,
            direction: None,
            filter: PurchaseFilter::default(),
        };
        let result = purchases::list::list_paginated(connection, inventory_id, &params)
            .map_err(app_error)?;
        let fetched = result.data.len();
        for row in result.data {
            rows.push(list_row_figures(row)?);
        }
        if fetched == 0 || rows.len() >= usize::try_from(result.total).unwrap_or(0) {
            return Ok(rows);
        }
        page += 1;
    }
}

/// Differences between two upgrade snapshots, one readable line each; empty when nothing changed.
pub fn upgrade_differences(before: &UpgradeFigures, after: &UpgradeFigures) -> Vec<String> {
    let mut differences = Vec::new();
    for (table, rows) in &before.tables {
        let after_rows = after.tables.get(table);
        let count = rows.len().max(after_rows.map_or(0, Vec::len));
        for index in 0..count {
            let before_row = rows.get(index);
            let after_row = after_rows.and_then(|list| list.get(index));
            if before_row != after_row {
                differences.push(format!(
                    "{table} row {index}: {before_row:?} became {after_row:?}"
                ));
            }
        }
    }
    diff_json("figures", &before.figures, &after.figures, &mut differences);
    differences
}

fn diff_json(path: &str, before: &Value, after: &Value, out: &mut Vec<String>) {
    match (before, after) {
        (Value::Object(left), Value::Object(right)) => {
            let keys = left.keys().chain(right.keys()).collect::<BTreeSet<_>>();
            for key in keys {
                diff_json(
                    &format!("{path}.{key}"),
                    left.get(key).unwrap_or(&Value::Null),
                    right.get(key).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => {
            for (index, (left, right)) in left.iter().zip(right).enumerate() {
                diff_json(&format!("{path}[{index}]"), left, right, out);
            }
        }
        _ if before != after => out.push(format!("{path}: {before} became {after}")),
        _ => {}
    }
}
