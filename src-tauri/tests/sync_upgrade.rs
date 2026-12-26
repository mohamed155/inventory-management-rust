#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T017: the upgrade writes starting changes that reproduce the data exactly (FR-060, FR-061,
//! research R10). Written before the starting-changes step (T030), so the tests that need it fail until
//! then. The log is read with SQL and the existing change-format types only.
//!
//! Failure messages name tables, ids and columns, never stored values.

mod common;
#[path = "common/rebuild.rs"]
mod rebuild_check;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::types::Value as SqlValue;
use rusqlite::Connection;
use serde_json::{Map, Value};

use inventory_management::ledger::movements::{record_movement, MovementLink};
use inventory_management::ledger::MovementType;
use inventory_management::startup::{self, migrate};
use inventory_management::sync::actor::Actor;
use inventory_management::sync::format::{Change, Envelope, Operation};
use inventory_management::sync::identity;
use inventory_management::sync::transaction::LoggedTransaction;

const CHANGE_LOG_MIGRATION: &str = "20261222000000_change_log";
const MAX_MOVEMENTS_PER_CHANGE: usize = 1_000;

/// Written with the pre-spec-010 schema. `batch-neg` ends at -2. `batch-late` was sold in March and only
/// received in May, and ends at 2. `sale-sub-id` has a paid amount with more than two decimals.
const SEED: &str = "
INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES
    ('inv-1', 'Main', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('prov-nile', 'Nile Supplies', NULL, NULL, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('prod-rice', 'Rice', NULL, 0, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00'),
    ('prod-sugar', 'Sugar', NULL, 2.5, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-late', 'prod-rice', NULL, NULL, 2, '2026-01-02T03:04:05.000+00:00'),
    ('batch-neg', 'prod-sugar', NULL, NULL, -2, '2026-01-02T03:04:05.000+00:00'),
    ('batch-sub', 'prod-rice', NULL, NULL, 4, '2026-01-02T03:04:05.000+00:00');
INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, date, payDueDate, createdAt, updatedAt, discount) VALUES
    ('pur-late', 'user-ada', 'prov-nile', 'inv-1', 0, '2026-05-01T10:00:00.000+00:00', '2026-05-01T10:00:00.000+00:00', '2026-05-01T10:00:00.000+00:00', '2026-05-01T10:00:00.000+00:00', 0),
    ('pur-sugar', 'user-ada', 'prov-nile', 'inv-1', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0);
INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES
    ('pur-late-item', 'pur-late', 'prod-rice', 'batch-late', 5, 1),
    ('pur-sugar-item', 'pur-sugar', 'prod-sugar', 'batch-neg', 1, 2);
INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES
    ('sale-early', 'user-ada', 'cust-ali', 'inv-1', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00'),
    ('sale-sub-id', 'user-ada', 'cust-ali', 'inv-1', 33.333, '2026-06-09T21:00:00.000+00:00', '2026-06-09T21:00:00.000+00:00', 0, '2026-06-09T21:00:00.000+00:00', '2026-06-09T21:00:00.000+00:00'),
    ('sale-neg', 'user-ada', 'cust-ali', 'inv-1', 0, '2026-06-13T10:00:00.000+00:00', '2026-06-13T10:00:00.000+00:00', 0, '2026-06-13T10:00:00.000+00:00', '2026-06-13T10:00:00.000+00:00');
INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES
    ('sale-early-item', 'sale-early', 'prod-rice', 'batch-late', 3, 1),
    ('sale-sub-item', 'sale-sub-id', 'prod-rice', 'batch-sub', 1, 43.333),
    ('sale-neg-item', 'sale-neg', 'prod-sugar', 'batch-neg', 3, 1);
";

/// 1,200 corrections of one batch, +1 and -1 in turn, so the batch ends where it was. Written after the
/// spec 010 migration.
const MANY_MOVEMENTS: &str = "
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1200)
INSERT INTO StockMovement (id, batchId, change, type, createdAt, userId, userName, note, saleId, purchaseId, reference, beforeUpgrade)
SELECT printf('many-%05d', i), 'batch-late', CASE WHEN i % 2 = 1 THEN 1 ELSE -1 END, 'stock_correction',
       '2026-07-01T00:00:00.000+00:00', 'user-ada', 'ada', NULL, NULL, NULL, NULL, 0 FROM n;
";

// ---- setup helpers -----------------------------------------------------------------------------

fn embedded_sql(name: &str) -> &'static str {
    migrate::MIGRATIONS
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, sql)| *sql)
        .expect("the migration is embedded")
}

/// A database with every migration before the change log applied: seeded with the old schema first,
/// then spec 010's migration, then `after_010`.
fn database_before_change_log(before_010: &str, after_010: &str) -> PathBuf {
    let path = common::temp_dir()
        .expect("temporary directory")
        .join("app.db");
    let connection = Connection::open(&path).expect("open a new database");
    common::migrate_to_before_upgrade(&connection).expect("before spec 010");
    connection.execute_batch(before_010).expect("seed");
    migrate::apply_migration(
        &connection,
        common::STOCK_PAYMENT_MIGRATION,
        embedded_sql(common::STOCK_PAYMENT_MIGRATION),
    )
    .expect("apply spec 010");
    connection.execute_batch(after_010).expect("seed after 010");
    assert_eq!(
        migrate::pending(&connection).expect("pending"),
        vec![CHANGE_LOG_MIGRATION, "20261224000000_resolve_conflicts"],
        "only the change-log migration and the ones after it are left"
    );
    path
}

fn upgraded(before_010: &str, after_010: &str) -> Connection {
    let path = database_before_change_log(before_010, after_010);
    let connection = Connection::open(path).expect("open");
    migrate::apply_pending(&connection).expect("apply the change log");
    connection
}

