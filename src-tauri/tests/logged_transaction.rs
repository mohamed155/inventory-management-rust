#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `sync::LoggedTransaction` (spec 011, T013): one change per user action, built from the rows the
//! capture triggers recorded. Outside a logged transaction (mode `none`) a write is refused.

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use inventory_management::error::ErrorCode;
use inventory_management::ledger::movements::{record_movement, MovementLink};
use inventory_management::ledger::payments::{record_payment, PaymentTarget};
use inventory_management::ledger::{MovementType, PaymentKind};
use inventory_management::startup::migrate;
use inventory_management::sync::actor::Actor;
use inventory_management::sync::clock::{Clock, TimeSource};
use inventory_management::sync::format::{Change, Envelope, Operation, Replaces, Touch, WriteRef};
use inventory_management::sync::receive::receive;
use inventory_management::sync::transaction::LoggedTransaction;

const AT: &str = "2026-01-02T03:04:05.000+00:00";
const USER: &str = "user-1";

struct FixedTime(i64);

impl TimeSource for FixedTime {
    fn now_ms(&self) -> i64 {
        self.0
    }
}

fn database() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    migrate::ensure_bookkeeping(&connection).unwrap();
    migrate::apply_pending(&connection).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    // Written in mode `apply`, so the setup logs no change and takes no seq or clock.
    set_mode(&connection, "apply");
    connection
        .execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, 'O', 'W', 'owner', 'hash', 'admin', ?2, ?2)",
            params![USER, AT],
        )
        .unwrap();
    set_mode(&connection, "none");
    connection
}

/// [`database`] with its user in the log, which a sale or purchase refers to. The user arrives as
/// another device's starting change, so this device's seqs still start at 1.
fn database_with_logged_user() -> Connection {
    let connection = database();
    set_mode(&connection, "apply");
    connection
        .execute("DELETE FROM User WHERE id = ?1", [USER])
        .unwrap();
    set_mode(&connection, "none");
    let device = "99999999-9999-4999-8999-999999999999";
    let start = Change::from_envelope(Envelope {
        v: 1,
        app: "3.0.0".to_owned(),
        device: device.to_owned(),
        seq: 1,
        clock: Clock { ms: 1, counter: 0 },
        at: AT.to_owned(),
        user: None,
        seen: Default::default(),
        unapplied: Vec::new(),
        touches: vec![Touch(
            "User".to_owned(),
            USER.to_owned(),
            "write".to_owned(),
        )],
        start: true,
        proof: None,
        body: json!({"ops": [{"op": "create", "type": "User", "id": USER, "fields": {
            "firstname": "O", "lastname": "W", "username": "owner", "password": "hash",
            "role": "admin", "createdAt": AT, "updatedAt": AT}}]}),
        extra: Default::default(),
    })
    .unwrap();
    let mut set = serde_json::to_vec(
        &json!({"format": "im-changes", "version": 1, "datasetId": null, "count": 1}),
    )
    .unwrap();
    set.push(b'\n');
    set.extend_from_slice(start.bytes());
    set.push(b'\n');
    assert_eq!(receive(&connection, &set).unwrap().applied, 1);
    connection
}

fn set_mode(connection: &Connection, mode: &str) {
    connection
        .execute("UPDATE SyncState SET mode = ?1", [mode])
        .unwrap();
}

fn actor() -> Actor {
    Actor {
        id: USER.to_owned(),
        user_name: "owner".to_owned(),
        is_admin: true,
    }
}

