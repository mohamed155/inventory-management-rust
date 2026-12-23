#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 task T038: `receive` parses one change set, refuses it whole or stores its changes, and
//! decides which of them are ready.

mod common;

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;

use common::sync::{self, Replica, Shop};
use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::error::ErrorCode;
use inventory_management::startup::migrate;
use inventory_management::sync::clock::Clock;
use inventory_management::sync::format::{
    body_value, Change, Envelope, Operation, Touch, User, WriteRef,
};
use inventory_management::sync::format::{compress, stored_bytes, MAX_STORED_BYTES};
use inventory_management::sync::receive::{
    missing_for, receive, receive_as, summary, take_up_as, ReceiveReport, Summary,
};
use rusqlite::Connection;
use serde_json::{json, Value};

const DATE: &str = "2026-06-10T20:30:00.000+00:00";
const PEER: &str = "11111111-1111-4111-8111-111111111111";
const OTHER: &str = "22222222-2222-4222-8222-222222222222";
const DATASET: &str = "123e4567-e89b-42d3-a456-426614174000";
const OTHER_DATASET: &str = "7d444840-9dc0-11d1-b245-5ffdce74fad2";
/// Past any clock the tests' local changes get.
const LATER: i64 = 4_000_000_000_000;
/// The ids of new records must be UUIDs (contracts/change-format.md "Checks").
const C1: &str = "33333333-3333-4333-8333-333333333331";
const C2: &str = "33333333-3333-4333-8333-333333333332";
const OWNER: &str = "33333333-3333-4333-8333-333333333333";

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Database {
    // Fields drop in this order, so the file is closed before its folder goes.
    connection: Connection,
    directory: TempDir,
}

fn database() -> Database {
    let directory = common::temp_dir().unwrap();
    let connection = Connection::open(directory.join("app.db")).unwrap();
    migrate::ensure_bookkeeping(&connection).unwrap();
    migrate::apply_pending(&connection).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    Database {
        connection,
        directory: TempDir(directory),
    }
}

fn dump(database: &Database) -> String {
    common::dump(&database.directory.0.join("app.db")).unwrap()
}