fn committed_fixtures() -> Vec<String> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures");
    let mut names = fs::read_dir(directory)
        .expect("fixtures directory")
        .map(|entry| {
            entry
                .expect("fixture entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with("electron-") && name.ends_with(".db"))
        .collect::<Vec<_>>();
    names.sort();
    assert!(!names.is_empty(), "the committed Electron fixtures exist");
    names
}

fn upgraded_fixture(name: &str) -> Connection {
    let path = common::copy_fixture(name).expect("copy fixture");
    let connection = Connection::open(path).expect("open the copy");
    common::migrate_to_before_upgrade(&connection).expect("before spec 010");
    migrate::apply_pending(&connection).unwrap_or_else(|error| panic!("{name}: {error:?}"));
    connection
}

// ---- reading the log ---------------------------------------------------------------------------

struct Logged {
    device: String,
    seq: i64,
    status: String,
    envelope: Envelope,
    ops: Vec<Operation>,
}

/// The starting changes in agreed order. Fails when there are none.
fn starting_changes(connection: &Connection, context: &str) -> Vec<Logged> {
    let mut statement = connection
        .prepare(
            "SELECT d.deviceId, c.seq, c.status, c.payload FROM \"Change\" c
             JOIN Device d ON d.localId = c.device ORDER BY c.clockMs, c.counter, d.deviceId",
        )
        .expect("prepare the change query");
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })
        .expect("query changes")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("read changes");
    assert!(
        !rows.is_empty(),
        "{context}: no starting changes were written"
    );
    rows.into_iter()
        .map(|(device, seq, status, payload)| {
            let change = Change::from_stored(&payload)
                .unwrap_or_else(|_| panic!("{context}: the envelope of seq {seq} does not parse"));
            let ops = change
                .operations()
                .unwrap_or_else(|_| panic!("{context}: the body of seq {seq} does not parse"));
            Logged {
                device,
                seq,
                status,
                envelope: change.envelope,
                ops,
            }
        })
        .collect()
}

fn as_map(value: impl serde::Serialize) -> Map<String, Value> {
    match serde_json::to_value(value).expect("serialize") {
        Value::Object(map) => map,
        _ => panic!("a row serializes to an object"),
    }
}

/// What the starting changes say, rebuilt as rows by table and id.
#[derive(Default)]
struct Rebuilt {
    records: BTreeMap<(String, String), Map<String, Value>>,
    created: BTreeSet<(String, String)>,
    duplicates: Vec<String>,
    lines: BTreeMap<(String, String), Map<String, Value>>,
    movements: BTreeMap<String, Vec<Map<String, Value>>>,
    payments: BTreeMap<String, Vec<Map<String, Value>>>,
    baselines: BTreeMap<String, BTreeSet<i64>>,
}

impl Rebuilt {
    fn movement(&mut self, mut row: Map<String, Value>) {
        row.remove("replaces");
        let id = row["id"].as_str().expect("movement id").to_owned();
        self.movements.entry(id).or_default().push(row);
    }

    fn payment(&mut self, mut row: Map<String, Value>) {
        row.remove("replaces");
        let id = row["id"].as_str().expect("payment id").to_owned();
        self.payments.entry(id).or_default().push(row);
    }

    fn apply(&mut self, operation: &Operation) {
        match operation {
            Operation::Create {
                record_type,
                id,
                fields,
            } => {
                if !self.created.insert((record_type.clone(), id.clone())) {
                    self.duplicates
                        .push(format!("{record_type} {id}: created twice"));
                }
                let row = self
                    .records
                    .entry((record_type.clone(), id.clone()))
                    .or_default();
                row.extend(fields.clone());
            }
            Operation::Set {
                record_type,
                id,
                fields,
            } => {
                let row = self
                    .records
                    .entry((record_type.clone(), id.clone()))
                    .or_default();
                for (name, change) in fields {
                    row.insert(name.clone(), change.value.clone());
                }
            }
            Operation::Items(items) => {
                let table = format!("{}Item", items.record_type);
                for line in &items.lines {
                    let mut row = as_map(line);
                    let parent = if items.record_type == "Sale" {
                        "saleId"
                    } else {
                        "purchaseId"
                    };
                    row.insert(parent.to_owned(), Value::String(items.id.clone()));
                    if self
                        .lines
                        .insert((table.clone(), line.id.clone()), row)
                        .is_some()
                    {
                        self.duplicates
                            .push(format!("{table} {}: logged twice", line.id));
                    }
                }
                for movement in &items.movements {
                    self.movement(as_map(movement));
                }
                if let Some(payment) = &items.payment {
                    self.payment(as_map(payment));
                }
            }
            Operation::Movement(movement) => self.movement(as_map(movement)),
            Operation::Payment(payment) => self.payment(as_map(payment)),
            Operation::Delete(delete) => {
                self.records
                    .remove(&(delete.record_type.clone(), delete.id.clone()));
                for movement in &delete.movements {
                    self.movement(as_map(movement));
                }
            }
            Operation::Baseline(baseline) => {
                self.baselines
                    .entry(baseline.batch_id.clone())
                    .or_default()
                    .insert(baseline.quantity);
                for movement in &baseline.movements {
                    self.movement(as_map(movement));
                }
            }
            Operation::Resolve(_) => panic!("a starting change has no resolution"),
        }
    }
}

fn rebuild(changes: &[Logged]) -> Rebuilt {
    let mut rebuilt = Rebuilt::default();
    for change in changes {
        for operation in &change.ops {
            rebuilt.apply(operation);
        }
    }
    rebuilt
}

// ---- comparing with the tables -----------------------------------------------------------------

