#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T036 and T037: several databases that write offline and exchange their changes.
//!
//! - A [`Replica`] is one database in a folder of its own, removed with it. It derefs to its
//!   connection, so the app's repository functions write to it directly.
//! - [`Shop::open`] makes a user, a customer, a provider and a product with stock through the log.
//! - [`Replica::write_at`] and [`Replica::edit_at`] write with a chosen wall time.
//! - [`Replica::pull`] and [`converge`] exchange as the app will. [`Replica::lines`], [`set_of`] and
//!   [`Replica::receive`] deliver any subset, in any order.
//! - [`assert_converged`] compares databases and checks each one.
//! - A [`World`] (spec 012) is 2 or 3 databases with two inventories and an admin and an assistant for
//!   each database. It has one builder for each conflict type.
//!
//! Failure messages name tables and columns. The values are test data.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::path::PathBuf;

use chrono::{TimeZone, Utc};
use rusqlite::types::Value;
use rusqlite::{params, Connection};

use inventory_management::conflicts::{FigureChange, ResolutionPreview, SideValue};
use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::error::AppError;
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::providers::{repo as providers, ProviderInput};
use inventory_management::purchases::{write as purchase_write, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::{
    write as sale_write, SaleInput, SaleLineInput, SalePaymentInput,
};
use inventory_management::startup::migrate;
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::sync::clock::TimeSource;
use inventory_management::sync::conflicts::{self, FieldChoice, Resolution};
use inventory_management::sync::format::{compress, stored_bytes, v2, Change};
use inventory_management::sync::identity;
use inventory_management::sync::receive::{missing_for, receive, summary, ReceiveReport, Summary};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::sync::transaction::LoggedTransaction;
use inventory_management::sync::validate::check_local;
use inventory_management::time;

/// The built-in inventory every new install has.
pub const INVENTORY: &str = "default";
/// The unit price of every product. Purchases use it too, so they never change a price by accident.
pub const PRICE: f64 = 2.0;
/// The starting stock of a [`Shop`] product: more than the sales of any test.
pub const STOCK: i32 = 100;
pub const DAY_MS: i64 = 86_400_000;

const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// The stored text of a wall time, as `updatedAt` holds it.
pub fn db_time(ms: i64) -> String {
    time::now_db(Utc.timestamp_millis_opt(ms).unwrap())
}

struct At(i64);

impl TimeSource for At {
    fn now_ms(&self) -> i64 {
        self.0
    }
}

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One database. Fields drop in this order, so the file is closed before its folder goes.
pub struct Replica {
    connection: Connection,
    folder: Folder,
}

impl Deref for Replica {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.connection
    }
}

impl Replica {
    fn in_folder(folder: Folder) -> Self {
        let connection = Connection::open(folder.0.join("app.db")).unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        Self { connection, folder }
    }

    /// A migrated database with no data: a new install.
    pub fn new_install() -> Self {
        let replica = Self::in_folder(Folder(crate::common::temp_dir().unwrap()));
        replica.migrate_pending();
        replica
    }

    /// A database that held `old_data` before spec 010, then was upgraded. It has a dataset ID and
    /// starting changes.
    pub fn upgraded(old_data: &str) -> Self {
        let replica = Self::in_folder(Folder(crate::common::temp_dir().unwrap()));
        // The old schema is built with foreign keys off, as the migration runner leaves it.
        replica.pragma_update(None, "foreign_keys", "OFF").unwrap();
        crate::common::migrate_to_before_upgrade(&replica).unwrap();
        replica.execute_batch(old_data).unwrap();
        replica.migrate_pending();
        replica
    }

    fn migrate_pending(&self) {
        migrate::ensure_bookkeeping(self).unwrap();
        migrate::apply_pending(self).unwrap();
        self.pragma_update(None, "foreign_keys", "ON").unwrap();
    }

    /// The same database in another folder, with the same device ID. For replaying one starting
    /// point in several orders; a copy and its source must not both write.
    pub fn copy(&self) -> Self {
        let folder = Folder(crate::common::temp_dir().unwrap());
        let path = folder.0.join("app.db");
        self.execute("VACUUM INTO ?1", [path.to_str().unwrap()])
            .unwrap();
        Self::in_folder(folder)
    }

    pub fn path(&self) -> PathBuf {
        self.folder.0.join("app.db")
    }

    /// This device's ID. It has one after its first write.
    pub fn device_id(&self) -> String {
        self.query_row(
            "SELECT d.deviceId FROM DeviceSelf s JOIN Device d ON d.localId = s.device",
            [],
            |row| row.get(0),
        )
        .unwrap()
    }

    pub fn dataset_id(&self) -> Option<String> {
        identity::dataset_id(self).unwrap()
    }

