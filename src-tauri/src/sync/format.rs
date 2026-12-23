//! The version 1 change format (spec 011, contracts/change-format.md): the envelope, the operations of
//! the body, and the payload bytes that are stored and passed on unchanged.
//!
//! This module only parses and writes; the checks of the contract are in [`crate::sync::validate`]. The
//! body stays raw JSON in the envelope, so a change from a newer body version
//! still parses and can be stored (`needs_update`). The body structs refuse unknown fields, so a version 1
//! body with an unknown field fails in [`Envelope::operations`]; the envelope keeps its unknown fields.
//!
//! `Change.payload` holds these bytes compressed (zlib deflate, spec 011 T090). That is storage only:
//! exchanged bytes and every size limit of the contract are of the uncompressed bytes. Stored payloads
//! are read with [`Change::from_stored`] or [`stored_bytes`], never with [`Change::parse`].

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::sync::clock::Clock;

/// Why a change could not be read.
#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("the change is not valid JSON in the version 1 format: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the stored payload is damaged or too large")]
    Stored,
}

/// The most bytes a stored payload may inflate to, so damaged or hostile data cannot fill the memory. It is
/// far above the 4 MiB limit of one change, because a starting change of old data is not checked against
/// that limit and must stay readable.
pub const MAX_STORED_BYTES: usize = 64 * 1024 * 1024;

/// The stored form of payload bytes. Refuses what [`stored_bytes`] could not read back.
pub fn compress(bytes: &[u8]) -> Result<Vec<u8>, FormatError> {
    if bytes.len() > MAX_STORED_BYTES {
        return Err(FormatError::Stored);
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(bytes)
        .and_then(|()| encoder.finish())
        .map_err(|_| FormatError::Stored)
}

/// The payload bytes of a stored payload, exactly as they were compressed.
pub fn stored_bytes(stored: &[u8]) -> Result<Vec<u8>, FormatError> {
    let mut decoder = ZlibDecoder::new(stored);
    let mut bytes = Vec::new();
    (&mut decoder)
        .take(MAX_STORED_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FormatError::Stored)?;
    // All of the stored payload is one stream, with nothing after it.
    if bytes.len() > MAX_STORED_BYTES || decoder.total_in() != stored.len() as u64 {
        return Err(FormatError::Stored);
    }
    Ok(bytes)
}

/// The user who made a change (`user` of the envelope).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub name: String,
}

/// A write named by its change: `[device, seq]`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WriteRef(pub String, pub u64);

/// A record a change writes to, adds to or refers to: `["Sale", "<id>", "write"]`. The role is kept as text.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Touch(pub String, pub String, pub String);

/// What a field write replaces (contracts/change-format.md): `"builtin"` for the built-in inventory, one
/// write `[device, seq]`, or a list of writes in a resolution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Replaces {
    Builtin,
    Write(WriteRef),
    Writes(Vec<WriteRef>),
}

impl Serialize for Replaces {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Builtin => serializer.serialize_str("builtin"),
            Self::Write(write) => write.serialize(serializer),
            Self::Writes(writes) => writes.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Replaces {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value == Value::String("builtin".to_owned()) {
            return Ok(Self::Builtin);
        }
        let Value::Array(items) = &value else {
            return Err(D::Error::custom(
                "replaces must be \"builtin\", a [device, seq] pair or a list of pairs",
            ));
        };
        let is_one_write = items.first().is_some_and(Value::is_string);
        if is_one_write {
            serde_json::from_value(value)
                .map(Self::Write)
                .map_err(D::Error::custom)
        } else {
            serde_json::from_value(value)
                .map(Self::Writes)
                .map_err(D::Error::custom)
        }
    }
}

/// The new value of one field, and the write it replaces (`set` fields).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldChange {
    pub value: Value,
    pub replaces: Replaces,
}

/// A stock movement with every column of its `StockMovement` row. `kind` is the row's `type`. Inside
/// `items`, `delete` and `baseline` a movement has no `replaces`; the `movement` operation has one
/// ([`MovementOp`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Movement {
    pub id: String,
    pub batch_id: String,
    pub change: i64,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sale_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purchase_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    pub before_upgrade: bool,
}

/// The `movement` operation: a [`Movement`] outside `items`, with `replaces` for a correction. Its fields
/// are flat, so the `op` tag and `replaces` sit beside the columns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MovementOp {
    pub id: String,
    pub batch_id: String,
    pub change: i64,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sale_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purchase_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    pub before_upgrade: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Replaces>,
}

/// A payment with every column of its `Payment` row (`cents` is the row's `amountCents`), as the `payment`
/// operation and as `items.payment`. A payment belongs to a sale or a purchase, so exactly one of `saleId`
/// and `purchaseId` is set (checked later). `replaces` is for a correction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaymentOp {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sale_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purchase_id: Option<String>,
    pub cents: i64,
    pub kind: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Replaces>,
}