fn table_rows(connection: &Connection, table: &str) -> Vec<BTreeMap<String, SqlValue>> {
    let mut statement = connection
        .prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"))
        .expect("prepare a table");
    let names = statement
        .column_names()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    statement
        .query_map([], |row| {
            names
                .iter()
                .enumerate()
                .map(|(index, name)| Ok((name.clone(), row.get::<_, SqlValue>(index)?)))
                .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        })
        .expect("query a table")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("read a table")
}

/// Exact equality of a stored value and a logged one. Reals are compared bit for bit, a missing field
/// means null, and a 0 or 1 column may be logged as a boolean.
fn same_value(stored: &SqlValue, logged: Option<&Value>) -> bool {
    let logged = logged.unwrap_or(&Value::Null);
    match (stored, logged) {
        (SqlValue::Null, Value::Null) => true,
        (SqlValue::Integer(a), Value::Bool(b)) => *a == i64::from(*b),
        (SqlValue::Integer(a), Value::Number(b)) => {
            b.as_i64() == Some(*a) || b.as_f64() == Some(*a as f64)
        }
        (SqlValue::Real(a), Value::Number(b)) => {
            b.as_f64().is_some_and(|b| b.to_bits() == a.to_bits())
        }
        (SqlValue::Text(a), Value::String(b)) => a == b,
        _ => false,
    }
}

fn id_of(row: &BTreeMap<String, SqlValue>) -> String {
    match &row["id"] {
        SqlValue::Text(id) => id.clone(),
        _ => panic!("an id is text"),
    }
}

/// Differences between a table and what the starting changes say, by id and column only. `renames` maps
/// a column to its name in the change; `skipped` columns are derived or filled later.
fn differences(
    table: &str,
    rows: &[BTreeMap<String, SqlValue>],
    logged: &BTreeMap<String, Map<String, Value>>,
    renames: &[(&str, &str)],
    skipped: &[&str],
) -> Vec<String> {
    let mut found = Vec::new();
    for row in rows {
        let id = id_of(row);
        let Some(logged_row) = logged.get(&id) else {
            found.push(format!("{table} {id}: not in the starting changes"));
            continue;
        };
        for (column, stored) in row {
            if column == "id" || skipped.contains(&column.as_str()) {
                continue;
            }
            let name = renames
                .iter()
                .find(|(from, _)| from == column)
                .map_or(column.as_str(), |(_, to)| *to);
            if !same_value(stored, logged_row.get(name)) {
                found.push(format!("{table} {id}: {column} differs"));
            }
        }
    }
    let stored_ids = rows.iter().map(id_of).collect::<BTreeSet<_>>();
    for id in logged.keys().filter(|id| !stored_ids.contains(*id)) {
        found.push(format!("{table} {id}: logged but not in the table"));
    }
    found
}

/// The `default` inventory of a new install, as logged values.
fn builtin_inventory() -> Map<String, Value> {
    let (path, db) = common::dashboard_fresh_db().expect("a new install");
    drop(db);
    let connection = Connection::open(path).expect("open");
    table_rows(&connection, "Inventory")
        .into_iter()
        .find(|row| id_of(row) == "default")
        .expect("the built-in inventory")
        .into_iter()
        .map(|(column, value)| {
            let value = match value {
                SqlValue::Text(text) => Value::String(text),
                SqlValue::Integer(number) => Value::from(number),
                SqlValue::Real(number) => Value::from(number),
                SqlValue::Null | SqlValue::Blob(_) => Value::Null,
            };
            (column, value)
        })
        .collect()
}

/// Every record, line, movement and payment of the database is in the starting changes exactly, and
/// nothing else is.
fn content_differences(connection: &Connection, rebuilt: &Rebuilt) -> Vec<String> {
    let mut found = rebuilt.duplicates.clone();
    for table in [
        "User",
        "Inventory",
        "Customer",
        "Provider",
        "Product",
        "ProductBatch",
        "Purchase",
        "Sale",
    ] {
        let logged = rebuilt
            .records
            .iter()
            .filter(|((kind, _), _)| kind == table)
            .map(|((_, id), row)| (id.clone(), row.clone()))
            .collect::<BTreeMap<_, _>>();
        let rows = table_rows(connection, table);
        // The built-in inventory is known to every device, so its starting change may be a `set` that
        // carries only what differs from it. The built-in row of a new install fills the rest.
        let mut logged = logged;
        let builtin = ("Inventory".to_owned(), "default".to_owned());
        if table == "Inventory" && !rebuilt.created.contains(&builtin) {
            if let Some(set) = logged.get_mut("default") {
                let mut row = builtin_inventory();
                row.extend(std::mem::take(set));
                *set = row;
            }
        }
        found.extend(differences(
            table,
            &rows,
            &logged,
            &[],
            &["quantity", "paidAmount", "currency"],
        ));
    }
    for table in ["PurchaseItem", "SaleItem"] {
        let logged = rebuilt
            .lines
            .iter()
            .filter(|((kind, _), _)| kind == table)
            .map(|((_, id), row)| (id.clone(), row.clone()))
            .collect::<BTreeMap<_, _>>();
        let rows = table_rows(connection, table);
        found.extend(differences(table, &rows, &logged, &[], &[]));
    }
    for (table, logged, renames) in [
        ("StockMovement", &rebuilt.movements, &[("type", "kind")][..]),
        (
            "Payment",
            &rebuilt.payments,
            &[("amountCents", "cents")][..],
        ),
    ] {
        let mut once = BTreeMap::new();
        for (id, copies) in logged {
            if copies.len() != 1 {
                found.push(format!("{table} {id}: logged {} times", copies.len()));
            }
            once.insert(id.clone(), copies[0].clone());
        }
        found.extend(differences(
            table,
            &table_rows(connection, table),
            &once,
            renames,
            &[],
        ));
    }
    found
}

fn scalar(connection: &Connection, sql: &str) -> i64 {
    connection
        .query_row(sql, [], |row| row.get(0))
        .expect("a single number")
}