    pub fn count(&self, table: &str) -> i64 {
        self.query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
            row.get(0)
        })
        .unwrap()
    }

    /// The value of one column of one record.
    pub fn value<T: rusqlite::types::FromSql>(&self, table: &str, id: &str, column: &str) -> T {
        self.query_row(
            &format!("SELECT \"{column}\" FROM \"{table}\" WHERE id = ?1"),
            [id],
            |row| row.get(0),
        )
        .unwrap()
    }

    // ---- writing --------------------------------------------------------------------------------

    /// Runs `write` as one change of `user_id`, made at the wall time `at_ms`.
    pub fn write_at<T>(
        &self,
        at_ms: i64,
        user_id: &str,
        write: impl FnOnce(&LoggedTransaction<'_>, &Actor) -> T,
    ) -> T {
        let actor = acting_user(self, user_id).unwrap();
        let time = At(at_ms);
        let transaction = LoggedTransaction::begin_with_time(self, &actor, &time).unwrap();
        let value = write(&transaction, &actor);
        transaction.commit().unwrap();
        value
    }

    /// Sets one column, and `updatedAt` to `at_ms`, as one change. For tables that have `updatedAt`.
    pub fn edit_at(
        &self,
        at_ms: i64,
        user_id: &str,
        table: &str,
        id: &str,
        column: &str,
        value: impl rusqlite::types::ToSql,
    ) {
        self.write_at(at_ms, user_id, |transaction, _| {
            let changed = transaction
                .execute(
                    &format!(
                        "UPDATE \"{table}\" SET \"{column}\" = ?1, updatedAt = ?2 WHERE id = ?3"
                    ),
                    params![value, db_time(at_ms), id],
                )
                .unwrap();
            assert_eq!(changed, 1, "{table} has no such record");
        });
    }

    /// Sells `quantity` units, returning the sale's id.
    pub fn sell(&self, shop: &Shop, quantity: i32) -> String {
        self.sell_to(shop, &shop.customer, quantity)
    }

    pub fn sell_to(&self, shop: &Shop, customer: &str, quantity: i32) -> String {
        self.sell_in(INVENTORY, shop, customer, quantity)
    }

    /// [`Replica::sell_to`] in another inventory, with that inventory's shop.
    pub fn sell_in(&self, inventory: &str, shop: &Shop, customer: &str, quantity: i32) -> String {
        sale_write::create(self, inventory, &sale_of(shop, customer, quantity))
            .unwrap()
            .id
    }

    /// Buys `quantity` units into the shop's batch, returning the purchase's id.
    pub fn buy(&self, shop: &Shop, quantity: i32) -> String {
        purchase_write::create(
            self,
            INVENTORY,
            &PurchaseInput {
                user_id: shop.user.clone(),
                paid_amount: 1.0,
                discount: None,
                date: DATE.to_owned(),
                pay_due_date: DUE_DATE.to_owned(),
                provider_id: Some(shop.provider.clone()),
                provider_name: None,
                provider_phone: None,
                provider_address: None,
                products: vec![PurchaseLineInput {
                    id: Some(shop.product.clone()),
                    name: None,
                    is_expirable: None,
                    quantity,
                    unit_price: PRICE,
                    production_date: None,
                    expiration_date: None,
                }],
            },
        )
        .unwrap()
        .id
    }

    pub fn delete_sale(&self, shop: &Shop, sale: &str) {
        sale_write::delete(self, sale, &shop.user).unwrap();
    }

    pub fn add_customer(&self, shop: &Shop, firstname: &str, phone: Option<&str>) -> String {
        customers::create(
            self,
            INVENTORY,
            &CustomerInput {
                firstname: firstname.to_owned(),
                lastname: "Test".to_owned(),
                phone: phone.map(str::to_owned),
                address: None,
            },
            &shop.user,
        )
        .unwrap()
        .id
    }

    /// Adds a customer with this phone as one change of `user_id`, made at `at_ms`.
    pub fn customer_at(&self, at_ms: i64, user_id: &str, phone: &str) -> String {
        self.customer_in(INVENTORY, at_ms, user_id, Some(phone))
    }

    /// [`Replica::customer_at`] in another inventory.
    pub fn customer_in(
        &self,
        inventory: &str,
        at_ms: i64,
        user_id: &str,
        phone: Option<&str>,
    ) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.write_at(at_ms, user_id, |transaction, _| {
            transaction
                .execute(
                    "INSERT INTO Customer (id, firstname, lastname, phone, inventoryId, createdAt, updatedAt)
                     VALUES (?1, 'Ann', 'Test', ?2, ?3, ?4, ?4)",
                    params![id, phone, inventory, db_time(at_ms)],
                )
                .unwrap();
        });
        id
    }

    /// [`Replica::customer_at`] for a provider.
    pub fn provider_at(&self, at_ms: i64, user_id: &str, phone: &str) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.write_at(at_ms, user_id, |transaction, _| {
            transaction
                .execute(
                    "INSERT INTO Provider (id, name, phone, inventoryId, createdAt, updatedAt)
                     VALUES (?1, 'Mill', ?2, ?3, ?4, ?4)",
                    params![id, phone, INVENTORY, db_time(at_ms)],
                )
                .unwrap();
        });
        id
    }

    /// Adds a user who cannot sign in (the password is not a hash) as one change of `by`.
    pub fn user_at(&self, at_ms: i64, by: &str, username: &str, role: &str) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.write_at(at_ms, by, |transaction, _| {
            transaction
                .execute(
                    "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
                     VALUES (?1, ?2, 'Test', ?2, 'not-a-hash', ?3, ?4, ?4)",
                    params![id, username, role, db_time(at_ms)],
                )
                .unwrap();
        });
        id
    }

    // ---- exchanging -----------------------------------------------------------------------------

    /// The change sets `receiver` is missing from this database.
    pub fn sets_for(&self, receiver: &Replica) -> Vec<Vec<u8>> {
        missing_for(self, &summary(receiver).unwrap()).unwrap()
    }

    /// Every change this database holds, one line each, in agreed order.
    pub fn lines(&self) -> Vec<Vec<u8>> {
        missing_for(self, &Summary::default())
            .unwrap()
            .iter()
            .flat_map(|set| lines_of(set))
            .collect()
    }

    /// The changes this database made itself.
    pub fn own_lines(&self) -> Vec<Vec<u8>> {
        let own = self.device_id();
        self.lines()
            .into_iter()
            .filter(|line| envelope(line)["device"] == own.as_str())
            .collect()
    }

    pub fn try_receive(&self, set: &[u8]) -> Result<ReceiveReport, AppError> {
        receive(self, set)
    }

    pub fn receive(&self, set: &[u8]) -> ReceiveReport {
        self.try_receive(set).expect("receive a change set")
    }

    /// Delivers the given change lines as one set with `from`'s dataset ID.
    pub fn receive_lines(&self, from: &Replica, lines: &[Vec<u8>]) -> ReceiveReport {
        self.receive(&set_of(from.dataset_id().as_deref(), lines))
    }

    /// Receives everything missing from `sender`. The counts of all sets are added up.
    pub fn pull(&self, sender: &Replica) -> ReceiveReport {
        let mut total = ReceiveReport::default();
        for set in sender.sets_for(self) {
            let report = self.receive(&set);
            total.applied += report.applied;
            total.known += report.known;
            total.waiting = report.waiting;
            total.needs_update += report.needs_update;
            total.rejected += report.rejected;
            total.not_stored += report.not_stored;
            total.changed.extend(report.changed);
            total.update_needed = report.update_needed;
        }
        total
    }
}

/// Both directions.
pub fn exchange(one: &Replica, other: &Replica) {
    other.pull(one);
    one.pull(other);
}

/// Exchanges between all pairs until nobody is missing anything.
pub fn converge(replicas: &[&Replica]) {
    for _ in 0..replicas.len() + 2 {
        if replicas
            .iter()
            .all(|from| replicas.iter().all(|to| from.sets_for(to).is_empty()))
        {
            return;
        }
        for from in replicas {
            for to in replicas {
                to.pull(from);
            }
        }
    }
    panic!("the databases still miss changes after repeated exchanges");
}