fn logged(connection: &Connection, work: impl FnOnce(&LoggedTransaction<'_>)) {
    let actor = actor();
    let transaction = LoggedTransaction::begin(connection, &actor).unwrap();
    work(&transaction);
    transaction.commit().unwrap();
}

fn run(transaction: &LoggedTransaction<'_>, sql: &str) {
    transaction.execute_batch(sql).unwrap();
}

fn add_inventory(transaction: &LoggedTransaction<'_>, id: &str) {
    run(
        transaction,
        &format!(
            "INSERT INTO Inventory (id, name, createdAt, updatedAt, currency) VALUES ('{id}', '{id}', '{AT}', '{AT}', 'EGP')"
        ),
    );
}

fn add_customer(transaction: &LoggedTransaction<'_>, id: &str, inventory: &str) {
    run(
        transaction,
        &format!(
            "INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES ('{id}', 'Sara', 'Hassan', NULL, NULL, '{inventory}', '{AT}', '{AT}')"
        ),
    );
}

/// A product and a batch holding `quantity` in the `default` inventory, logged as one change.
fn add_stock(transaction: &LoggedTransaction<'_>, product: &str, batch: &str, quantity: i64) {
    run(
        transaction,
        &format!(
            "INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES ('{product}', 'Rice', 2.5, 0, 'default', '{AT}', '{AT}');
             INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES ('{batch}', '{product}', 0, '{AT}')"
        ),
    );
    record_movement(
        transaction,
        &actor(),
        batch,
        quantity,
        MovementType::StartingQuantity,
        None,
        MovementLink::None,
    )
    .unwrap();
}

fn add_sale(transaction: &LoggedTransaction<'_>, id: &str, customer: &str) {
    run(
        transaction,
        &format!(
            "INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('{id}', '{USER}', '{customer}', 'default', 0, 0, '{AT}', '{AT}', '{AT}', '{AT}')"
        ),
    );
}

fn add_line(transaction: &LoggedTransaction<'_>, id: &str, sale: &str, batch: &str, quantity: i64) {
    run(
        transaction,
        &format!(
            "INSERT INTO SaleItem (id, saleId, productId, batchId, quantity, unitPrice) VALUES ('{id}', '{sale}', '1d000000-0000-4000-8000-000000000009', '{batch}', {quantity}, 2.5)"
        ),
    );
}

fn sell(
    transaction: &LoggedTransaction<'_>,
    batch: &str,
    change: i64,
    kind: MovementType,
    sale: &str,
) {
    record_movement(
        transaction,
        &actor(),
        batch,
        change,
        kind,
        None,
        MovementLink::Sale(sale),
    )
    .unwrap();
}

fn count(connection: &Connection, sql: &str) -> i64 {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn changes(connection: &Connection) -> Vec<Change> {
    let mut statement = connection
        .prepare("SELECT payload FROM \"Change\" ORDER BY id")
        .unwrap();
    let payloads = statement
        .query_map([], |row| row.get::<_, Vec<u8>>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    payloads
        .iter()
        .map(|bytes| Change::from_stored(bytes).unwrap())
        .collect()
}

fn last_change(connection: &Connection) -> Change {
    changes(connection).pop().unwrap()
}

/// The operations of the newest change as JSON, which reads well in assertions.
fn last_ops(connection: &Connection) -> Vec<Value> {
    let body = last_change(connection).envelope.body;
    body["ops"].as_array().unwrap().clone()
}

fn op_names(ops: &[Value]) -> Vec<String> {
    ops.iter()
        .map(|op| {
            let target = op["type"].as_str().unwrap_or_default();
            format!("{} {target}", op["op"].as_str().unwrap())
                .trim_end()
                .to_owned()
        })
        .collect()
}

fn touch(record_type: &str, id: &str, role: &str) -> Touch {
    Touch(record_type.to_owned(), id.to_owned(), role.to_owned())
}

fn assert_clean(connection: &Connection) {
    assert_eq!(count(connection, "SELECT count(*) FROM PendingOp"), 0);
    assert_eq!(
        count(
            connection,
            "SELECT count(*) FROM SyncState WHERE mode = 'none' AND currentChange IS NULL"
        ),
        1
    );
    assert_eq!(
        count(
            connection,
            "SELECT count(*) FROM sqlite_temp_master WHERE name LIKE '_sync%'"
        ),
        0
    );
}

fn device_id(connection: &Connection) -> String {
    connection
        .query_row(
            "SELECT d.deviceId FROM DeviceSelf s JOIN Device d ON d.localId = s.device",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn every_commit_writes_one_change_with_the_next_seq() {
    let connection = database();

    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default")
    });
    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000005", "default")
    });

    let all = changes(&connection);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].envelope.seq, 1);
    assert_eq!(all[1].envelope.seq, 2);
    assert!(all[0].envelope.clock < all[1].envelope.clock);
    let envelope = &all[0].envelope;
    assert_eq!(envelope.v, 1);
    assert_eq!(envelope.device, device_id(&connection));
    assert_eq!(envelope.user.as_ref().unwrap().id, USER);
    assert_eq!(envelope.user.as_ref().unwrap().name, "owner");
    assert!(envelope.seen.is_empty() && envelope.unapplied.is_empty());
    assert!(!envelope.start);
    assert_eq!(
        envelope.touches,
        vec![
            touch("Customer", "1d000000-0000-4000-8000-000000000004", "write"),
            touch("Inventory", "default", "child")
        ]
    );
    let ops = all[0].operations().unwrap();
    let Operation::Create { id, fields, .. } = &ops[0] else {
        panic!("expected a create");
    };
    assert_eq!(id, "1d000000-0000-4000-8000-000000000004");
    assert_eq!(fields["firstname"], json!("Sara"));
    assert_eq!(fields["phone"], Value::Null);
    assert!(!fields.contains_key("id"));
    assert_eq!(
        count(
            &connection,
            "SELECT count(*) FROM \"Change\" WHERE status = 'ready' AND formatVersion = 1 AND userName = 'owner'"
        ),
        2
    );
    assert_eq!(count(&connection, "SELECT count(*) FROM ChangeTouch"), 4);
    assert_clean(&connection);
}

#[test]
fn an_empty_commit_writes_no_change_and_takes_no_seq_or_device() {
    let connection = database();

    logged(&connection, |_| {});
    // A change to a derived column only captures nothing.
    logged(&connection, |t| {
        run(t, "UPDATE Sale SET paidAmount = 1 WHERE id = 'none'")
    });

    assert_eq!(count(&connection, "SELECT count(*) FROM \"Change\""), 0);
    assert_eq!(count(&connection, "SELECT count(*) FROM Device"), 0);
    assert_clean(&connection);
    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default")
    });
    assert_eq!(last_change(&connection).envelope.seq, 1);
}

#[test]
fn dropping_it_rolls_back_data_mode_and_pending_rows() {
    let connection = database();
    {
        let actor = actor();
        let transaction = LoggedTransaction::begin(&connection, &actor).unwrap();
        add_customer(
            &transaction,
            "1d000000-0000-4000-8000-000000000004",
            "default",
        );
        assert_eq!(count(&transaction, "SELECT count(*) FROM PendingOp"), 1);
    }

    assert_eq!(count(&connection, "SELECT count(*) FROM Customer"), 0);
    assert_eq!(count(&connection, "SELECT count(*) FROM \"Change\""), 0);
    assert_eq!(count(&connection, "SELECT count(*) FROM Device"), 0);
    assert_clean(&connection);
}

#[test]
fn a_row_inserted_and_deleted_in_one_transaction_writes_nothing() {
    let connection = database();

    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default");
        run(
            t,
            "DELETE FROM Customer WHERE id = '1d000000-0000-4000-8000-000000000004'",
        );
    });

    assert_eq!(count(&connection, "SELECT count(*) FROM \"Change\""), 0);
    assert_clean(&connection);
}

#[test]
fn a_parent_delete_with_cascaded_children_is_one_operation() {
    let connection = database();
    logged(&connection, |t| {
        add_inventory(t, "1d000000-0000-4000-8000-0000000000f1");
        add_inventory(t, "1d000000-0000-4000-8000-0000000000f2");
        add_customer(
            t,
            "1d000000-0000-4000-8000-000000000004",
            "1d000000-0000-4000-8000-0000000000f1",
        );
        add_customer(
            t,
            "1d000000-0000-4000-8000-000000000005",
            "1d000000-0000-4000-8000-0000000000f2",
        );
        run(
            t,
            &format!(
                "INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES ('1d000000-0000-4000-8000-00000000000a', 'Tea', 1, 0, '1d000000-0000-4000-8000-0000000000f1', '{AT}', '{AT}');
                 INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES ('1d000000-0000-4000-8000-000000000003', '1d000000-0000-4000-8000-00000000000a', 0, '{AT}')"
            ),
        );
        record_movement(
            t,
            &actor(),
            "1d000000-0000-4000-8000-000000000003",
            3,
            MovementType::StartingQuantity,
            None,
            MovementLink::None,
        )
        .unwrap();
    });

    logged(&connection, |t| {
        run(
            t,
            "DELETE FROM Inventory WHERE id = '1d000000-0000-4000-8000-0000000000f1'",
        );
        run(
            t,
            "DELETE FROM Customer WHERE id = '1d000000-0000-4000-8000-000000000005'",
        );
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["delete Inventory", "delete Customer"]);
    assert_eq!(ops[0]["id"], "1d000000-0000-4000-8000-0000000000f1");
    assert_eq!(ops[0]["movements"], json!([]));
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![
            touch("Customer", "1d000000-0000-4000-8000-000000000005", "write"),
            touch("Inventory", "1d000000-0000-4000-8000-0000000000f1", "write"),
        ]
    );
    assert_clean(&connection);
}