fn assert_no_starting_changes(connection: &Connection, context: &str) {
    assert_eq!(
        scalar(connection, "SELECT COUNT(*) FROM \"Change\""),
        0,
        "{context}: a new install has no starting changes"
    );
    assert!(
        identity::dataset_id(connection)
            .expect("read the dataset ID")
            .is_none(),
        "{context}: a new install has no dataset ID"
    );
    assert_eq!(
        scalar(connection, "SELECT currencyPending FROM SyncState"),
        0,
        "{context}: nothing to hand over"
    );
}

// ---- tests -------------------------------------------------------------------------------------

#[test]
fn committed_fixtures_show_the_same_values_after_the_upgrade() {
    for name in committed_fixtures() {
        let path = common::copy_fixture(&name).expect("copy fixture");
        let connection = Connection::open(path).expect("open the copy");
        common::migrate_to_before_upgrade(&connection).expect("before spec 010");
        let before = common::upgrade_figures(&connection).expect("figures before");
        common::apply_stock_payment_upgrade(&connection)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let after = common::upgrade_figures(&connection).expect("figures after");
        let count = common::upgrade_differences(&before, &after).len();
        assert_eq!(count, 0, "{name}: displayed values changed");
    }
}

#[test]
fn committed_fixtures_get_starting_changes_that_reproduce_every_row() {
    let mut failures = Vec::new();
    for name in committed_fixtures() {
        let connection = upgraded_fixture(&name);
        assert!(
            scalar(&connection, "SELECT COUNT(*) FROM User") > 0,
            "{name}: the fixture holds data"
        );
        let rebuilt = rebuild(&starting_changes(&connection, &name));
        for line in content_differences(&connection, &rebuilt) {
            failures.push(format!("{name}: {line}"));
        }
    }
    assert!(
        failures.is_empty(),
        "starting changes differ from the data:\n{}",
        failures.join("\n")
    );
}

