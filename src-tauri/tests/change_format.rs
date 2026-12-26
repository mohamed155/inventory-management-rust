#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 T007 and T008: the version 1 change format (contracts/change-format.md, research R2 and R3).
//! Envelope and operations round-trip, numbers keep their exact value, unknown envelope fields survive
//! with the original bytes, and an unknown field inside a version 1 body is refused by the operations.
//!
//! Spec 011 T059: what a receiving device does with each of them (contracts/change-format.md "Checks",
//! story 5), through `receive`.

mod common;

use std::collections::BTreeMap;

use inventory_management::sync::clock::Clock;
use inventory_management::sync::format::{
    Baseline, Change, Delete, Envelope, FieldChange, Items, Line, Movement, MovementOp, Operation,
    PaymentOp, Replaces, Resolve, Touch, User, WriteRef,
};
use proptest::prelude::*;
use serde_json::{json, Value};

const DEVICE: &str = "3f1c2a7e-8b4d-4e6f-9a1b-2c3d4e5f6a7b";
const OTHER: &str = "9d8c7b6a-5f4e-4d3c-8b2a-1f0e9d8c7b6a";

/// Every envelope key of the contract.
const ENVELOPE_KEYS: [&str; 13] = [
    "v",
    "app",
    "device",
    "seq",
    "clock",
    "at",
    "user",
    "seen",
    "unapplied",
    "touches",
    "start",
    "proof",
    "body",
];

fn movement() -> Movement {
    Movement {
        id: "m1".to_owned(),
        batch_id: "b1".to_owned(),
        change: -2,
        kind: "sale".to_owned(),
        sale_id: Some("s1".to_owned()),
        purchase_id: None,
        note: None,
        reference: Some("2026-06-09 · Ali Hassan · #sale-rou".to_owned()),
        created_at: "2026-06-09T21:00:00.000+00:00".to_owned(),
        user_id: Some("u1".to_owned()),
        user_name: Some("sara".to_owned()),
        before_upgrade: false,
    }
}

fn movement_op() -> MovementOp {
    let columns = movement();
    MovementOp {
        id: columns.id,
        batch_id: columns.batch_id,
        change: columns.change,
        kind: columns.kind,
        sale_id: columns.sale_id,
        purchase_id: columns.purchase_id,
        note: columns.note,
        reference: columns.reference,
        created_at: columns.created_at,
        user_id: columns.user_id,
        user_name: columns.user_name,
        before_upgrade: columns.before_upgrade,
        replaces: Some(Replaces::Write(WriteRef(DEVICE.to_owned(), 3))),
    }
}

fn payment_op() -> PaymentOp {
    PaymentOp {
        id: "p1".to_owned(),
        sale_id: Some("s1".to_owned()),
        purchase_id: None,
        cents: 3333,
        kind: "payment".to_owned(),
        created_at: "2026-06-09T21:00:00.000+00:00".to_owned(),
        user_id: Some("u1".to_owned()),
        user_name: Some("sara".to_owned()),
        replaces: Some(Replaces::Write(WriteRef(DEVICE.to_owned(), 3))),
    }
}

fn line() -> Line {
    Line {
        id: "l1".to_owned(),
        product_id: "p1".to_owned(),
        batch_id: "b1".to_owned(),
        quantity: 2,
        unit_price: 16.665,
    }
}

/// One operation of each kind, with the name its `op` field must have.
fn every_operation() -> Vec<(Operation, &'static str)> {
    vec![
        (
            Operation::Create {
                record_type: "Sale".to_owned(),
                id: "s1".to_owned(),
                fields: BTreeMap::from([(
                    "date".to_owned(),
                    json!("2026-06-09T21:00:00.000+00:00"),
                )]),
            },
            "create",
        ),
        (
            Operation::Set {
                record_type: "Customer".to_owned(),
                id: "c1".to_owned(),
                fields: BTreeMap::from([(
                    "name".to_owned(),
                    FieldChange {
                        value: json!("Ali Hassan"),
                        replaces: Replaces::Builtin,
                    },
                )]),
            },
            "set",
        ),
        (
            Operation::Items(Items {
                record_type: "Sale".to_owned(),
                id: "s1".to_owned(),
                lines: vec![line()],
                movements: vec![movement()],
                payment: Some(payment_op()),
                replaces: Replaces::Writes(vec![WriteRef(OTHER.to_owned(), 5)]),
            }),
            "items",
        ),
        (Operation::Movement(movement_op()), "movement"),
        (Operation::Payment(payment_op()), "payment"),
        (
            Operation::Delete(Delete {
                record_type: "Sale".to_owned(),
                id: "s1".to_owned(),
                movements: vec![movement()],
            }),
            "delete",
        ),
        (
            Operation::Baseline(Baseline {
                batch_id: "b1".to_owned(),
                quantity: 4,
                movements: vec![movement()],
            }),
            "baseline",
        ),
        (
            Operation::Resolve(Resolve {
                conflict_id: "c-1".to_owned(),
                settles: vec![WriteRef(DEVICE.to_owned(), 3)],
                ops: vec![Operation::Payment(payment_op())],
            }),
            "resolve",
        ),
    ]
}

fn envelope_with_body(body: Value) -> Envelope {
    Envelope {
        v: 1,
        app: "3.1.0".to_owned(),
        device: DEVICE.to_owned(),
        seq: 42,
        clock: Clock {
            ms: 1_766_361_600_000,
            counter: 0,
        },
        at: "2026-12-22T00:00:00.000+00:00".to_owned(),
        user: Some(User {
            id: "u1".to_owned(),
            name: "sara".to_owned(),
        }),
        seen: BTreeMap::from([(OTHER.to_owned(), 17)]),
        unapplied: vec![WriteRef(OTHER.to_owned(), 16)],
        touches: vec![
            Touch("Sale".to_owned(), "s1".to_owned(), "write".to_owned()),
            Touch("Customer".to_owned(), "c1".to_owned(), "refer".to_owned()),
            Touch("Inventory".to_owned(), "i1".to_owned(), "child".to_owned()),
        ],
        start: false,
        proof: None,
        body,
        extra: BTreeMap::new(),
    }
}

fn envelope_with(ops: Vec<Operation>) -> Envelope {
    envelope_with_body(json!({ "ops": ops }))
}

/// A `set` of one field whose value is `value`, to test numbers.
fn set_value(value: Value) -> Operation {
    Operation::Set {
        record_type: "Sale".to_owned(),
        id: "s1".to_owned(),
        fields: BTreeMap::from([(
            "paidAmount".to_owned(),
            FieldChange {
                value,
                replaces: Replaces::Builtin,
            },
        )]),
    }
}

/// Adds `key: field` to a JSON object (a no-op for anything else).
fn add(mut value: Value, key: &str, field: Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert(key.to_owned(), field);
    }
    value
}

#[test]
fn every_operation_round_trips_with_its_op_name() {
    for (operation, name) in every_operation() {
        let value = serde_json::to_value(&operation).unwrap();

        assert_eq!(value["op"], name, "op name of {name}");
        let back: Operation = serde_json::from_value(value).unwrap();
        assert_eq!(back, operation, "round trip of {name}");
    }
}

#[test]
fn envelope_round_trips_through_its_payload_bytes() {
    let operations: Vec<Operation> = every_operation().into_iter().map(|(op, _)| op).collect();
    let envelope = envelope_with(operations.clone());

    let change = Change::from_envelope(envelope.clone()).unwrap();
    let value: Value = serde_json::from_slice(change.bytes()).unwrap();

    for key in ENVELOPE_KEYS {
        assert!(value.get(key).is_some(), "envelope key {key} is written");
    }
    assert_eq!(value["clock"], json!([1_766_361_600_000_u64, 0]));
    let parsed = Change::parse(change.bytes()).unwrap();
    assert_eq!(parsed.envelope, envelope);
    assert_eq!(parsed.bytes(), change.bytes());
    assert_eq!(parsed.operations().unwrap(), operations);
}

#[test]
fn movement_and_payment_keep_every_column_under_the_contract_names() {
    // Sale movement: every column of the row, with `kind` for the row's `type`.
    let sale_movement = json!({
        "id": "m1", "batchId": "b1", "change": -2, "kind": "sale", "saleId": "s1",
        "reference": "2026-06-09 · Ali Hassan · #sale-rou",
        "createdAt": "2026-06-09T21:00:00.000+00:00", "userId": "u1", "userName": "sara",
        "beforeUpgrade": false, "replaces": [DEVICE, 3],
    });
    let back =
        serde_json::to_value(serde_json::from_value::<MovementOp>(sale_movement.clone()).unwrap())
            .unwrap();
    assert_eq!(back, sale_movement);

    // Purchase movement: `purchaseId` takes the place of `saleId`, and the optional columns may be absent.
    let purchase_movement = json!({
        "id": "m2", "batchId": "b1", "change": 3, "kind": "purchase_received", "purchaseId": "pu1",
        "createdAt": "2026-06-10T09:00:00.000+00:00", "beforeUpgrade": true,
    });
    let back = serde_json::to_value(
        serde_json::from_value::<Movement>(purchase_movement.clone()).unwrap(),
    )
    .unwrap();
    assert_eq!(back, purchase_movement);

    // Payment: `cents` and `kind`, `saleId` or `purchaseId`, `createdAt`, and the optional user columns.
    let payment_value = json!({
        "id": "p1", "saleId": "s1", "cents": 3333, "kind": "payment",
        "createdAt": "2026-06-09T21:00:00.000+00:00", "userId": "u1", "userName": "sara",
        "replaces": "builtin",
    });
    let back =
        serde_json::to_value(serde_json::from_value::<PaymentOp>(payment_value.clone()).unwrap())
            .unwrap();
    assert_eq!(back, payment_value);

    // A line: the columns of a sale or purchase line.
    let line_value = json!({
        "id": "l1", "productId": "p1", "batchId": "b1", "quantity": 2, "unitPrice": 16.665,
    });
    let back =
        serde_json::to_value(serde_json::from_value::<Line>(line_value.clone()).unwrap()).unwrap();
    assert_eq!(back, line_value);
}

#[test]
fn replaces_is_builtin_one_write_or_a_list_of_writes() {
    let cases = [
        (Replaces::Builtin, json!("builtin")),
        (
            Replaces::Write(WriteRef(DEVICE.to_owned(), 3)),
            json!([DEVICE, 3]),
        ),
        (
            Replaces::Writes(vec![
                WriteRef(DEVICE.to_owned(), 3),
                WriteRef(OTHER.to_owned(), 4),
            ]),
            json!([[DEVICE, 3], [OTHER, 4]]),
        ),
        (Replaces::Writes(Vec::new()), json!([])),
    ];

    for (replaces, expected) in cases {
        let value = serde_json::to_value(&replaces).unwrap();

        assert_eq!(value, expected);
        let back: Replaces = serde_json::from_value(value).unwrap();
        assert_eq!(back, replaces);
    }
    assert!(serde_json::from_value::<Replaces>(json!("someone")).is_err());
}

#[test]
fn exact_decimal_values_are_written_and_read_back_unchanged() {
    let sum = 0.1_f64 + 0.2_f64;

    for amount in [sum, 33.333_f64] {
        let number = serde_json::Number::from_f64(amount).unwrap();
        let change =
            Change::from_envelope(envelope_with(vec![set_value(Value::Number(number))])).unwrap();
        let text = std::str::from_utf8(change.bytes()).unwrap();

        assert!(
            text.contains(&amount.to_string()),
            "{amount} is written in full: {text}"
        );
        let parsed = Change::parse(change.bytes()).unwrap().operations().unwrap();
        let Operation::Set { fields, .. } = &parsed[0] else {
            panic!("the operation is a set");
        };
        assert_eq!(
            fields["paidAmount"].value.as_f64().unwrap().to_bits(),
            amount.to_bits()
        );
    }
}

proptest! {
    #[test]
    fn any_finite_amount_comes_back_exactly(
        amount in any::<f64>().prop_filter("finite", |x| x.is_finite()),
    ) {
        let number = serde_json::Number::from_f64(amount).unwrap();
        let change = Change::from_envelope(envelope_with(vec![set_value(Value::Number(number))]))
            .unwrap();

        let parsed = Change::parse(change.bytes()).unwrap().operations().unwrap();
        let Operation::Set { fields, .. } = &parsed[0] else {
            panic!("the operation is a set");
        };
        prop_assert_eq!(
            fields["paidAmount"].value.as_f64().unwrap().to_bits(),
            amount.to_bits()
        );
    }
}

#[test]
fn unknown_field_in_any_operation_is_refused_but_the_envelope_still_parses() {
    for (operation, name) in every_operation() {
        let value = add(
            serde_json::to_value(&operation).unwrap(),
            "unexpected",
            json!(1),
        );
        let change = Change::from_envelope(envelope_with_body(json!({ "ops": [value] }))).unwrap();

        let parsed = Change::parse(change.bytes()).unwrap();
        assert!(
            parsed.operations().is_err(),
            "{name} with an unknown field is refused"
        );
        assert!(
            parsed.envelope.body.get("ops").is_some(),
            "{name}: the envelope and its raw body are still kept"
        );
    }
}