/// A line of `items`, with the columns of its `SaleItem` or `PurchaseItem` row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Line {
    pub id: String,
    pub product_id: String,
    pub batch_id: String,
    pub quantity: i64,
    pub unit_price: f64,
}

/// The unit of FR-022: a sale or purchase with its lines, movements and an optional correction payment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Items {
    #[serde(rename = "type")]
    pub record_type: String,
    pub id: String,
    pub lines: Vec<Line>,
    pub movements: Vec<Movement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payment: Option<PaymentOp>,
    pub replaces: Replaces,
}

/// Removes a record and what it contains.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    #[serde(rename = "type")]
    pub record_type: String,
    pub id: String,
    pub movements: Vec<Movement>,
}

/// The starting stock of a batch (only when `start` is true).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Baseline {
    pub batch_id: String,
    pub quantity: i64,
    pub movements: Vec<Movement>,
}

/// A resolution of a conflict: the branch heads it settles and the operations it makes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Resolve {
    pub conflict_id: String,
    pub settles: Vec<WriteRef>,
    pub ops: Vec<Operation>,
}

/// One operation of a change body, tagged by `op`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Operation {
    /// A new record with its field values.
    Create {
        #[serde(rename = "type")]
        record_type: String,
        id: String,
        fields: BTreeMap<String, Value>,
    },
    /// Changed fields only, each with the write it replaces.
    Set {
        #[serde(rename = "type")]
        record_type: String,
        id: String,
        fields: BTreeMap<String, FieldChange>,
    },
    Items(Items),
    Movement(MovementOp),
    Payment(PaymentOp),
    Delete(Delete),
    Baseline(Baseline),
    Resolve(Resolve),
}

/// The body of a change: its operations. Only the envelope keeps the raw body (see the module docs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Body {
    pub ops: Vec<Operation>,
}

/// The JSON value of a body holding `ops`, ready for an envelope.
pub fn body_value(ops: Vec<Operation>) -> Result<Value, FormatError> {
    Ok(serde_json::to_value(Body { ops })?)
}

/// The envelope of a change (contracts/change-format.md). `extra` keeps every field this version does not
/// name, so a later version's fields are passed on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u32,
    pub app: String,
    pub device: String,
    pub seq: u64,
    pub clock: Clock,
    pub at: String,
    #[serde(deserialize_with = "required_nullable")]
    pub user: Option<User>,
    pub seen: BTreeMap<String, u64>,
    pub unapplied: Vec<WriteRef>,
    pub touches: Vec<Touch>,
    pub start: bool,
    #[serde(deserialize_with = "required_nullable")]
    pub proof: Option<Value>,
    /// The raw body. Parse it with [`Envelope::operations`] when its version is known.
    pub body: Value,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Reads a field that must be present in the envelope, though its value may be `null`. Serde alone would
/// read a missing `Option` as `null`.
fn required_nullable<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer)
}

impl Envelope {
    /// The operations of the body. Fails when the body does not parse as this version's operations,
    /// including when it has an unknown field.
    pub fn operations(&self) -> Result<Vec<Operation>, FormatError> {
        let body: Body = serde_json::from_value(self.body.clone())?;
        Ok(body.ops)
    }
}

/// A change as stored (compressed) and passed on: its envelope, and the exact bytes it was read from or written as.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub envelope: Envelope,
    bytes: Vec<u8>,
}

impl Change {
    /// Reads a change from its payload bytes, keeping the bytes unchanged.
    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        let envelope = serde_json::from_slice(bytes)?;
        Ok(Self {
            envelope,
            bytes: bytes.to_vec(),
        })
    }

    /// Reads a change from its stored (compressed) payload.
    pub fn from_stored(stored: &[u8]) -> Result<Self, FormatError> {
        let bytes = stored_bytes(stored)?;
        let envelope = serde_json::from_slice(&bytes)?;
        Ok(Self { envelope, bytes })
    }

    /// The `payload` column of this change.
    pub fn to_stored(&self) -> Result<Vec<u8>, FormatError> {
        compress(&self.bytes)
    }

    /// The `resolves` column: whether the change holds a resolution. It comes from the parsed
    /// operations, since JSON may spell any text with escapes. A body that cannot be read here counts as
    /// one that does: the column is never updated, a later app may read the body, and the only cost
    /// is a full replay. A resolution is never inside another operation that passes the checks.
    pub fn may_resolve(&self) -> bool {
        match self.operations() {
            Ok(operations) => operations
                .iter()
                .any(|operation| matches!(operation, Operation::Resolve(_))),
            Err(_) => true,
        }
    }

    /// Writes a change from its envelope; the payload bytes are the written JSON.
    pub fn from_envelope(envelope: Envelope) -> Result<Self, FormatError> {
        let bytes = serde_json::to_vec(&envelope)?;
        Ok(Self { envelope, bytes })
    }

    /// The payload bytes, envelope and body, exactly as made or received.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The operations of the body (see [`Envelope::operations`]).
    pub fn operations(&self) -> Result<Vec<Operation>, FormatError> {
        self.envelope.operations()
    }
}