#[test]
fn a_sale_that_creates_a_customer_is_one_change() {
    let connection = database_with_logged_user();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            10,
        )
    });

    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default");
        add_sale(
            t,
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000004",
        );
        record_payment(
            t,
            &actor(),
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            250,
            PaymentKind::Payment,
        )
        .unwrap();
        add_line(
            t,
            "1d000000-0000-4000-8000-000000000006",
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000001",
            4,
        );
        sell(
            t,
            "1d000000-0000-4000-8000-000000000001",
            -4,
            MovementType::Sale,
            "1d000000-0000-4000-8000-00000000000d",
        );
    });

    let ops = last_ops(&connection);
    assert_eq!(
        op_names(&ops),
        ["create Customer", "create Sale", "items Sale", "payment"]
    );
    assert!(ops[1]["fields"].get("paidAmount").is_none());
    assert_eq!(
        ops[1]["fields"]["customerId"],
        "1d000000-0000-4000-8000-000000000004"
    );
    let items = &ops[2];
    assert_eq!(items["replaces"], json!([]));
    assert_eq!(
        items["lines"],
        json!([{"id": "1d000000-0000-4000-8000-000000000006", "productId": "1d000000-0000-4000-8000-000000000009", "batchId": "1d000000-0000-4000-8000-000000000001", "quantity": 4, "unitPrice": 2.5}])
    );
    assert_eq!(items["movements"][0]["change"], -4);
    assert_eq!(
        items["movements"][0]["saleId"],
        "1d000000-0000-4000-8000-00000000000d"
    );
    assert!(items.get("payment").is_none());
    assert_eq!(ops[3]["cents"], 250);
    assert!(ops[3].get("replaces").is_none());
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![
            touch("Customer", "1d000000-0000-4000-8000-000000000004", "refer"),
            touch("Customer", "1d000000-0000-4000-8000-000000000004", "write"),
            touch("Inventory", "default", "child"),
            touch("Product", "1d000000-0000-4000-8000-000000000009", "child"),
            touch("Product", "1d000000-0000-4000-8000-000000000009", "refer"),
            touch(
                "ProductBatch",
                "1d000000-0000-4000-8000-000000000001",
                "child"
            ),
            touch(
                "ProductBatch",
                "1d000000-0000-4000-8000-000000000001",
                "refer"
            ),
            touch("Sale", "1d000000-0000-4000-8000-00000000000d", "child"),
            touch("Sale", "1d000000-0000-4000-8000-00000000000d", "write"),
            touch("User", USER, "refer"),
        ]
    );
    assert_eq!(
        count(&connection, "SELECT count(*) FROM FieldHead"),
        0,
        "a created record has no field heads"
    );
    assert_clean(&connection);
}

#[test]
fn two_updates_to_the_same_field_become_one_write_of_the_final_value() {
    let connection = database();
    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default")
    });

    logged(&connection, |t| {
        run(
            t,
            "UPDATE Customer SET firstname = 'A' WHERE id = '1d000000-0000-4000-8000-000000000004'",
        );
        run(
            t,
            "UPDATE Customer SET firstname = 'B' WHERE id = '1d000000-0000-4000-8000-000000000004'",
        );
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["set Customer"]);
    assert_eq!(
        ops[0]["fields"],
        json!({"firstname": {"value": "B", "replaces": [device_id(&connection), 1]}})
    );
    assert_eq!(
        count(
            &connection,
            "SELECT seq FROM FieldHead WHERE recordId = '1d000000-0000-4000-8000-000000000004' AND field = 'firstname'"
        ),
        2
    );

    // A value set and set back is not a change.
    logged(&connection, |t| {
        run(
            t,
            "UPDATE Customer SET firstname = 'C' WHERE id = '1d000000-0000-4000-8000-000000000004'",
        );
        run(
            t,
            "UPDATE Customer SET firstname = 'B' WHERE id = '1d000000-0000-4000-8000-000000000004'",
        );
    });
    assert_eq!(changes(&connection).len(), 2);

    // The next write replaces the newest one.
    logged(&connection, |t| {
        run(
            t,
            "UPDATE Customer SET firstname = 'D' WHERE id = '1d000000-0000-4000-8000-000000000004'",
        )
    });
    assert_eq!(
        last_ops(&connection)[0]["fields"]["firstname"]["replaces"],
        json!([device_id(&connection), 2])
    );
}

#[test]
fn only_the_untouched_default_inventory_replaces_builtin() {
    let connection = database();

    logged(&connection, |t| {
        run(t, "UPDATE Inventory SET name = 'Shop' WHERE id = 'default'")
    });
    let Operation::Set { fields, .. } = &last_change(&connection).operations().unwrap()[0] else {
        panic!("expected a set");
    };
    assert_eq!(fields["name"].replaces, Replaces::Builtin);

    logged(&connection, |t| {
        add_inventory(t, "1d000000-0000-4000-8000-0000000000f1")
    });
    logged(&connection, |t| {
        run(
            t,
            "UPDATE Inventory SET name = 'B' WHERE id = '1d000000-0000-4000-8000-0000000000f1'",
        )
    });
    let Operation::Set { fields, .. } = &last_change(&connection).operations().unwrap()[0] else {
        panic!("expected a set");
    };
    assert_eq!(
        fields["name"].replaces,
        Replaces::Write(WriteRef(device_id(&connection), 2))
    );
}