#[test]
fn unknown_fields_inside_nested_structures_are_refused() {
    let entry = json!({
        "id": "m1", "batchId": "b1", "change": -2, "kind": "sale", "saleId": "s1",
        "createdAt": "2026-06-09T21:00:00.000+00:00", "beforeUpgrade": false,
    });
    let payment_entry = json!({
        "id": "p1", "saleId": "s1", "cents": 3333, "kind": "payment",
        "createdAt": "2026-06-09T21:00:00.000+00:00",
    });
    let line_entry = json!({
        "id": "l1", "productId": "p1", "batchId": "b1", "quantity": 2, "unitPrice": 16.665,
    });
    // Each helper returns a whole body, `{"ops": [operation]}`, so the cases are bodies like the others.
    let set = |field: Value| json!({"ops": [{"op": "set", "type": "Customer", "id": "c1", "fields": {"name": field}}]});
    let items = |line: Value, movement: Value, payment: Value| {
        json!({"ops": [{
            "op": "items", "type": "Sale", "id": "s1", "lines": [line],
            "movements": [movement], "payment": payment, "replaces": [],
        }]})
    };
    let resolve = |op: Value| json!({"ops": [{"op": "resolve", "conflictId": "c-1", "settles": [], "ops": [op]}]});
    let delete = |movement: Value| json!({"ops": [{"op": "delete", "type": "Sale", "id": "s1", "movements": [movement]}]});
    let valid_field = json!({"value": "Ali", "replaces": "builtin"});
    let valid_payment_op = json!({"op": "payment", "id": "p1", "saleId": "s1", "cents": 3333, "kind": "payment",
               "createdAt": "2026-06-09T21:00:00.000+00:00"});

    // Each case: the body with one unknown field, and the same body without it, which must be accepted.
    let cases = [
        (
            "body",
            json!({"ops": [], "unexpected": 1}),
            json!({"ops": []}),
        ),
        (
            "set field",
            set(add(valid_field.clone(), "unexpected", json!(1))),
            set(valid_field),
        ),
        (
            "line",
            items(
                add(line_entry.clone(), "unexpected", json!(1)),
                entry.clone(),
                Value::Null,
            ),
            items(line_entry.clone(), entry.clone(), Value::Null),
        ),
        (
            "movement inside items (replaces is not a column there)",
            items(
                line_entry.clone(),
                add(entry.clone(), "replaces", json!("builtin")),
                Value::Null,
            ),
            items(line_entry.clone(), entry.clone(), Value::Null),
        ),
        (
            "payment inside items",
            items(
                line_entry.clone(),
                entry.clone(),
                add(payment_entry.clone(), "unexpected", json!(1)),
            ),
            items(line_entry.clone(), entry.clone(), payment_entry),
        ),
        (
            "movement of a delete",
            delete(add(entry.clone(), "source", json!("sale"))),
            delete(entry),
        ),
        (
            "operation inside a resolution",
            resolve(add(valid_payment_op.clone(), "unexpected", json!(1))),
            resolve(valid_payment_op),
        ),
    ];

    for (name, invalid, valid) in cases {
        let invalid_change = Change::from_envelope(envelope_with_body(invalid)).unwrap();
        let valid_change = Change::from_envelope(envelope_with_body(valid)).unwrap();

        assert!(
            Change::parse(invalid_change.bytes())
                .unwrap()
                .operations()
                .is_err(),
            "{name}: the unknown field is refused"
        );
        assert!(
            Change::parse(valid_change.bytes())
                .unwrap()
                .operations()
                .is_ok(),
            "{name}: the same body without the unknown field is accepted"
        );
    }
}

#[test]
fn unknown_envelope_fields_survive_with_the_original_bytes() {
    let text = format!(
        r#"{{"v":1,"app":"3.1.0","device":"{DEVICE}","seq":42,"clock":[1766361600000,0],"at":"2026-12-22T00:00:00.000+00:00","user":null,"seen":{{}},"unapplied":[],"touches":[],"start":false,"proof":null,"body":{{"ops":[]}},"future":{{"b":1.50,"a":[true, null]}}}}"#
    );

    let change = Change::parse(text.as_bytes()).unwrap();

    assert_eq!(change.bytes(), text.as_bytes());
    assert_eq!(
        change.envelope.extra["future"],
        json!({"b": 1.5, "a": [true, null]})
    );
    let rewritten = Change::from_envelope(change.envelope.clone()).unwrap();
    let value: Value = serde_json::from_slice(rewritten.bytes()).unwrap();
    assert_eq!(value["future"], json!({"b": 1.5, "a": [true, null]}));
}

#[test]
fn every_envelope_key_is_required_and_bad_json_is_refused() {
    let full = serde_json::to_value(envelope_with(Vec::new())).unwrap();

    for key in ENVELOPE_KEYS {
        let mut missing = full.clone();
        missing.as_object_mut().unwrap().remove(key);
        let bytes = serde_json::to_vec(&missing).unwrap();

        assert!(
            Change::parse(&bytes).is_err(),
            "a change without {key} is refused"
        );
    }
    assert!(Change::parse(b"{not json").is_err());
    assert!(Change::parse(&[0xff, 0xfe]).is_err());
}

#[test]
fn a_payment_inside_items_keeps_its_own_replaces() {
    let value = json!({
        "op": "items", "type": "Sale", "id": "s1", "lines": [], "movements": [],
        "payment": {
            "id": "p1", "saleId": "s1", "cents": -100, "kind": "correction",
            "createdAt": "2026-06-09T21:00:00.000+00:00", "replaces": [DEVICE, 3],
        },
        "replaces": [OTHER, 5],
    });

    let back =
        serde_json::to_value(serde_json::from_value::<Operation>(value.clone()).unwrap()).unwrap();

    assert_eq!(back, value);
}

// ---------------------------------------------------------------------------------------------------
// Spec 011 T059: a receiving device checks every change (contracts/change-format.md "Checks").
// The changes are written by hand, with their `touches`, so the recomputed list is tested against an
// independent one.

mod checks {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use inventory_management::customers::{repo as customers, CustomerInput};
    use inventory_management::error::ErrorCode;
    use inventory_management::inventories::repo as inventories;
    use inventory_management::products::{repo as products, ProductBatchInput};
    use inventory_management::providers::{repo as providers, ProviderInput};
    use inventory_management::purchases::{
        write as purchases, PurchaseInput, PurchaseLineInput, PurchasePaymentInput,
    };
    use inventory_management::sales::{write as sales, SaleInput, SaleLineInput, SalePaymentInput};
    use inventory_management::startup::migrate;
    use inventory_management::sync::clock::Clock;
    use inventory_management::sync::format::{Change, Envelope, Touch, User, WriteRef};
    use inventory_management::sync::receive::{
        missing_for, receive, take_up_as, ReceiveReport, Summary,
    };
    use inventory_management::sync::replay::rebuild_all;
    use inventory_management::sync::validate::check_local;
    use inventory_management::users::repo as users;
    use proptest::prelude::*;
    use rusqlite::Connection;
    use serde_json::{json, Value};

    use super::common;

    const DATE: &str = "2026-06-10T20:30:00.000+00:00";
    const PEER: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";
    /// Past any clock the tests' local changes get.
    const LATER: i64 = 4_000_000_000_000;

    const USER: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const CUSTOMER: &str = "aaaaaaaa-0000-4000-8000-000000000002";
    const PROVIDER: &str = "aaaaaaaa-0000-4000-8000-000000000003";
    const PRODUCT: &str = "aaaaaaaa-0000-4000-8000-000000000004";
    const BATCH: &str = "aaaaaaaa-0000-4000-8000-000000000005";
    const STOCKING: &str = "aaaaaaaa-0000-4000-8000-000000000006";
    const SHOP2: &str = "aaaaaaaa-0000-4000-8000-000000000007";
    const CUSTOMER2: &str = "aaaaaaaa-0000-4000-8000-000000000008";
    const SALE: &str = "aaaaaaaa-0000-4000-8000-000000000009";
    const LINE: &str = "aaaaaaaa-0000-4000-8000-00000000000a";
    const SOLD: &str = "aaaaaaaa-0000-4000-8000-00000000000b";
    const PAID: &str = "aaaaaaaa-0000-4000-8000-00000000000c";
    const NEW: &str = "aaaaaaaa-0000-4000-8000-0000000000f0";
    const NEW2: &str = "aaaaaaaa-0000-4000-8000-0000000000f1";
    const NEW3: &str = "aaaaaaaa-0000-4000-8000-0000000000f2";

    /// A change of another device.
    #[derive(Clone)]
    struct Made(Envelope);

    impl Made {
        fn new(device: &str, seq: u64, ms: i64) -> Self {
            Self(Envelope {
                v: 1,
                app: "3.0.0".to_owned(),
                device: device.to_owned(),
                seq,
                clock: Clock { ms, counter: 0 },
                at: DATE.to_owned(),
                user: Some(User {
                    id: USER.to_owned(),
                    name: "ada".to_owned(),
                }),
                seen: BTreeMap::new(),
                unapplied: Vec::new(),
                touches: Vec::new(),
                start: false,
                proof: None,
                body: json!({"ops": []}),
                extra: BTreeMap::new(),
            })
        }

        fn seen(mut self, device: &str, seq: u64) -> Self {
            self.0.seen.insert(device.to_owned(), seq);
            self
        }

        fn op(mut self, operation: Value) -> Self {
            self.0.body["ops"].as_array_mut().unwrap().push(operation);
            self
        }

        fn touch(mut self, record_type: &str, id: &str, role: &str) -> Self {
            self.0.touches.push(Touch(
                record_type.to_owned(),
                id.to_owned(),
                role.to_owned(),
            ));
            self
        }

        fn with(mut self, change: impl FnOnce(&mut Envelope)) -> Self {
            change(&mut self.0);
            self
        }

        /// Sets the value at a JSON pointer into the body; `null` in the path's last step is a value.
        fn body(self, pointer: &str, value: Value) -> Self {
            self.with(|envelope| {
                let (parent, key) = pointer.rsplit_once('/').unwrap();
                match envelope.body.pointer_mut(parent).unwrap() {
                    Value::Object(object) => {
                        object.insert(key.to_owned(), value);
                    }
                    Value::Array(items) => items[key.parse::<usize>().unwrap()] = value,
                    _ => panic!("no container at {parent}"),
                }
            })
        }

        fn bytes(&self) -> Vec<u8> {
            Change::from_envelope(self.0.clone())
                .unwrap()
                .bytes()
                .to_vec()
        }
    }

    fn create(record_type: &str, id: &str, fields: Value) -> Value {
        json!({"op": "create", "type": record_type, "id": id, "fields": fields})
    }

    fn set_field(record_type: &str, id: &str, field: &str, value: Value, replaces: Value) -> Value {
        let mut fields = serde_json::Map::new();
        fields.insert(
            field.to_owned(),
            json!({"value": value, "replaces": replaces}),
        );
        json!({"op": "set", "type": record_type, "id": id, "fields": fields})
    }

    fn person(first: &str, inventory: &str) -> Value {
        json!({"firstname": first, "lastname": "Peer", "phone": null, "address": null,
            "inventoryId": inventory, "createdAt": DATE, "updatedAt": DATE})
    }

    fn movement(id: &str, change: i64, kind: &str) -> Value {
        json!({"id": id, "batchId": BATCH, "change": change, "kind": kind,
            "createdAt": DATE, "beforeUpgrade": false})
    }

    fn sale_movement(id: &str, change: i64, kind: &str, sale: &str) -> Value {
        let mut value = movement(id, change, kind);
        value["saleId"] = json!(sale);
        value
    }

    fn payment(id: &str, sale: &str, cents: i64, kind: &str) -> Value {
        json!({"op": "payment", "id": id, "saleId": sale, "cents": cents, "kind": kind,
            "createdAt": DATE})
    }

    fn sale_fields(customer: &str, inventory: &str) -> Value {
        json!({"userId": USER, "customerId": customer, "inventoryId": inventory, "date": DATE,
            "payDueDate": DATE, "discount": 0.0, "createdAt": DATE, "updatedAt": DATE})
    }

    fn line(id: &str, quantity: i64) -> Value {
        json!({"id": id, "productId": PRODUCT, "batchId": BATCH, "quantity": quantity,
            "unitPrice": 2.5})
    }

    /// PEER#1: a user, a customer, a provider, a product with ten in stock, and a second inventory
    /// with its own customer.
    fn stock() -> Made {
        let mut op = movement(STOCKING, 10, "starting_quantity");
        op["op"] = json!("movement");
        Made::new(PEER, 1, LATER)
            .op(create(
                "User",
                USER,
                json!({"firstname": "Ada", "lastname": "Admin", "username": "ada",
                    "password": "x", "role": "admin", "createdAt": DATE, "updatedAt": DATE}),
            ))
            .op(create("Customer", CUSTOMER, person("Ann", "default")))
            .op(create(
                "Provider",
                PROVIDER,
                json!({"name": "Mill", "phone": null, "address": null, "inventoryId": "default",
                    "createdAt": DATE, "updatedAt": DATE}),
            ))
            .op(create(
                "Product",
                PRODUCT,
                json!({"name": "Rice", "description": null, "unitPrice": 2.5,
                    "inventoryId": "default", "createdAt": DATE, "updatedAt": DATE,
                    "isExpirable": 0}),
            ))
            .op(create(
                "ProductBatch",
                BATCH,
                json!({"productId": PRODUCT, "productionDate": null, "expirationDate": null,
                    "createdAt": DATE}),
            ))
            .op(create(
                "Inventory",
                SHOP2,
                json!({"name": "Second", "createdAt": DATE, "updatedAt": DATE,
                    "currency": "EGP"}),
            ))
            .op(create("Customer", CUSTOMER2, person("Bo", SHOP2)))
            .op(op)
            .touch("User", USER, "write")
            .touch("Customer", CUSTOMER, "write")
            .touch("Provider", PROVIDER, "write")
            .touch("Product", PRODUCT, "write")
            .touch("Product", PRODUCT, "child")
            .touch("ProductBatch", BATCH, "write")
            .touch("ProductBatch", BATCH, "child")
            .touch("Inventory", "default", "child")
            .touch("Inventory", SHOP2, "write")
            .touch("Inventory", SHOP2, "child")
            .touch("Customer", CUSTOMER2, "write")
    }