/// The change lines of a set, without its header, byte for byte.
pub fn lines_of(set: &[u8]) -> Vec<Vec<u8>> {
    set.split(|byte| *byte == b'\n')
        .skip(1)
        .filter(|line| !line.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// A change set holding `lines` (contracts/change-format.md "Change set").
pub fn set_of(dataset_id: Option<&str>, lines: &[Vec<u8>]) -> Vec<u8> {
    let header = serde_json::json!({
        "format": "im-changes",
        "version": 1,
        "datasetId": dataset_id,
        "count": lines.len(),
    });
    let mut set = header.to_string().into_bytes();
    set.push(b'\n');
    for line in lines {
        set.extend_from_slice(line);
        set.push(b'\n');
    }
    set
}

pub fn envelope(line: &[u8]) -> serde_json::Value {
    serde_json::from_slice(line).expect("a change line is JSON")
}

// ---- comparing ----------------------------------------------------------------------------------

/// The tables that must be equal (research R15), the conflicts and the log. Line ids of sales and
/// purchases are left out, and local device numbers become device IDs. Local-only tables,
/// `DataIssue` and `Change.id` are not compared.
const COMPARED: [&str; 22] = [
    "User",
    "Inventory",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Purchase",
    "PurchaseItem",
    "Sale",
    "SaleItem",
    "StockMovement",
    "Payment",
    "BatchBaseline",
    "PaidRemainder",
    "AppliedAmount",
    "FieldHead",
    "Conflict",
    "ConflictPart",
    "Decision",
    "SignInBlock",
    "Change",
    "ChangeTouch",
];

/// One sorted line per row of each compared table.
pub fn snapshot(connection: &Connection) -> Vec<String> {
    let devices: BTreeMap<i64, String> = connection
        .prepare("SELECT localId, deviceId FROM Device")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut lines = Vec::new();
    for table in COMPARED {
        let mut statement = connection
            .prepare(&format!("SELECT * FROM \"{table}\""))
            .unwrap();
        let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
        let mut rows = statement.query([]).unwrap();
        let mut found = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            let mut columns = BTreeMap::new();
            for (index, name) in names.iter().enumerate() {
                if name == "id" && matches!(table, "SaleItem" | "PurchaseItem" | "Change") {
                    continue;
                }
                let value: Value = row.get(index).unwrap();
                let text = match (name.as_str(), &value) {
                    ("device", Value::Integer(local)) => devices[local].clone(),
                    ("payload", Value::Blob(bytes)) => {
                        String::from_utf8_lossy(&stored_bytes(bytes).unwrap()).into_owned()
                    }
                    _ => format!("{value:?}"),
                };
                columns.insert(name.clone(), text);
            }
            found.push(format!("{table} {columns:?}"));
        }
        found.sort();
        lines.extend(found);
    }
    lines
}

/// Invariants 1 to 7 of data-model.md: applied amounts make up every quantity and paid amount, no
/// batch is below zero and its baseline, a device's changes that are not waiting have no gap, a full
/// rebuild changes nothing, nothing refers to a missing record, and no capture is left open.
pub fn assert_invariants(replica: &Replica) {
    let count = |sql: &str| -> i64 { replica.query_row(sql, [], |row| row.get(0)).unwrap() };
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM ProductBatch b WHERE b.quantity <> COALESCE((
                 SELECT SUM(COALESCE(a.applied, m.change)) FROM StockMovement m
                 LEFT JOIN AppliedAmount a ON a.recordId = m.id WHERE m.batchId = b.id), 0)"
        ),
        0,
        "a batch quantity differs from its movements"
    );
    for (table, column) in [("Sale", "saleId"), ("Purchase", "purchaseId")] {
        assert_eq!(
            count(&format!(
                "SELECT COUNT(*) FROM \"{table}\" t WHERE CAST(ROUND(t.paidAmount * 100) AS INTEGER) <>
                     COALESCE((SELECT SUM(COALESCE(a.applied, p.amountCents)) FROM Payment p
                         LEFT JOIN AppliedAmount a ON a.recordId = p.id WHERE p.{column} = t.id), 0)"
            )),
            0,
            "a paid amount of {table} differs from its payments"
        );
    }
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM ProductBatch b WHERE b.quantity < MIN(0, COALESCE(
                 (SELECT l.quantity FROM BatchBaseline l WHERE l.batchId = b.id), 0))"
        ),
        0,
        "a batch is below zero and below its baseline"
    );
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM (SELECT device FROM \"Change\" WHERE status <> 'waiting'
                 GROUP BY device HAVING COUNT(*) <> MAX(seq))"
        ),
        0,
        "a device's changes that are not waiting have a gap"
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0,
        "a row refers to a missing one"
    );
    assert_eq!(count("SELECT COUNT(*) FROM PendingOp"), 0);
    assert_eq!(
        count("SELECT COUNT(*) FROM SyncState WHERE mode = 'none'"),
        1,
        "capture mode was left on"
    );
    let before = compared(replica);
    rebuild_all(replica).expect("rebuild");
    assert_eq!(
        compared(replica),
        before,
        "a full rebuild differs from the incremental state"
    );
}

/// The whole database but the rows of `ReviewCheck`: a local store of results, which data-model.md
/// does not compare. A replay of part of the log leaves an outdated one, which is never read again.
fn compared(replica: &Replica) -> String {
    let mut table = String::new();
    crate::common::dump(&replica.path())
        .unwrap()
        .lines()
        .filter(|line| {
            if let Some(name) = line.strip_prefix("TABLE ") {
                table = name.to_owned();
                return true;
            }
            table != "ReviewCheck"
        })
        .fold(String::new(), |mut kept, line| {
            kept.push_str(line);
            kept.push('\n');
            kept
        })
}

/// Every database holds the same data, conflicts and log, is sound, and misses nothing.
pub fn assert_converged(replicas: &[&Replica]) {
    let first = snapshot(replicas[0]);
    for (index, replica) in replicas.iter().enumerate() {
        assert_invariants(replica);
        let other = snapshot(replica);
        // The sorted rows themselves, so that a row held twice shows.
        assert!(
            first == other,
            "database {index} differs from database 0 ({} and {} rows)\nonly in 0: {:#?}\nonly in {index}: {:#?}",
            first.len(),
            other.len(),
            first.iter().filter(|line| !other.contains(line)).collect::<Vec<_>>(),
            other.iter().filter(|line| !first.contains(line)).collect::<Vec<_>>(),
        );
        for to in replicas {
            assert!(replica.sets_for(to).is_empty(), "a change is missing");
        }
    }
}

// ---- a shop -------------------------------------------------------------------------------------

/// The records a test works with.
#[derive(Clone, Debug)]
pub struct Shop {
    pub user: String,
    pub customer: String,
    pub provider: String,
    pub product: String,
    pub batch: String,
}

impl Shop {
    /// Creates a user named `name`, a customer, a provider and a product with [`STOCK`] units, each
    /// as one change. Two shops need different names.
    pub fn open(replica: &Replica, name: &str) -> Self {
        Self::open_with_stock(replica, name, STOCK)
    }

    /// [`Shop::open`] with a batch of `stock` units.
    pub fn open_with_stock(replica: &Replica, name: &str, stock: i32) -> Self {
        let user = uuid::Uuid::new_v4().to_string();
        let actor = Actor {
            id: user.clone(),
            user_name: name.to_owned(),
            is_admin: true,
        };
        // Written directly: `users::create` hashes the password, which is slow.
        let transaction = LoggedTransaction::begin(replica, &actor).unwrap();
        transaction
            .execute(
                "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
                 VALUES (?1, ?2, 'Test', ?2, 'not-a-hash', 'admin', ?3, ?3)",
                params![user, name, db_time(now_ms())],
            )
            .unwrap();
        transaction.commit().unwrap();

        Self::stock(replica, INVENTORY, &user, name, stock)
    }