#[test]
fn a_quantity_change_is_logged_as_a_movement_not_as_a_batch_update() {
    let connection = database();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            10,
        )
    });
    assert_eq!(
        op_names(&last_ops(&connection)),
        ["create Product", "create ProductBatch", "movement"]
    );
    assert!(last_ops(&connection)[1]["fields"].get("quantity").is_none());
    assert!(last_ops(&connection)[2].get("replaces").is_none());

    logged(&connection, |t| {
        record_movement(
            t,
            &actor(),
            "1d000000-0000-4000-8000-000000000001",
            -3,
            MovementType::StockCorrection,
            Some("count"),
            MovementLink::None,
        )
        .unwrap();
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["movement"]);
    assert_eq!(ops[0]["change"], -3);
    assert_eq!(ops[0]["kind"], "stock_correction");
    assert_eq!(ops[0]["replaces"], json!([device_id(&connection), 1]));
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![
            touch("Inventory", "default", "child"),
            touch("Product", "1d000000-0000-4000-8000-000000000009", "child"),
            touch(
                "ProductBatch",
                "1d000000-0000-4000-8000-000000000001",
                "write"
            ),
        ]
    );
    assert_eq!(
        count(
            &connection,
            "SELECT seq FROM FieldHead WHERE recordId = '1d000000-0000-4000-8000-000000000001' AND field = 'count_correction'"
        ),
        2
    );
}

#[test]
fn a_paid_correction_without_a_line_change_is_a_payment_that_replaces() {
    let connection = database_with_logged_user();
    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default");
        add_sale(
            t,
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000004",
        );
        record_payment(
            t,
            &actor(),
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            500,
            PaymentKind::Payment,
        )
        .unwrap();
    });

    logged(&connection, |t| {
        record_payment(
            t,
            &actor(),
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            -100,
            PaymentKind::Correction,
        )
        .unwrap();
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["payment"]);
    assert_eq!(ops[0]["replaces"], json!([device_id(&connection), 1]));
    assert_eq!(
        count(
            &connection,
            "SELECT seq FROM FieldHead WHERE recordId = '1d000000-0000-4000-8000-00000000000d' AND field = 'paid_correction'"
        ),
        2
    );
}

#[test]
fn removing_a_line_sends_the_remaining_lines_and_the_correction_with_the_items() {
    let connection = database_with_logged_user();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            10,
        )
    });
    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default");
        add_sale(
            t,
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000004",
        );
        add_line(
            t,
            "1d000000-0000-4000-8000-000000000006",
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000001",
            4,
        );
        add_line(
            t,
            "1d000000-0000-4000-8000-000000000007",
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000001",
            1,
        );
        sell(
            t,
            "1d000000-0000-4000-8000-000000000001",
            -5,
            MovementType::Sale,
            "1d000000-0000-4000-8000-00000000000d",
        );
        record_payment(
            t,
            &actor(),
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            500,
            PaymentKind::Payment,
        )
        .unwrap();
    });

    logged(&connection, |t| {
        run(
            t,
            "DELETE FROM SaleItem WHERE id = '1d000000-0000-4000-8000-000000000007'",
        );
        sell(
            t,
            "1d000000-0000-4000-8000-000000000001",
            1,
            MovementType::SaleEdited,
            "1d000000-0000-4000-8000-00000000000d",
        );
        record_payment(
            t,
            &actor(),
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            -100,
            PaymentKind::Correction,
        )
        .unwrap();
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["items Sale"]);
    assert_eq!(ops[0]["lines"].as_array().unwrap().len(), 1);
    assert_eq!(
        ops[0]["lines"][0]["id"],
        "1d000000-0000-4000-8000-000000000006"
    );
    assert_eq!(ops[0]["movements"][0]["change"], 1);
    assert_eq!(ops[0]["payment"]["cents"], -100);
    assert_eq!(ops[0]["replaces"], json!([device_id(&connection), 2]));
    assert_eq!(
        count(
            &connection,
            "SELECT count(*) FROM FieldHead WHERE recordId = '1d000000-0000-4000-8000-00000000000d' AND field IN ('items', 'paid_correction') AND seq = 3"
        ),
        2
    );
}

#[test]
fn a_sale_delete_carries_its_movements() {
    let connection = database_with_logged_user();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            10,
        )
    });
    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default");
        add_sale(
            t,
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000004",
        );
        add_line(
            t,
            "1d000000-0000-4000-8000-000000000006",
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000001",
            4,
        );
        sell(
            t,
            "1d000000-0000-4000-8000-000000000001",
            -4,
            MovementType::Sale,
            "1d000000-0000-4000-8000-00000000000d",
        );
        record_payment(
            t,
            &actor(),
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            500,
            PaymentKind::Payment,
        )
        .unwrap();
    });

    logged(&connection, |t| {
        sell(
            t,
            "1d000000-0000-4000-8000-000000000001",
            4,
            MovementType::SaleDeleted,
            "1d000000-0000-4000-8000-00000000000d",
        );
        run(
            t,
            "DELETE FROM Sale WHERE id = '1d000000-0000-4000-8000-00000000000d'",
        );
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["delete Sale"]);
    assert_eq!(ops[0]["movements"][0]["change"], 4);
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![
            touch("Inventory", "default", "child"),
            touch("Product", "1d000000-0000-4000-8000-000000000009", "child"),
            touch(
                "ProductBatch",
                "1d000000-0000-4000-8000-000000000001",
                "child"
            ),
            touch("Sale", "1d000000-0000-4000-8000-00000000000d", "write"),
        ]
    );
}

#[test]
fn a_sale_created_and_deleted_in_one_change_is_refused() {
    let connection = database_with_logged_user();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            10,
        )
    });

    // No command does this. Its movements would name a sale that no device can know, so it is
    // refused rather than saved for others to reject.
    let actor = actor();
    let t = LoggedTransaction::begin(&connection, &actor).unwrap();
    add_customer(&t, "1d000000-0000-4000-8000-000000000004", "default");
    add_sale(
        &t,
        "1d000000-0000-4000-8000-00000000000d",
        "1d000000-0000-4000-8000-000000000004",
    );
    add_line(
        &t,
        "1d000000-0000-4000-8000-000000000006",
        "1d000000-0000-4000-8000-00000000000d",
        "1d000000-0000-4000-8000-000000000001",
        4,
    );
    sell(
        &t,
        "1d000000-0000-4000-8000-000000000001",
        -4,
        MovementType::Sale,
        "1d000000-0000-4000-8000-00000000000d",
    );
    sell(
        &t,
        "1d000000-0000-4000-8000-000000000001",
        4,
        MovementType::SaleDeleted,
        "1d000000-0000-4000-8000-00000000000d",
    );
    run(
        &t,
        "DELETE FROM Sale WHERE id = '1d000000-0000-4000-8000-00000000000d'",
    );

    let error = t.commit().unwrap_err();

    assert_eq!(error.code, ErrorCode::Internal);
    assert_eq!(
        error.internal_detail(),
        Some("the change does not pass: an unknown record")
    );
    assert_eq!(count(&connection, "SELECT count(*) FROM Customer"), 0);
    assert_clean(&connection);
}