    fn with_sale_touches(made: Made, sale: &str) -> Made {
        made.touch("Sale", sale, "write")
            .touch("Inventory", "default", "child")
            .touch("Product", PRODUCT, "refer")
            .touch("ProductBatch", BATCH, "refer")
            .touch("ProductBatch", BATCH, "child")
            .touch("Product", PRODUCT, "child")
    }

    /// PEER#2: a sale of two, half paid.
    fn sale() -> Made {
        with_sale_touches(
            Made::new(PEER, 2, LATER + 1)
                .op(create("Sale", SALE, sale_fields(CUSTOMER, "default")))
                .op(
                    json!({"op": "items", "type": "Sale", "id": SALE, "lines": [line(LINE, 2)],
                    "movements": [sale_movement(SOLD, -2, "sale", SALE)], "replaces": []}),
                )
                .op(payment(PAID, SALE, 250, "payment")),
            SALE,
        )
        .touch("Sale", SALE, "child")
        .touch("Customer", CUSTOMER, "refer")
        .touch("User", USER, "refer")
    }

    fn base() -> [Made; 2] {
        [stock(), sale()]
    }

    /// The next change of PEER, renaming the customer.
    fn rename(seq: u64) -> Made {
        Made::new(PEER, seq, LATER + 10 + seq as i64)
            .op(set_field(
                "Customer",
                CUSTOMER,
                "firstname",
                json!("Anne"),
                json!([PEER, 1]),
            ))
            .touch("Customer", CUSTOMER, "write")
            .touch("Inventory", "default", "child")
    }

    /// PEER#3, one valid change of each kind to break.
    fn newcomer() -> Made {
        Made::new(PEER, 3, LATER + 2)
            .op(create("Customer", NEW, person("Cy", "default")))
            .touch("Customer", NEW, "write")
            .touch("Inventory", "default", "child")
    }

    fn edit_sale() -> Made {
        let mut correction = payment(NEW2, SALE, 100, "correction");
        correction["replaces"] = json!([PEER, 2]);
        correction.as_object_mut().unwrap().remove("op");
        with_sale_touches(
            Made::new(PEER, 3, LATER + 2).op(json!({"op": "items", "type": "Sale", "id": SALE,
                "lines": [line(NEW3, 3)],
                "movements": [sale_movement(NEW, -1, "sale_edited", SALE)],
                "payment": correction, "replaces": [PEER, 2]})),
            SALE,
        )
    }

    fn pay() -> Made {
        Made::new(PEER, 3, LATER + 2)
            .op(payment(NEW, SALE, 100, "payment"))
            .touch("Sale", SALE, "child")
            .touch("Inventory", "default", "child")
    }

    fn count_stock() -> Made {
        let mut op = movement(NEW, -1, "stock_correction");
        op["op"] = json!("movement");
        op["replaces"] = json!([PEER, 1]);
        Made::new(PEER, 3, LATER + 2)
            .op(op)
            .touch("ProductBatch", BATCH, "write")
            .touch("Product", PRODUCT, "child")
            .touch("Inventory", "default", "child")
    }

    fn delete_sale() -> Made {
        Made::new(PEER, 3, LATER + 2)
            .op(json!({"op": "delete", "type": "Sale", "id": SALE,
                "movements": [sale_movement(NEW, 2, "sale_deleted", SALE)]}))
            .touch("Sale", SALE, "write")
            .touch("ProductBatch", BATCH, "child")
            .touch("Product", PRODUCT, "child")
            .touch("Inventory", "default", "child")
    }

    fn resolve() -> Made {
        Made::new(PEER, 3, LATER + 2)
            .op(json!({"op": "resolve", "conflictId": "c", "settles": [[PEER, 1]], "ops": []}))
    }

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn migrated(connection: Connection) -> Connection {
        migrate::ensure_bookkeeping(&connection).unwrap();
        migrate::apply_pending(&connection).unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        connection
    }

    /// In memory, so the many cases use no disk.
    fn memory() -> Connection {
        migrated(Connection::open_in_memory().unwrap())
    }

    fn set_of(lines: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = serde_json::to_vec(&json!({"format": "im-changes", "version": 1,
            "datasetId": null, "count": lines.len()}))
        .unwrap();
        bytes.push(b'\n');
        for line in lines {
            bytes.extend_from_slice(line);
            bytes.push(b'\n');
        }
        bytes
    }

    fn take(connection: &Connection, changes: &[&Made]) -> ReceiveReport {
        let lines: Vec<Vec<u8>> = changes.iter().map(|made| made.bytes()).collect();
        receive(connection, &set_of(&lines)).unwrap()
    }

    /// The stored status, or `None` when the change is not in the log.
    fn status(connection: &Connection, device: &str, seq: u64) -> Option<String> {
        connection
            .query_row(
                "SELECT c.status FROM \"Change\" c JOIN Device d ON d.localId = c.device
                 WHERE d.deviceId = ?1 AND c.seq = ?2",
                (device, i64::try_from(seq).unwrap()),
                |row| row.get(0),
            )
            .ok()
    }

