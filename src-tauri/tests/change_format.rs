//! Spec 011 T007 and T008: the version 1 change format (contracts/change-format.md, research R2 and R3).
//! Envelope and operations round-trip, numbers keep their exact value, unknown envelope fields survive
//! with the original bytes, and an unknown field inside a version 1 body is refused by the operations.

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
