//! The change format (spec 011, contracts/change-format.md): the envelope, the operations of the
//! version 1 body, and the payload bytes that are stored and passed on unchanged. The version 2 body, of
//! resolutions only, is in [`v2`].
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

/// What only a resolution writes beside a movement or payment row (spec 012 data-model.md). Empty for
/// all other work.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Mark {
    pub conflict_id: Option<String>,
    pub purpose: Option<String>,
    /// The payment that a `removed` entry cancels.
    pub removes: Option<String>,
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
    /// The version 1 operations of the body. Fails when the body does not parse as this version's
    /// operations, including when it has an unknown field.
    ///
    /// A version 2 body that can be read holds none of them: read it with [`Envelope::resolution`], or
    /// with [`Envelope::effects`] for what it writes.
    pub fn operations(&self) -> Result<Vec<Operation>, FormatError> {
        if self.v == v2::VERSION {
            return self.resolution().map(|_| Vec::new());
        }
        let body: Body = serde_json::from_value(self.body.clone())?;
        Ok(body.ops)
    }

    /// What the change writes, of either version. The operations of a version 2 resolution are given
    /// as the version 1 ones they are like, without their marks; `pick`, `restore` and `adopt` write
    /// no values of their own.
    pub(crate) fn effects(&self) -> Result<Vec<Operation>, FormatError> {
        if self.v != v2::VERSION {
            return self.operations();
        }
        Ok(self
            .resolution()?
            .ops
            .iter()
            .filter_map(v2::Op::operation)
            .collect())
    }

    /// The one operation of a version 2 body. Fails for any other body.
    pub fn resolution(&self) -> Result<v2::Resolve, FormatError> {
        let mut body: v2::Body = serde_json::from_value(self.body.clone())?;
        match (body.ops.pop(), body.ops.is_empty()) {
            (Some(v2::Top::Resolve(resolve)), true) => Ok(*resolve),
            _ => Err(FormatError::Json(serde_json::Error::custom(
                "a version 2 body holds one resolution",
            ))),
        }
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
        if self.envelope.v == v2::VERSION {
            return true;
        }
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

    /// What the change writes (see [`Envelope::effects`]).
    pub(crate) fn effects(&self) -> Result<Vec<Operation>, FormatError> {
        self.envelope.effects()
    }

    /// The operations of the body (see [`Envelope::operations`]).
    pub fn operations(&self) -> Result<Vec<Operation>, FormatError> {
        self.envelope.operations()
    }
}