#[test]
fn a_purchase_with_a_new_product_logs_the_records_and_one_items_unit() {
    let connection = database_with_logged_user();

    logged(&connection, |t| {
        run(
            t,
            &format!(
                "INSERT INTO Provider (id, name, inventoryId, createdAt, updatedAt) VALUES ('1d000000-0000-4000-8000-00000000000b', 'Nile', 'default', '{AT}', '{AT}');
                 INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('1d000000-0000-4000-8000-00000000000c', '{USER}', '1d000000-0000-4000-8000-00000000000b', 'default', 0, 0, '{AT}', '{AT}', '{AT}', '{AT}');
                 INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES ('1d000000-0000-4000-8000-000000000009', 'Rice', 2.5, 0, 'default', '{AT}', '{AT}');
                 INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES ('1d000000-0000-4000-8000-000000000001', '1d000000-0000-4000-8000-000000000009', 0, '{AT}');
                 INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES ('1d000000-0000-4000-8000-000000000006', '1d000000-0000-4000-8000-00000000000c', '1d000000-0000-4000-8000-000000000009', '1d000000-0000-4000-8000-000000000001', 7, 2.5)"
            ),
        );
        record_movement(
            t,
            &actor(),
            "1d000000-0000-4000-8000-000000000001",
            7,
            MovementType::PurchaseReceived,
            None,
            MovementLink::Purchase("1d000000-0000-4000-8000-00000000000c"),
        )
        .unwrap();
        record_payment(
            t,
            &actor(),
            PaymentTarget::Purchase("1d000000-0000-4000-8000-00000000000c"),
            100,
            PaymentKind::Payment,
        )
        .unwrap();
    });

    let ops = last_ops(&connection);
    assert_eq!(
        op_names(&ops),
        [
            "create Provider",
            "create Purchase",
            "create Product",
            "create ProductBatch",
            "items Purchase",
            "payment"
        ]
    );
    assert_eq!(
        ops[4]["movements"][0]["purchaseId"],
        "1d000000-0000-4000-8000-00000000000c"
    );
    assert_eq!(ops[5]["purchaseId"], "1d000000-0000-4000-8000-00000000000c");
}

#[test]
fn an_error_part_way_leaves_the_connection_ready_for_the_next_write() {
    let connection = database();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            1,
        )
    });
    {
        let actor = actor();
        let transaction = LoggedTransaction::begin(&connection, &actor).unwrap();
        add_customer(
            &transaction,
            "1d000000-0000-4000-8000-000000000004",
            "default",
        );
        let error = record_movement(
            &transaction,
            &actor,
            "1d000000-0000-4000-8000-000000000001",
            -5,
            MovementType::Sale,
            None,
            MovementLink::None,
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::InsufficientStock);
    }

    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000005", "default")
    });

    assert_eq!(count(&connection, "SELECT count(*) FROM Customer"), 1);
    assert_eq!(last_change(&connection).envelope.seq, 2);
    assert_clean(&connection);
}

#[test]
fn rows_written_without_a_logged_transaction_are_refused() {
    let connection = database();

    for sql in [
        format!("INSERT INTO Customer (id, firstname, lastname, inventoryId, createdAt, updatedAt) VALUES ('1d000000-0000-4000-8000-000000000004', 'O', 'L', 'default', '{AT}', '{AT}')"),
        "UPDATE User SET firstname = 'X'".to_owned(),
        "DELETE FROM User".to_owned(),
    ] {
        let error = connection.execute_batch(&sql).unwrap_err();
        assert!(error.to_string().contains("UNLOGGED_WRITE"), "{sql}: {error}");
    }

    assert_eq!(count(&connection, "SELECT count(*) FROM Customer"), 0);
    assert_eq!(count(&connection, "SELECT count(*) FROM User"), 1);
    assert_eq!(count(&connection, "SELECT count(*) FROM \"Change\""), 0);
    assert_clean(&connection);
}

#[test]
fn a_clock_set_back_still_sorts_after_the_previous_change() {
    let connection = database();
    let actor = actor();
    for (now, id) in [
        (2_000, "1d000000-0000-4000-8000-000000000004"),
        (1_000, "1d000000-0000-4000-8000-000000000005"),
    ] {
        let time = FixedTime(now);
        let transaction = LoggedTransaction::begin_with_time(&connection, &actor, &time).unwrap();
        add_customer(&transaction, id, "default");
        transaction.commit().unwrap();
    }

    let all = changes(&connection);
    assert_eq!(
        (all[0].envelope.clock.ms, all[0].envelope.clock.counter),
        (2_000, 0)
    );
    assert_eq!(
        (all[1].envelope.clock.ms, all[1].envelope.clock.counter),
        (2_000, 1)
    );
}

#[test]
fn seen_lists_the_other_devices_and_their_unapplied_changes() {
    let connection = database();
    const OTHER: &str = "00000000-0000-4000-8000-00000000000b";
    connection
        .execute_batch(&format!(
            "INSERT INTO Device (localId, deviceId) VALUES (50, '{OTHER}')"
        ))
        .unwrap();
    for (seq, status, clock) in [
        (1, "ready", 5_000),
        (2, "needs_update", 6_000),
        (3, "waiting", 9_000),
    ] {
        connection
            .execute(
                "INSERT INTO \"Change\" (device, seq, clockMs, counter, formatVersion, appVersion, recordedAt, resolves, payload, status) VALUES (50, ?1, ?2, 0, 1, '1', ?3, 0, x'00', ?4)",
                params![seq, clock, AT, status],
            )
            .unwrap();
    }

    let actor = actor();
    let time = FixedTime(1_000);
    let transaction = LoggedTransaction::begin_with_time(&connection, &actor, &time).unwrap();
    add_customer(
        &transaction,
        "1d000000-0000-4000-8000-000000000004",
        "default",
    );
    transaction.commit().unwrap();

    let bytes: Vec<u8> = connection
        .query_row(
            "SELECT payload FROM \"Change\" WHERE device <> 50",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let envelope = Change::from_stored(&bytes).unwrap().envelope;
    assert_eq!(envelope.seen.get(OTHER), Some(&2));
    assert_eq!(envelope.seen.len(), 1);
    assert_eq!(envelope.unapplied, vec![WriteRef(OTHER.to_owned(), 2)]);
    // The waiting change has not been seen.
    assert_eq!((envelope.clock.ms, envelope.clock.counter), (6_000, 1));
}

#[test]
fn a_change_above_4_mib_is_refused_and_nothing_is_kept() {
    let connection = database();
    let actor = actor();
    let transaction = LoggedTransaction::begin(&connection, &actor).unwrap();
    add_customer(
        &transaction,
        "1d000000-0000-4000-8000-000000000004",
        "default",
    );
    transaction
        .execute(
            "UPDATE Customer SET address = ?1 WHERE id = '1d000000-0000-4000-8000-000000000004'",
            ["x".repeat(4 * 1024 * 1024)],
        )
        .unwrap();

    let error = transaction.commit().unwrap_err();

    assert_eq!(error.code, ErrorCode::ChangeTooLarge);
    assert_eq!(count(&connection, "SELECT count(*) FROM Customer"), 0);
    assert_clean(&connection);
    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000005", "default")
    });
    assert_eq!(last_change(&connection).envelope.seq, 1);
}