#[test]
fn starting_changes_are_one_ready_gapless_start_sequence_in_the_order_of_r10() {
    let connection = upgraded(SEED, MANY_MOVEMENTS);
    let changes = starting_changes(&connection, "seed");

    let mut previous_clock = None;
    let mut highest_rank = 0;
    let device = changes[0].device.clone();
    for (index, change) in changes.iter().enumerate() {
        let envelope = &change.envelope;
        assert_eq!(
            change.device, device,
            "one device wrote the starting changes"
        );
        assert_eq!(envelope.device, change.device);
        assert_eq!(change.seq, i64::try_from(index).expect("small") + 1);
        assert_eq!(i64::try_from(envelope.seq).expect("small"), change.seq);
        assert_eq!(change.status, "ready");
        assert!(envelope.start, "seq {} has start set", change.seq);
        assert!(
            previous_clock < Some(envelope.clock),
            "seq {}: the clock goes forward",
            change.seq
        );
        previous_clock = Some(envelope.clock);

        let mut movement_count = 0;
        for operation in &change.ops {
            let rank = match operation {
                Operation::Create { record_type, .. } | Operation::Set { record_type, .. } => {
                    Some(rank_of(record_type))
                }
                Operation::Items(items) => Some(rank_of(&items.record_type)),
                Operation::Baseline(_) | Operation::Movement(_) => Some(rank_of("ProductBatch")),
                Operation::Payment(payment) if payment.sale_id.is_some() => Some(rank_of("Sale")),
                Operation::Payment(_) => Some(rank_of("Purchase")),
                Operation::Delete(_) | Operation::Resolve(_) => None,
            };
            if let Some(rank) = rank {
                // A record's own payments and movements may follow it in the same group.
                assert!(
                    rank >= highest_rank || matches!(operation, Operation::Movement(_)),
                    "seq {}: a record comes before a type it follows",
                    change.seq
                );
                highest_rank = highest_rank.max(rank);
            }
            movement_count += match operation {
                Operation::Baseline(baseline) => baseline.movements.len(),
                Operation::Items(items) => items.movements.len(),
                Operation::Delete(delete) => delete.movements.len(),
                Operation::Movement(_) => 1,
                _ => 0,
            };
        }
        assert!(
            movement_count <= MAX_MOVEMENTS_PER_CHANGE,
            "seq {}: {movement_count} movements",
            change.seq
        );

        let logged_touches = envelope
            .touches
            .iter()
            .map(|touch| (touch.0.clone(), touch.1.clone(), touch.2.clone()))
            .collect::<BTreeSet<_>>();
        let mut statement = connection
            .prepare(
                "SELECT t.recordType, t.recordId, t.role FROM ChangeTouch t
                 JOIN Device d ON d.localId = t.device WHERE d.deviceId = ?1 AND t.seq = ?2",
            )
            .expect("prepare touches");
        let stored_touches = statement
            .query_map(rusqlite::params![change.device, change.seq], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .expect("query touches")
            .collect::<rusqlite::Result<BTreeSet<(String, String, String)>>>()
            .expect("read touches");
        assert!(
            stored_touches == logged_touches,
            "seq {}: ChangeTouch matches the envelope",
            change.seq
        );
    }

    let movement_rows = scalar(&connection, "SELECT COUNT(*) FROM StockMovement");
    let logged = rebuild(&changes).movements.len();
    assert_eq!(i64::try_from(logged).expect("small"), movement_rows);
    let dataset = identity::dataset_id(&connection)
        .expect("read the dataset ID")
        .expect("the upgrade creates a dataset ID");
    assert!(uuid::Uuid::parse_str(&dataset).is_ok(), "a UUID");
    assert_eq!(
        scalar(&connection, "SELECT currencyPending FROM SyncState"),
        1
    );
}

/// The roles match what a normal save lists: the record is written, and added to by its payments or
/// stock history.
#[test]
fn a_paid_sale_and_a_batch_are_touched_as_written_and_added_to() {
    let connection = upgraded(SEED, "");
    for id in ["sale-sub-id", "batch-late"] {
        let roles = connection
            .prepare(
                "SELECT role FROM ChangeTouch WHERE recordId = ?1 AND role <> 'refer' ORDER BY role",
            )
            .expect("prepare touches")
            .query_map([id], |row| row.get::<_, String>(0))
            .expect("query touches")
            .collect::<rusqlite::Result<Vec<_>>>()
            .expect("read touches");
        assert_eq!(roles, ["child", "write"], "{id}");
    }
}

/// The order of research R10.
fn rank_of(record_type: &str) -> u8 {
    match record_type {
        "User" => 0,
        "Inventory" => 1,
        "Product" => 2,
        "ProductBatch" => 3,
        "Customer" => 4,
        "Provider" => 5,
        "Purchase" => 6,
        "Sale" => 7,
        other => panic!("unexpected record type {other}"),
    }
}

#[test]
fn out_of_order_old_movements_create_no_shortage() {
    let connection = upgraded(SEED, "");
    let changes = starting_changes(&connection, "seed");
    let rebuilt = rebuild(&changes);

    assert_eq!(
        rebuilt.baselines.get("batch-late"),
        Some(&BTreeSet::from([2]))
    );
    assert_eq!(
        scalar(
            &connection,
            "SELECT quantity FROM BatchBaseline WHERE batchId = 'batch-late'"
        ),
        2
    );
    assert_eq!(
        scalar(
            &connection,
            "SELECT quantity FROM ProductBatch WHERE id = 'batch-late'"
        ),
        2
    );
    // The sale of March is logged with its own date, before the receipt of May.
    let dates = rebuilt
        .movements
        .values()
        .map(|copies| &copies[0])
        .filter(|row| row["batchId"] == "batch-late")
        .map(|row| {
            (
                row["createdAt"].as_str().expect("a date").to_owned(),
                row["change"].as_i64().expect("a change"),
            )
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(
        dates,
        BTreeSet::from([
            ("2026-03-01T10:00:00.000+00:00".to_owned(), -3),
            ("2026-05-01T10:00:00.000+00:00".to_owned(), 5),
        ])
    );
    assert_eq!(scalar(&connection, "SELECT COUNT(*) FROM Conflict"), 0);
    assert_eq!(scalar(&connection, "SELECT COUNT(*) FROM AppliedAmount"), 0);
}

#[test]
fn a_negative_batch_is_kept_exactly() {
    let connection = upgraded(SEED, "");
    assert_eq!(
        scalar(
            &connection,
            "SELECT quantity FROM ProductBatch WHERE id = 'batch-neg'"
        ),
        -2
    );
    let rebuilt = rebuild(&starting_changes(&connection, "seed"));
    assert_eq!(
        rebuilt.baselines.get("batch-neg"),
        Some(&BTreeSet::from([-2]))
    );
    assert_eq!(
        scalar(
            &connection,
            "SELECT quantity FROM BatchBaseline WHERE batchId = 'batch-neg'"
        ),
        -2
    );
}

#[test]
fn a_sub_cent_paid_amount_is_kept_exactly() {
    let connection = upgraded(SEED, "");
    let paid: f64 = connection
        .query_row(
            "SELECT paidAmount FROM Sale WHERE id = 'sale-sub-id'",
            [],
            |row| row.get(0),
        )
        .expect("paid amount");
    assert!(paid.to_bits() == 33.333_f64.to_bits(), "paid is unchanged");
    let remainder: f64 = connection
        .query_row(
            "SELECT amount FROM PaidRemainder WHERE recordId = 'sale-sub-id'",
            [],
            |row| row.get(0),
        )
        .expect("the remainder");
    let cents = scalar(
        &connection,
        "SELECT SUM(amountCents) FROM Payment WHERE saleId = 'sale-sub-id'",
    );
    assert!(
        (cents as f64 / 100.0 + remainder).to_bits() == paid.to_bits(),
        "payments plus the remainder give the stored amount"
    );
}

/// A receiving device has only the changes, so the starting change of the sale has to carry the
/// remainder (or the exact paid amount). The contract names no field for it yet.
#[test]
fn starting_changes_carry_the_sub_cent_remainder() {
    let connection = upgraded(SEED, "");
    let changes = starting_changes(&connection, "seed");
    let remainder: f64 = connection
        .query_row(
            "SELECT amount FROM PaidRemainder WHERE recordId = 'sale-sub-id'",
            [],
            |row| row.get(0),
        )
        .expect("the remainder");

    fn holds(value: &Value, wanted: [u64; 2]) -> bool {
        match value {
            Value::Number(number) => number
                .as_f64()
                .is_some_and(|number| wanted.contains(&number.to_bits())),
            Value::Array(values) => values.iter().any(|value| holds(value, wanted)),
            Value::Object(fields) => fields.values().any(|value| holds(value, wanted)),
            _ => false,
        }
    }
    let wanted = [remainder.to_bits(), 33.333_f64.to_bits()];
    let carried = changes
        .iter()
        .flat_map(|change| &change.ops)
        .filter(|operation| match operation {
            Operation::Create { id, .. } | Operation::Set { id, .. } => id == "sale-sub-id",
            Operation::Items(items) => items.id == "sale-sub-id",
            Operation::Payment(payment) => payment.sale_id.as_deref() == Some("sale-sub-id"),
            _ => false,
        })
        .any(|operation| holds(&serde_json::to_value(operation).expect("serialize"), wanted));
    assert!(carried, "no starting change carries the sub-cent remainder");
}

/// The starting changes need more pages than the schema change alone, so limiting the file to that many
/// pages makes the Rust step fail after the SQL has run.
#[test]
fn a_failure_while_writing_starting_changes_leaves_the_database_unchanged() {
    let schema_only = database_before_change_log(SEED, MANY_MOVEMENTS);
    let connection = Connection::open(&schema_only).expect("open");
    connection
        .execute_batch(&format!(
            "PRAGMA foreign_keys = OFF; BEGIN; {} INSERT INTO _applied_migrations (name) VALUES ('{CHANGE_LOG_MIGRATION}'); COMMIT;",
            embedded_sql(CHANGE_LOG_MIGRATION)
        ))
        .expect("apply the schema change alone");
    let pages = scalar(&connection, "PRAGMA page_count");
    assert!(
        scalar(&connection, "PRAGMA freelist_count") <= 2,
        "there are no free pages the starting changes could use"
    );
    drop(connection);

    let path = database_before_change_log(SEED, MANY_MOVEMENTS);
    let before = common::dump(&path).expect("dump before");
    let connection = Connection::open(&path).expect("open");
    let limit: i64 = connection
        .query_row(&format!("PRAGMA max_page_count = {pages}"), [], |row| {
            row.get(0)
        })
        .expect("limit the file size");
    assert_eq!(limit, pages);

    let error = match migrate::apply_pending(&connection) {
        Ok(()) => panic!("no starting changes were written: the upgrade did not need more room"),
        Err(error) => error,
    };
    assert_eq!(error.code, "DB_MIGRATION_FAILED");
    drop(connection);
    assert!(
        common::dump(&path).expect("dump after") == before,
        "the database is unchanged"
    );
}

/// Whether a pre-migration backup sits beside the database.
fn holds_a_backup(directory: &Path) -> bool {
    fs::read_dir(directory)
        .expect("read the directory")
        .map(|entry| entry.expect("an entry").file_name())
        .any(|name| {
            name.to_string_lossy()
                .starts_with("app.db.backup-premigration-")
        })
}

#[test]
fn a_failed_upgrade_leaves_the_file_unchanged_and_gives_the_startup_error() {
    let path = database_before_change_log(SEED, "");
    // Makes the change-log migration fail near its end.
    Connection::open(&path)
        .expect("open")
        .execute_batch("CREATE TABLE SyncDiagnostic (blocker TEXT)")
        .expect("add a clashing table");
    fs::write(path.with_file_name("app.db.adopted"), "test\n").expect("adoption marker");
    let before = common::dump(&path).expect("dump before");

    let error = match startup::run_with_paths(&path, None) {
        Ok(_) => panic!("startup must fail"),
        Err(error) => error,
    };
    assert_eq!(error.code, "DB_MIGRATION_FAILED");
    assert!(
        common::dump(&path).expect("dump after") == before,
        "the database is unchanged"
    );
    assert!(
        holds_a_backup(path.parent().expect("a directory")),
        "a backup was made before the upgrade"
    );
}

#[test]
fn the_startup_error_for_a_failed_upgrade_has_english_and_arabic_text() {
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("startup")
            .join("report.rs"),
    )
    .expect("read the startup report source");
    let arm = source
        .split_once("\"DB_MIGRATION_FAILED\" => (")
        .and_then(|(_, rest)| rest.split_once("),"))
        .map(|(arm, _)| arm)
        .expect("the startup error text has an arm for DB_MIGRATION_FAILED");
    let texts = arm.split('"').skip(1).step_by(2).collect::<Vec<_>>();
    assert_eq!(texts.len(), 2, "an English and an Arabic text");
    assert!(texts[0].chars().any(|c| c.is_ascii_alphabetic()), "English");
    assert!(
        texts[1]
            .chars()
            .any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)),
        "Arabic"
    );
    // The frontend has its own text for the same code.
    for locale in ["en.ts", "ar.ts"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/i18n/locales")
            .join(locale);
        let text = fs::read_to_string(path).expect("read a locale");
        let value = text
            .split_once("'startup.failed.DB_MIGRATION_FAILED': '")
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(value, _)| value);
        assert!(value.is_some_and(|value| !value.is_empty()), "{locale}");
    }
}