    /// A customer, a provider and a product with `stock` units in `inventory`, made by `user`. The
    /// names and phones hold `name`, so it differs between two shops.
    pub fn stock(replica: &Replica, inventory: &str, user: &str, name: &str, stock: i32) -> Self {
        let user = user.to_owned();
        let customer = customers::create(
            replica,
            inventory,
            &CustomerInput {
                firstname: format!("{name}-customer"),
                lastname: "Test".to_owned(),
                phone: Some(format!("{name}-1")),
                address: None,
            },
            &user,
        )
        .unwrap()
        .id;
        let provider = providers::create(
            replica,
            inventory,
            &ProviderInput {
                name: format!("{name}-provider"),
                phone: Some(format!("{name}-2")),
                address: None,
            },
            &user,
        )
        .unwrap()
        .id;
        let batch = products::create(
            replica,
            inventory,
            &ProductBatchInput {
                id: None,
                product_id: None,
                name: Some(format!("{name}-rice")),
                description: None,
                unit_price: Some(PRICE),
                is_expirable: Some(false),
                quantity: stock,
                production_date: None,
                expiration_date: None,
                user_id: user.clone(),
                note: None,
            },
        )
        .unwrap();
        Self {
            user,
            customer,
            provider,
            product: batch.product_id,
            batch: batch.id,
        }
    }

    /// The same records, written by `user`.
    pub fn as_user(&self, user: &str) -> Self {
        Self {
            user: user.to_owned(),
            ..self.clone()
        }
    }
}

pub fn sale_of(shop: &Shop, customer: &str, quantity: i32) -> SaleInput {
    SaleInput {
        user_id: shop.user.clone(),
        paid_amount: 1.0,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: DUE_DATE.to_owned(),
        customer_id: Some(customer.to_owned()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: shop.product.clone(),
            quantity,
            unit_price: PRICE,
        }],
    }
}

// ---- one builder per conflict type (spec 012) ---------------------------------------------------

/// The next write, on any database, gets a later clock than the last one. This holds as long as no
/// write was given a time in the future.
pub fn tick() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

/// Two or three databases that hold the same two inventories. Database `i` is used by `admins[i]` and
/// `assistants[i]`, whom every database knows.
///
/// Each builder makes its own records, has databases 0 and 1 change them offline, database 0 first,
/// brings every database up to date and returns the one new conflict. `inventory` is 0 for the built-in
/// inventory and 1 for the branch. [`World::last_admin`] and [`World::last_inventory`] change what
/// every other builder relies on, so they come last or in a world of their own.
pub struct World {
    pub dbs: Vec<Replica>,
    pub inventories: [String; 2],
    /// The shop of each inventory, written by `admins[0]`.
    pub shops: [Shop; 2],
    pub admins: Vec<String>,
    pub assistants: Vec<String>,
}

/// A conflict a builder made, with what data-model.md says is stored for it.
#[derive(Clone, Debug)]
pub struct Built {
    pub id: String,
    pub kind: &'static str,
    /// The type of the record in `Conflict.scopeId`.
    pub record_type: &'static str,
    pub scope_id: String,
    /// `None` for a conflict about a user.
    pub inventory_id: Option<String>,
}

impl World {
    pub fn new(databases: usize) -> Self {
        assert!((2..=3).contains(&databases));
        let dbs: Vec<Replica> = (0..databases).map(|_| Replica::new_install()).collect();
        let first = &dbs[0];
        let shop = Shop::open(first, "owner");
        let branch = inventories::create(first, "Branch", None, &shop.user)
            .unwrap()
            .id;
        let branch_shop = Shop::stock(first, &branch, &shop.user, "branch", STOCK);
        let mut admins = vec![shop.user.clone()];
        for index in 1..databases {
            let name = format!("admin-{index}");
            admins.push(first.user_at(now_ms(), &shop.user, &name, "admin"));
        }
        let assistants = (0..databases)
            .map(|index| {
                let name = format!("assistant-{index}");
                first.user_at(now_ms(), &shop.user, &name, "assistant")
            })
            .collect();
        for other in &dbs[1..] {
            other.pull(first);
        }
        tick();
        Self {
            dbs,
            inventories: [INVENTORY.to_owned(), branch],
            shops: [shop, branch_shop],
            admins,
            assistants,
        }
    }

    /// Brings every database up to date and checks that they agree.
    pub fn merge(&self) {
        let all: Vec<&Replica> = self.dbs.iter().collect();
        converge(&all);
        assert_converged(&all);
        tick();
    }

    /// The shop of `inventory`, written by the admin of database `database`.
    pub fn shop(&self, inventory: usize, database: usize) -> Shop {
        self.shops[inventory].as_user(&self.admins[database])
    }

    /// A product of its own with [`STOCK`] units, known to every database.
    pub fn product(&self, inventory: usize) -> Shop {
        let name = uuid::Uuid::new_v4().to_string();
        let shop = Shop::stock(
            &self.dbs[0],
            &self.inventories[inventory],
            &self.admins[0],
            &name,
            STOCK,
        );
        self.merge();
        shop
    }

    fn customer(&self, inventory: usize) -> String {
        let id = self.dbs[0].customer_in(
            &self.inventories[inventory],
            now_ms(),
            &self.admins[0],
            None,
        );
        self.merge();
        id
    }

    fn sale(&self, inventory: usize, shop: &Shop, quantity: i32) -> String {
        let sale =
            self.dbs[0].sell_in(&self.inventories[inventory], shop, &shop.customer, quantity);
        self.merge();
        sale
    }