#[test]
fn a_change_that_other_devices_would_reject_is_refused_and_nothing_is_kept() {
    let connection = database();
    let actor = actor();
    let transaction = LoggedTransaction::begin(&connection, &actor).unwrap();
    add_customer(&transaction, "not-a-uuid", "default");

    let error = transaction.commit().unwrap_err();

    assert_eq!(error.code, ErrorCode::Internal);
    assert_eq!(count(&connection, "SELECT count(*) FROM Customer"), 0);
    assert_clean(&connection);
}

#[test]
fn unchanged_real_columns_are_not_logged_as_writes() {
    let connection = database_with_logged_user();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            10,
        );
        run(
            t,
            "UPDATE Product SET unitPrice = 2.0 WHERE id = '1d000000-0000-4000-8000-000000000009'",
        );
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default");
        add_sale(
            t,
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000004",
        );
        add_line(
            t,
            "1d000000-0000-4000-8000-000000000006",
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000001",
            1,
        );
        sell(
            t,
            "1d000000-0000-4000-8000-000000000001",
            -1,
            MovementType::Sale,
            "1d000000-0000-4000-8000-00000000000d",
        );
    });

    logged(&connection, |t| {
        run(
            t,
            "UPDATE Sale SET payDueDate = '2027-01-01T00:00:00.000+00:00' WHERE id = '1d000000-0000-4000-8000-00000000000d'",
        );
        run(
            t,
            "UPDATE Product SET name = 'Basmati', unitPrice = 2.0 WHERE id = '1d000000-0000-4000-8000-000000000009'",
        );
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["set Sale", "set Product"]);
    let fields = |index: usize| {
        ops[index]["fields"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(fields(0), ["payDueDate"]);
    assert_eq!(fields(1), ["name"]);
}

const LATER: &str = "2026-02-03T04:05:06.000+00:00";

fn pay(
    transaction: &LoggedTransaction<'_>,
    target: PaymentTarget<'_>,
    cents: i64,
    kind: PaymentKind,
) {
    record_payment(transaction, &actor(), target, cents, kind).unwrap();
}

fn stock(transaction: &LoggedTransaction<'_>, batch: &str, change: i64, kind: MovementType) {
    record_movement(
        transaction,
        &actor(),
        batch,
        change,
        kind,
        None,
        MovementLink::None,
    )
    .unwrap();
}

/// Purchase `pu1` of 7 of product `p1` into batch `b1`, with 1000 cents paid, as one change.
fn add_purchase(transaction: &LoggedTransaction<'_>) {
    run(
        transaction,
        &format!(
            "INSERT INTO Provider (id, name, inventoryId, createdAt, updatedAt) VALUES ('1d000000-0000-4000-8000-00000000000b', 'Nile', 'default', '{AT}', '{AT}');
             INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt) VALUES ('1d000000-0000-4000-8000-00000000000c', '{USER}', '1d000000-0000-4000-8000-00000000000b', 'default', 0, 0, '{AT}', '{AT}', '{AT}', '{AT}');
             INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt) VALUES ('1d000000-0000-4000-8000-000000000009', 'Rice', 2.5, 0, 'default', '{AT}', '{AT}');
             INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES ('1d000000-0000-4000-8000-000000000001', '1d000000-0000-4000-8000-000000000009', 0, '{AT}');
             INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES ('1d000000-0000-4000-8000-000000000006', '1d000000-0000-4000-8000-00000000000c', '1d000000-0000-4000-8000-000000000009', '1d000000-0000-4000-8000-000000000001', 7, 2.5)"
        ),
    );
    record_movement(
        transaction,
        &actor(),
        "1d000000-0000-4000-8000-000000000001",
        7,
        MovementType::PurchaseReceived,
        None,
        MovementLink::Purchase("1d000000-0000-4000-8000-00000000000c"),
    )
    .unwrap();
    pay(
        transaction,
        PaymentTarget::Purchase("1d000000-0000-4000-8000-00000000000c"),
        1000,
        PaymentKind::Payment,
    );
}

/// The lines of a sale are removed and written again with new ids, as `sales::write` does on an edit.
fn replace_line(transaction: &LoggedTransaction<'_>, id: &str, quantity: i64, stock_change: i64) {
    run(
        transaction,
        "DELETE FROM SaleItem WHERE saleId = '1d000000-0000-4000-8000-00000000000d'",
    );
    add_line(
        transaction,
        id,
        "1d000000-0000-4000-8000-00000000000d",
        "1d000000-0000-4000-8000-000000000001",
        quantity,
    );
    sell(
        transaction,
        "1d000000-0000-4000-8000-000000000001",
        stock_change,
        MovementType::SaleEdited,
        "1d000000-0000-4000-8000-00000000000d",
    );
}

/// Change 1 adds the stock; change 2 is sale `s1` of 4, with 500 cents paid.
fn paid_sale() -> Connection {
    let connection = database_with_logged_user();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            10,
        )
    });
    logged(&connection, |t| {
        add_customer(t, "1d000000-0000-4000-8000-000000000004", "default");
        add_sale(
            t,
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000004",
        );
        add_line(
            t,
            "1d000000-0000-4000-8000-000000000006",
            "1d000000-0000-4000-8000-00000000000d",
            "1d000000-0000-4000-8000-000000000001",
            4,
        );
        sell(
            t,
            "1d000000-0000-4000-8000-000000000001",
            -4,
            MovementType::Sale,
            "1d000000-0000-4000-8000-00000000000d",
        );
        pay(
            t,
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            500,
            PaymentKind::Payment,
        );
    });
    connection
}

