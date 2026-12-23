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
//!
//! Failure messages name tables and columns. The values are test data.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::path::PathBuf;

use chrono::{TimeZone, Utc};
use rusqlite::types::Value;
use rusqlite::{params, Connection};

use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::error::AppError;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::providers::{repo as providers, ProviderInput};
use inventory_management::purchases::{write as purchase_write, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::{write as sale_write, SaleInput, SaleLineInput};
use inventory_management::startup::migrate;
use inventory_management::sync::actor::{acting_user, Actor};
use inventory_management::sync::clock::TimeSource;
use inventory_management::sync::format::stored_bytes;
use inventory_management::sync::identity;
use inventory_management::sync::receive::{missing_for, receive, summary, ReceiveReport, Summary};
use inventory_management::sync::replay::rebuild_all;
use inventory_management::sync::transaction::LoggedTransaction;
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
        sale_write::create(
            self,
            INVENTORY,
            &SaleInput {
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
            },
        )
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
        let id = uuid::Uuid::new_v4().to_string();
        self.write_at(at_ms, user_id, |transaction, _| {
            transaction
                .execute(
                    "INSERT INTO Customer (id, firstname, lastname, phone, inventoryId, createdAt, updatedAt)
                     VALUES (?1, 'Ann', 'Test', ?2, ?3, ?4, ?4)",
                    params![id, phone, INVENTORY, db_time(at_ms)],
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
const COMPARED: [&str; 21] = [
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
    let before = crate::common::dump(&replica.path()).unwrap();
    rebuild_all(replica).expect("rebuild");
    assert_eq!(
        crate::common::dump(&replica.path()).unwrap(),
        before,
        "a full rebuild differs from the incremental state"
    );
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

        let customer = customers::create(
            replica,
            INVENTORY,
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
            INVENTORY,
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
            INVENTORY,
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
}