    fn ids(&self, kind: &str) -> Vec<String> {
        self.dbs[0]
            .prepare("SELECT id FROM Conflict WHERE type = ?1 AND state = 'open'")
            .unwrap()
            .query_map([kind], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// Runs `writes`, merges, and returns the one new open conflict of `kind`.
    fn build(
        &self,
        kind: &'static str,
        record_type: &'static str,
        scope_id: &str,
        inventory_id: Option<&str>,
        writes: impl FnOnce(),
    ) -> Built {
        let before = self.ids(kind);
        writes();
        self.merge();
        let new: Vec<String> = self
            .ids(kind)
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        assert_eq!(new.len(), 1, "expected one new {kind} conflict");
        Built {
            id: new[0].clone(),
            kind,
            record_type,
            scope_id: scope_id.to_owned(),
            inventory_id: inventory_id.map(str::to_owned),
        }
    }

    /// Two addresses of one customer.
    pub fn field(&self, inventory: usize) -> Built {
        let customer = self.customer(inventory);
        let place = &self.inventories[inventory];
        self.build("field", "Customer", &customer, Some(place), || {
            for (database, address) in [(0, "Nile St"), (1, "Port Rd")] {
                self.dbs[database].edit_at(
                    now_ms(),
                    &self.admins[database],
                    "Customer",
                    &customer,
                    "address",
                    address,
                );
                tick();
            }
        })
    }

    /// A customer deleted on one database and edited on the other.
    pub fn edit_delete(&self, inventory: usize) -> Built {
        let customer = self.customer(inventory);
        let place = &self.inventories[inventory];
        self.build("edit_delete", "Customer", &customer, Some(place), || {
            customers::delete(&self.dbs[0], &customer, &self.admins[0]).unwrap();
            tick();
            self.dbs[1].edit_at(
                now_ms(),
                &self.admins[1],
                "Customer",
                &customer,
                "address",
                "Port Rd",
            );
        })
    }

    /// Two different sets of lines for one sale.
    pub fn items(&self, inventory: usize) -> Built {
        let shop = self.product(inventory);
        let sale = self.sale(inventory, &shop, 3);
        let place = &self.inventories[inventory];
        self.build("items", "Sale", &sale, Some(place), || {
            for (database, quantity) in [(0, 1), (1, 2)] {
                let shop = shop.as_user(&self.admins[database]);
                let input = sale_of(&shop, &shop.customer, quantity);
                sale_write::update_with_items(&self.dbs[database], place, &sale, &input).unwrap();
                tick();
            }
        })
    }

    /// Two stock counts of one batch.
    pub fn count_correction(&self, inventory: usize) -> Built {
        let shop = self.product(inventory);
        let place = &self.inventories[inventory];
        self.build(
            "count_correction",
            "ProductBatch",
            &shop.batch,
            Some(place),
            || {
                for (database, quantity) in [(0, 90), (1, 80)] {
                    let input = ProductBatchInput {
                        id: Some(shop.batch.clone()),
                        product_id: Some(shop.product.clone()),
                        name: None,
                        description: None,
                        unit_price: Some(PRICE),
                        is_expirable: Some(false),
                        quantity,
                        production_date: None,
                        expiration_date: None,
                        user_id: self.admins[database].clone(),
                        note: None,
                    };
                    products::update(&self.dbs[database], &shop.batch, &input).unwrap();
                    tick();
                }
            },
        )
    }

    /// Two corrected paid amounts of one sale.
    pub fn paid_correction(&self, inventory: usize) -> Built {
        let shop = self.product(inventory);
        let sale = self.sale(inventory, &shop, 3);
        let place = &self.inventories[inventory];
        self.build("paid_correction", "Sale", &sale, Some(place), || {
            for (database, paid_amount) in [(0, 3.0), (1, 5.0)] {
                let shop = shop.as_user(&self.admins[database]);
                let input = SaleInput {
                    paid_amount,
                    ..sale_of(&shop, &shop.customer, 3)
                };
                sale_write::update_with_items(&self.dbs[database], place, &sale, &input).unwrap();
                tick();
            }
        })
    }

    /// A lower total on one database and a payment on the other, so more is paid than the total.
    pub fn payment_range(&self, inventory: usize) -> Built {
        let shop = self.product(inventory);
        let sale = self.sale(inventory, &shop, 3);
        let place = &self.inventories[inventory];
        self.build("payment_range", "Sale", &sale, Some(place), || {
            let input = sale_of(&shop, &shop.customer, 1);
            sale_write::update_with_items(&self.dbs[0], place, &sale, &input).unwrap();
            tick();
            let payment = SalePaymentInput {
                user_id: self.admins[1].clone(),
                amount: 4.0,
                pay_due_date: DUE_DATE.to_owned(),
            };
            sale_write::update_payment(&self.dbs[1], &sale, &payment).unwrap();
        })
    }

    /// A discount on one database that is above the total the other gave the sale.
    pub fn combined_rule(&self, inventory: usize) -> Built {
        let shop = self.product(inventory);
        let sale = self.sale(inventory, &shop, 3);
        let place = &self.inventories[inventory];
        self.build("combined_rule", "Sale", &sale, Some(place), || {
            let input = sale_of(&shop, &shop.customer, 1);
            sale_write::update_with_items(&self.dbs[0], place, &sale, &input).unwrap();
            tick();
            let other = shop.as_user(&self.admins[1]);
            let discounted = SaleInput {
                discount: Some(5.0),
                ..sale_of(&other, &other.customer, 3)
            };
            sale_write::update_with_items(&self.dbs[1], place, &sale, &discounted).unwrap();
        })
    }

    /// Both databases sell 60 of 100 units.
    pub fn shortage(&self, inventory: usize) -> Built {
        let shop = self.product(inventory);
        let place = &self.inventories[inventory];
        self.build("shortage", "ProductBatch", &shop.batch, Some(place), || {
            for database in [0, 1] {
                let shop = shop.as_user(&self.admins[database]);
                self.dbs[database].sell_in(place, &shop, &shop.customer, 60);
                tick();
            }
        })
    }

    /// A customer deleted on one database and sold to on the other.
    pub fn add_delete(&self, inventory: usize) -> Built {
        let shop = self.product(inventory);
        let customer = self.customer(inventory);
        let place = &self.inventories[inventory];
        self.build("add_delete", "Customer", &customer, Some(place), || {
            customers::delete(&self.dbs[0], &customer, &self.admins[0]).unwrap();
            tick();
            self.dbs[1].sell_in(place, &shop.as_user(&self.admins[1]), &customer, 1);
        })
    }

    /// One phone given to two new customers.
    pub fn duplicate_phone(&self, inventory: usize) -> Built {
        let phone = uuid::Uuid::new_v4().to_string();
        let place = &self.inventories[inventory];
        self.build("duplicate_phone", "Customer", place, Some(place), || {
            for database in [0, 1] {
                self.dbs[database].customer_in(
                    place,
                    now_ms(),
                    &self.admins[database],
                    Some(&phone),
                );
                tick();
            }
        })
    }

    /// One username given to two new users.
    pub fn duplicate_username(&self) -> Built {
        let name = uuid::Uuid::new_v4().to_string();
        self.build("duplicate_username", "User", "User", None, || {
            for database in [0, 1] {
                self.dbs[database].user_at(now_ms(), &self.admins[database], &name, "assistant");
                tick();
            }
        })
    }

    /// The two admins left demote each other.
    pub fn last_admin(&self) -> Built {
        for other in self.admins.iter().skip(2) {
            self.dbs[0].edit_at(
                now_ms(),
                &self.admins[0],
                "User",
                other,
                "role",
                "assistant",
            );
        }
        self.merge();
        self.build("last_admin", "User", "User", None, || {
            for (database, demoted) in [(0, 1), (1, 0)] {
                self.dbs[database].edit_at(
                    now_ms(),
                    &self.admins[database],
                    "User",
                    &self.admins[demoted],
                    "role",
                    "assistant",
                );
                tick();
            }
        })
    }

    /// Each database deletes one of the two inventories. The branch, deleted later, is kept.
    pub fn last_inventory(&self) -> Built {
        let kept = &self.inventories[1];
        self.build(
            "last_inventory",
            "Inventory",
            "Inventory",
            Some(kept),
            || {
                for database in [0, 1] {
                    inventories::delete(
                        &self.dbs[database],
                        &self.inventories[database],
                        &self.admins[database],
                    )
                    .unwrap();
                    tick();
                }
            },
        )
    }

    /// Records `value` as the choice for `conflict` on database `database`.
    pub fn resolve(&self, database: usize, conflict: &str, value: &str) {
        let replica = &self.dbs[database];
        let (record_type, id, column): (String, String, String) = replica
            .query_row(
                "SELECT p.recordType, p.recordId, c.field FROM Conflict c
                 JOIN ConflictPart p ON p.conflictId = c.id
                 WHERE c.id = ?1 AND p.role <> 'involved'
                 ORDER BY p.role, p.recordId LIMIT 1",
                [conflict],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        let actor = acting_user(replica, &self.admins[database]).unwrap();
        let resolution = Resolution {
            writes: vec![FieldChoice {
                record_type,
                id,
                column,
                value: value.into(),
            }],
        };
        conflicts::resolve(replica, &actor, conflict, &resolution).unwrap();
    }

    /// Two databases choose differently for `original`, a conflict of one field: a `resolution`
    /// conflict. `original` may itself be one.
    pub fn resolution(&self, original: &Built) -> Built {
        self.build(
            "resolution",
            original.record_type,
            &original.scope_id,
            original.inventory_id.as_deref(),
            || {
                let first = uuid::Uuid::new_v4().to_string();
                let second = uuid::Uuid::new_v4().to_string();
                self.resolve(0, &original.id, &first);
                tick();
                self.resolve(1, &original.id, &second);
            },
        )
    }
}

// ---- version 2 resolutions (spec 012 T035) ------------------------------------------------------

type Json = serde_json::Value;

/// A version 2 resolution as its parts, so that a test can make it valid or break any of them. An ID
/// that is `""` gets the derived one. The touches are computed here, apart from the validator.
#[derive(Clone, Debug)]
pub struct Resolving {
    pub about: Json,
    pub sides: Json,
    pub round: u64,
    pub choice: Json,
    pub covers: Json,
    pub ops: Vec<Json>,
    pub shown: Json,
}

impl Resolving {
    pub fn new(about: Json, sides: Json, choice: Json) -> Self {
        Self {
            about,
            sides,
            round: 1,
            choice,
            covers: serde_json::json!({}),
            ops: Vec::new(),
            shown: serde_json::json!({"names": {}, "changes": [], "deletes": [], "cut": 0}),
        }
    }

    /// The `about` and `sides` of a conflict `replica` holds, with the computed ID checked against
    /// the stored one.
    pub fn of(replica: &Replica, conflict: &str, choice: Json) -> Self {
        let about = about_of(replica, conflict);
        let units: Option<i64> = replica
            .query_row(
                "SELECT units FROM Conflict WHERE id = ?1",
                [conflict],
                |row| row.get(0),
            )
            .unwrap();
        let parts: Vec<v2::SidePart> = replica
            .prepare(
                "SELECT d.deviceId, p.seq, p.role, p.recordType, p.recordId FROM ConflictPart p
                 JOIN Device d ON d.localId = p.device WHERE p.conflictId = ?1",
            )
            .unwrap()
            .query_map([conflict], |row| {
                Ok(v2::SidePart(
                    row.get(0)?,
                    row.get::<_, i64>(1)? as u64,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<std::collections::BTreeSet<_>>>()
            .unwrap()
            .into_iter()
            .collect();
        let made = Self::new(
            about,
            serde_json::json!({"parts": parts, "units": units}),
            choice,
        );
        assert_eq!(made.conflict_id(), conflict, "the ID from `about`");
        made
    }

    /// The writes of the sides that are not `involved`, on `record` when one is named.
    pub fn side_writes(&self, record: Option<&str>) -> Vec<Json> {
        let mut writes = Vec::new();
        for part in self.sides["parts"].as_array().unwrap() {
            let write = serde_json::json!([part[0], part[1]]);
            if part[2] != "involved"
                && record.is_none_or(|record| part[4] == record)
                && !writes.contains(&write)
            {
                writes.push(write);
            }
        }
        writes
    }

    pub fn conflict_id(&self) -> String {
        serde_json::from_value::<v2::About>(self.about.clone())
            .unwrap()
            .conflict_id()
            .expect("a known conflict type")
    }

    /// The decision key of these parts.
    pub fn key(&self) -> String {
        let resolve: v2::Resolve = serde_json::from_value(self.resolve()).unwrap();
        v2::decision_key(
            &self.conflict_id(),
            resolve.round,
            &resolve.choice,
            &resolve.ops,
        )
        .unwrap()
    }

    fn resolve(&self) -> Json {
        serde_json::json!({
            "about": self.about, "sides": self.sides, "round": self.round,
            "choice": self.choice, "covers": self.covers, "ops": self.ops, "shown": self.shown,
        })
    }

    /// Gives every ID that is `""` its derived value. A choice that can't be read keeps them.
    pub fn seal(&mut self) {
        let known = serde_json::from_value::<v2::Resolve>(self.resolve())
            .is_ok_and(|resolve| resolve.about.conflict_id().is_some());
        if !known {
            return;
        }
        let key = self.key();
        let fill = |value: &mut Json, op: usize, kind: &str, index: usize| {
            if value["id"] == "" {
                value["id"] = v2::derived_id(&key, op, kind, index).into();
            }
        };
        for (op, operation) in self.ops.iter_mut().enumerate() {
            match operation["op"].as_str() {
                Some("movement") => fill(operation, op, "movement", 0),
                Some("payment") => fill(operation, op, "payment", 0),
                _ => {
                    for (list, kind) in [("lines", "line"), ("movements", "movement")] {
                        // Indexing would add the key to an operation without it.
                        if let Some(all) = operation.get_mut(list).and_then(Json::as_array_mut) {
                            for (index, entry) in all.iter_mut().enumerate() {
                                fill(entry, op, kind, index);
                            }
                        }
                    }
                }
            }
        }
    }

    /// The `touches` of the contract.
    pub fn touches(&self, replica: &Replica) -> Vec<Json> {
        let mut touches = Touched {
            replica,
            all: Default::default(),
        };
        let changes: Vec<Json> = replica.lines().iter().map(|line| envelope(line)).collect();
        let change_of = |write: &Json| {
            changes
                .iter()
                .find(|change| change["device"] == write[0] && change["seq"] == write[1])
        };
        for operation in &self.ops {
            let text = |key: &str| operation[key].as_str().unwrap_or_default().to_owned();
            let (record_type, id) = (text("type"), text("id"));
            let batches = |movements: &Json| -> Vec<String> {
                movements
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|movement| movement["batchId"].as_str().map(str::to_owned))
                    .collect()
            };
            match operation["op"].as_str().unwrap_or_default() {
                "set" => {
                    touches.add(&record_type, &id, "write");
                    for (column, field) in operation["fields"].as_object().into_iter().flatten() {
                        let referred = match column.as_str() {
                            "customerId" => "Customer",
                            "providerId" => "Provider",
                            _ => continue,
                        };
                        if let Some(other) = field["value"].as_str() {
                            touches.refer(referred, other);
                        }
                    }
                }
                "items" => {
                    touches.add(&record_type, &id, "write");
                    for line in operation["lines"].as_array().into_iter().flatten() {
                        touches.refer("Product", line["productId"].as_str().unwrap());
                        touches.refer("ProductBatch", line["batchId"].as_str().unwrap());
                    }
                    for batch in batches(&operation["movements"]) {
                        touches.add("ProductBatch", &batch, "child");
                    }
                }
                "movement" => {
                    let role = if operation["replaces"].is_null() {
                        "child"
                    } else {
                        "write"
                    };
                    touches.add("ProductBatch", &text("batchId"), role);
                }
                "payment" => {
                    let (table, column) = if operation["saleId"].is_string() {
                        ("Sale", "saleId")
                    } else {
                        ("Purchase", "purchaseId")
                    };
                    let role = if operation["replaces"].is_null() {
                        "child"
                    } else {
                        "write"
                    };
                    touches.add(table, &text(column), role);
                }
                "delete" => {
                    touches.all.insert((record_type, id, "write".to_owned()));
                    for batch in batches(&operation["movements"]) {
                        touches.add("ProductBatch", &batch, "child");
                    }
                }
                "restore" => touches.add("Inventory", &id, "write"),
                "pick" => {
                    touches.add(&record_type, &id, "write");
                    let chosen = change_of(&operation["write"]);
                    let ops = chosen.map(|change| flattened(&change["body"]["ops"]));
                    for items in ops.into_iter().flatten() {
                        if operation["field"] == "items" && items["id"] == id.as_str() {
                            for line in items["lines"].as_array().into_iter().flatten() {
                                touches.refer("Product", line["productId"].as_str().unwrap());
                                touches.refer("ProductBatch", line["batchId"].as_str().unwrap());
                            }
                            for batch in batches(&items["movements"]) {
                                touches.add("ProductBatch", &batch, "child");
                            }
                        }
                    }
                }
                "adopt" => {
                    let chosen = change_of(&operation["write"]);
                    for touch in chosen
                        .into_iter()
                        .flat_map(|change| change["touches"].as_array().unwrap())
                    {
                        let part = |at: usize| touch[at].as_str().unwrap().to_owned();
                        touches.all.insert((part(0), part(1), part(2)));
                    }
                }
                _ => {}
            }
        }

        let mut about = &self.about;
        while about["type"] == "resolution" && about["original"].is_object() {
            about = &about["original"];
        }
        let many = matches!(
            about["type"].as_str(),
            Some("last_admin" | "last_inventory" | "duplicate_phone" | "duplicate_username")
        );
        if !many {
            touches.add(
                self.about["recordType"].as_str().unwrap_or_default(),
                self.about["id"].as_str().unwrap_or_default(),
                "write",
            );
        }
        for part in self.sides["parts"].as_array().into_iter().flatten() {
            let (record_type, id) = (part[3].as_str().unwrap(), part[4].as_str().unwrap());
            if many && part[2] != "involved" {
                touches.add(record_type, id, "write");
            }
            if matches!(record_type, "Sale" | "Purchase") {
                touches.add(record_type, id, "child");
            }
        }
        for batch in self.covers.as_object().into_iter().flatten() {
            touches.add("ProductBatch", batch.0, "child");
        }
        touches
            .all
            .into_iter()
            .map(|(record_type, id, role)| serde_json::json!([record_type, id, role]))
            .collect()
    }

    /// The envelope `replica` would write for these parts now, as a change of `user`.
    pub fn envelope(&self, replica: &Replica, user: &str) -> Json {
        let mut sealed = self.clone();
        sealed.seal();
        let device = replica.device_id();
        let seen: BTreeMap<String, i64> = replica
            .prepare(
                "SELECT d.deviceId, MAX(c.seq) FROM \"Change\" c JOIN Device d ON d.localId = c.device
                 WHERE c.status <> 'waiting' AND d.deviceId <> ?1 GROUP BY d.deviceId",
            )
            .unwrap()
            .query_map([&device], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let (seq, clock): (i64, i64) = replica
            .query_row(
                "SELECT COALESCE((SELECT MAX(c.seq) FROM \"Change\" c JOIN Device d
                     ON d.localId = c.device WHERE d.deviceId = ?1), 0) + 1,
                     (SELECT MAX(clockMs) FROM \"Change\") + 1",
                [&device],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let name = acting_user(replica, user).unwrap().user_name;
        let mut body = sealed.resolve();
        body["op"] = "resolve".into();
        serde_json::json!({
            "v": 2, "app": "3.1.0", "device": device, "seq": seq, "clock": [clock, 0],
            "at": db_time(clock), "user": {"id": user, "name": name}, "seen": seen,
            "unapplied": [], "touches": sealed.touches(replica), "start": false, "proof": null,
            "body": {"ops": [body]},
        })
    }

    pub fn line(&self, replica: &Replica, user: &str) -> Vec<u8> {
        self.envelope(replica, user).to_string().into_bytes()
    }

    /// What this app answers when it is about to save these parts.
    pub fn check(&self, replica: &Replica, user: &str) -> Result<(), AppError> {
        check_line(replica, &self.line(replica, user))
    }

    /// Stores it as a change `replica` made itself, and replays. Returns its line.
    pub fn store(&self, replica: &Replica, user: &str) -> Vec<u8> {
        let line = self.line(replica, user);
        store_line(replica, &line);
        line
    }
}

/// [`Resolving::check`] for a change line, for tests that break the envelope.
pub fn check_line(replica: &Replica, line: &[u8]) -> Result<(), AppError> {
    check_local(replica, &Change::parse(line).unwrap())
}

/// Stores a change line as one of this database's own, and replays.
pub fn store_line(replica: &Replica, line: &[u8]) {
    let change = envelope(line);
    let local: i64 = replica
        .query_row("SELECT device FROM DeviceSelf", [], |row| row.get(0))
        .unwrap();
    let seq = change["seq"].as_i64().unwrap();
    replica
        .execute(
            "INSERT INTO \"Change\" (device, seq, clockMs, counter, formatVersion, appVersion, userId,
                 userName, recordedAt, status, resolves, payload)
             VALUES (?1, ?2, ?3, 0, 2, '3.1.0', ?4, ?5, ?6, 'ready', 1, ?7)",
            params![
                local,
                seq,
                change["clock"][0].as_i64().unwrap(),
                change["user"]["id"].as_str(),
                change["user"]["name"].as_str(),
                change["at"].as_str(),
                compress(line).unwrap()
            ],
        )
        .unwrap();
    replica
        .execute("UPDATE DeviceSelf SET lastSeq = ?1", [seq])
        .unwrap();
    for touch in change["touches"].as_array().unwrap() {
        replica
            .execute(
                "INSERT INTO ChangeTouch (recordType, recordId, device, seq, role)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    touch[0].as_str(),
                    touch[1].as_str(),
                    local,
                    seq,
                    touch[2].as_str()
                ],
            )
            .unwrap();
    }
    rebuild_all(replica).expect("rebuild");
}

/// The `about` of a stored conflict, with that of its original for a `resolution` one.
fn about_of(replica: &Replica, conflict: &str) -> Json {
    type Row = (
        String,
        String,
        String,
        Option<String>,
        String,
        Option<String>,
    );
    let (kind, record_type, id, field, fork, original): Row = replica
        .query_row(
            "SELECT type, recordType, scopeId, field, fork, originalId FROM Conflict WHERE id = ?1",
            [conflict],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    let mut about = serde_json::json!({
        "type": kind, "recordType": record_type, "id": id, "field": field, "fork": fork,
    });
    if let Some(original) = original {
        about["original"] = about_of(replica, &original);
    }
    about
}

/// The operations of a body, those of version 1 resolutions in place of them.
fn flattened(operations: &Json) -> Vec<Json> {
    operations
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|operation| match operation["op"].as_str() {
            Some("resolve") => flattened(&operation["ops"]),
            _ => vec![operation.clone()],
        })
        .collect()
}

struct Touched<'a> {
    replica: &'a Replica,
    all: std::collections::BTreeSet<(String, String, String)>,
}

impl Touched<'_> {
    fn refer(&mut self, record_type: &str, id: &str) {
        self.all
            .insert((record_type.to_owned(), id.to_owned(), "refer".to_owned()));
    }

    /// The record with `role`, and every record that contains it as `child`.
    fn add(&mut self, record_type: &str, id: &str, role: &str) {
        self.all
            .insert((record_type.to_owned(), id.to_owned(), role.to_owned()));
        let (parent, column) = match record_type {
            "ProductBatch" => ("Product", "productId"),
            "Product" | "Customer" | "Provider" | "Sale" | "Purchase" => {
                ("Inventory", "inventoryId")
            }
            _ => return,
        };
        // A deleted record is only in the log.
        let found = self
            .replica
            .lines()
            .iter()
            .flat_map(|line| flattened(&envelope(line)["body"]["ops"]))
            .find(|op| op["op"] == "create" && op["type"] == record_type && op["id"] == id)
            .and_then(|op| op["fields"][column].as_str().map(str::to_owned));
        if let Some(found) = found {
            self.add(parent, &found, "child");
        }
    }
}

// ---- a preview against what is stored (spec 012 T055) -------------------------------------------

const RECORDS: [&str; 8] = [
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Sale",
    "Purchase",
    "User",
    "Inventory",
];

pub type Rows = BTreeMap<(&'static str, String), BTreeMap<String, Value>>;

pub fn records(replica: &Replica) -> Rows {
    let mut found = Rows::new();
    for table in RECORDS {
        let mut statement = replica
            .prepare(&format!("SELECT * FROM \"{table}\""))
            .unwrap();
        let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
        let mut rows = statement.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let columns: BTreeMap<String, Value> = names
                .iter()
                .enumerate()
                .map(|(at, name)| (name.clone(), row.get(at).unwrap()))
                .collect();
            let Value::Text(id) = &columns["id"] else {
                panic!("an id of {table} is no text");
            };
            found.insert((table, id.clone()), columns);
        }
    }
    found
}

/// Every figure the preview gave an `after` value holds it.
pub fn assert_stored(replica: &Replica, changes: &[FigureChange]) {
    let rows = records(replica);
    for change in changes {
        let Some(after) = &change.after else {
            continue;
        };
        let at = format!(
            "{} {} of {}",
            change.record_type, change.field, change.title
        );
        let (_, row) = rows
            .iter()
            .find(|((table, id), _)| *table == change.record_type && *id == change.record_id)
            .unwrap_or_else(|| panic!("{at}: the record is gone"));
        match (change.field.as_str(), after) {
            ("items", SideValue::Lines { lines, discount }) => {
                let mut shown: Vec<(String, i64, f64)> = lines
                    .iter()
                    .map(|line| {
                        (
                            line.product_name.clone(),
                            line.quantity.into(),
                            line.unit_price,
                        )
                    })
                    .collect();
                let mut held = items(replica, &change.record_type, &change.record_id);
                shown.sort_by(|a, b| a.partial_cmp(b).unwrap());
                held.sort_by(|a, b| a.partial_cmp(b).unwrap());
                assert_eq!(held, shown, "{at}");
                assert_eq!(
                    figure(&row["discount"]),
                    discount.unwrap_or_default(),
                    "{at}"
                );
            }
            ("total", SideValue::Number { value }) => {
                let lines = items(replica, &change.record_type, &change.record_id);
                let total: f64 = lines.iter().map(|line| line.1 as f64 * line.2).sum();
                assert_eq!(total - figure(&row["discount"]), *value, "{at}");
            }
            // A record a value names is shown by name; the case checks the ID.
            (field, _) if field.ends_with("Id") => {}
            (field, SideValue::Number { value }) => assert_eq!(figure(&row[field]), *value, "{at}"),
            (field, SideValue::Text { value }) => {
                let held = match &row[field] {
                    Value::Text(text) => Some(text.clone()),
                    _ => None,
                };
                assert_eq!(held, *value, "{at}");
            }
            (_, SideValue::Hidden) => {}
            (_, SideValue::Lines { .. }) => panic!("{at}: lines"),
        }
    }
}

fn figure(value: &Value) -> f64 {
    match value {
        Value::Integer(number) => *number as f64,
        Value::Real(number) => *number,
        other => panic!("no number: {other:?}"),
    }
}

/// The product, quantity and price of each line.
fn items(replica: &Replica, table: &str, id: &str) -> Vec<(String, i64, f64)> {
    replica
        .prepare(&format!(
            "SELECT p.name, i.quantity, i.unitPrice FROM \"{table}Item\" i
             JOIN Product p ON p.id = i.productId WHERE i.\"{}Id\" = ?1",
            table.to_ascii_lowercase()
        ))
        .unwrap()
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// Nothing changed or went that the preview did not say.
pub fn assert_nothing_unlisted(before: &Rows, after: &Rows, shown: &ResolutionPreview) {
    let listed = |table: &str, id: &str, field: Option<&str>| {
        shown.changes.iter().any(|change| {
            change.record_type == table
                && change.record_id == id
                && field.is_none_or(|field| change.field == field)
        })
    };
    for ((table, id), old) in before {
        let Some(new) = after.get(&(*table, id.clone())) else {
            assert!(
                listed(table, id, None)
                    || shown.deletes.iter().any(|one| one.record_type == *table),
                "a {table} went and the preview did not say"
            );
            continue;
        };
        for (column, value) in old {
            if column == "updatedAt" || new[column] == *value {
                continue;
            }
            assert!(
                listed(table, id, Some(column)),
                "{table}.{column} changed and the preview did not say"
            );
        }
    }
}