fn head_seq(connection: &Connection, record: &str, field: &str) -> i64 {
    connection
        .query_row(
            "SELECT seq FROM FieldHead WHERE recordId = ?1 AND field = ?2",
            [record, field],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn items_replaces_the_earlier_item_edit_not_the_creating_change() {
    let connection = paid_sale();
    let device = device_id(&connection);

    logged(&connection, |t| {
        replace_line(t, "1d000000-0000-4000-8000-000000000007", 5, -1)
    });
    let first = last_ops(&connection);
    assert_eq!(op_names(&first), ["items Sale"]);
    assert_eq!(first[0]["replaces"], json!([device, 2]));

    // A change of the header alone is not a write of the items.
    logged(&connection, |t| {
        run(
            t,
            &format!("UPDATE Sale SET payDueDate = '{LATER}' WHERE id = '1d000000-0000-4000-8000-00000000000d'"),
        )
    });
    assert_eq!(op_names(&last_ops(&connection)), ["set Sale"]);

    logged(&connection, |t| {
        replace_line(t, "1d000000-0000-4000-8000-000000000008", 2, 3)
    });
    let second = last_ops(&connection);
    assert_eq!(op_names(&second), ["items Sale"]);
    assert_eq!(second[0]["replaces"], json!([device, 3]));
    assert_eq!(
        head_seq(&connection, "1d000000-0000-4000-8000-00000000000d", "items"),
        5
    );
}

#[test]
fn a_purchase_edit_is_the_changed_records_and_one_items_unit() {
    let connection = database_with_logged_user();
    logged(&connection, add_purchase);
    let device = device_id(&connection);

    logged(&connection, |t| {
        run(
            t,
            &format!("UPDATE Purchase SET discount = 1, updatedAt = '{LATER}' WHERE id = '1d000000-0000-4000-8000-00000000000c'"),
        );
        record_movement(
            t,
            &actor(),
            "1d000000-0000-4000-8000-000000000001",
            2,
            MovementType::PurchaseEdited,
            None,
            MovementLink::Purchase("1d000000-0000-4000-8000-00000000000c"),
        )
        .unwrap();
        run(
            t,
            &format!(
                "DELETE FROM PurchaseItem WHERE purchaseId = '1d000000-0000-4000-8000-00000000000c';
                 INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice) VALUES ('1d000000-0000-4000-8000-000000000007', '1d000000-0000-4000-8000-00000000000c', '1d000000-0000-4000-8000-000000000009', '1d000000-0000-4000-8000-000000000001', 9, 3.5);
                 UPDATE Product SET unitPrice = 3.5, updatedAt = '{LATER}' WHERE id = '1d000000-0000-4000-8000-000000000009'"
            ),
        );
        pay(
            t,
            PaymentTarget::Purchase("1d000000-0000-4000-8000-00000000000c"),
            -200,
            PaymentKind::Correction,
        );
    });

    let ops = last_ops(&connection);
    assert_eq!(
        op_names(&ops),
        ["set Purchase", "set Product", "items Purchase"]
    );
    let created = json!([device, 1]);
    assert_eq!(
        ops[0]["fields"],
        json!({
            "discount": {"value": 1.0, "replaces": created},
            "updatedAt": {"value": LATER, "replaces": created},
        })
    );
    assert_eq!(
        ops[1]["fields"],
        json!({
            "unitPrice": {"value": 3.5, "replaces": created},
            "updatedAt": {"value": LATER, "replaces": created},
        })
    );
    let items = &ops[2];
    assert_eq!(items["id"], "1d000000-0000-4000-8000-00000000000c");
    assert_eq!(items["replaces"], created);
    assert_eq!(
        items["lines"],
        json!([{"id": "1d000000-0000-4000-8000-000000000007", "productId": "1d000000-0000-4000-8000-000000000009", "batchId": "1d000000-0000-4000-8000-000000000001", "quantity": 9, "unitPrice": 3.5}])
    );
    assert_eq!(items["movements"].as_array().unwrap().len(), 1);
    assert_eq!(items["movements"][0]["change"], 2);
    assert_eq!(items["movements"][0]["kind"], "purchase_edited");
    assert_eq!(
        items["movements"][0]["purchaseId"],
        "1d000000-0000-4000-8000-00000000000c"
    );
    assert_eq!(items["payment"]["cents"], -200);
    assert_eq!(items["payment"]["kind"], "correction");
    assert_eq!(
        items["payment"]["purchaseId"],
        "1d000000-0000-4000-8000-00000000000c"
    );
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![
            touch("Inventory", "default", "child"),
            touch("Product", "1d000000-0000-4000-8000-000000000009", "child"),
            touch("Product", "1d000000-0000-4000-8000-000000000009", "refer"),
            touch("Product", "1d000000-0000-4000-8000-000000000009", "write"),
            touch(
                "ProductBatch",
                "1d000000-0000-4000-8000-000000000001",
                "child"
            ),
            touch(
                "ProductBatch",
                "1d000000-0000-4000-8000-000000000001",
                "refer"
            ),
            touch("Purchase", "1d000000-0000-4000-8000-00000000000c", "write"),
        ]
    );
    assert_eq!(
        head_seq(&connection, "1d000000-0000-4000-8000-00000000000c", "items"),
        2
    );
    assert_eq!(
        head_seq(
            &connection,
            "1d000000-0000-4000-8000-00000000000c",
            "paid_correction"
        ),
        2
    );
    assert_clean(&connection);
}

#[test]
fn a_purchase_delete_is_one_operation_with_its_movements() {
    let connection = database_with_logged_user();
    logged(&connection, add_purchase);

    logged(&connection, |t| {
        record_movement(
            t,
            &actor(),
            "1d000000-0000-4000-8000-000000000001",
            -7,
            MovementType::PurchaseDeleted,
            None,
            MovementLink::Purchase("1d000000-0000-4000-8000-00000000000c"),
        )
        .unwrap();
        run(
            t,
            "DELETE FROM Purchase WHERE id = '1d000000-0000-4000-8000-00000000000c'",
        );
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["delete Purchase"]);
    assert_eq!(ops[0]["id"], "1d000000-0000-4000-8000-00000000000c");
    assert_eq!(ops[0]["movements"].as_array().unwrap().len(), 1);
    assert_eq!(ops[0]["movements"][0]["change"], -7);
    assert_eq!(ops[0]["movements"][0]["kind"], "purchase_deleted");
    assert_eq!(
        ops[0]["movements"][0]["purchaseId"],
        "1d000000-0000-4000-8000-00000000000c"
    );
    assert!(ops[0].get("replaces").is_none());
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![
            touch("Inventory", "default", "child"),
            touch("Product", "1d000000-0000-4000-8000-000000000009", "child"),
            touch(
                "ProductBatch",
                "1d000000-0000-4000-8000-000000000001",
                "child"
            ),
            touch("Purchase", "1d000000-0000-4000-8000-00000000000c", "write"),
        ]
    );
    assert_clean(&connection);
}