#[test]
fn a_new_install_gets_no_starting_changes_and_no_dataset_id() {
    let (path, db) = common::dashboard_fresh_db().expect("a new install");
    drop(db);
    let connection = Connection::open(path).expect("open");
    assert_no_starting_changes(&connection, "new file");

    // A database from before this upgrade that holds only the untouched built-in inventory.
    assert_no_starting_changes(&upgraded("", ""), "untouched database");
}

#[test]
fn a_deleted_default_inventory_is_recorded_as_deleted() {
    let connection = upgraded(
        &format!("DELETE FROM Inventory WHERE id = 'default';{SEED}"),
        "",
    );
    assert_eq!(
        scalar(
            &connection,
            "SELECT COUNT(*) FROM Inventory WHERE id = 'default'"
        ),
        0
    );
    let changes = starting_changes(&connection, "deleted default");
    let deletes = changes
        .iter()
        .filter(|change| {
            change.ops.iter().any(|operation| {
                matches!(operation, Operation::Delete(delete)
                    if delete.record_type == "Inventory" && delete.id == "default")
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(deletes.len(), 1, "one delete of the built-in inventory");
    assert!(
        deletes[0]
            .envelope
            .touches
            .iter()
            .any(|touch| touch.0 == "Inventory" && touch.1 == "default" && touch.2 == "write"),
        "the delete writes the inventory"
    );
    assert!(
        !changes.iter().flat_map(|change| &change.ops).any(
            |operation| matches!(operation, Operation::Create { record_type, id, .. }
                if record_type == "Inventory" && id == "default")
        ),
        "a deleted inventory is not created again"
    );
}

// ---- an empty database rebuilt from the log (T042, SC-007) ------------------------------------

/// Removes a test folder when dropped.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A test database whose folder is removed with it.
struct Database {
    // Fields drop in this order, so the file is closed before its folder goes.
    connection: Connection,
    _folder: Folder,
}

impl Database {
    fn new(connection: Connection) -> Self {
        let path = Path::new(connection.path().expect("a database file"));
        let folder = Folder(path.parent().expect("a folder").to_owned());
        Self {
            connection,
            _folder: folder,
        }
    }
}

/// What differs between `source` and a new install rebuilt from its log.
fn rebuilt_differences(source: &Connection) -> Vec<String> {
    let folder = Folder(common::temp_dir().expect("temporary directory"));
    rebuild_check::rebuild_from_log(source, &folder.0)
        .unwrap_or_else(|error| panic!("rebuild from the log: {error}"))
}

#[test]
fn an_empty_database_rebuilt_from_each_upgraded_fixture_has_no_differences() {
    let mut failures = Vec::new();
    for name in committed_fixtures() {
        let database = Database::new(upgraded_fixture(&name));
        for line in rebuilt_differences(&database.connection) {
            failures.push(format!("{name}: {line}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The seed has a batch at -2 (research R6), a paid amount with a part below one cent, and a batch whose history
/// is split over several changes.
#[test]
fn a_rebuild_keeps_a_negative_baseline_and_split_history() {
    let database = Database::new(upgraded(SEED, MANY_MOVEMENTS));
    assert_eq!(
        rebuilt_differences(&database.connection),
        Vec::<String>::new()
    );
}

/// A batch that was below zero at the upgrade and has risen since, but is still below zero, cannot be
/// inserted at its final quantity: it goes in at the baseline and is then raised.
#[test]
fn a_rebuild_keeps_a_negative_batch_that_has_risen_since_the_upgrade() {
    let database = Database::new(upgraded(SEED, ""));
    let connection = &database.connection;
    let actor = Actor {
        id: "user-ada".to_owned(),
        user_name: "ada".to_owned(),
        is_admin: true,
    };
    let logged = LoggedTransaction::begin(connection, &actor).expect("begin a change");
    record_movement(
        &logged,
        &actor,
        "batch-neg",
        1,
        MovementType::StockCorrection,
        None,
        MovementLink::None,
    )
    .expect("raise the negative batch");
    logged.commit().expect("commit");
    assert_eq!(
        scalar(
            connection,
            "SELECT quantity FROM ProductBatch WHERE id = 'batch-neg'"
        ),
        -1
    );

    assert_eq!(rebuilt_differences(connection), Vec::<String>::new());
}

// ---- orphan rows (T083) -------------------------------------------------------------------------

/// Old data with good records and rows whose references are missing: a customer and a product of a
/// missing inventory, a batch of a missing product, a sale of a missing customer and a sale with a
/// line of the orphan batch, and a sale of a missing user. The first and last sell from the good batch.
/// The app cannot delete `sale-orphan` (it needs the customer's name), but it can `sale-no-user`.
const ORPHANS: &str = "
PRAGMA foreign_keys = OFF;
INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES
    ('inv-1', 'Main', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES
    ('user-ada', 'Ada', 'Admin', 'ada', 'x', 'admin', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES
    ('cust-ali', 'Ali', 'Hassan', NULL, NULL, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00'),
    ('cust-lost', 'Lost', 'One', NULL, NULL, 'gone', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO Product (id, name, description, unitPrice, inventoryId, createdAt, updatedAt) VALUES
    ('prod-rice', 'Rice', NULL, 1, 'inv-1', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00'),
    ('prod-lost', 'Lost', NULL, 1, 'gone', '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES
    ('batch-good', 'prod-rice', NULL, NULL, 10, '2026-01-02T03:04:05.000+00:00'),
    ('batch-lost', 'prod-lost', NULL, NULL, 3, '2026-01-02T03:04:05.000+00:00'),
    ('batch-orphan', 'gone-prod', NULL, NULL, 4, '2026-01-02T03:04:05.000+00:00'),
    ('batch-free', 'gone-prod', NULL, NULL, 5, '2026-01-02T03:04:05.000+00:00');
INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, discount, createdAt, updatedAt) VALUES
    ('sale-good', 'user-ada', 'cust-ali', 'inv-1', 1, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00'),
    ('sale-orphan', 'user-ada', 'gone-cust', 'inv-1', 1, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00'),
    ('sale-no-user', 'gone-user', 'cust-ali', 'inv-1', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00'),
    ('sale-bad-line', 'user-ada', 'cust-ali', 'inv-1', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00', 0, '2026-03-01T10:00:00.000+00:00', '2026-03-01T10:00:00.000+00:00');
INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES
    ('line-good', 'sale-good', 'prod-rice', 'batch-good', 2, 1),
    ('line-orphan', 'sale-orphan', 'prod-rice', 'batch-good', 2, 1),
    ('line-no-user', 'sale-no-user', 'prod-rice', 'batch-good', 3, 1),
    ('line-bad', 'sale-bad-line', 'gone-prod', 'batch-orphan', 1, 1);
";

fn ids_of(connection: &Connection, table: &str) -> Vec<String> {
    connection
        .prepare(&format!("SELECT id FROM \"{table}\" ORDER BY id"))
        .expect("prepare ids")
        .query_map([], |row| row.get(0))
        .expect("query ids")
        .collect::<rusqlite::Result<_>>()
        .expect("read ids")
}

/// A new install that received everything from `source` has its good rows, and nothing was rejected.
fn received_without_orphans(source: &common::sync::Replica) -> common::sync::Replica {
    let receiver = common::sync::Replica::new_install();
    let report = receiver.pull(source);
    assert_eq!(
        (report.rejected, report.waiting, report.not_stored),
        (0, 0, 0)
    );
    receiver
}

#[test]
fn a_database_with_orphan_rows_sends_its_other_data() {
    let source = common::sync::Replica::upgraded(ORPHANS);
    let before = ids_of(&source, "Sale");

    let receiver = received_without_orphans(&source);

    assert_eq!(ids_of(&receiver, "User"), ["user-ada"]);
    assert_eq!(ids_of(&receiver, "Customer"), ["cust-ali"]);
    assert_eq!(ids_of(&receiver, "Product"), ["prod-rice"]);
    assert_eq!(ids_of(&receiver, "ProductBatch"), ["batch-good"]);
    assert_eq!(ids_of(&receiver, "Sale"), ["sale-good"]);
    assert_eq!(
        receiver.value::<i64>("ProductBatch", "batch-good", "quantity"),
        10
    );
    common::sync::assert_invariants(&receiver);
    assert_eq!(ids_of(&source, "Sale"), before, "no business row changed");
}

#[test]
fn the_orphan_rows_of_an_upgrade_are_reported_by_table() {
    let source = common::sync::Replica::upgraded(ORPHANS);

    let reported: Vec<String> = source
        .prepare("SELECT code FROM SyncDiagnostic ORDER BY code")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();

    assert_eq!(
        reported,
        [
            "orphan rows left out: Customer 1",
            "orphan rows left out: Product 1",
            "orphan rows left out: ProductBatch 3",
            "orphan rows left out: Sale 3",
        ]
    );
}

#[test]
fn later_edits_and_deletes_of_orphan_rows_keep_replay_and_exchange_working() {
    use common::sync::{assert_invariants, Replica};
    use inventory_management::products::repo as products;
    use inventory_management::sales::{write as sale_write, SalePaymentInput};
    use inventory_management::sync::replay::rebuild_all;

    let source = Replica::upgraded(ORPHANS);
    let peer = received_without_orphans(&source);

    // What the app can still do with the orphan rows.
    let pay = SalePaymentInput {
        user_id: "user-ada".to_owned(),
        amount: 1.0,
        pay_due_date: "2026-12-31T00:00:00.000Z".to_owned(),
    };
    sale_write::update_payment(&source, "sale-orphan", &pay).expect("pay an orphan sale");
    sale_write::delete(&source, "sale-no-user", "user-ada").expect("delete an orphan sale");
    products::delete(&source, "batch-free", "user-ada").expect("delete an orphan batch");
    products::delete(&source, "batch-lost", "user-ada").expect("delete a lost product's batch");
    assert_eq!(
        source.value::<i64>("ProductBatch", "batch-good", "quantity"),
        13,
        "the stock of the deleted orphan sale came back"
    );

    rebuild_all(&source).expect("rebuild after the edits");
    peer.pull(&source);
    assert_eq!(
        peer.value::<i64>("ProductBatch", "batch-good", "quantity"),
        13
    );
    assert_eq!(ids_of(&peer, "Sale"), ["sale-good"]);
    assert_invariants(&peer);

    // And the orphan database still receives.
    peer.edit_at(
        common::sync::now_ms() + 1_000,
        "user-ada",
        "Customer",
        "cust-ali",
        "address",
        "Cairo",
    );
    let report = source.pull(&peer);
    assert_eq!(report.rejected, 0);
    assert_eq!(
        source.value::<String>("Customer", "cust-ali", "address"),
        "Cairo"
    );
    rebuild_all(&source).expect("rebuild after receiving");
}

#[test]
fn deleting_the_inventory_that_holds_orphan_sales_keeps_working() {
    use common::sync::{assert_invariants, Replica};
    use inventory_management::inventories::repo as inventories;
    use inventory_management::sync::replay::rebuild_all;

    let source = Replica::upgraded(ORPHANS);
    let peer = received_without_orphans(&source);

    inventories::delete(&source, "inv-1", "user-ada").expect("delete the inventory");

    rebuild_all(&source).expect("rebuild");
    let report = peer.pull(&source);
    assert_eq!(report.rejected, 0);
    assert_eq!(ids_of(&peer, "Sale"), Vec::<String>::new());
    assert_eq!(ids_of(&peer, "Customer"), Vec::<String>::new());
    assert_invariants(&peer);
}

/// A peer does not know the left out rows, so it may delete what they refer to.
#[test]
fn a_peer_delete_of_what_an_orphan_row_refers_to_keeps_receiving_working() {
    use common::sync::{converge, Replica};
    use inventory_management::customers::repo as customers;
    use inventory_management::inventories::repo as inventories;
    use inventory_management::products::repo as products;
    use inventory_management::sales::write as sale_write;
    use inventory_management::sync::replay::rebuild_all;

    let source = Replica::upgraded(ORPHANS);
    let peer = received_without_orphans(&source);
    // The orphan sales still refer to the customer's product and batch, the other one to the customer.
    sale_write::delete(&peer, "sale-good", "user-ada").expect("delete the good sale");
    products::delete(&peer, "batch-good", "user-ada").expect("delete the good batch");
    customers::delete(&peer, "cust-ali", "user-ada").expect("delete the customer");

    let report = source.pull(&peer);

    assert_eq!(report.rejected, 0);
    assert_eq!(
        ids_of(&source, "Sale"),
        ["sale-bad-line", "sale-no-user", "sale-orphan"]
    );
    rebuild_all(&source).expect("rebuild");
    converge(&[&source, &peer]);

    inventories::delete(&peer, "inv-1", "user-ada").expect("delete the inventory");
    source.pull(&peer);
    rebuild_all(&source).expect("rebuild without the inventory");
    assert!(!ids_of(&source, "Inventory").contains(&"inv-1".to_owned()));
    assert_eq!(ids_of(&source, "Sale"), Vec::<String>::new());
}
