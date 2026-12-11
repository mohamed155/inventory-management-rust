#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, Utc};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use inventory_management::dashboard::LocalClock;
use inventory_management::db::Db;
use inventory_management::{startup::migrate, time};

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

pub fn purchases_fixture() -> Result<(PathBuf, Db), String> {
    let path = copy_fixture("electron-purchases.db").map_err(|error| error.to_string())?;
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
    let mut statement = connection.prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))?;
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

pub fn seed_dashboard_inventory(
    connection: &Connection,
    id: &str,
    name: &str,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?3) ON CONFLICT(id) DO UPDATE SET name=excluded.name, updatedAt=excluded.updatedAt",
        params![id, name, DASHBOARD_TEST_TIME],
    )?;
    Ok(())
}

pub fn seed_dashboard_user(connection: &Connection, id: &str) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, 'Dashboard', 'Test User', ?1, 'fixture-only', 'admin', ?2, ?2) ON CONFLICT(id) DO NOTHING",
        params![id, DASHBOARD_TEST_TIME],
    )?;
    Ok(())
}

pub fn seed_dashboard_product(
    connection: &Connection,
    id: &str,
    name: &str,
    inventory_id: &str,
    unit_price: f64,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO Product (id, name, description, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, NULL, ?3, 1, ?4, ?5, ?5)",
        params![id, name, unit_price, inventory_id, DASHBOARD_TEST_TIME],
    )?;
    Ok(())
}

pub fn seed_dashboard_batch(
    connection: &Connection,
    id: &str,
    product_id: &str,
    expiration: Option<(DateTime<Utc>, DashboardDateForm)>,
    quantity: i32,
) -> rusqlite::Result<()> {
    let expiration = expiration.map(|(date, form)| dashboard_date_value(date, form));
    connection.execute(
        "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES (?1, ?2, NULL, ?3, ?4, ?5)",
        params![id, product_id, expiration, quantity, DASHBOARD_TEST_TIME],
    )?;
    Ok(())
}

pub fn seed_dashboard_customer(
    connection: &Connection,
    id: &str,
    inventory_id: &str,
    firstname: &str,
    lastname: &str,
    phone: Option<&str>,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?6)",
        params![id, firstname, lastname, phone, inventory_id, DASHBOARD_TEST_TIME],
    )?;
    Ok(())
}

pub fn seed_dashboard_provider(
    connection: &Connection,
    id: &str,
    inventory_id: &str,
    name: &str,
    phone: Option<&str>,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?5)",
        params![id, name, phone, inventory_id, DASHBOARD_TEST_TIME],
    )?;
    Ok(())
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