/// Product `p1` with batch `b1` holding 10 and batch `b2` holding 3.
fn two_batches() -> Connection {
    let connection = database_with_logged_user();
    logged(&connection, |t| {
        add_stock(
            t,
            "1d000000-0000-4000-8000-000000000009",
            "1d000000-0000-4000-8000-000000000001",
            10,
        );
        run(
            t,
            &format!(
                "INSERT INTO ProductBatch (id, productId, quantity, createdAt) VALUES ('1d000000-0000-4000-8000-000000000002', '1d000000-0000-4000-8000-000000000009', 0, '{AT}')"
            ),
        );
        stock(
            t,
            "1d000000-0000-4000-8000-000000000002",
            3,
            MovementType::StartingQuantity,
        );
    });
    connection
}

#[test]
fn a_product_delete_is_one_operation_without_its_cascaded_batches() {
    let connection = two_batches();

    logged(&connection, |t| {
        run(
            t,
            "DELETE FROM Product WHERE id = '1d000000-0000-4000-8000-000000000009'",
        )
    });

    assert_eq!(count(&connection, "SELECT count(*) FROM ProductBatch"), 0);
    assert_eq!(
        last_ops(&connection),
        [
            json!({"op": "delete", "type": "Product", "id": "1d000000-0000-4000-8000-000000000009", "movements": []})
        ]
    );
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![touch(
            "Product",
            "1d000000-0000-4000-8000-000000000009",
            "write"
        )]
    );
    assert_clean(&connection);
}

#[test]
fn a_batch_delete_on_its_own_is_one_operation() {
    let connection = two_batches();

    logged(&connection, |t| {
        run(
            t,
            "DELETE FROM ProductBatch WHERE id = '1d000000-0000-4000-8000-000000000002'",
        )
    });

    assert_eq!(
        last_ops(&connection),
        [
            json!({"op": "delete", "type": "ProductBatch", "id": "1d000000-0000-4000-8000-000000000002", "movements": []})
        ]
    );
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![touch(
            "ProductBatch",
            "1d000000-0000-4000-8000-000000000002",
            "write"
        )]
    );
    assert_clean(&connection);
}

#[test]
fn two_paid_corrections_in_one_change_replace_the_same_earlier_write() {
    let connection = paid_sale();
    let device = device_id(&connection);

    logged(&connection, |t| {
        for cents in [-100, -50] {
            pay(
                t,
                PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
                cents,
                PaymentKind::Correction,
            );
        }
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["payment", "payment"]);
    for (op, cents) in ops.iter().zip([-100, -50]) {
        assert_eq!(op["cents"], cents);
        assert_eq!(op["saleId"], "1d000000-0000-4000-8000-00000000000d");
        // The change had not seen itself, so neither names the other.
        assert_eq!(op["replaces"], json!([device, 2]));
    }
    assert_eq!(
        last_change(&connection).envelope.touches,
        vec![
            touch("Inventory", "default", "child"),
            touch("Sale", "1d000000-0000-4000-8000-00000000000d", "write"),
        ]
    );
    assert_eq!(
        head_seq(
            &connection,
            "1d000000-0000-4000-8000-00000000000d",
            "paid_correction"
        ),
        3
    );
    assert_clean(&connection);
}

#[test]
fn a_second_paid_correction_beside_an_item_edit_is_its_own_payment() {
    let connection = paid_sale();
    let device = device_id(&connection);

    logged(&connection, |t| {
        replace_line(t, "1d000000-0000-4000-8000-000000000007", 3, 1);
        for cents in [-100, -50] {
            pay(
                t,
                PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
                cents,
                PaymentKind::Correction,
            );
        }
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["items Sale", "payment"]);
    assert_eq!(ops[0]["replaces"], json!([device, 2]));
    assert_eq!(ops[0]["payment"]["cents"], -100);
    assert_eq!(ops[1]["cents"], -50);
    assert_eq!(ops[1]["replaces"], json!([device, 2]));
    assert_eq!(
        head_seq(&connection, "1d000000-0000-4000-8000-00000000000d", "items"),
        3
    );
    assert_eq!(
        head_seq(
            &connection,
            "1d000000-0000-4000-8000-00000000000d",
            "paid_correction"
        ),
        3
    );
    assert_clean(&connection);
}

#[test]
fn a_correction_with_an_item_edit_names_the_earlier_paid_correction() {
    let connection = paid_sale();
    let device = device_id(&connection);
    logged(&connection, |t| {
        pay(
            t,
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            -100,
            PaymentKind::Correction,
        );
    });

    logged(&connection, |t| {
        replace_line(t, "1d000000-0000-4000-8000-000000000007", 3, 1);
        pay(
            t,
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            -50,
            PaymentKind::Correction,
        );
    });

    let ops = last_ops(&connection);
    assert_eq!(op_names(&ops), ["items Sale"]);
    assert_eq!(ops[0]["replaces"], json!([device, 2]));
    assert_eq!(ops[0]["payment"]["replaces"], json!([device, 3]));
    assert_eq!(
        head_seq(
            &connection,
            "1d000000-0000-4000-8000-00000000000d",
            "paid_correction"
        ),
        4
    );
}

#[test]
fn a_first_correction_with_an_item_edit_replaces_the_creating_change() {
    let connection = paid_sale();
    let device = device_id(&connection);

    logged(&connection, |t| {
        replace_line(t, "1d000000-0000-4000-8000-000000000007", 3, 1);
        pay(
            t,
            PaymentTarget::Sale("1d000000-0000-4000-8000-00000000000d"),
            -100,
            PaymentKind::Correction,
        );
    });

    assert_eq!(
        last_ops(&connection)[0]["payment"]["replaces"],
        json!([device, 2])
    );
}