fn text(connection: &Connection, sql: &str) -> String {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn count(connection: &Connection, sql: &str) -> i64 {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// A change of another device, with one operation or more.
#[derive(Clone)]
struct Made {
    envelope: Envelope,
}

impl Made {
    fn new(device: &str, seq: u64, ms: i64) -> Self {
        Self {
            envelope: Envelope {
                v: 1,
                app: "3.0.0".to_owned(),
                device: device.to_owned(),
                seq,
                clock: Clock { ms, counter: 0 },
                at: DATE.to_owned(),
                user: Some(User {
                    id: "peer-user".to_owned(),
                    name: "peer".to_owned(),
                }),
                seen: BTreeMap::new(),
                unapplied: Vec::new(),
                touches: Vec::new(),
                start: false,
                proof: None,
                body: json!({"ops": []}),
                extra: BTreeMap::new(),
            },
        }
    }

    fn seen(mut self, device: &str, seq: u64) -> Self {
        self.envelope.seen.insert(device.to_owned(), seq);
        self
    }

    fn unapplied(mut self, device: &str, seq: u64) -> Self {
        self.envelope
            .unapplied
            .push(WriteRef(device.to_owned(), seq));
        self
    }

    fn version(mut self, v: u32) -> Self {
        self.envelope.v = v;
        self
    }

    fn touch(mut self, record_type: &str, id: &str, role: &str) -> Self {
        self.envelope.touches.push(Touch(
            record_type.to_owned(),
            id.to_owned(),
            role.to_owned(),
        ));
        self
    }

    fn op(mut self, operation: Value) -> Self {
        let mut ops = self.envelope.body["ops"].as_array().unwrap().clone();
        ops.push(operation);
        self.envelope.body = json!({ "ops": ops });
        self
    }

    /// Creates a customer of the built-in inventory.
    fn creates_customer(self, id: &str, name: &str) -> Self {
        self.op(
            json!({"op": "create", "type": "Customer", "id": id, "fields": {
                "firstname": name, "lastname": "Peer", "phone": null, "address": null,
                "inventoryId": "default", "createdAt": DATE, "updatedAt": DATE,
            }}),
        )
        .touch("Customer", id, "write")
        .touch("Inventory", "default", "child")
    }

    fn renames_customer(self, id: &str, name: &str, replaces: (&str, u64)) -> Self {
        self.op(
            json!({"op": "set", "type": "Customer", "id": id, "fields": {
                "firstname": {"value": name, "replaces": [replaces.0, replaces.1]},
            }}),
        )
        .touch("Customer", id, "write")
        .touch("Inventory", "default", "child")
    }

    fn bytes(&self) -> Vec<u8> {
        Change::from_envelope(self.envelope.clone())
            .unwrap()
            .bytes()
            .to_vec()
    }
}

fn set_with_header(header: &Value, changes: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(header).unwrap();
    bytes.push(b'\n');
    for change in changes {
        bytes.extend_from_slice(change);
        bytes.push(b'\n');
    }
    bytes
}

fn set_of(dataset: Option<&str>, changes: &[Vec<u8>]) -> Vec<u8> {
    set_with_header(
        &json!({"format": "im-changes", "version": 1, "datasetId": dataset, "count": changes.len()}),
        changes,
    )
}

fn set(changes: &[&Made]) -> Vec<u8> {
    set_of(
        None,
        &changes.iter().map(|made| made.bytes()).collect::<Vec<_>>(),
    )
}

fn take(database: &Database, changes: &[&Made]) -> ReceiveReport {
    receive(&database.connection, &set(changes)).unwrap()
}

fn status(database: &Database, device: &str, seq: u64) -> String {
    database
        .connection
        .query_row(
            "SELECT c.status FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE d.deviceId = ?1 AND c.seq = ?2",
            (device, i64::try_from(seq).unwrap()),
            |row| row.get(0),
        )
        .unwrap()
}

fn customer_name(database: &Database, id: &str) -> String {
    database
        .connection
        .query_row(
            "SELECT firstname FROM Customer WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

fn owner(database: &Database) {
    common::seed(&database.connection, |connection| {
        connection.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
             VALUES (?2, 'Olga', 'Owner', 'olga', 'x', 'admin', ?1, ?1)",
            [DATE, OWNER],
        )
    })
    .unwrap();
}

fn customer_input(name: &str) -> CustomerInput {
    CustomerInput {
        firstname: name.to_owned(),
        lastname: "Hassan".to_owned(),
        phone: None,
        address: None,
    }
}

fn give(from: &Database, to: &Database) -> Vec<ReceiveReport> {
    let has = summary(&to.connection).unwrap();
    missing_for(&from.connection, &has)
        .unwrap()
        .iter()
        .map(|bytes| receive(&to.connection, bytes).unwrap())
        .collect()
}

#[test]
fn changes_made_on_one_device_are_applied_on_another_and_a_resend_changes_nothing() {
    let (one, two) = (database(), database());
    owner(&one);
    let customer = customers::create(&one.connection, "default", &customer_input("Sara"), OWNER)
        .unwrap()
        .id;

    let sets = missing_for(&one.connection, &Summary::default()).unwrap();
    let report = receive(&two.connection, &sets[0]).unwrap();

    assert_eq!(report.applied, 2);
    assert_eq!((report.known, report.waiting, report.rejected), (0, 0, 0));
    assert!(report
        .changed
        .iter()
        .any(|record| record.record_type == "Customer" && record.id == customer));
    assert_eq!(customer_name(&two, &customer), "Sara");
    assert_eq!(text(&two.connection, "SELECT mode FROM SyncState"), "none");

    let before = dump(&two);
    let again = receive(&two.connection, &sets[0]).unwrap();
    assert_eq!(again.known, 2);
    assert_eq!(again.applied, 0);
    assert!(again.changed.is_empty());
    assert_eq!(dump(&two), before);
}

#[test]
fn edits_travel_both_ways() {
    let (one, two) = (database(), database());
    owner(&one);
    let customer = customers::create(&one.connection, "default", &customer_input("Sara"), OWNER)
        .unwrap()
        .id;
    give(&one, &two);

    customers::update(&two.connection, &customer, &customer_input("Salma"), OWNER).unwrap();
    give(&two, &one);

    assert_eq!(customer_name(&one, &customer), "Salma");
    assert_eq!(
        summary(&one.connection).unwrap(),
        summary(&two.connection).unwrap()
    );
}

#[test]
fn a_change_waits_for_what_it_had_seen_and_is_released_when_that_arrives() {
    let database = database();
    let first = Made::new(PEER, 1, LATER).creates_customer(C1, "Ann");
    let second = Made::new(PEER, 2, LATER + 1).renames_customer(C1, "Anne", (PEER, 1));
    let third = Made::new(OTHER, 1, LATER + 2)
        .seen(PEER, 2)
        .renames_customer(C1, "Anna", (PEER, 2));

    let report = take(&database, &[&third]);
    assert_eq!((report.waiting, report.applied), (1, 0));
    let report = take(&database, &[&second]);
    assert_eq!((report.waiting, report.applied), (1, 0));
    assert_eq!(status(&database, PEER, 2), "waiting");

    let report = take(&database, &[&first]);
    assert_eq!((report.waiting, report.applied), (0, 3));
    assert_eq!(customer_name(&database, C1), "Anna");
}

#[test]
fn a_clock_not_after_what_was_seen_is_rejected() {
    let database = database();
    let first = Made::new(PEER, 1, LATER).creates_customer(C1, "Ann");
    let early = Made::new(PEER, 2, LATER).renames_customer(C1, "Anne", (PEER, 1));
    // After the rejected one, but not after the first: the whole seen prefix counts.
    let late = Made::new(PEER, 3, LATER).renames_customer(C1, "Anna", (PEER, 1));
    let other = Made::new(OTHER, 1, LATER - 5)
        .seen(PEER, 1)
        .creates_customer(C2, "Bea");

    let report = take(&database, &[&first, &early, &late, &other]);

    assert_eq!((report.applied, report.rejected), (1, 3));
    assert_eq!(status(&database, PEER, 3), "rejected");
    assert_eq!(customer_name(&database, C1), "Ann");
}

#[test]
fn a_record_unknown_in_what_was_seen_is_rejected_even_if_held() {
    let database = database();
    let first = Made::new(PEER, 1, LATER).creates_customer(C1, "Ann");
    // Another device that had not seen the create.
    let blind = Made::new(OTHER, 1, LATER + 1).renames_customer(C1, "Anne", (PEER, 1));

    take(&database, &[&first]);
    let report = take(&database, &[&blind]);

    assert_eq!(report.rejected, 1);
    assert_eq!(customer_name(&database, C1), "Ann");
}

#[test]
fn a_body_that_does_not_parse_is_rejected_but_kept_and_counted_as_seen() {
    let database = database();
    let mut bad = Made::new(PEER, 1, LATER);
    bad.envelope.body = json!({"ops": [{"op": "nonsense"}]});
    let next = Made::new(PEER, 2, LATER + 1).creates_customer(C1, "Ann");

    let report = take(&database, &[&bad, &next]);

    assert_eq!((report.rejected, report.applied), (1, 1));
    assert_eq!(summary(&database.connection).unwrap().have[PEER], 2);
}

/// A device's newer-format write of a customer, and changes around it.
fn newer_format_history() -> Vec<Made> {
    let create = Made::new(PEER, 1, LATER).creates_customer(C1, "Ann");
    let mut newer = Made::new(PEER, 2, LATER + 1)
        .version(2)
        .touch("Customer", C1, "write")
        .touch("Inventory", "default", "child");
    newer.envelope.body = json!({"something": "new"});
    // Had applied it: waits.
    let dependent = Made::new(OTHER, 1, LATER + 2)
        .seen(PEER, 2)
        .renames_customer(C1, "Anne", (PEER, 1));
    // Had it set aside too: merges.
    let without = Made::new(OTHER, 2, LATER + 3)
        .seen(PEER, 2)
        .unapplied(PEER, 2)
        .unapplied(OTHER, 1)
        .renames_customer(C1, "Anna", (PEER, 1));
    // Unrelated record: merges.
    let unrelated = Made::new(OTHER, 3, LATER + 4)
        .seen(PEER, 2)
        .creates_customer(C2, "Bea");
    vec![create, newer, dependent, without, unrelated]
}

#[test]
fn newer_changes_and_what_depends_on_them_wait_for_an_update_in_any_order() {
    let history = newer_format_history();
    let expected = [
        (PEER, 1, "ready"),
        (PEER, 2, "needs_update"),
        (OTHER, 1, "needs_update"),
        (OTHER, 2, "ready"),
        (OTHER, 3, "ready"),
    ];
    let orders: [[usize; 5]; 4] = [
        [0, 1, 2, 3, 4],
        [4, 3, 2, 1, 0],
        [2, 4, 0, 3, 1],
        [3, 0, 4, 1, 2],
    ];
    for order in orders {
        let database = database();
        let mut update_needed = false;
        for index in order {
            update_needed = take(&database, &[&history[index]]).update_needed;
        }
        for (device, seq, wanted) in expected {
            assert_eq!(status(&database, device, seq), wanted, "{order:?} {seq}");
        }
        assert!(update_needed);
        assert_eq!(customer_name(&database, C1), "Anna");
        assert_eq!(customer_name(&database, C2), "Bea");
    }
}

#[test]
fn a_record_that_only_a_newer_change_can_have_created_makes_its_contents_wait() {
    let database = database();
    let mut newer = Made::new(PEER, 1, LATER)
        .version(2)
        .touch("Inventory", "inv-new", "write");
    newer.envelope.body = json!({"x": 1});
    let inside = Made::new(PEER, 2, LATER + 1)
        .touch("Customer", C1, "write")
        .touch("Inventory", "inv-new", "child");

    let report = take(&database, &[&newer, &inside]);

    assert_eq!(report.needs_update, 2);
    assert!(report.update_needed);
}

#[test]
fn a_refused_set_changes_nothing() {
    let database = database();
    let change = Made::new(PEER, 1, LATER)
        .creates_customer(C1, "Ann")
        .bytes();
    database
        .connection
        .execute(
            "INSERT INTO SyncDataset (id, datasetId) VALUES (1, ?1)",
            [DATASET],
        )
        .unwrap();
    let header = |value: Value| set_with_header(&value, std::slice::from_ref(&change));
    let many = vec![change.clone(); 501];
    let cases: Vec<(Vec<u8>, ErrorCode)> = vec![
        (
            set_of(Some(OTHER_DATASET), std::slice::from_ref(&change)),
            ErrorCode::DatasetMismatch,
        ),
        (set_of(None, &many), ErrorCode::SetTooLarge),
        (vec![b' '; 16 * 1024 * 1024 + 1], ErrorCode::SetTooLarge),
        (b"not json\n".to_vec(), ErrorCode::SetMalformed),
        (Vec::new(), ErrorCode::SetMalformed),
        (
            header(json!({"format": "other", "version": 1, "datasetId": null, "count": 1})),
            ErrorCode::SetMalformed,
        ),
        (
            header(json!({"format": "im-changes", "version": 2, "datasetId": null, "count": 1})),
            ErrorCode::SetMalformed,
        ),
        (
            header(json!({"format": "im-changes", "version": 1, "datasetId": "x", "count": 1})),
            ErrorCode::SetMalformed,
        ),
        (
            header(json!({"format": "im-changes", "version": 1, "datasetId": null, "count": 2})),
            ErrorCode::SetMalformed,
        ),
    ];
    let before = dump(&database);
    for (bytes, code) in cases {
        let error = receive(&database.connection, &bytes).unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(dump(&database), before);
    }
}

#[test]
fn a_device_without_a_dataset_id_adopts_the_one_it_first_merges_with() {
    let database = database();
    let change = Made::new(PEER, 1, LATER)
        .creates_customer(C1, "Ann")
        .bytes();

    receive(&database.connection, &set_of(Some(DATASET), &[change])).unwrap();

    assert_eq!(
        text(&database.connection, "SELECT datasetId FROM SyncDataset"),
        DATASET
    );
}

#[test]
fn a_set_that_stores_no_change_does_not_give_its_dataset_id() {
    let database = database();
    let sets = [
        ("empty", set_of(Some(DATASET), &[])),
        (
            "bad envelope only",
            set_of(Some(DATASET), &[b"{}".to_vec()]),
        ),
    ];

    for (name, bytes) in sets {
        receive(&database.connection, &bytes).unwrap();

        assert_eq!(
            count(&database.connection, "SELECT COUNT(*) FROM SyncDataset"),
            0,
            "{name}"
        );
    }

    // The real source is still accepted.
    let change = Made::new(PEER, 1, LATER)
        .creates_customer(C1, "Ann")
        .bytes();
    let real = "33333333-3333-4333-8333-333333333333";
    receive(&database.connection, &set_of(Some(real), &[change])).unwrap();
    assert_eq!(
        text(&database.connection, "SELECT datasetId FROM SyncDataset"),
        real
    );
}

#[test]
fn a_bad_envelope_is_not_stored_and_the_rest_of_the_set_is() {
    let database = database();
    let good = Made::new(PEER, 1, LATER).creates_customer(C1, "Ann");
    let mut bad = Vec::new();
    bad.push(b"{}".to_vec());
    let mut upper = Made::new(PEER, 2, LATER + 1);
    upper.envelope.device = "AAAAAAAA-1111-4111-8111-111111111111".to_owned();
    bad.push(upper.bytes());
    bad.push(Made::new(PEER, 0, LATER).bytes());
    bad.push(Made::new(PEER, u64::MAX, LATER).bytes());
    bad.push(Made::new(PEER, 2, LATER).version(0).bytes());
    bad.push(Made::new(PEER, 2, -1).bytes());
    bad.push(Made::new(PEER, 2, LATER).seen(PEER, 1).bytes());
    bad.push(Made::new(PEER, 2, LATER).unapplied(OTHER, 1).bytes());
    bad.push(
        Made::new(PEER, 2, LATER)
            .touch("Customer", "c", "owns")
            .bytes(),
    );
    let mut undated = Made::new(PEER, 2, LATER);
    undated.envelope.at = "yesterday".to_owned();
    bad.push(undated.bytes());
    let refused = bad.len();
    bad.push(good.bytes());

    let report = receive(&database.connection, &set_of(None, &bad)).unwrap();

    assert_eq!(report.not_stored, refused);
    assert_eq!(report.applied, 1);
    assert_eq!(
        count(&database.connection, "SELECT COUNT(*) FROM \"Change\""),
        1
    );
}

#[test]
fn a_reused_id_keeps_the_first_change_and_keeps_the_payload_unchanged() {
    let database = database();
    let first = Made::new(PEER, 1, LATER).creates_customer(C1, "Ann");
    let mut with_extra = first.clone();
    with_extra
        .envelope
        .extra
        .insert("later".to_owned(), json!(1));
    let second = Made::new(PEER, 1, LATER).creates_customer(C1, "Zed");

    let report = take(&database, &[&with_extra, &second, &with_extra]);

    assert_eq!((report.applied, report.not_stored, report.known), (1, 1, 1));
    let payload: Vec<u8> = database
        .connection
        .query_row("SELECT payload FROM \"Change\"", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored_bytes(&payload).unwrap(), with_extra.bytes());
}

#[test]
fn a_change_under_this_devices_id_that_it_never_made_gives_it_a_new_id() {
    let database = database();
    owner(&database);
    let own = text(
        &database.connection,
        "SELECT d.deviceId FROM DeviceSelf s JOIN Device d ON d.localId = s.device",
    );
    let lost = Made::new(&own, 2, LATER).creates_customer(C1, "Ann");

    take(&database, &[&lost]);

    let new = text(
        &database.connection,
        "SELECT d.deviceId FROM DeviceSelf s JOIN Device d ON d.localId = s.device",
    );
    assert_ne!(new, own);
    // Saving still works.
    customers::create(
        &database.connection,
        "default",
        &customer_input("Sara"),
        OWNER,
    )
    .unwrap();
}

#[test]
fn a_failure_while_applying_leaves_nothing_of_the_set() {
    let database = database();
    let good = Made::new(PEER, 1, LATER).creates_customer(C1, "Ann");
    database
        .connection
        .execute_batch(
            "CREATE TEMP TRIGGER fail_customer BEFORE INSERT ON Customer
             BEGIN SELECT RAISE(ABORT, 'INJECTED'); END;",
        )
        .unwrap();
    let before = dump(&database);

    assert!(receive(&database.connection, &set(&[&good])).is_err());

    assert_eq!(dump(&database), before);
}

#[test]
fn operations_of_the_hand_made_changes_parse() {
    let made = Made::new(PEER, 1, LATER).creates_customer(C1, "Ann");
    let operations: Vec<Operation> = made.envelope.operations().unwrap();
    assert_eq!(body_value(operations).unwrap(), made.envelope.body);
}

/// The starting changes of every upgraded fixture pass the checks of a receiving device (research R10).
#[test]
fn the_starting_changes_of_the_fixtures_are_all_applied_on_a_new_install() {
    for name in [
        "electron-contacts.db",
        "electron-products.db",
        "electron-purchases.db",
        "electron-sales.db",
        "electron-dashboard.db",
    ] {
        let path = common::copy_fixture(name).unwrap();
        let _directory = TempDir(path.parent().unwrap().to_path_buf());
        let upgraded = Connection::open(&path).unwrap();
        common::migrate_to_before_upgrade(&upgraded).unwrap();
        migrate::apply_pending(&upgraded).unwrap();
        let joining = database();

        for bytes in missing_for(&upgraded, &Summary::default()).unwrap() {
            let report = receive(&joining.connection, &bytes).unwrap();
            assert_eq!(
                (report.rejected, report.needs_update, report.not_stored),
                (0, 0, 0),
                "{name}"
            );
        }

        for table in [
            "Customer",
            "Provider",
            "Product",
            "ProductBatch",
            "Sale",
            "Purchase",
        ] {
            let sql = format!("SELECT COUNT(*) FROM \"{table}\"");
            assert_eq!(
                count(&joining.connection, &sql),
                count(&upgraded, &sql),
                "{name} {table}"
            );
        }
        assert_eq!(
            count(
                &joining.connection,
                "SELECT COUNT(*) FROM \"Change\" WHERE status = 'waiting'"
            ),
            0,
            "{name}"
        );
    }
}

// ---- newer versions (T062, FR-052) ------------------------------------------------------------------

/// The same change as a newer format would send it: a higher `v`, which this app cannot read.
fn newer_version(line: &[u8]) -> Vec<u8> {
    let mut change = sync::envelope(line);
    change["v"] = json!(2);
    change.to_string().into_bytes()
}

/// Every compared row except the stored changes, whose bytes differ by `v`.
fn without_log(replica: &Replica) -> Vec<String> {
    let mut rows = sync::snapshot(replica);
    rows.retain(|row| !row.starts_with("Change "));
    rows
}

fn statuses_of(replica: &Replica) -> Vec<String> {
    replica
        .prepare("SELECT status FROM \"Change\" ORDER BY clockMs, counter, device")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// A shop, then a newer-format price, a later one that had seen it, and an unrelated customer.
fn history() -> (Replica, Shop, Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let source = Replica::new_install();
    let shop = Shop::open(&source, "owner");
    let base = source.lines();
    let at = sync::now_ms();
    source.edit_at(at, &shop.user, "Product", &shop.product, "unitPrice", 3.0);
    source.edit_at(
        at + 1,
        &shop.user,
        "Product",
        &shop.product,
        "unitPrice",
        4.0,
    );
    source.customer_at(at + 2, &shop.user, "0100");
    let later = source.lines().split_off(base.len());
    (source, shop, base, later)
}

#[test]
fn a_newer_change_is_stored_passed_on_and_applied_after_the_update() {
    let (source, shop, base, mut later) = history();
    let reference = Replica::new_install();
    reference.receive_lines(&source, &base);
    reference.receive_lines(&source, &later);

    later[0] = newer_version(&later[0]);
    let old = Replica::new_install();
    old.receive_lines(&source, &base);
    let report = old.receive_lines(&source, &later);

    assert_eq!(
        (report.applied, report.needs_update, report.rejected),
        (1, 2, 0)
    );
    assert!(report.update_needed);
    assert_eq!(
        old.value::<f64>("Product", &shop.product, "unitPrice"),
        sync::PRICE
    );
    // Passed on byte for byte.
    let passed: Vec<Vec<u8>> = old.lines();
    assert!(later.iter().all(|line| passed.contains(line)));

    // An update that still cannot read it changes nothing, not even when it was first noted.
    let before = common::dump(&old.path()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(take_up_as(&old, 1).unwrap(), 0);
    assert_eq!(common::dump(&old.path()).unwrap(), before);
    assert_eq!(take_up_as(&old, 2).unwrap(), 2);

    assert!(statuses_of(&old).iter().all(|status| status == "ready"));
    assert_eq!(without_log(&old), without_log(&reference));
    sync::assert_invariants(&old);
    assert_eq!(take_up_as(&old, 2).unwrap(), 0);
}

#[test]
fn startup_applies_what_an_older_app_set_aside() {
    let (source, _, base, later) = history();
    let lines: Vec<Vec<u8>> = base.into_iter().chain(later).collect();
    let reference = Replica::new_install();
    reference.receive_lines(&source, &lines);

    let phone = Replica::new_install();
    let set = sync::set_of(source.dataset_id().as_deref(), &lines);
    // An app that knows no body version sets every change aside.
    let report = receive_as(&phone, &set, 0).unwrap();
    assert_eq!((report.applied, report.needs_update), (0, lines.len()));
    assert_eq!(phone.count("Product"), 0);

    inventory_management::startup::run_with_paths(&phone.path(), None).expect("start the app");

    assert!(statuses_of(&phone).iter().all(|status| status == "ready"));
    assert_eq!(without_log(&phone), without_log(&reference));
}

/// The stored payload is compressed (T090). What is passed on is the received line, byte for byte.
#[test]
fn a_payload_is_stored_compressed_and_passed_on_byte_for_byte() {
    let database = database();
    owner(&database);
    // Odd spacing and a repeated text: a rewrite would lose the first, and the second compresses.
    let mut line = Made::new(PEER, 1, LATER)
        .creates_customer(C1, "Ann")
        .bytes();
    line.truncate(line.len() - 1);
    line.extend_from_slice(format!(",   \"extra\" :  \"{}\" }}", "again ".repeat(200)).as_bytes());

    receive(
        &database.connection,
        &set_of(None, std::slice::from_ref(&line)),
    )
    .unwrap();

    let stored: Vec<u8> = database
        .connection
        .query_row(
            "SELECT payload FROM \"Change\" c JOIN Device d ON d.localId = c.device WHERE d.deviceId = ?1",
            [PEER],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        stored.len() < line.len() / 2,
        "{} of {}",
        stored.len(),
        line.len()
    );
    assert_eq!(stored_bytes(&stored).unwrap(), line);
    let offered = missing_for(&database.connection, &Summary::default()).unwrap();
    assert!(offered.iter().any(|set| set
        .split(|byte| *byte == b'\n')
        .any(|offered| offered == line)));
}

#[test]
fn a_stored_payload_inflates_only_within_its_limit_and_only_when_whole() {
    let at_limit = vec![b' '; MAX_STORED_BYTES];
    let stored = compress(&at_limit).unwrap();
    assert_eq!(stored_bytes(&stored).unwrap().len(), MAX_STORED_BYTES);
    assert!(compress(&vec![b' '; MAX_STORED_BYTES + 1]).is_err());

    // A small stream that inflates past the limit, as a damaged or hostile database may hold.
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&vec![0; MAX_STORED_BYTES + 1]).unwrap();
    let bomb = encoder.finish().unwrap();
    assert!(bomb.len() < 1024 * 1024);
    assert!(stored_bytes(&bomb).is_err());

    let whole = compress(b"{\"v\":1}").unwrap();
    assert!(stored_bytes(&whole[..whole.len() - 1]).is_err());
    assert!(stored_bytes(&[whole.as_slice(), b"x"].concat()).is_err());
    assert!(stored_bytes(b"{\"v\":1}").is_err());
}