    /// Every row of every business table.
    fn business(connection: &Connection) -> String {
        let mut dump = String::new();
        for table in [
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
        ] {
            let mut statement = connection
                .prepare(&format!("SELECT * FROM \"{table}\" ORDER BY id"))
                .unwrap();
            let columns = statement.column_count();
            let mut rows = statement.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                dump.push_str(table);
                for column in 0..columns {
                    let value: rusqlite::types::Value = row.get(column).unwrap();
                    dump.push_str(&format!(" {value:?}"));
                }
                dump.push('\n');
            }
        }
        dump
    }

    fn shop() -> Connection {
        let connection = memory();
        let [first, second] = base();
        let report = take(&connection, &[&first, &second]);
        assert_eq!(report.applied, 2, "the base history is valid");
        connection
    }

    #[test]
    fn each_kind_of_valid_change_is_applied() {
        for (name, made) in [
            ("create", newcomer()),
            ("items", edit_sale()),
            ("payment", pay()),
            ("count correction", count_stock()),
            ("delete", delete_sale()),
            ("set", rename(3)),
        ] {
            let connection = shop();
            let report = take(&connection, &[&made]);
            assert_eq!((report.applied, report.rejected), (1, 0), "{name}");
        }
    }

    #[test]
    fn a_resolution_with_no_operations_passes_the_checks() {
        // Replay does not apply resolutions yet (T056), so only the checks are asked.
        let connection = shop();
        let change = Change::from_envelope(resolve().0).unwrap();
        check_local(&connection, &change).unwrap();
    }

    /// Each broken change fails the named check, is `rejected`, stored, leaves the data alone and does
    /// not stop the next one.
    fn assert_rejected(cases: Vec<(&str, &str, Made)>) {
        for (name, reason, made) in cases {
            let connection = shop();
            let before = business(&connection);
            let change = Change::from_envelope(made.0.clone()).unwrap();
            let found = check_local(&connection, &change)
                .unwrap_err()
                .internal_detail()
                .unwrap_or_default()
                .to_owned();
            assert!(found.ends_with(&format!(": {reason}")), "{name}: {found}");

            let report = take(&connection, &[&made]);

            assert_eq!(
                (report.rejected, report.applied, report.not_stored),
                (1, 0, 0),
                "{name}"
            );
            assert_eq!(
                status(&connection, PEER, 3).as_deref(),
                Some("rejected"),
                "{name}"
            );
            assert_eq!(business(&connection), before, "{name}");
            let next = take(&connection, &[&rename(4)]);
            assert_eq!(next.applied, 1, "{name}: a later change still applies");
        }
    }

    #[test]
    fn a_failed_envelope_check_stores_nothing() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("not JSON", b"{nonsense".to_vec()),
            ("not UTF-8", vec![0xff, 0xfe]),
            ("missing fields", b"{\"v\":1}".to_vec()),
            ("version 0", newcomer().with(|e| e.v = 0).bytes()),
            (
                "device",
                newcomer().with(|e| e.device = "me".to_owned()).bytes(),
            ),
            ("seq 0", newcomer().with(|e| e.seq = 0).bytes()),
            ("seen device", newcomer().seen("me", 1).bytes()),
            ("seen itself", newcomer().seen(PEER, 1).bytes()),
            (
                "unapplied outside seen",
                newcomer()
                    .with(|e| e.unapplied.push(WriteRef(OTHER.to_owned(), 1)))
                    .bytes(),
            ),
            (
                "clock before 1970",
                newcomer().with(|e| e.clock.ms = -1).bytes(),
            ),
            (
                "clock past 2200",
                newcomer().with(|e| e.clock.ms = 7_258_118_400_000).bytes(),
            ),
            (
                "counter",
                newcomer().with(|e| e.clock.counter = 2_147_483_648).bytes(),
            ),
            ("at", newcomer().with(|e| e.at = "noon".to_owned()).bytes()),
            ("touch role", newcomer().touch("Sale", "s", "owns").bytes()),
            (
                "over 4 MiB",
                newcomer()
                    .body(
                        "/ops/0/fields/firstname",
                        json!("a".repeat(4 * 1024 * 1024)),
                    )
                    .bytes(),
            ),
        ];
        for (name, bytes) in cases {
            let connection = shop();
            let before = business(&connection);

            let report = receive(&connection, &set_of(&[bytes])).unwrap();

            assert_eq!((report.not_stored, report.applied), (1, 0), "{name}");
            assert_eq!(status(&connection, PEER, 3), None, "{name}");
            assert_eq!(business(&connection), before, "{name}");
        }
    }

    #[test]
    fn a_change_of_just_under_4_mib_is_accepted() {
        let connection = shop();
        let long = newcomer().body("/ops/0/fields/firstname", json!("a".repeat(4_000_000)));

        assert_eq!(take(&connection, &[&long]).applied, 1);
    }

    #[test]
    fn a_clock_that_is_not_after_what_was_seen_is_rejected() {
        assert_rejected(vec![
            (
                "equal to its previous",
                "clock",
                newcomer().with(|e| e.clock.ms = LATER + 1),
            ),
            (
                "before a seen one",
                "clock",
                newcomer().with(|e| e.clock.ms = LATER - 1),
            ),
        ]);
    }

    #[test]
    fn wrong_ids_users_and_names_are_rejected() {
        let field = "/ops/0/fields";
        assert_rejected(vec![
            (
                "new id that is not a UUID",
                "a new id that is not a UUID",
                newcomer()
                    .body("/ops/0/id", json!("c9"))
                    .with(|e| e.touches[0].1 = "c9".to_owned()),
            ),
            (
                "new movement id that is not a UUID",
                "a new id that is not a UUID",
                count_stock().body("/ops/0/id", json!("m9")),
            ),
            (
                "new line id that is not a UUID",
                "a new id that is not a UUID",
                edit_sale().body("/ops/0/lines/0/id", json!("l9")),
            ),
            (
                "upper-case UUID",
                "a new id that is not a UUID",
                newcomer()
                    .body("/ops/0/id", json!(NEW.to_uppercase()))
                    .with(|e| e.touches[0].1 = NEW.to_uppercase()),
            ),
            ("no user", "no user", newcomer().with(|e| e.user = None)),
            (
                "unknown operation",
                "the body cannot be read",
                newcomer().body("/ops/0", json!({"op": "drop"})),
            ),
            (
                "the log as a record",
                "an unknown record type",
                newcomer().body("/ops/0/type", json!("Change")),
            ),
            (
                "unknown field",
                "an unknown field",
                newcomer().body(&format!("{field}/nickname"), json!("x")),
            ),
            (
                "derived field",
                "a field that cannot be set",
                edit_sale().op(set_field(
                    "Sale",
                    SALE,
                    "paidAmount",
                    json!(9.0),
                    json!([PEER, 2]),
                )),
            ),
            (
                "derived field of a new batch",
                "an unknown field",
                newcomer()
                    .op(create(
                        "ProductBatch",
                        NEW2,
                        json!({"productId": PRODUCT, "quantity": 5, "productionDate": null,
                            "expirationDate": null, "createdAt": DATE}),
                    ))
                    .touch("ProductBatch", NEW2, "write")
                    .touch("Product", PRODUCT, "child"),
            ),
            (
                "paid remainder outside a starting change",
                "an unknown field",
                sale_again().body("/ops/0/fields/paidRemainder", json!(0.001)),
            ),
        ]);
    }

    /// PEER#3: a second sale, the base for breaking a sale's `create`.
    fn sale_again() -> Made {
        let text = String::from_utf8(sale().bytes()).unwrap();
        let text = text
            .replace(SALE, NEW)
            .replace(LINE, NEW2)
            .replace(SOLD, NEW3)
            .replace(PAID, "aaaaaaaa-0000-4000-8000-0000000000f3");
        let mut envelope = Change::parse(text.as_bytes()).unwrap().envelope;
        envelope.seq = 3;
        envelope.clock.ms = LATER + 2;
        Made(envelope)
    }

    #[test]
    fn a_second_sale_like_the_first_is_applied() {
        assert_eq!(take(&shop(), &[&sale_again()]).applied, 1);
    }

    #[test]
    fn wrong_numbers_dates_and_values_are_rejected() {
        assert_rejected(vec![
            (
                "missing required field",
                "a missing field",
                newcomer().body(
                    "/ops/0/fields",
                    json!({"firstname": "Cy", "phone": null, "address": null,
                        "inventoryId": "default", "createdAt": DATE, "updatedAt": DATE}),
                ),
            ),
            (
                "null name",
                "a wrong value",
                newcomer().body("/ops/0/fields/firstname", Value::Null),
            ),
            (
                "number as name",
                "a wrong value",
                newcomer().body("/ops/0/fields/firstname", json!(7)),
            ),
            (
                "boolean",
                "a wrong value",
                newcomer().body("/ops/0/fields/phone", json!(true)),
            ),
            (
                "bad date",
                "a wrong value",
                newcomer().body("/ops/0/fields/createdAt", json!("soon")),
            ),
            (
                "bad movement date",
                "a date that cannot be read",
                count_stock().body("/ops/0/createdAt", json!("soon")),
            ),
            (
                "bad payment date",
                "a date that cannot be read",
                pay().body("/ops/0/createdAt", json!("soon")),
            ),
            (
                "change 0",
                "a change out of range",
                count_stock().body("/ops/0/change", json!(0)),
            ),
            (
                "change out of range",
                "a change out of range",
                count_stock().body("/ops/0/change", json!(3_000_000_000_u64)),
            ),
            (
                "cents 0",
                "an amount out of range",
                pay().body("/ops/0/cents", json!(0)),
            ),
            (
                "negative payment",
                "a negative payment",
                pay().body("/ops/0/cents", json!(-5)),
            ),
            (
                "cents out of range",
                "an amount out of range",
                pay().body("/ops/0/cents", json!(9_007_199_254_740_993_u64)),
            ),
            (
                "quantity 0",
                "a quantity out of range",
                edit_sale().body("/ops/0/lines/0/quantity", json!(0)),
            ),
            (
                "negative quantity",
                "a quantity out of range",
                edit_sale()
                    .body("/ops/0/lines/0/quantity", json!(-3))
                    .body("/ops/0/movements/0/change", json!(5)),
            ),
            (
                "movement kind",
                "an unknown movement kind",
                count_stock().body("/ops/0/kind", json!("theft")),
            ),
            (
                "payment kind",
                "an unknown payment kind",
                pay().body("/ops/0/kind", json!("gift")),
            ),
            (
                "role",
                "a wrong value",
                rename(3)
                    .body(
                        "/ops/0",
                        set_field("User", USER, "role", json!("root"), json!([PEER, 1])),
                    )
                    .with(|e| {
                        e.touches = vec![Touch(
                            "User".to_owned(),
                            USER.to_owned(),
                            "write".to_owned(),
                        )];
                    }),
            ),
            (
                "currency",
                "a wrong value",
                Made::new(PEER, 3, LATER + 2)
                    .op(set_field(
                        "Inventory",
                        SHOP2,
                        "currency",
                        json!("XXX"),
                        json!([PEER, 1]),
                    ))
                    .touch("Inventory", SHOP2, "write"),
            ),
            (
                "sale and purchase",
                "a payment needs one sale or purchase",
                pay().body("/ops/0/purchaseId", json!(SALE)),
            ),
            (
                "no sale or purchase",
                "a payment needs one sale or purchase",
                pay().body("/ops/0/saleId", Value::Null),
            ),
            (
                "movement with both links",
                "a sale and a purchase",
                delete_sale().body("/ops/0/movements/0/purchaseId", json!(SALE)),
            ),
        ]);
    }

    #[test]
    fn wrong_references_are_rejected() {
        assert_rejected(vec![
            (
                "unknown inventory",
                "an unknown record",
                newcomer()
                    .body("/ops/0/fields/inventoryId", json!(NEW2))
                    .with(|e| e.touches[1].1 = NEW2.to_owned()),
            ),
            (
                "unknown record edited",
                "an unknown record",
                rename(3)
                    .with(|e| {
                        e.seq = 3;
                        e.touches[0].1 = NEW.to_owned();
                    })
                    .body("/ops/0/id", json!(NEW)),
            ),
            (
                "unknown customer",
                "an unknown record",
                sale_again()
                    .body("/ops/0/fields/customerId", json!(NEW))
                    .with(|e| {
                        for touch in &mut e.touches {
                            if touch.1 == CUSTOMER {
                                touch.1 = NEW.to_owned();
                            }
                        }
                    }),
            ),
            (
                "customer of another inventory",
                "a record of another inventory",
                sale_again()
                    .body("/ops/0/fields/customerId", json!(CUSTOMER2))
                    .with(|e| {
                        for touch in &mut e.touches {
                            if touch.1 == CUSTOMER {
                                touch.1 = CUSTOMER2.to_owned();
                            }
                        }
                    }),
            ),
            (
                "line of an unknown batch",
                "an unknown record",
                edit_sale()
                    .body("/ops/0/lines/0/batchId", json!(NEW2))
                    .touch("ProductBatch", NEW2, "refer"),
            ),
            (
                "movement of an unknown batch",
                "an unknown record",
                count_stock().body("/ops/0/batchId", json!(NEW2)),
            ),
            (
                "movement of an unknown sale",
                "an unknown record",
                delete_sale().body("/ops/0/movements/0/saleId", json!(NEW2)),
            ),
            (
                "payment of an unknown sale",
                "an unknown record",
                pay()
                    .body("/ops/0/saleId", json!(NEW2))
                    .with(|e| e.touches[0].1 = NEW2.to_owned()),
            ),
            (
                "a record created twice",
                "a record created twice",
                newcomer()
                    .body("/ops/0/id", json!(CUSTOMER))
                    .with(|e| e.touches[0].1 = CUSTOMER.to_owned()),
            ),
            (
                "the built-in inventory created",
                "a new id that is not a UUID",
                Made::new(PEER, 3, LATER + 2)
                    .op(create(
                        "Inventory",
                        "default",
                        json!({"name": "x", "createdAt": DATE, "updatedAt": DATE,
                            "currency": "EGP"}),
                    ))
                    .touch("Inventory", "default", "write"),
            ),
            (
                "a record moved to another inventory",
                "a field that cannot be set",
                rename(3)
                    .body(
                        "/ops/0",
                        set_field(
                            "Customer",
                            CUSTOMER,
                            "inventoryId",
                            json!(SHOP2),
                            json!([PEER, 1]),
                        ),
                    )
                    .with(|e| e.seq = 3),
            ),
        ]);
    }

    #[test]
    fn a_wrong_replaces_is_rejected() {
        let field = "/ops/0/fields/firstname/replaces";
        let named = |value: Value| rename(3).body(field, value);
        assert_rejected(vec![
            (
                "not seen",
                "a write it had not seen",
                named(json!([OTHER, 1])),
            ),
            (
                "its own seq",
                "a write it had not seen",
                named(json!([PEER, 3])),
            ),
            (
                "another record's write",
                "a change that did not write the field",
                named(json!([PEER, 2])),
            ),
            (
                "built-in on another record",
                "builtin for another record",
                named(json!("builtin")),
            ),
            ("a list", "a list of writes", named(json!([[PEER, 1]]))),
            ("an empty list", "a list of writes", named(json!([]))),
            (
                "items without the earlier write",
                "a list of writes",
                edit_sale().body("/ops/0/replaces", json!([])),
            ),
            (
                "items replacing another record",
                "a change that did not write the field",
                edit_sale().body("/ops/0/replaces", json!([PEER, 1])),
            ),
            (
                "count correction without replaces",
                "replaces of a movement",
                count_stock().body("/ops/0/replaces", Value::Null),
            ),
            (
                "payment correction without replaces",
                "replaces of a payment",
                edit_sale().body("/ops/0/payment/replaces", Value::Null),
            ),
            (
                "a payment that corrects nothing has replaces",
                "replaces of a payment",
                pay().body("/ops/0/replaces", json!([PEER, 2])),
            ),
            (
                "settles an unseen write",
                "a write it had not seen",
                resolve().body("/ops/0/settles", json!([[OTHER, 4]])),
            ),
            (
                "a resolution inside a resolution",
                "a resolution inside a resolution",
                resolve().body(
                    "/ops/0/ops",
                    json!([{"op": "resolve", "conflictId": "d", "settles": [], "ops": []}]),
                ),
            ),
        ]);
    }

    /// Replay opens a resolution only when it is the whole change; a mixed one would fail its set.
    #[test]
    fn a_resolution_beside_other_operations_is_rejected() {
        let resolution = json!({"op": "resolve", "conflictId": "d", "settles": [], "ops": []});
        assert_rejected(vec![
            (
                "after another operation",
                "a resolution with other operations",
                rename(3).op(resolution.clone()),
            ),
            (
                "two resolutions",
                "a resolution with other operations",
                resolve().op(resolution),
            ),
        ]);
    }

    /// Replay reads a claimed `start` when it follows old money, so a received one is refused.
    #[test]
    fn a_later_change_claiming_start_holds_no_money() {
        // Replay opens a resolution, so what it holds counts too.
        let resolved = |made: Made| {
            let operations = made.0.body["ops"].clone();
            let mut wrapped = made.body(
                "/ops",
                json!([{"op": "resolve", "conflictId": "c", "settles": [], "ops": []}]),
            );
            wrapped.0.body["ops"][0]["ops"] = operations;
            wrapped
        };
        for (name, made) in [
            ("a payment", pay()),
            ("an edit of a sale", edit_sale()),
            ("a resolved payment", resolved(pay())),
            ("a resolved edit of a sale", resolved(edit_sale())),
        ] {
            let claimed = made.with(|e| {
                e.start = true;
                e.user = None;
            });
            let connection = shop();
            let before = business(&connection);
            let report = take(&connection, &[&claimed]);
            assert_eq!((report.rejected, report.applied), (1, 0), "{name}");
            assert_eq!(business(&connection), before, "{name}");
            let next = take(&connection, &[&rename(4)]);
            assert_eq!(next.applied, 1, "{name}: a later change still applies");
        }
    }

    #[test]
    fn touches_that_are_not_those_of_the_body_are_rejected() {
        assert_rejected(vec![
            (
                "one too many",
                "touches differ from the body",
                newcomer().touch("Sale", SALE, "refer"),
            ),
            (
                "one missing",
                "touches differ from the body",
                newcomer().with(|e| {
                    e.touches.pop();
                }),
            ),
            (
                "another role",
                "touches differ from the body",
                newcomer().with(|e| e.touches[0].2 = "child".to_owned()),
            ),
        ]);
    }

    #[test]
    fn baselines_and_movements_that_do_not_match_the_lines_are_rejected() {
        assert_rejected(vec![
            (
                "baseline without start",
                "a baseline outside a starting change",
                Made::new(PEER, 3, LATER + 2)
                    .op(json!({"op": "baseline", "batchId": BATCH, "quantity": 5,
                        "movements": []}))
                    .touch("ProductBatch", BATCH, "child")
                    .touch("Product", PRODUCT, "child")
                    .touch("Inventory", "default", "child"),
            ),
            (
                "movement too small",
                "movements that do not match the lines",
                edit_sale().body("/ops/0/lines/0/quantity", json!(4)),
            ),
            (
                "movement with the wrong sign",
                "movements that do not match the lines",
                edit_sale().body("/ops/0/movements/0/change", json!(1)),
            ),
            (
                "no movement",
                "movements that do not match the lines",
                edit_sale().body("/ops/0/movements", json!([])),
            ),
            (
                "movement of another sale",
                "a movement of another record",
                edit_sale().body("/ops/0/movements/0/saleId", Value::Null),
            ),
            (
                "payment of another record",
                "an unknown record",
                edit_sale().body("/ops/0/payment/saleId", json!(NEW2)),
            ),
        ]);
    }

    #[test]
    fn a_change_that_refers_to_a_rejected_record_is_rejected_too() {
        let connection = shop();
        let bad = newcomer().body("/ops/0/fields/firstname", Value::Null);
        let about_it = Made::new(PEER, 4, LATER + 3)
            .op(set_field(
                "Customer",
                NEW,
                "firstname",
                json!("Di"),
                json!([PEER, 3]),
            ))
            .touch("Customer", NEW, "write")
            .touch("Inventory", "default", "child");

        let report = take(&connection, &[&bad, &about_it]);

        assert_eq!(report.rejected, 2);
    }

    // Story 5.

    #[test]
    fn one_invalid_change_leaves_the_rest_of_its_set() {
        let connection = shop();
        let bad = newcomer().body("/ops/0/fields/firstname", Value::Null);

        let report = take(&connection, &[&bad, &rename(4)]);

        assert_eq!((report.rejected, report.applied), (1, 1));
    }

    #[test]
    fn a_reused_id_is_refused_and_the_first_change_stays() {
        let connection = shop();
        take(&connection, &[&newcomer()]);
        let before = business(&connection);

        let other = newcomer().body("/ops/0/fields/firstname", json!("Zed"));
        let report = take(&connection, &[&other]);

        assert_eq!((report.not_stored, report.applied), (1, 0));
        assert_eq!(business(&connection), before);
        assert_eq!(status(&connection, PEER, 3).as_deref(), Some("ready"));
    }

    #[test]
    fn no_change_makes_a_batch_negative_or_edits_the_log() {
        let connection = shop();
        let log = |connection: &Connection| -> Vec<u8> {
            connection
                .query_row(
                    "SELECT payload FROM \"Change\" ORDER BY id LIMIT 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        };
        let first = log(&connection);
        let overdraw = count_stock().body("/ops/0/change", json!(-50));

        // It applies as far as the stock goes; the rest is a shortage (T045).
        let report = receive(&connection, &set_of(&[overdraw.bytes()])).unwrap();
        assert_eq!(report.applied, 1);

        let negative: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM ProductBatch WHERE quantity < 0",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(negative, 0);
        let shortages: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM Conflict WHERE type = 'shortage' AND units > 0",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(shortages, 1);
        assert_eq!(log(&connection), first);
    }

    // Starting data may only give stock to the batches it creates itself (T081).

    /// The next part of a starting batch's history, or a forged one.
    fn baseline(seq: u64, batch: &str, product: &str, quantity: i64) -> Made {
        Made::new(PEER, seq, LATER + seq as i64)
            .with(|e| {
                e.start = true;
                e.user = None;
            })
            .op(
                json!({"op": "baseline", "batchId": batch, "quantity": quantity,
                "movements": []}),
            )
            .touch("ProductBatch", batch, "child")
            .touch("Product", product, "child")
            .touch("Inventory", "default", "child")
    }

    #[test]
    fn a_starting_change_after_an_ordinary_one_is_rejected() {
        assert_rejected(vec![(
            "a baseline on a full batch",
            "a starting change after an ordinary one",
            baseline(3, BATCH, PRODUCT, -500),
        )]);
    }

    #[test]
    fn a_starting_change_that_had_seen_another_device_cannot_touch_its_stock() {
        let connection = shop();
        let before = business(&connection);
        let forged = baseline(1, BATCH, PRODUCT, -500)
            .with(|e| {
                e.device = OTHER.to_owned();
                e.clock.ms = LATER + 5;
            })
            .seen(PEER, 2);

        let report = take(&connection, &[&forged]);

        assert_eq!((report.applied, report.rejected), (0, 1));
        assert_eq!(business(&connection), before);
    }

    #[test]
    fn a_later_baseline_must_repeat_the_one_its_batch_started_with() {
        for (quantity, applied) in [(-2, 1), (-500, 0), (40, 0)] {
            let connection = memory();
            assert_eq!(take(&connection, &[&old_shop()]).applied, 1);

            let report = take(
                &connection,
                &[&baseline(2, "old-batch", "old-product", quantity)],
            );

            assert_eq!(
                (report.applied, report.rejected),
                (applied, 1 - applied),
                "{quantity}"
            );
            let stored: i64 = connection
                .query_row("SELECT quantity FROM ProductBatch", [], |row| row.get(0))
                .unwrap();
            assert_eq!(stored, -2, "{quantity}");
        }
    }

    #[test]
    fn a_batch_created_without_a_baseline_cannot_get_one_later() {
        let connection = memory();
        let without = old_shop().with(|e| {
            let ops = e.body["ops"].as_array_mut().unwrap();
            ops.retain(|op| op["op"] == "create" && op["type"] == "Product");
            e.touches
                .retain(|touch| touch.1 == "old-product" && touch.2 == "write");
            e.touches.push(Touch(
                "Inventory".to_owned(),
                "default".to_owned(),
                "child".to_owned(),
            ));
        });
        let batch = Made::new(PEER, 2, LATER + 1)
            .with(|e| {
                e.start = true;
                e.user = None;
            })
            .op(create(
                "ProductBatch",
                "old-batch",
                json!({"productId": "old-product", "productionDate": null,
                    "expirationDate": null, "createdAt": DATE}),
            ))
            .touch("ProductBatch", "old-batch", "write")
            .touch("Product", "old-product", "child")
            .touch("Inventory", "default", "child");
        assert_eq!(take(&connection, &[&without, &batch]).applied, 2);

        let report = take(&connection, &[&baseline(3, "old-batch", "old-product", 40)]);

        assert_eq!((report.applied, report.rejected), (0, 1));
    }

    #[test]
    fn a_later_starting_change_cannot_sell_without_taking_stock() {
        let connection = shop();
        let forged = sale_again()
            .with(|e| {
                e.start = true;
                e.user = None;
            })
            .body("/ops/1/movements", json!([]));
        let before = business(&connection);

        let report = take(&connection, &[&forged]);

        assert_eq!((report.applied, report.rejected), (0, 1));
        assert_eq!(business(&connection), before);
    }

    /// The checks cannot see this one: it names a batch it had not seen, with a clock that puts it
    /// first, so it takes the ID. No honest history uses an ID twice.
    #[test]
    fn a_forged_starting_change_that_takes_a_batch_id_cannot_leave_it_below_zero() {
        let connection = shop();
        let forged = Made::new(OTHER, 1, 1)
            .with(|e| {
                e.start = true;
                e.user = None;
            })
            .op(create(
                "Product",
                NEW,
                json!({"name": "X", "description": null, "unitPrice": 1,
                    "inventoryId": "default", "createdAt": DATE, "updatedAt": DATE,
                    "isExpirable": 0}),
            ))
            .op(create(
                "ProductBatch",
                BATCH,
                json!({"productId": NEW, "productionDate": null, "expirationDate": null,
                    "createdAt": DATE}),
            ))
            .op(json!({"op": "baseline", "batchId": BATCH, "quantity": -500, "movements": []}))
            .touch("Product", NEW, "write")
            .touch("Product", NEW, "child")
            .touch("ProductBatch", BATCH, "write")
            .touch("ProductBatch", BATCH, "child")
            .touch("Inventory", "default", "child");

        take(&connection, &[&forged]);

        let lowest: i64 = connection
            .query_row("SELECT MIN(quantity) FROM ProductBatch", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(lowest, 0);
        let applied = business(&connection);
        rebuild_all(&connection).unwrap();
        assert_eq!(business(&connection), applied);
    }

    // Only real starting data is exempt, not a change that says it is (T101).

    /// The change, claiming to be data from before the upgrade after PEER's ordinary changes.
    fn claims_start(made: Made) -> Made {
        made.with(|e| {
            e.start = true;
            e.user = None;
        })
    }

    #[test]
    fn a_claimed_start_keeps_no_id_that_is_not_a_uuid() {
        assert_rejected(vec![(
            "id",
            "a new id that is not a UUID",
            claims_start(
                newcomer()
                    .body("/ops/0/id", json!("c9"))
                    .with(|e| e.touches[0].1 = "c9".to_owned()),
            ),
        )]);
    }

    #[test]
    fn a_claimed_start_keeps_no_movement_or_payment_date_that_cannot_be_read() {
        assert_rejected(vec![
            (
                "movement date",
                "a date that cannot be read",
                claims_start(count_stock().body("/ops/0/createdAt", json!("soon"))),
            ),
            (
                "payment date",
                "a date that cannot be read",
                claims_start(pay().body("/ops/0/createdAt", json!("soon"))),
            ),
        ]);
    }

    #[test]
    fn a_claimed_start_keeps_no_record_date_text_that_cannot_be_read() {
        assert_rejected(vec![(
            "date text",
            "a wrong value",
            claims_start(sale_again().body("/ops/0/fields/date", json!("not a date"))),
        )]);
    }

    #[test]
    fn a_claimed_start_keeps_no_record_date_number_that_cannot_be_read() {
        assert_rejected(vec![(
            "date number",
            "a wrong value",
            claims_start(sale_again().body("/ops/0/fields/date", json!(i64::MAX))),
        )]);
    }

    #[test]
    fn a_claimed_start_keeps_no_unknown_role() {
        assert_rejected(vec![(
            "role",
            "a wrong value",
            claims_start(
                newcomer()
                    .body(
                        "/ops/0",
                        create(
                            "User",
                            NEW,
                            json!({"firstname": "E", "lastname": "V", "username": "eve",
                                "password": "x", "role": "owner", "createdAt": DATE,
                                "updatedAt": DATE}),
                        ),
                    )
                    .with(|e| {
                        e.touches =
                            vec![Touch("User".to_owned(), NEW.to_owned(), "write".to_owned())];
                    }),
            ),
        )]);
    }

    #[test]
    fn a_claimed_start_cannot_sell_to_a_customer_of_another_inventory() {
        assert_rejected(vec![(
            "customer",
            "a record of another inventory",
            claims_start(
                sale_again()
                    .body("/ops/0/fields/customerId", json!(CUSTOMER2))
                    .with(|e| {
                        for touch in &mut e.touches {
                            if touch.1 == CUSTOMER {
                                touch.1 = CUSTOMER2.to_owned();
                            }
                        }
                    }),
            ),
        )]);
    }

    #[test]
    fn a_claimed_start_cannot_sell_stock_of_another_inventory() {
        let (sale, batch) = (NEW, NEW3);
        let new_line = "aaaaaaaa-0000-4000-8000-0000000000f3";
        let taken = "aaaaaaaa-0000-4000-8000-0000000000f4";
        let mut out = sale_movement(taken, -1, "sale", sale);
        out["batchId"] = json!(batch);
        let made = Made::new(PEER, 3, LATER + 2)
            .op(create(
                "Product",
                NEW2,
                json!({"name": "Oil", "description": null, "unitPrice": 1,
                    "inventoryId": SHOP2, "createdAt": DATE, "updatedAt": DATE,
                    "isExpirable": 0}),
            ))
            .op(create(
                "ProductBatch",
                batch,
                json!({"productId": NEW2, "productionDate": null, "expirationDate": null,
                    "createdAt": DATE}),
            ))
            .op(create("Sale", sale, sale_fields(CUSTOMER, "default")))
            .op(json!({"op": "items", "type": "Sale", "id": sale,
                "lines": [{"id": new_line, "productId": NEW2, "batchId": batch,
                    "quantity": 1, "unitPrice": 1}],
                "movements": [out], "replaces": []}))
            .touch("Product", NEW2, "write")
            .touch("Product", NEW2, "child")
            .touch("Product", NEW2, "refer")
            .touch("ProductBatch", batch, "write")
            .touch("ProductBatch", batch, "child")
            .touch("ProductBatch", batch, "refer")
            .touch("Inventory", SHOP2, "child")
            .touch("Inventory", "default", "child")
            .touch("Sale", sale, "write")
            .touch("Customer", CUSTOMER, "refer")
            .touch("User", USER, "refer");
        assert_rejected(vec![(
            "line",
            "a record of another inventory",
            claims_start(made),
        )]);
    }

    #[test]
    fn a_claimed_start_cannot_add_stock_by_selling_a_quantity_below_zero() {
        assert_rejected(vec![
            (
                "below zero",
                "a quantity out of range",
                claims_start(
                    sale_again()
                        .body("/ops/1/lines/0/quantity", json!(-2))
                        .body("/ops/1/movements/0/change", json!(2)),
                ),
            ),
            (
                "zero",
                "a quantity out of range",
                claims_start(
                    sale_again()
                        .body("/ops/1/lines/0/quantity", json!(0))
                        .body("/ops/1/movements", json!([])),
                ),
            ),
        ]);
    }

    #[test]
    fn a_claimed_start_cannot_set_a_paid_remainder() {
        assert_rejected(vec![(
            "paid remainder",
            "an unknown field",
            claims_start(sale_again().body("/ops/0/fields/paidRemainder", json!(0.001))),
        )]);
    }

    #[test]
    fn a_first_change_that_had_seen_another_device_is_not_starting_data() {
        let connection = shop();
        let forged = claims_start(newcomer().body("/ops/0/id", json!("c9")).with(|e| {
            e.device = OTHER.to_owned();
            e.seq = 1;
            e.touches[0].1 = "c9".to_owned();
        }))
        .seen(PEER, 2);

        let report = take(&connection, &[&forged]);

        assert_eq!((report.applied, report.rejected), (0, 1));
    }

    /// A later part of a split upgrade: a sale of old data whose customer and stock are of another
    /// inventory.
    #[test]
    fn a_later_part_of_an_upgrade_keeps_references_to_another_inventory() {
        let connection = memory();
        let mut fields = sale_fields("old-c2", "old-shop2");
        fields["userId"] = json!("old-user");
        let part = claims_start(Made::new(PEER, 2, LATER + 1))
            .op(create(
                "Inventory",
                "old-shop2",
                json!({"name": "Old", "createdAt": DATE, "updatedAt": DATE, "currency": "EGP"}),
            ))
            .op(create("Customer", "old-c2", person("Far", "default")))
            .op(create("Sale", "old-sale2", fields))
            .op(
                json!({"op": "items", "type": "Sale", "id": "old-sale2", "lines": [
                {"id": "old-line2", "productId": "old-product", "batchId": "old-batch",
                    "quantity": 1, "unitPrice": 2}], "movements": [], "replaces": []}),
            )
            .touch("Inventory", "old-shop2", "write")
            .touch("Inventory", "old-shop2", "child")
            .touch("Inventory", "default", "child")
            .touch("Customer", "old-c2", "write")
            .touch("Customer", "old-c2", "refer")
            .touch("Sale", "old-sale2", "write")
            .touch("User", "old-user", "refer")
            .touch("Product", "old-product", "refer")
            .touch("ProductBatch", "old-batch", "refer");

        let report = take(&connection, &[&old_shop(), &part]);

        assert_eq!((report.applied, report.rejected), (2, 0));
    }

    // Version 1 checks of business rules (T085).

    /// PEER#3: a resolution that edits the sale of two down to `quantity`, giving back `back`.
    fn resolved_items(quantity: i64, back: i64) -> Made {
        with_sale_touches(
            Made::new(PEER, 3, LATER + 2).op(json!({"op": "resolve", "conflictId": "c",
                "settles": [[PEER, 2]], "ops": [{"op": "items", "type": "Sale", "id": SALE,
                "lines": [line(NEW3, quantity)],
                "movements": [sale_movement(NEW, back, "sale_edited", SALE)],
                "replaces": [[PEER, 2]]}]})),
            SALE,
        )
    }

    #[test]
    fn a_resolution_of_items_whose_movements_match_is_applied() {
        assert_eq!(take(&shop(), &[&resolved_items(1, 1)]).applied, 1);
    }

    #[test]
    fn stock_that_no_line_explains_is_rejected() {
        let deleted_customer = Made::new(PEER, 3, LATER + 2)
            .op(json!({"op": "delete", "type": "Customer", "id": CUSTOMER2,
                "movements": [movement(NEW, 1000, "sale_deleted")]}))
            .touch("Customer", CUSTOMER2, "write")
            .touch("ProductBatch", BATCH, "child")
            .touch("Product", PRODUCT, "child")
            .touch("Inventory", "default", "child");
        assert_rejected(vec![
            (
                "a delete of a record that moves no stock",
                "a movement of another record",
                deleted_customer,
            ),
            (
                "a delete whose movement names no sale",
                "a movement of another record",
                delete_sale().body("/ops/0/movements/0/saleId", Value::Null),
            ),
            (
                "a delete that returns more than was sold",
                "movements that do not match the lines",
                delete_sale().body("/ops/0/movements/0/change", json!(1000)),
            ),
            (
                "a delete that returns nothing",
                "movements that do not match the lines",
                delete_sale().body("/ops/0/movements", json!([])).with(|e| {
                    e.touches
                        .retain(|touch| touch.0 == "Sale" || touch.0 == "Inventory");
                }),
            ),
            (
                "a resolution that invents stock",
                "movements that do not match the lines",
                resolved_items(1, 500),
            ),
        ]);
    }

    #[test]
    fn a_price_below_zero_is_rejected() {
        let product = Made::new(PEER, 3, LATER + 2)
            .op(create(
                "Product",
                NEW,
                json!({"name": "Salt", "description": null, "unitPrice": -5,
                    "inventoryId": "default", "createdAt": DATE, "updatedAt": DATE,
                    "isExpirable": 0}),
            ))
            .touch("Product", NEW, "write")
            .touch("Inventory", "default", "child");
        let repriced = Made::new(PEER, 3, LATER + 2)
            .op(set_field(
                "Product",
                PRODUCT,
                "unitPrice",
                json!(-5.0),
                json!([PEER, 1]),
            ))
            .touch("Product", PRODUCT, "write")
            .touch("Inventory", "default", "child");
        assert_rejected(vec![
            ("a new product", "a negative price", product),
            ("a new price", "a negative price", repriced),
            (
                "a line",
                "a negative price",
                edit_sale().body("/ops/0/lines/0/unitPrice", json!(-1)),
            ),
        ]);
    }

    #[test]
    fn an_old_negative_price_can_stay_on_an_edited_line() {
        let connection = memory();
        let mut old = old_shop();
        for op in old.0.body["ops"].as_array_mut().unwrap() {
            if op["op"] == "items" {
                op["lines"][0]["unitPrice"] = json!(-2);
            }
        }
        assert_eq!(take(&connection, &[&old]).applied, 1);
        let edit = Made::new(PEER, 2, LATER + 1)
            .op(
                json!({"op": "items", "type": "Sale", "id": "old-sale", "lines": [
                    {"id": NEW, "productId": "old-product", "batchId": "old-batch",
                        "quantity": 2, "unitPrice": -2}],
                "movements": [], "replaces": [PEER, 1]}),
            )
            .touch("Sale", "old-sale", "write")
            .touch("Product", "old-product", "refer")
            .touch("ProductBatch", "old-batch", "refer")
            .touch("Inventory", "default", "child");

        assert_eq!(take(&connection, &[&edit]).applied, 1);
    }

    // A resolution of a change set aside waits with it (T084).

    #[test]
    fn a_resolution_that_settles_a_newer_change_waits_with_it() {
        let connection = shop();
        let written = rename(3).with(|e| e.v = 3);
        let resolution = Made::new(PEER, 4, LATER + 20)
            .op(json!({"op": "resolve", "conflictId": "c", "settles": [[PEER, 3]], "ops": []}));
        let after = Made::new(PEER, 5, LATER + 21)
            .op(json!({"op": "resolve", "conflictId": "c", "settles": [[PEER, 4]], "ops": []}));

        let report = take(&connection, &[&written, &resolution, &after]);

        assert_eq!((report.needs_update, report.rejected), (3, 0));
        assert_eq!(take_up_as(&connection, 3).unwrap(), 3);
        for seq in [3, 4, 5] {
            assert_eq!(
                status(&connection, PEER, seq).as_deref(),
                Some("ready"),
                "{seq}"
            );
        }
    }

    // Newer formats (quickstart §2).

    fn newer(seq: u64, ms: i64) -> Made {
        Made::new(PEER, seq, ms).with(|e| {
            e.v = 3;
            e.body = json!({"something": "new"});
        })
    }

    #[test]
    fn a_sale_for_a_customer_a_newer_change_created_waits_instead_of_being_rejected() {
        let connection = shop();
        let created = newer(3, LATER + 2).touch("Customer", NEW, "write").touch(
            "Inventory",
            "default",
            "child",
        );
        let sold = Made::new(PEER, 4, LATER + 3)
            .op(create("Sale", NEW2, sale_fields(NEW, "default")))
            .touch("Sale", NEW2, "write")
            .touch("Customer", NEW, "refer")
            .touch("User", USER, "refer")
            .touch("Inventory", "default", "child");

        let report = take(&connection, &[&created, &sold]);

        assert_eq!((report.needs_update, report.rejected), (2, 0));
        assert!(report.update_needed);
    }

    #[test]
    fn a_sale_this_app_understands_applies_and_a_newer_customer_change_waits() {
        let connection = shop();
        let customer = newer(3, LATER + 2)
            .touch("Customer", CUSTOMER, "write")
            .touch("Inventory", "default", "child");
        // A phone that holds the newer change without applying it sells to the customer.
        let sold = Made(sale_again().0).with(|e| {
            e.device = OTHER.to_owned();
            e.seq = 1;
            e.clock.ms = LATER + 3;
            e.seen.insert(PEER.to_owned(), 3);
            e.unapplied.push(WriteRef(PEER.to_owned(), 3));
        });
        // The newer device's own later change about the customer.
        let later = Made::new(PEER, 4, LATER + 4)
            .seen(OTHER, 1)
            .op(set_field(
                "Customer",
                CUSTOMER,
                "firstname",
                json!("Al"),
                json!([PEER, 1]),
            ))
            .touch("Customer", CUSTOMER, "write")
            .touch("Inventory", "default", "child");

        let report = take(&connection, &[&customer, &sold, &later]);

        assert_eq!(status(&connection, OTHER, 1).as_deref(), Some("ready"));
        assert_eq!(
            status(&connection, PEER, 3).as_deref(),
            Some("needs_update")
        );
        assert_eq!(
            status(&connection, PEER, 4).as_deref(),
            Some("needs_update")
        );
        assert_eq!(report.rejected, 0);
    }

    #[test]
    fn a_record_created_by_a_change_that_was_set_aside_there_is_unknown() {
        let connection = shop();
        // PEER#3 is readable here, but OTHER had set it aside, so OTHER cannot have used it.
        let used = Made::new(OTHER, 1, LATER + 3)
            .seen(PEER, 3)
            .with(|e| e.unapplied.push(WriteRef(PEER.to_owned(), 3)))
            .op(set_field(
                "Customer",
                NEW,
                "firstname",
                json!("Di"),
                json!([PEER, 3]),
            ))
            .touch("Customer", NEW, "write")
            .touch("Inventory", "default", "child");

        let report = take(&connection, &[&newcomer(), &used]);

        assert_eq!((report.applied, report.rejected), (1, 1));
    }

    #[test]
    fn a_save_on_an_app_holding_a_newer_change_is_after_it_and_accepted_everywhere() {
        let connection = shop();
        let held = newer(3, LATER + 2)
            .touch("Customer", CUSTOMER, "write")
            .touch("Inventory", "default", "child");
        assert_eq!(take(&connection, &[&held]).needs_update, 1);

        let input = CustomerInput {
            firstname: "Anne".to_owned(),
            lastname: "Peer".to_owned(),
            phone: None,
            address: None,
        };
        customers::update(&connection, CUSTOMER, &input, USER).unwrap();

        let payload: Vec<u8> = connection
            .query_row(
                "SELECT payload FROM \"Change\" ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let change = Change::from_stored(&payload).unwrap();
        assert!(change.envelope.clock > held.0.clock);
        assert_eq!(change.envelope.unapplied, [WriteRef(PEER.to_owned(), 3)]);
        check_local(&connection, &change).unwrap();
        let other = memory();
        for set in missing_for(&connection, &Summary::default()).unwrap() {
            let report = receive(&other, &set).unwrap();
            assert_eq!((report.rejected, report.not_stored), (0, 0));
        }
    }

    // Starting changes.

    /// Old data as an upgrade describes it: old ids, a negative batch, a line of nothing, a date that
    /// cannot be read, lines without movements and movements of a sale that is gone.
    fn old_shop() -> Made {
        let mut op = payment("old-paid", "old-sale", 100, "before_upgrade");
        op["createdAt"] = json!("long ago");
        Made::new(PEER, 1, LATER)
            .with(|e| {
                e.start = true;
                e.user = None;
            })
            .op(create(
                "User",
                "old-user",
                json!({"firstname": "O", "lastname": "U", "username": "o", "password": "x",
                    "role": "owner", "createdAt": 1_700_000_000_000_i64, "updatedAt": "then"}),
            ))
            .op(create("Customer", "old-customer", person("Old", "default")))
            .op(create(
                "Product",
                "old-product",
                json!({"name": "Rice", "description": null, "unitPrice": 2,
                    "inventoryId": "default", "createdAt": DATE, "updatedAt": DATE,
                    "isExpirable": 0}),
            ))
            .op(create(
                "ProductBatch",
                "old-batch",
                json!({"productId": "old-product", "productionDate": null,
                    "expirationDate": null, "createdAt": DATE}),
            ))
            .op(
                json!({"op": "baseline", "batchId": "old-batch", "quantity": -2, "movements": [
                {"id": "old-movement", "batchId": "old-batch", "change": -2, "kind": "sale",
                    "saleId": "gone", "createdAt": "long ago", "beforeUpgrade": true}]}),
            )
            .op(create(
                "Sale",
                "old-sale",
                json!({"userId": "old-user", "customerId": "old-customer",
                    "inventoryId": "default", "date": "long ago", "payDueDate": DATE,
                    "discount": 0, "createdAt": DATE, "updatedAt": DATE,
                    "paidRemainder": 0.001}),
            ))
            .op(
                json!({"op": "items", "type": "Sale", "id": "old-sale", "lines": [
                {"id": "old-line", "productId": "old-product", "batchId": "old-batch",
                    "quantity": 2, "unitPrice": 2},
                {"id": "old-empty", "productId": "old-product", "batchId": "old-batch",
                    "quantity": 0, "unitPrice": 2}], "movements": [], "replaces": []}),
            )
            .op(op)
            .touch("User", "old-user", "write")
            .touch("User", "old-user", "refer")
            .touch("Customer", "old-customer", "write")
            .touch("Customer", "old-customer", "refer")
            .touch("Product", "old-product", "write")
            .touch("Product", "old-product", "child")
            .touch("Product", "old-product", "refer")
            .touch("ProductBatch", "old-batch", "write")
            .touch("ProductBatch", "old-batch", "child")
            .touch("ProductBatch", "old-batch", "refer")
            .touch("Sale", "old-sale", "write")
            .touch("Sale", "old-sale", "child")
            .touch("Inventory", "default", "child")
    }

    #[test]
    fn starting_changes_of_old_data_are_applied_and_the_old_records_can_be_edited() {
        let connection = memory();
        assert_eq!(take(&connection, &[&old_shop()]).applied, 1);

        // The sale is edited after the upgrade: the lines of 2 and 0 become 1 and 1, so no stock moves.
        let edit = Made::new(PEER, 2, LATER + 1)
            .op(
                json!({"op": "items", "type": "Sale", "id": "old-sale", "lines": [
                    {"id": NEW, "productId": "old-product", "batchId": "old-batch",
                        "quantity": 1, "unitPrice": 2},
                    {"id": "old-empty", "productId": "old-product", "batchId": "old-batch",
                        "quantity": 1, "unitPrice": 2}],
                "movements": [], "replaces": [PEER, 1]}),
            )
            .touch("Sale", "old-sale", "write")
            .touch("Product", "old-product", "refer")
            .touch("ProductBatch", "old-batch", "refer")
            .touch("Inventory", "default", "child");
        // The old empty line keeps its old id and now holds one.
        let report = take(&connection, &[&edit]);

        assert_eq!((report.applied, report.rejected), (1, 0));
    }

    // Changes the app writes.

    /// Every change in the log passes the checks a receiving device will make, and a new device that
    /// receives them all rejects none.
    fn assert_all_pass(connection: &Connection, context: &str) {
        let payloads = connection
            .prepare("SELECT payload FROM \"Change\" ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get::<_, Vec<u8>>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        for payload in payloads {
            let change = Change::from_stored(&payload).unwrap();
            if let Err(error) = check_local(connection, &change) {
                panic!("{context}: seq {}: {error:?}", change.envelope.seq);
            }
        }
        let joining = memory();
        for set in missing_for(connection, &Summary::default()).unwrap() {
            let report = receive(&joining, &set).unwrap();
            assert_eq!(
                (report.rejected, report.not_stored, report.needs_update),
                (0, 0, 0),
                "{context}"
            );
        }
    }

    #[test]
    fn every_change_the_app_saves_passes_the_checks() {
        let folder = Folder(common::temp_dir().unwrap());
        let connection = migrated(Connection::open(folder.0.join("app.db")).unwrap());
        app_saves(&connection);
        assert_all_pass(&connection, "app");
    }

    fn app_saves(connection: &Connection) {
        let new_user = |name: &str, role: &str| users::NewUser {
            firstname: name.to_owned(),
            lastname: "Admin".to_owned(),
            username: name.to_owned(),
            password: "password".to_owned(),
            role: Some(role.to_owned()),
        };
        let admin = users::create(connection, new_user("ada", "admin"), None)
            .unwrap()
            .id;
        let clerk = users::create(connection, new_user("bo", "assistant"), Some(&admin))
            .unwrap()
            .id;
        users::update(
            connection,
            &clerk,
            users::UserUpdate {
                firstname: Some("Bea".to_owned()),
                lastname: None,
                username: None,
                role: Some("admin".to_owned()),
                password: Some("another one".to_owned()),
            },
            &admin,
        )
        .unwrap();
        users::delete(connection, &clerk, &admin).unwrap();

        let shop = "default";
        inventories::update(connection, shop, Some("Shop"), None, &admin).unwrap();
        let second = inventories::create(connection, "Second", None, &admin)
            .unwrap()
            .id;

        let person = |name: &str| CustomerInput {
            firstname: name.to_owned(),
            lastname: "Hassan".to_owned(),
            phone: None,
            address: None,
        };
        let customer = customers::create(connection, shop, &person("Sara"), &admin)
            .unwrap()
            .id;
        customers::update(connection, &customer, &person("Salma"), &admin).unwrap();
        let spare = customers::create(connection, &second, &person("Omar"), &admin)
            .unwrap()
            .id;
        customers::delete(connection, &spare, &admin).unwrap();
        let mill = ProviderInput {
            name: "Mill".to_owned(),
            phone: Some("0100".to_owned()),
            address: None,
        };
        let provider = providers::create(connection, shop, &mill, &admin)
            .unwrap()
            .id;
        providers::update(connection, &provider, &mill, &admin).unwrap();

        let batch_input =
            |product: Option<&str>, quantity: i32, expiry: Option<&str>| ProductBatchInput {
                id: None,
                product_id: product.map(str::to_owned),
                name: Some("Rice".to_owned()),
                description: None,
                unit_price: Some(1.5),
                is_expirable: Some(true),
                quantity,
                production_date: None,
                expiration_date: expiry.map(str::to_owned),
                user_id: admin.clone(),
                note: Some("counted".to_owned()),
            };
        let batch = products::create(connection, shop, &batch_input(None, 5, Some(DATE))).unwrap();
        let product = batch.product_id.clone();
        products::create(connection, shop, &batch_input(Some(&product), 0, None)).unwrap();
        products::update(
            connection,
            &batch.id,
            &batch_input(Some(&product), 8, Some(DATE)),
        )
        .unwrap();
        let unused =
            products::create(connection, shop, &batch_input(Some(&product), 3, None)).unwrap();
        products::delete(connection, &unused.id, &admin).unwrap();

        let bought = |lines: Vec<(Option<&str>, i32)>, paid: f64| PurchaseInput {
            user_id: admin.clone(),
            paid_amount: paid,
            discount: Some(0.5),
            date: DATE.to_owned(),
            pay_due_date: DATE.to_owned(),
            provider_id: Some(provider.clone()),
            provider_name: None,
            provider_phone: None,
            provider_address: None,
            products: lines
                .into_iter()
                .map(|(id, quantity)| PurchaseLineInput {
                    id: id.map(str::to_owned),
                    name: Some("Flour".to_owned()),
                    is_expirable: Some(false),
                    quantity,
                    unit_price: 2.0,
                    production_date: None,
                    expiration_date: None,
                })
                .collect(),
        };
        let purchase = purchases::create(
            connection,
            shop,
            &bought(
                vec![(Some(&product), 4), (None, 3), (Some(&product), 1)],
                5.0,
            ),
        )
        .unwrap()
        .id;
        purchases::update_payment(
            connection,
            &purchase,
            &PurchasePaymentInput {
                user_id: admin.clone(),
                amount: 1.0,
                pay_due_date: DATE.to_owned(),
            },
        )
        .unwrap();
        purchases::update_with_items(
            connection,
            shop,
            &purchase,
            &bought(vec![(Some(&product), 9), (None, 2)], 4.0),
        )
        .unwrap();
        purchases::update_with_items(
            connection,
            shop,
            &purchase,
            &bought(vec![(Some(&product), 9)], 4.0),
        )
        .unwrap();
        let second_purchase =
            purchases::create(connection, shop, &bought(vec![(Some(&product), 2)], 0.0))
                .unwrap()
                .id;
        purchases::delete(connection, &second_purchase, &admin).unwrap();

        let sold = |quantity: i32, paid: f64, customer: Option<&str>| SaleInput {
            user_id: admin.clone(),
            paid_amount: paid,
            discount: None,
            date: DATE.to_owned(),
            pay_due_date: DATE.to_owned(),
            customer_id: customer.map(str::to_owned),
            customer_firstname: Some("Walk".to_owned()),
            customer_lastname: Some("In".to_owned()),
            customer_phone: None,
            customer_address: None,
            products: vec![SaleLineInput {
                id: product.clone(),
                quantity,
                unit_price: 3.0,
            }],
        };
        let sale = sales::create(connection, shop, &sold(10, 9.0, None))
            .unwrap()
            .id;
        sales::update_payment(
            connection,
            &sale,
            &SalePaymentInput {
                user_id: admin.clone(),
                amount: 3.0,
                pay_due_date: DATE.to_owned(),
            },
        )
        .unwrap();
        sales::update_with_items(connection, shop, &sale, &sold(4, 6.0, Some(&customer))).unwrap();
        sales::update_with_items(connection, shop, &sale, &sold(4, 5.0, Some(&customer))).unwrap();
        sales::update_with_items(connection, shop, &sale, &sold(12, 5.0, Some(&customer))).unwrap();
        let dropped = sales::create(connection, shop, &sold(1, 0.0, Some(&customer)))
            .unwrap()
            .id;
        sales::delete(connection, &dropped, &admin).unwrap();
        inventories::delete(connection, &second, &admin).unwrap();
    }

    #[test]
    fn the_starting_changes_of_every_fixture_pass_and_so_do_edits_after_the_upgrade() {
        let mut saved = BTreeMap::new();
        for name in [
            "electron-contacts.db",
            "electron-products.db",
            "electron-purchases.db",
            "electron-sales.db",
            "electron-dashboard.db",
            "electron-latest.db",
            "electron-pre-multi-inventory.db",
            "electron-broken-multi-inventory.db",
        ] {
            let path = common::copy_fixture(name).unwrap();
            let _folder = Folder(path.parent().unwrap().to_path_buf());
            let upgraded = Connection::open(&path).unwrap();
            common::migrate_to_before_upgrade(&upgraded).unwrap();
            migrate::apply_pending(&upgraded).unwrap();
            upgraded.pragma_update(None, "foreign_keys", "ON").unwrap();
            assert_all_pass(&upgraded, name);

            edit_old_records(&upgraded, &mut saved);
            assert_all_pass(&upgraded, name);
        }
        for kind in ["customer", "stock", "purchase", "sale", "sale delete"] {
            assert!(saved.contains_key(kind), "no {kind} was saved: {saved:?}");
        }
    }

    // Purchase edits on data whose batch dates are not written as the app writes them.

    const OLD_USER: &str = "old-admin";
    const EXPIRY: &str = "2030-03-17T17:46:40.000Z";

    /// An upgraded shop with one purchase of 5 units, whose batch's expiry is stored as `expiry`.
    fn upgraded_purchase(expiry: rusqlite::types::Value) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        common::migrate_to_before_upgrade(&connection).unwrap();
        connection
            .execute_batch(&format!(
                "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt)
                     VALUES ('{OLD_USER}', 'Old', 'Admin', 'old', 'x', 'admin', '{DATE}', '{DATE}');
                 INSERT INTO Provider (id, name, inventoryId, createdAt, updatedAt)
                     VALUES ('old-provider', 'Mill', 'default', '{DATE}', '{DATE}');
                 INSERT INTO Product (id, name, unitPrice, isExpirable, inventoryId, createdAt, updatedAt)
                     VALUES ('old-product', 'Rice', 2, 1, 'default', '{DATE}', '{DATE}');"
            ))
            .unwrap();
        connection
            .execute(
                "INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt)
                 VALUES ('old-batch', 'old-product', NULL, ?1, 5, ?2)",
                rusqlite::params![expiry, DATE],
            )
            .unwrap();
        connection
            .execute_batch(&format!(
                "INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt)
                     VALUES ('old-purchase', '{OLD_USER}', 'old-provider', 'default', 0, 0, '{DATE}', '{DATE}', '{DATE}', '{DATE}');
                 INSERT INTO PurchaseItem (id, purchaseId, productId, batchId, quantity, unitPrice)
                     VALUES ('old-line', 'old-purchase', 'old-product', 'old-batch', 5, 2);"
            ))
            .unwrap();
        migrate::apply_pending(&connection).unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        connection
    }

    fn purchase_of(user: &str, provider: &str, lines: &[(&str, i32, &str)]) -> PurchaseInput {
        PurchaseInput {
            user_id: user.to_owned(),
            paid_amount: 0.0,
            discount: None,
            date: DATE.to_owned(),
            pay_due_date: DATE.to_owned(),
            provider_id: Some(provider.to_owned()),
            provider_name: None,
            provider_phone: None,
            provider_address: None,
            products: lines
                .iter()
                .map(|&(product, quantity, expiry)| PurchaseLineInput {
                    id: Some(product.to_owned()),
                    name: None,
                    is_expirable: None,
                    quantity,
                    unit_price: 2.0,
                    production_date: None,
                    expiration_date: Some(expiry.to_owned()),
                })
                .collect(),
        }
    }

    /// Each batch's id and quantity, and each purchase line's batch and quantity.
    type Stock = (Vec<(String, i64)>, Vec<(String, i64)>);

    fn stock_of(connection: &Connection) -> Stock {
        let read = |sql: &str| {
            connection
                .prepare(sql)
                .unwrap()
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        (
            read("SELECT id, quantity FROM ProductBatch ORDER BY id"),
            read("SELECT batchId, quantity FROM PurchaseItem ORDER BY batchId, quantity"),
        )
    }

    #[test]
    fn a_purchase_of_old_dates_can_be_lowered_raised_and_saved_again() {
        use rusqlite::types::Value as Stored;
        let forms = [
            ("old text", Stored::Text("2030-03-17 17:46:40".to_owned())),
            ("milliseconds", Stored::Integer(1_900_000_000_000)),
        ];
        for (form, expiry) in forms {
            for quantity in [3, 5, 8] {
                let context = format!("{form}, {quantity}");
                let connection = upgraded_purchase(expiry.clone());
                let input = purchase_of(
                    OLD_USER,
                    "old-provider",
                    &[("old-product", quantity, EXPIRY)],
                );

                let saved =
                    purchases::update_with_items(&connection, "default", "old-purchase", &input);

                assert!(saved.is_ok(), "{context}: {saved:?}");
                let quantity = i64::from(quantity);
                let batch = "old-batch".to_owned();
                assert_eq!(
                    stock_of(&connection),
                    (vec![(batch.clone(), quantity)], vec![(batch, quantity)]),
                    "{context}"
                );
                assert_all_pass(&connection, &context);
            }
        }
    }

    /// Two batches of one product with the same dates, each with a line of one purchase: the second
    /// batch's date was corrected on the inventory page after the purchase.
    #[test]
    fn a_purchase_with_two_batches_of_equal_dates_can_be_edited() {
        const LATER_EXPIRY: &str = "2031-01-01T00:00:00.000Z";
        let edits: [(&str, &[i32]); 4] = [
            ("unchanged", &[5, 4]),
            ("first lowered", &[3, 4]),
            ("second line removed", &[5]),
            ("merged into one line", &[9]),
        ];
        for (name, quantities) in edits {
            let connection = shop();
            let bought = purchase_of(
                USER,
                PROVIDER,
                &[(PRODUCT, 5, EXPIRY), (PRODUCT, 4, LATER_EXPIRY)],
            );
            let purchase = purchases::create(&connection, "default", &bought)
                .unwrap()
                .id;
            let second: String = connection
                .query_row(
                    "SELECT batchId FROM PurchaseItem WHERE purchaseId = ?1 AND quantity = 4",
                    [&purchase],
                    |row| row.get(0),
                )
                .unwrap();
            let corrected = ProductBatchInput {
                id: None,
                product_id: Some(PRODUCT.to_owned()),
                name: None,
                description: None,
                unit_price: Some(2.0),
                is_expirable: None,
                quantity: 4,
                production_date: None,
                expiration_date: Some(EXPIRY.to_owned()),
                user_id: USER.to_owned(),
                note: None,
            };
            products::update(&connection, &second, &corrected).unwrap();
            let lines: Vec<(&str, i32, &str)> = quantities
                .iter()
                .map(|&quantity| (PRODUCT, quantity, EXPIRY))
                .collect();

            let saved = purchases::update_with_items(
                &connection,
                "default",
                &purchase,
                &purchase_of(USER, PROVIDER, &lines),
            );

            assert!(saved.is_ok(), "{name}: {saved:?}");
            assert_all_pass(&connection, name);
        }
    }

    /// The first five rows of `sql`, as text.
    fn rows(connection: &Connection, sql: &str) -> Vec<Vec<Option<String>>> {
        let mut statement = connection.prepare(&format!("{sql} LIMIT 5")).unwrap();
        let columns = statement.column_count();
        let found = statement
            .query_map([], |row| {
                (0..columns).map(|column| row.get(column)).collect()
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        found
    }

    /// Saves old records again, and counts what was saved. Some cannot be (no stock, or a flagged
    /// amount): that is the app's rule, not the change format's.
    fn edit_old_records(connection: &Connection, saved: &mut BTreeMap<&'static str, usize>) {
        let mut count = |kind, done: bool| {
            if done {
                *saved.entry(kind).or_default() += 1;
            }
        };
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        let Some(admin) = rows(connection, "SELECT id FROM User WHERE role = 'admin'")
            .first()
            .map(|row| text(&row[0]))
        else {
            return;
        };

        for row in rows(connection, "SELECT id FROM Customer") {
            let input = CustomerInput {
                firstname: "Renamed".to_owned(),
                lastname: "Customer".to_owned(),
                phone: None,
                address: None,
            };
            let done = customers::update(connection, &text(&row[0]), &input, &admin);
            count("customer", done.is_ok());
        }

        for row in rows(
            connection,
            "SELECT id, productId, CAST(quantity AS TEXT), productionDate, expirationDate
             FROM ProductBatch",
        ) {
            let input = ProductBatchInput {
                id: None,
                product_id: row[1].clone(),
                name: None,
                description: None,
                unit_price: Some(3.0),
                is_expirable: None,
                quantity: text(&row[2]).parse::<i32>().unwrap() + 1,
                production_date: row[3].clone(),
                expiration_date: row[4].clone(),
                user_id: admin.clone(),
                note: None,
            };
            count(
                "stock",
                products::update(connection, &text(&row[0]), &input).is_ok(),
            );
        }

        for row in rows(
            connection,
            "SELECT p.id, p.inventoryId, p.providerId, i.productId, CAST(i.quantity AS TEXT),
                b.productionDate, b.expirationDate
             FROM Purchase p JOIN PurchaseItem i ON i.purchaseId = p.id
             JOIN ProductBatch b ON b.id = i.batchId GROUP BY p.id",
        ) {
            let mut input = PurchaseInput {
                user_id: admin.clone(),
                paid_amount: 0.0,
                discount: None,
                date: DATE.to_owned(),
                pay_due_date: DATE.to_owned(),
                provider_id: row[2].clone(),
                provider_name: None,
                provider_phone: None,
                provider_address: None,
                products: vec![PurchaseLineInput {
                    id: row[3].clone(),
                    name: None,
                    is_expirable: None,
                    quantity: text(&row[4]).parse::<i32>().unwrap() + 2,
                    unit_price: 2.0,
                    production_date: row[5].clone(),
                    expiration_date: row[6].clone(),
                }],
            };
            let done =
                purchases::update_with_items(connection, &text(&row[1]), &text(&row[0]), &input);
            count("purchase", done.is_ok());
            input.products[0].quantity -= 1;
            let done =
                purchases::update_with_items(connection, &text(&row[1]), &text(&row[0]), &input);
            count("purchase lowered", done.is_ok());
        }

        for (position, row) in rows(
            connection,
            "SELECT s.id, s.inventoryId, s.customerId, i.productId, CAST(SUM(i.quantity) AS TEXT)
             FROM Sale s JOIN SaleItem i ON i.saleId = s.id GROUP BY s.id",
        )
        .into_iter()
        .enumerate()
        {
            let quantity = text(&row[4]).parse::<i32>().unwrap();
            let input = SaleInput {
                user_id: admin.clone(),
                paid_amount: 0.0,
                discount: None,
                date: DATE.to_owned(),
                pay_due_date: DATE.to_owned(),
                customer_id: row[2].clone(),
                customer_firstname: None,
                customer_lastname: None,
                customer_phone: None,
                customer_address: None,
                products: vec![SaleLineInput {
                    id: text(&row[3]),
                    quantity: (quantity - 1).max(1),
                    unit_price: 5.0,
                }],
            };
            let done = sales::update_with_items(connection, &text(&row[1]), &text(&row[0]), &input);
            count("sale", done.is_ok());
            if position % 2 == 0 {
                let done = sales::delete(connection, &text(&row[0]), &admin);
                count("sale delete", done.is_ok());
            }
        }
    }

    // Damage.

    #[derive(Clone, Debug)]
    enum Damage {
        Flip(prop::sample::Index, u8),
        Digit(prop::sample::Index, u8),
        Delete(prop::sample::Index, u8),
        Insert(prop::sample::Index, u8),
        Cut(prop::sample::Index),
    }

    fn damage() -> impl Strategy<Value = Damage> {
        let at = any::<prop::sample::Index>;
        prop_oneof![
            (at(), 1..=255_u8).prop_map(|(at, bits)| Damage::Flip(at, bits)),
            (at(), 0..10_u8).prop_map(|(at, digit)| Damage::Digit(at, digit)),
            (at(), 1..40_u8).prop_map(|(at, length)| Damage::Delete(at, length)),
            (at(), any::<u8>()).prop_map(|(at, byte)| Damage::Insert(at, byte)),
            at().prop_map(Damage::Cut),
        ]
    }

    fn harm(bytes: &mut Vec<u8>, damage: &Damage) {
        if bytes.is_empty() {
            return;
        }
        match damage {
            Damage::Flip(at, bits) => {
                let at = at.index(bytes.len());
                bytes[at] ^= bits;
            }
            Damage::Digit(at, digit) => {
                // Changes a number, so that the text stays JSON more often.
                let start = at.index(bytes.len());
                if let Some(found) = bytes[start..].iter().position(u8::is_ascii_digit) {
                    bytes[start + found] = b'0' + digit;
                }
            }
            Damage::Delete(at, length) => {
                let at = at.index(bytes.len());
                let end = bytes.len().min(at + usize::from(*length));
                bytes.drain(at..end);
            }
            Damage::Insert(at, byte) => {
                let at = at.index(bytes.len());
                bytes.insert(at, *byte);
            }
            Damage::Cut(at) => bytes.truncate(at.index(bytes.len())),
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn damaged_bytes_never_damage_the_data(
            kind in 0..6_usize,
            damages in prop::collection::vec(damage(), 1..6),
        ) {
            let connection = shop();
            let next = [newcomer, edit_sale, pay, count_stock, delete_sale][kind.min(4)]();
            let mut bytes = set_of(&[next.bytes()]);
            for damage in &damages {
                harm(&mut bytes, damage);
            }
            let before = business(&connection);

            match receive(&connection, &bytes) {
                // Any other error means a body passed the checks and then broke the replay. A shortage
                // does until it is a conflict (T045).
                Err(error) => {
                    prop_assert!(
                        matches!(
                            error.code,
                            ErrorCode::SetMalformed
                                | ErrorCode::SetTooLarge
                                | ErrorCode::DatasetMismatch
                                | ErrorCode::InsufficientStock
                        ),
                        "{error:?}"
                    );
                    prop_assert_eq!(business(&connection), before);
                }
                Ok(_) => {
                    let applied = business(&connection);
                    let negative: i64 = connection
                        .query_row(
                            "SELECT COUNT(*) FROM ProductBatch WHERE quantity < 0",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    prop_assert_eq!(negative, 0);
                    rebuild_all(&connection).unwrap();
                    prop_assert_eq!(business(&connection), applied);
                }
            }
        }
    }
}

/// Spec 012 T002: version 1 is frozen. `fixtures/changes-v1.jsonl` is a change set written once by the
/// code from before spec 012, with every version 1 operation and resolutions made by admins (research
/// R1). `fixtures/changes-v1-result.txt` is what it replayed to then.
///
/// **Never regenerate or edit either file.** A failure here means version 1 bytes or results changed.
mod frozen {
    use std::collections::{BTreeMap, BTreeSet};

    use inventory_management::sync::format::{body_value, stored_bytes, Change, Operation};
    use inventory_management::sync::replay::rebuild_all;
    use rusqlite::types::Value;
    use rusqlite::Connection;
    use sha2::{Digest, Sha256};

    use super::common::sync::{lines_of, Replica};

    const FIXTURE: &[u8] = include_bytes!("fixtures/changes-v1.jsonl");
    const RESULT: &str = include_str!("fixtures/changes-v1-result.txt");
    const FIXTURE_SHA256: &str = "ff5bf531d6d4316d3f69885f10e737ee115d787330cf9cf7f565071a8f6844be";

    /// What the log decides, with the columns of the version 1 schema. They are listed one by one, so a
    /// later column does not change the comparison. `device` is read as the device's ID.
    const COMPARED: [(&str, &str); 21] = [
        ("User", "id,firstname,lastname,username,password,role,createdAt,updatedAt"),
        ("Inventory", "id,name,createdAt,updatedAt,currency"),
        ("Customer", "id,firstname,lastname,phone,address,inventoryId,createdAt,updatedAt"),
        ("Provider", "id,name,phone,address,inventoryId,createdAt,updatedAt"),
        ("Product", "id,name,description,unitPrice,inventoryId,createdAt,updatedAt,isExpirable"),
        ("ProductBatch", "id,productId,productionDate,expirationDate,quantity,createdAt"),
        (
            "Purchase",
            "id,userId,providerId,inventoryId,paidAmount,date,payDueDate,createdAt,updatedAt,discount",
        ),
        // Line ids of sales and purchases differ between databases.
        ("PurchaseItem", "purchaseId,productId,batchId,quantity,unitPrice"),
        (
            "Sale",
            "id,userId,customerId,inventoryId,paidAmount,date,payDueDate,discount,createdAt,updatedAt",
        ),
        ("SaleItem", "saleId,productId,batchId,quantity,unitPrice"),
        (
            "StockMovement",
            "id,batchId,change,type,createdAt,userId,userName,note,saleId,purchaseId,reference,beforeUpgrade",
        ),
        ("Payment", "id,saleId,purchaseId,amountCents,kind,createdAt,userId,userName"),
        ("BatchBaseline", "batchId,quantity"),
        ("PaidRemainder", "recordId,amount"),
        ("AppliedAmount", "recordId,applied,held"),
        ("FieldHead", "recordId,field,device,seq"),
        ("Conflict", "id,type,scopeId,field,state,units"),
        ("ConflictPart", "conflictId,device,seq,role,recordType,recordId"),
        ("SignInBlock", "userId,reason"),
        ("Change", "device,seq,clockMs,counter,formatVersion,userId,userName,status"),
        ("ChangeTouch", "recordType,recordId,device,seq,role"),
    ];

    /// One sorted line per row of each compared table.
    fn replayed(connection: &Connection) -> String {
        let devices: BTreeMap<i64, String> = connection
            .prepare("SELECT localId, deviceId FROM Device")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut text = String::new();
        for (table, columns) in COMPARED {
            let names: Vec<&str> = columns.split(',').collect();
            let quoted: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
            let mut statement = connection
                .prepare(&format!("SELECT {} FROM \"{table}\"", quoted.join(", ")))
                .unwrap();
            let mut rows = statement.query([]).unwrap();
            let mut found = Vec::new();
            while let Some(row) = rows.next().unwrap() {
                let values: Vec<String> = names
                    .iter()
                    .enumerate()
                    .map(|(index, name)| {
                        let value: Value = row.get(index).unwrap();
                        match (*name, value) {
                            ("device", Value::Integer(local)) => devices[&local].clone(),
                            (_, value) => format!("{value:?}"),
                        }
                    })
                    .collect();
                found.push(format!("{table} {}", values.join(" | ")));
            }
            found.sort();
            for line in found {
                text.push_str(&line);
                text.push('\n');
            }
        }
        text
    }

    /// Every change line of the fixture.
    fn lines() -> Vec<Vec<u8>> {
        lines_of(FIXTURE)
    }

    #[test]
    fn the_fixture_is_the_one_written_by_version_1() {
        let hash: String = Sha256::digest(FIXTURE)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hash, FIXTURE_SHA256);
    }

    #[test]
    fn every_version_1_operation_is_written_byte_for_byte_as_before() {
        let mut outside = BTreeSet::new();
        let mut inside = BTreeSet::new();
        let name = |operation: &Operation| {
            serde_json::to_value(operation).unwrap()["op"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        for line in lines() {
            let change = Change::parse(&line).unwrap();
            assert_eq!(change.envelope.v, 1);
            let operations = change.operations().unwrap();
            for operation in &operations {
                outside.insert(name(operation));
                if let Operation::Resolve(resolve) = operation {
                    if resolve.ops.is_empty() {
                        inside.insert("none".to_owned());
                    }
                    inside.extend(resolve.ops.iter().map(name));
                }
            }
            let mut envelope = change.envelope.clone();
            envelope.body = body_value(operations).unwrap();
            let written = Change::from_envelope(envelope).unwrap();
            assert_eq!(
                String::from_utf8_lossy(written.bytes()),
                String::from_utf8_lossy(&line)
            );
        }
        let names = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect();
        let every: BTreeSet<String> = names(&[
            "baseline", "create", "delete", "items", "movement", "payment", "resolve", "set",
        ]);
        assert_eq!(outside, every);
        let resolved: BTreeSet<String> =
            names(&["delete", "items", "movement", "none", "payment", "set"]);
        assert_eq!(inside, resolved);
    }

    #[test]
    fn a_version_1_log_replays_to_the_same_result_as_before() {
        let replica = Replica::new_install();
        let report = replica.receive(FIXTURE);
        assert_eq!(
            (
                report.applied,
                report.rejected,
                report.waiting,
                report.needs_update,
                report.not_stored
            ),
            (lines().len(), 0, 0, 0, 0)
        );
        assert_eq!(
            replica.lines(),
            lines(),
            "the log is passed on byte for byte"
        );
        let stored: Vec<u8> = replica
            .query_row(
                "SELECT payload FROM \"Change\" ORDER BY clockMs, counter LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(lines().contains(&stored_bytes(&stored).unwrap().to_vec()));
        assert_eq!(replayed(&replica), RESULT);
        rebuild_all(&replica).unwrap();
        assert_eq!(replayed(&replica), RESULT);
    }
}