/// The version 2 body (spec 012, contracts/resolution-format.md): one resolution. Every other change
/// keeps version 1. These types are separate from the version 1 ones, which are frozen.
pub mod v2 {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize};
    use serde_json::{json, Value};

    use super::{
        required_nullable, Delete, FieldChange, FormatError, Items, Line, Movement, MovementOp,
        Operation, PaymentOp, Replaces, WriteRef,
    };
    use crate::sync::conflicts::{conflict_id, hash, ConflictType};

    /// The body version of a resolution.
    pub const VERSION: u32 = 2;

    /// What a resolution is about: the parts of the conflict ID and the type of its record.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct About {
        #[serde(rename = "type")]
        pub conflict_type: String,
        pub record_type: String,
        pub id: String,
        #[serde(deserialize_with = "required_nullable")]
        pub field: Option<String>,
        pub fork: String,
        /// Only for type `resolution`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub original: Option<Box<About>>,
    }

    impl About {
        /// The conflict ID, as `sync::conflicts::conflict_id` computes it. `None` for an unknown type.
        pub fn conflict_id(&self) -> Option<String> {
            let conflict_type = [
                ConflictType::Field,
                ConflictType::EditDelete,
                ConflictType::Items,
                ConflictType::CountCorrection,
                ConflictType::PaidCorrection,
                ConflictType::DuplicateUsername,
                ConflictType::DuplicatePhone,
                ConflictType::LastAdmin,
                ConflictType::LastInventory,
                ConflictType::PaymentRange,
                ConflictType::AddDelete,
                ConflictType::CombinedRule,
                ConflictType::Shortage,
                ConflictType::Resolution,
            ]
            .into_iter()
            .find(|known| known.as_str() == self.conflict_type)?;
            Some(conflict_id(
                conflict_type,
                &self.id,
                self.field.as_deref(),
                &self.fork,
            ))
        }
    }

    /// A side as the deciding device saw it: `[device, seq, role, recordType, recordId]`.
    #[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
    pub struct SidePart(pub String, pub u64, pub String, pub String, pub String);

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Sides {
        pub parts: Vec<SidePart>,
        #[serde(deserialize_with = "required_nullable")]
        pub units: Option<i64>,
    }

    /// A line a user chose: a line without its ID.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct ChoiceLine {
        pub product_id: String,
        pub batch_id: String,
        pub quantity: i64,
        pub unit_price: f64,
    }

    /// One way of covering missing units.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(
        tag = "how",
        rename_all = "snake_case",
        rename_all_fields = "camelCase",
        deny_unknown_fields
    )]
    pub enum Cover {
        HandedOver {
            batch_id: String,
            units: i64,
        },
        OtherBatch {
            batch_id: String,
            other_batch_id: String,
            units: i64,
        },
        Reduce {
            sale_id: String,
            batch_id: String,
            units: i64,
        },
        Cancel {
            sale_id: String,
        },
    }

    /// What happens to the extra money of a sale or purchase.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub enum Money {
        /// `"returned"`.
        Returned(Returned),
        /// The payments to remove.
        Removed(Vec<String>),
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum Returned {
        Returned,
    }

    /// Answers to the problems a choice causes (FR-026).
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Also {
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        pub money: BTreeMap<String, Money>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub cover: Vec<Cover>,
    }

    /// Reads a value that is present, so that `null` differs from a missing one.
    fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
        Value::deserialize(deserializer).map(Some)
    }

    /// The decision, with every value the user entered. The variants without values are written with
    /// braces, so that an unknown field is refused.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(
        tag = "kind",
        rename_all = "snake_case",
        rename_all_fields = "camelCase",
        deny_unknown_fields
    )]
    pub enum Choice {
        /// A field: the value, or for a password the change that set it.
        Value {
            #[serde(
                default,
                deserialize_with = "present",
                skip_serializing_if = "Option::is_none"
            )]
            value: Option<Value>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            write: Option<WriteRef>,
        },
        Keep {},
        Delete {},
        KeepSide {
            write: WriteRef,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            also: Option<Also>,
        },
        Edit {
            lines: Vec<ChoiceLine>,
            discount: f64,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            also: Option<Also>,
        },
        Count {
            count: i64,
        },
        Amount {
            cents: i64,
        },
        /// Duplicates: who keeps the value, and another one (or none) for each other record.
        Assign {
            keeper: String,
            others: BTreeMap<String, Option<String>>,
        },
        /// The last admin: the new admin, and the user whose held change applies.
        Promote {
            admin: String,
            user: String,
        },
        /// The last inventory: the inventory that comes back.
        Swap {
            inventory: String,
        },
        Move {
            to: String,
        },
        Remove {
            payments: Vec<String>,
        },
        Returned {},
        Cover {
            parts: Vec<Cover>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            also: Option<Also>,
        },
        Adopt {
            write: WriteRef,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            also: Option<Also>,
        },
        /// Checked again. `counts` holds the real count of each batch of a shortage.
        Confirm {
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            counts: BTreeMap<String, i64>,
        },
    }

    impl Choice {
        /// The canonical JSON: keys sorted, no spaces, and lists whose order says nothing sorted.
        pub fn canonical(&self) -> Result<String, FormatError> {
            let mut value = serde_json::to_value(self)?;
            // Only these lists are in no order: what they hold says everything.
            for pointer in ["/lines", "/parts", "/also/cover", "/payments"] {
                if let Some(Value::Array(all)) = value.pointer_mut(pointer) {
                    all.sort_by_cached_key(canonical_json);
                }
            }
            if let Some(Value::Object(money)) = value.pointer_mut("/also/money") {
                for removed in money.values_mut() {
                    if let Value::Array(all) = removed {
                        all.sort_by_cached_key(canonical_json);
                    }
                }
            }
            Ok(canonical_json(&value))
        }
    }

    /// A stock movement: [`Movement`] with `purpose` and `replaces`.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct MovementEntry {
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
        pub purpose: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub replaces: Option<Vec<WriteRef>>,
    }

    impl MovementEntry {
        /// The columns that version 1 also has.
        pub fn columns(&self) -> Movement {
            Movement {
                id: self.id.clone(),
                batch_id: self.batch_id.clone(),
                change: self.change,
                kind: self.kind.clone(),
                sale_id: self.sale_id.clone(),
                purchase_id: self.purchase_id.clone(),
                note: self.note.clone(),
                reference: self.reference.clone(),
                created_at: self.created_at.clone(),
                user_id: self.user_id.clone(),
                user_name: self.user_name.clone(),
                before_upgrade: self.before_upgrade,
            }
        }
    }

    /// A payment with `purpose`, `removes` and `replaces`.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct PaymentEntry {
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
        pub purpose: Option<String>,
        /// The payment that a `removed` entry cancels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub removes: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub replaces: Option<Vec<WriteRef>>,
    }

    /// The new value of one field, and every write it replaces.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SetField {
        pub value: Value,
        pub replaces: Vec<WriteRef>,
    }

    /// One operation inside a resolution. `baseline` and `resolve` are not among them.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
    pub enum Op {
        /// A product or batch that a line of an edited purchase adds.
        Create {
            #[serde(rename = "type")]
            record_type: String,
            id: String,
            fields: BTreeMap<String, Value>,
        },
        Set {
            #[serde(rename = "type")]
            record_type: String,
            id: String,
            fields: BTreeMap<String, SetField>,
        },
        Items {
            #[serde(rename = "type")]
            record_type: String,
            id: String,
            lines: Vec<Line>,
            movements: Vec<MovementEntry>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            payment: Option<PaymentEntry>,
            replaces: Vec<WriteRef>,
        },
        Movement(MovementEntry),
        Payment(PaymentEntry),
        Delete {
            #[serde(rename = "type")]
            record_type: String,
            id: String,
            movements: Vec<MovementEntry>,
        },
        /// The side whose latest write is `write` applies.
        Pick {
            #[serde(rename = "type")]
            record_type: String,
            id: String,
            field: String,
            write: WriteRef,
        },
        /// The named deletes never applied.
        Restore {
            #[serde(rename = "type")]
            record_type: String,
            id: String,
            deletes: Vec<WriteRef>,
        },
        /// This earlier resolution counts.
        Adopt {
            write: WriteRef,
        },
    }

    impl PaymentEntry {
        /// The columns that version 1 also has, with the writes it replaces.
        fn columns(&self) -> PaymentOp {
            PaymentOp {
                id: self.id.clone(),
                sale_id: self.sale_id.clone(),
                purchase_id: self.purchase_id.clone(),
                cents: self.cents,
                kind: self.kind.clone(),
                created_at: self.created_at.clone(),
                user_id: self.user_id.clone(),
                user_name: self.user_name.clone(),
                replaces: self.replaces.clone().map(Replaces::Writes),
            }
        }
    }

    impl Op {
        /// The version 1 operation that writes the same, or `None` for `pick`, `restore` and `adopt`.
        pub(crate) fn operation(&self) -> Option<Operation> {
            let columns = |all: &[MovementEntry]| all.iter().map(MovementEntry::columns).collect();
            Some(match self {
                Self::Create {
                    record_type,
                    id,
                    fields,
                } => Operation::Create {
                    record_type: record_type.clone(),
                    id: id.clone(),
                    fields: fields.clone(),
                },
                Self::Set {
                    record_type,
                    id,
                    fields,
                } => Operation::Set {
                    record_type: record_type.clone(),
                    id: id.clone(),
                    fields: fields
                        .iter()
                        .map(|(column, field)| {
                            let change = FieldChange {
                                value: field.value.clone(),
                                replaces: Replaces::Writes(field.replaces.clone()),
                            };
                            (column.clone(), change)
                        })
                        .collect(),
                },
                Self::Items {
                    record_type,
                    id,
                    lines,
                    movements,
                    payment,
                    replaces,
                } => Operation::Items(Items {
                    record_type: record_type.clone(),
                    id: id.clone(),
                    lines: lines.clone(),
                    movements: columns(movements),
                    payment: payment.as_ref().map(PaymentEntry::columns),
                    replaces: Replaces::Writes(replaces.clone()),
                }),
                Self::Movement(entry) => {
                    let movement = entry.columns();
                    Operation::Movement(MovementOp {
                        id: movement.id,
                        batch_id: movement.batch_id,
                        change: movement.change,
                        kind: movement.kind,
                        sale_id: movement.sale_id,
                        purchase_id: movement.purchase_id,
                        note: movement.note,
                        reference: movement.reference,
                        created_at: movement.created_at,
                        user_id: movement.user_id,
                        user_name: movement.user_name,
                        before_upgrade: movement.before_upgrade,
                        replaces: entry.replaces.clone().map(Replaces::Writes),
                    })
                }
                Self::Payment(entry) => Operation::Payment(entry.columns()),
                Self::Delete {
                    record_type,
                    id,
                    movements,
                } => Operation::Delete(Delete {
                    record_type: record_type.clone(),
                    id: id.clone(),
                    movements: columns(movements),
                }),
                Self::Pick { .. } | Self::Restore { .. } | Self::Adopt { .. } => return None,
            })
        }
    }

    /// How many records of one type go with a delete.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct DeleteCount {
        pub record_type: String,
        pub count: u64,
    }

    /// What the preview showed, for the history only. Never checked against data.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Shown {
        pub names: BTreeMap<String, Value>,
        pub changes: Vec<Value>,
        pub deletes: Vec<DeleteCount>,
        pub cut: u64,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Resolve {
        pub about: About,
        pub sides: Sides,
        pub round: u64,
        pub choice: Choice,
        pub covers: BTreeMap<String, i64>,
        pub ops: Vec<Op>,
        pub shown: Shown,
    }

    /// The one operation of a version 2 body.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "op", rename_all = "lowercase")]
    pub enum Top {
        Resolve(Box<Resolve>),
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct Body {
        pub ops: Vec<Top>,
    }

    /// The decision key (research R3): the same for two devices that make the same choice in the same
    /// round and write the same values.
    pub fn decision_key(
        conflict_id: &str,
        round: u64,
        choice: &Choice,
        ops: &[Op],
    ) -> Result<String, FormatError> {
        // The IDs of what `create` makes follow from the key, so it holds their places instead. In
        // place before anything is sorted by content.
        let made: BTreeMap<String, String> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Create { id, .. } => Some(id),
                _ => None,
            })
            .enumerate()
            .map(|(at, id)| (id.clone(), format!("new:{at}")))
            .collect();
        let choice = renamed(choice, &made)?;
        let ops = renamed(&ops.to_vec(), &made)?;
        let mut written = Vec::new();
        for op in &ops {
            written.extend(values_of(op)?);
        }
        written.sort();
        Ok(hash(&[
            conflict_id,
            &round.to_string(),
            &choice.canonical()?,
            &canonical_json(&Value::from(written)),
        ]))
    }

    /// `value` with every text that is a key of `ids` replaced by what it maps to.
    pub(crate) fn renamed<T: Serialize + serde::de::DeserializeOwned>(
        value: &T,
        ids: &BTreeMap<String, String>,
    ) -> Result<T, FormatError> {
        fn rename(value: &mut Value, ids: &BTreeMap<String, String>) {
            match value {
                Value::String(text) => {
                    if let Some(new) = ids.get(text) {
                        text.clone_from(new);
                    }
                }
                Value::Array(values) => values.iter_mut().for_each(|value| rename(value, ids)),
                Value::Object(entries) => {
                    entries.values_mut().for_each(|value| rename(value, ids));
                }
                _ => {}
            }
        }
        let mut written = serde_json::to_value(value)?;
        rename(&mut written, ids);
        Ok(serde_json::from_value(written)?)
    }

    /// The values an operation writes, without times, users, line IDs and stock differences.
    fn values_of(op: &Op) -> Result<Vec<String>, FormatError> {
        let written = |parts: Value| canonical_json(&parts);
        Ok(match op {
            Op::Create {
                record_type,
                id,
                fields,
            } => {
                let mut fields = fields.clone();
                fields.remove("createdAt");
                fields.remove("updatedAt");
                vec![written(json!(["create", record_type, id, fields]))]
            }
            Op::Set {
                record_type,
                id,
                fields,
            } => fields
                .iter()
                .map(|(column, field)| {
                    written(json!(["set", record_type, id, column, field.value]))
                })
                .collect(),
            Op::Items {
                record_type,
                id,
                lines,
                ..
            } => {
                let mut kept = Vec::new();
                for line in lines {
                    kept.push(written(json!([
                        line.product_id,
                        line.batch_id,
                        line.quantity,
                        line.unit_price
                    ])));
                }
                kept.sort();
                vec![written(json!(["items", record_type, id, kept]))]
            }
            Op::Payment(payment) => payment
                .removes
                .iter()
                .map(|removed| written(json!(["removes", removed])))
                .collect(),
            Op::Delete {
                record_type, id, ..
            } => vec![written(json!(["delete", record_type, id]))],
            Op::Pick { write, field, .. } => vec![written(json!(["pick", field, write]))],
            Op::Restore { id, .. } => vec![written(json!(["restore", id]))],
            Op::Adopt { write } => vec![written(json!(["adopt", write]))],
            // A stock difference follows from the figures of the device.
            Op::Movement(_) => Vec::new(),
        })
    }

    /// JSON with the keys of every object sorted and no spaces. A whole number is written without a
    /// fraction, so that 13 and 13.0 are one value; other numbers are as in version 1.
    pub fn canonical_json(value: &Value) -> String {
        match value {
            Value::Object(map) => {
                let sorted: BTreeMap<&String, &Value> = map.iter().collect();
                let entries: Vec<String> = sorted
                    .into_iter()
                    .map(|(key, value)| {
                        format!("{}:{}", Value::from(key.as_str()), canonical_json(value))
                    })
                    .collect();
                format!("{{{}}}", entries.join(","))
            }
            Value::Array(all) => {
                let entries: Vec<String> = all.iter().map(canonical_json).collect();
                format!("[{}]", entries.join(","))
            }
            Value::Number(number) => match number.as_f64() {
                // Exact up to 2^53; `as` can't lose anything there.
                Some(float)
                    if number.is_f64()
                        && float.fract() == 0.0
                        && float.abs() <= 9_007_199_254_740_992.0 =>
                {
                    (float as i64).to_string()
                }
                _ => number.to_string(),
            },
            other => other.to_string(),
        }
    }

    /// The ID of the new movement, payment or line (`kind`) number `index` of the operation at `op`.
    pub fn derived_id(key: &str, op: usize, kind: &str, index: usize) -> String {
        let digest = hash(&["id", key, &op.to_string(), kind, &index.to_string()]);
        let mut bytes = [0_u8; 16];
        for (byte, pair) in bytes.iter_mut().zip(digest.as_bytes().chunks(2)) {
            // The digest is lowercase hex.
            *byte = pair.iter().fold(0, |sum, &digit| {
                sum * 16
                    + match digit {
                        b'0'..=b'9' => digit - b'0',
                        _ => digit.saturating_sub(b'a') + 10,
                    }
            });
        }
        uuid::Builder::from_custom_bytes(bytes)
            .into_uuid()
            .to_string()
    }
}
