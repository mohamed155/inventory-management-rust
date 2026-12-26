//! The checks of a version 1 change (spec 011, contracts/change-format.md "Checks", research R3): the
//! envelope checks, the ready check and the body checks, with the `touches` computed from the body.
//!
//! Each result depends only on the change and on the changes it had seen, never on the business tables
//! or this device's clock, so every device decides the same (FR-051). The field lists, enum values and
//! limits are written out here, not read from the tables, which a later migration changes.
//!
//! [`check_local`] asks the same of a change this device is about to save (research R1).
//!
//! A version 2 body holds a resolution and nothing else; its checks are in `validate_v2.rs` (spec 012).
//!
//! **Change format version 1 is frozen.** Stored and exchanged payloads are kept byte for byte, and every
//! device must reach the same result from them. Never edit what version 1 accepts: a new or changed
//! check, operation or field needs a new body version `v`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::error::{AppError, ErrorCode};
use crate::sync::clock::Clock;
use crate::sync::compose::{BUILTIN_INVENTORY, COUNT_CORRECTION, ITEMS, PAID_CORRECTION};
use crate::sync::format::{
    v2, Change, Envelope, FieldChange, Items, Line, Movement, MovementOp, Operation, PaymentOp,
    Replaces, Resolve, Touch, WriteRef,
};
use crate::sync::start::PAID_REMAINDER;
use crate::time;

#[path = "validate_v2.rs"]
mod validate_v2;

/// The largest change, envelope and body (research R13).
const MAX_CHANGE_BYTES: usize = 4 * 1024 * 1024;

/// The newest body version this app can read.
const KNOWN_BODY_VERSION: u32 = v2::VERSION;

/// The longest id of a record from before the upgrade, in bytes.
const MAX_ID_BYTES: usize = 200;

/// The largest amount a payment holds, `2^53` cents, as `ledger::payments::to_cents` allows.
const MAX_CENTS: i64 = 9_007_199_254_740_992;

const MOVEMENT_KINDS: [&str; 9] = [
    "starting_quantity",
    "purchase_received",
    "purchase_edited",
    "purchase_deleted",
    "sale",
    "sale_edited",
    "sale_deleted",
    "stock_correction",
    "opening_balance",
];
const PAYMENT_KINDS: [&str; 3] = ["payment", "correction", "before_upgrade"];
const ROLES: [&str; 2] = ["admin", "assistant"];
const CURRENCIES: [&str; 6] = ["EGP", "USD", "EUR", "SAR", "AED", "GBP"];

/// What a field holds.
#[derive(Clone, Copy)]
enum Kind {
    Text,
    Date,
    Real,
    /// 0 or 1.
    Flag,
    Role,
    Currency,
    /// The id of a record of this type.
    Ref(&'static str),
}

/// The name, kind and nullability of one field.
type Field = (&'static str, Kind, bool);

/// The record types of version 1.
const RECORD_TYPES: [&str; 8] = [
    "User",
    "Inventory",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Purchase",
    "Sale",
];

fn schema(record_type: &str) -> Option<&'static [Field]> {
    use Kind::{Currency, Date, Flag, Real, Ref, Role, Text};
    const REQUIRED: bool = false;
    const NULLABLE: bool = true;
    Some(match record_type {
        "User" => &[
            ("firstname", Text, REQUIRED),
            ("lastname", Text, REQUIRED),
            ("username", Text, REQUIRED),
            ("password", Text, REQUIRED),
            ("role", Role, REQUIRED),
            ("createdAt", Date, REQUIRED),
            ("updatedAt", Date, REQUIRED),
        ],
        "Inventory" => &[
            ("name", Text, REQUIRED),
            ("createdAt", Date, REQUIRED),
            ("updatedAt", Date, REQUIRED),
            ("currency", Currency, NULLABLE),
        ],
        "Customer" => &[
            ("firstname", Text, REQUIRED),
            ("lastname", Text, REQUIRED),
            ("phone", Text, NULLABLE),
            ("address", Text, NULLABLE),
            ("inventoryId", Ref("Inventory"), REQUIRED),
            ("createdAt", Date, REQUIRED),
            ("updatedAt", Date, REQUIRED),
        ],
        "Provider" => &[
            ("name", Text, REQUIRED),
            ("phone", Text, NULLABLE),
            ("address", Text, NULLABLE),
            ("inventoryId", Ref("Inventory"), REQUIRED),
            ("createdAt", Date, REQUIRED),
            ("updatedAt", Date, REQUIRED),
        ],
        "Product" => &[
            ("name", Text, REQUIRED),
            ("description", Text, NULLABLE),
            ("unitPrice", Real, REQUIRED),
            ("inventoryId", Ref("Inventory"), REQUIRED),
            ("createdAt", Date, REQUIRED),
            ("updatedAt", Date, REQUIRED),
            ("isExpirable", Flag, REQUIRED),
        ],
        "ProductBatch" => &[
            ("productId", Ref("Product"), REQUIRED),
            ("productionDate", Date, NULLABLE),
            ("expirationDate", Date, NULLABLE),
            ("createdAt", Date, REQUIRED),
        ],
        "Purchase" => &[
            ("userId", Ref("User"), REQUIRED),
            ("providerId", Ref("Provider"), REQUIRED),
            ("inventoryId", Ref("Inventory"), REQUIRED),
            ("date", Date, REQUIRED),
            ("payDueDate", Date, REQUIRED),
            ("createdAt", Date, REQUIRED),
            ("updatedAt", Date, REQUIRED),
            ("discount", Real, REQUIRED),
        ],
        "Sale" => &[
            ("userId", Ref("User"), REQUIRED),
            ("customerId", Ref("Customer"), REQUIRED),
            ("inventoryId", Ref("Inventory"), REQUIRED),
            ("date", Date, REQUIRED),
            ("payDueDate", Date, REQUIRED),
            ("discount", Real, REQUIRED),
            ("createdAt", Date, REQUIRED),
            ("updatedAt", Date, REQUIRED),
        ],
        _ => return None,
    })
}

/// The type of the record that contains a record of this type, and the field that names it.
fn parent_field(record_type: &str) -> Option<(&'static str, &'static str)> {
    match record_type {
        "ProductBatch" => Some(("Product", "productId")),
        "Product" | "Customer" | "Provider" | "Sale" | "Purchase" => {
            Some(("Inventory", "inventoryId"))
        }
        _ => None,
    }
}

fn record_type(name: &str) -> Option<&'static str> {
    RECORD_TYPES.into_iter().find(|known| *known == name)
}

/// The change on one line, or `None` when it fails an envelope check, so it is not stored.
pub(super) fn checked_envelope(line: &[u8]) -> Option<Change> {
    if line.len() > MAX_CHANGE_BYTES {
        return None;
    }
    let change = Change::parse(line).ok()?;
    envelope_is_valid(&change.envelope).then_some(change)
}

fn envelope_is_valid(envelope: &Envelope) -> bool {
    let is_device = |id: &str| is_uuid(id);
    let is_seq = |seq: u64| seq >= 1 && i64::try_from(seq).is_ok();
    envelope.v >= 1
        && is_device(&envelope.device)
        && is_seq(envelope.seq)
        && !envelope.seen.contains_key(&envelope.device)
        && envelope
            .seen
            .iter()
            .all(|(device, &seq)| is_device(device) && i64::try_from(seq).is_ok())
        && envelope.unapplied.iter().all(|WriteRef(device, seq)| {
            is_seq(*seq)
                && if *device == envelope.device {
                    *seq < envelope.seq
                } else {
                    envelope
                        .seen
                        .get(device)
                        .is_some_and(|highest| seq <= highest)
                }
        })
        && envelope
            .touches
            .iter()
            .all(|touch| matches!(touch.2.as_str(), "write" | "child" | "refer"))
        && envelope.clock.in_range()
        && is_date(&envelope.at)
}

/// Whether `id` is a UUID in its lowercase hyphenated form, which every device writes.
fn is_uuid(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

fn is_date(text: &str) -> bool {
    time::parse_db(&SqlValue::Text(text.to_owned())).is_ok()
}

/// The status of a change that no longer waits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Status {
    Ready,
    NeedsUpdate,
    Rejected,
}

impl Status {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NeedsUpdate => "needs_update",
            Self::Rejected => "rejected",
        }
    }
}

/// Why a change did not pass. The reasons are fixed texts, without data from the change.
enum Failure {
    Rejected(&'static str),
    Database(AppError),
}

impl From<AppError> for Failure {
    fn from(error: AppError) -> Self {
        Self::Database(error)
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

type Check<T = ()> = Result<T, Failure>;

fn ensure(valid: bool, reason: &'static str) -> Check {
    if valid {
        Ok(())
    } else {
        Err(Failure::Rejected(reason))
    }
}

/// Checks a change this device is about to save as a receiving device will, against the log it has
/// seen. `CHANGE_TOO_LARGE` when it is over the size limit; any other failure is a bug of this app, and
/// the error names the check that failed.
pub fn check_local(connection: &Connection, change: &Change) -> Result<(), AppError> {
    if change.bytes().len() > MAX_CHANGE_BYTES {
        return Err(AppError::new(ErrorCode::ChangeTooLarge));
    }
    let failed = |what: &str| AppError::internal(format!("the change does not pass: {what}"));
    let envelope = &change.envelope;
    if !envelope_is_valid(envelope) {
        return Err(failed("envelope"));
    }
    let past = Past { envelope };
    let mut validator = Validator::default();
    if !clock_is_after(connection, &past)? {
        return Err(failed("clock"));
    }
    match validator.check_body(connection, &past) {
        Ok(()) => Ok(()),
        Err(Failure::Rejected(reason)) => Err(failed(reason)),
        Err(Failure::Database(error)) => Err(error),
    }
}

/// The touches that the body of `draft`, a resolution being built here, comes to (spec 012 R6). The
/// draft lists none; [`check_local`] then checks it whole.
pub(super) fn resolution_touches(
    connection: &Connection,
    draft: &Change,
) -> Result<Vec<Touch>, AppError> {
    let past = Past {
        envelope: &draft.envelope,
    };
    let mut validator = Validator::default();
    let checked = validator.check_body(connection, &past);
    match (validator.computed.take(), checked) {
        (Some(touches), _) => Ok(touches),
        (None, Err(Failure::Database(error))) => Err(error),
        (None, Err(Failure::Rejected(reason))) => Err(AppError::internal(format!(
            "the change does not pass: {reason}"
        ))),
        (None, Ok(())) => Err(AppError::internal("the touches were not computed")),
    }
}

/// Whether the change `write` names created the record or wrote `field` of it, as `replaces` asks, and
/// the IDs of the lines it gave the record.
pub(super) fn written_by(
    connection: &Connection,
    write: &WriteRef,
    record_type: &str,
    id: &str,
    field: &str,
) -> Result<(bool, Vec<String>), AppError> {
    let row: i64 = connection.query_row(
        "SELECT c.id FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE d.deviceId = ?1 AND c.seq = ?2",
        params![write.0, to_stored(write.1)?],
        |row| row.get(0),
    )?;
    let summary = Validator::default().summary(connection, row)?;
    let Some(kind) = self::record_type(record_type) else {
        return Ok((false, Vec::new()));
    };
    let key = (kind, id.to_owned());
    let wrote = summary.creates.contains_key(&key)
        || summary.writes.contains(&(key.clone(), field.to_owned()));
    let lines = summary
        .items
        .get(&key)
        .into_iter()
        .flatten()
        .map(|line| line.id.clone())
        .collect();
    Ok((wrote, lines))
}

/// The changes a change had seen: each other device's up to `seen`, and its own earlier ones. All of
/// them have a status before the change gets one.
struct Past<'a> {
    envelope: &'a Envelope,
}

impl Past<'_> {
    fn highest(&self, device: &str) -> u64 {
        if device == self.envelope.device {
            self.envelope.seq - 1
        } else {
            self.envelope.seen.get(device).copied().unwrap_or(0)
        }
    }

    /// Whether the change had seen `(device, seq)` and had applied it, or could have.
    fn had_applied(&self, device: &str, seq: u64) -> bool {
        seq <= self.highest(device)
            && !self
                .envelope
                .unapplied
                .iter()
                .any(|write| write.0 == device && write.1 == seq)
    }
}

/// Whether the change is a resolution that settles a change set aside for an update, which it had
/// applied. It waits too: its operations may name nothing that shows the dependency.
fn settles_unreadable(connection: &Connection, past: &Past<'_>) -> Result<bool, AppError> {
    let envelope = past.envelope;
    // The writes a resolution names: those it settles, or in version 2 every one.
    let writes: Vec<WriteRef> = if envelope.v == v2::VERSION {
        envelope
            .resolution()
            .map(|resolve| validate_v2::writes_named(&resolve))
            .unwrap_or_default()
    } else {
        envelope
            .operations()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|operation| match operation {
                Operation::Resolve(resolve) => Some(resolve.settles),
                _ => None,
            })
            .flatten()
            .collect()
    };
    for write in writes {
        if !past.had_applied(&write.0, write.1) {
            continue;
        }
        let set_aside: bool = connection
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM \"Change\" c JOIN Device d ON d.localId = c.device
                 WHERE d.deviceId = ?1 AND c.seq = ?2 AND c.status = 'needs_update')",
            )?
            .query_row(params![write.0, to_stored(write.1)?], |row| row.get(0))?;
        if set_aside {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the clock is after every clock in the past of the change. A rejected change may be earlier
/// than its device's previous one, so the whole past counts, not only its last changes.
fn clock_is_after(connection: &Connection, past: &Past<'_>) -> Result<bool, AppError> {
    // Newest first. A change that is not rejected passed this check, so nothing before it is later
    // and the walk stops there.
    let mut newest = connection.prepare_cached(
        "SELECT c.clockMs, c.counter, c.status FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE d.deviceId = ?1 AND c.seq <= ?2 ORDER BY c.seq DESC",
    )?;
    let own = std::iter::once(&past.envelope.device);
    for device in past.envelope.seen.keys().chain(own) {
        let mut rows = newest.query(params![device, to_stored(past.highest(device))?])?;
        while let Some(row) = rows.next()? {
            let seen = Clock {
                ms: row.get(0)?,
                counter: row.get(1)?,
            };
            if past.envelope.clock <= seen {
                return Ok(false);
            }
            if row.get::<_, String>(2)? != Status::Rejected.as_str() {
                break;
            }
        }
    }
    Ok(true)
}

fn to_stored(seq: u64) -> Result<i64, AppError> {
    i64::try_from(seq).map_err(|_| AppError::internal("change seq is too large"))
}

/// A stored change with `role` `write` on a record.
struct Writer {
    device: String,
    seq: u64,
    row_id: i64,
}

/// The changes with `role` `write` on a record that have `status`.
fn writers(
    connection: &Connection,
    record_type: &str,
    id: &str,
    status: Status,
) -> Result<Vec<Writer>, AppError> {
    let rows = connection
        .prepare_cached(
            "SELECT d.deviceId, c.seq, c.id FROM ChangeTouch t
             JOIN \"Change\" c ON c.device = t.device AND c.seq = t.seq
             JOIN Device d ON d.localId = c.device
             WHERE t.recordType = ?1 AND t.recordId = ?2 AND t.role = 'write' AND c.status = ?3",
        )?
        .query_map(params![record_type, id, status.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(device, seq, row_id)| {
            let seq =
                u64::try_from(seq).map_err(|_| AppError::internal("a change seq is negative"))?;
            Ok(Writer {
                device,
                seq,
                row_id,
            })
        })
        .collect()
}

type Record = (&'static str, String);

/// What the checks of later changes ask of one stored change.
#[derive(Default)]
struct Summary {
    /// Each record it creates, with the id of the record that contains it.
    creates: HashMap<Record, Option<String>>,
    /// `(record, field)` of each write of a register or unit after creation.
    writes: HashSet<(Record, String)>,
    /// The lines its `items` gives each sale and purchase.
    items: HashMap<Record, Vec<Line>>,
    /// The starting quantity its `baseline` gives each batch.
    baselines: HashMap<String, i64>,
    // What only a resolution of version 2 asks of earlier changes.
    /// The batches whose stock its `items` of a sale or purchase moved.
    item_batches: HashMap<Record, Vec<String>>,
    /// Each payment it makes, with its record and amount.
    payments: HashMap<String, (Record, i64)>,
    /// The payments it removes.
    removed: HashSet<String>,
    /// The records it deletes.
    deletes: HashSet<Record>,
    /// The password it gives a user.
    passwords: HashMap<Record, Json>,
    /// The conflict it resolves and in which round.
    resolution: Option<(String, u64)>,
    /// The sides of a resolution of version 2; for a dispute, those of what it disputes.
    sides: Vec<v2::SidePart>,
    /// What a resolution of version 1 settles.
    settles: Vec<WriteRef>,
    /// Each sale or purchase with a customer or provider it gives it.
    referred: HashSet<(Record, String)>,
}

impl Summary {
    fn add(&mut self, operation: Operation) {
        match operation {
            Operation::Create {
                record_type: name,
                id,
                fields,
            } => {
                if let Some(kind) = record_type(&name) {
                    let parent = parent_field(kind)
                        .and_then(|(_, field)| fields.get(field))
                        .and_then(Json::as_str)
                        .map(str::to_owned);
                    for column in ["customerId", "providerId"] {
                        if let Some(other) = fields.get(column).and_then(Json::as_str) {
                            let key = (kind, id.clone());
                            self.referred.insert((key, other.to_owned()));
                        }
                    }
                    if let Some(password) = fields.get("password") {
                        self.passwords.insert((kind, id.clone()), password.clone());
                    }
                    self.creates.insert((kind, id), parent);
                }
            }
            Operation::Set {
                record_type: name,
                id,
                fields,
            } => {
                if let Some(kind) = record_type(&name) {
                    for (field, change) in fields {
                        if field == "password" {
                            self.passwords.insert((kind, id.clone()), change.value);
                        } else if let ("customerId" | "providerId", Some(other)) =
                            (field.as_str(), change.value.as_str())
                        {
                            let key = (kind, id.clone());
                            self.referred.insert((key, other.to_owned()));
                        }
                        self.writes.insert(((kind, id.clone()), field));
                    }
                }
            }
            Operation::Items(items) => {
                if let Some(kind) = record_type(&items.record_type) {
                    let key = (kind, items.id);
                    self.writes.insert((key.clone(), ITEMS.to_owned()));
                    let batches = items.movements.into_iter().map(|one| one.batch_id);
                    self.item_batches.insert(key.clone(), batches.collect());
                    self.items.insert(key, items.lines);
                    if let Some(payment) = items.payment {
                        self.add(Operation::Payment(payment));
                    }
                }
            }
            Operation::Movement(movement) => {
                if movement.replaces.is_some() {
                    let key = ("ProductBatch", movement.batch_id);
                    self.writes.insert((key, COUNT_CORRECTION.to_owned()));
                }
            }
            Operation::Payment(payment) => {
                if let Ok(key) = payment_target(&payment) {
                    if payment.replaces.is_some() {
                        self.writes
                            .insert((key.clone(), PAID_CORRECTION.to_owned()));
                    }
                    self.payments.insert(payment.id, (key, payment.cents));
                }
            }
            Operation::Resolve(resolve) => {
                // A version 1 resolution is round 1.
                self.resolution = Some((resolve.conflict_id, 1));
                self.settles = resolve.settles;
                for operation in resolve.ops {
                    self.add(operation);
                }
            }
            Operation::Baseline(baseline) => {
                self.baselines.insert(baseline.batch_id, baseline.quantity);
            }
            Operation::Delete(delete) => {
                if let Some(kind) = record_type(&delete.record_type) {
                    self.deletes.insert((kind, delete.id));
                }
            }
        }
    }
}

/// What replay reads to follow the money of starting data.
fn follows_money(operation: &Operation) -> bool {
    let money = |record_type: &str| record_type == "Sale" || record_type == "Purchase";
    match operation {
        Operation::Create { record_type, .. } | Operation::Set { record_type, .. } => {
            money(record_type)
        }
        Operation::Items(_) | Operation::Payment(_) => true,
        // Replay opens a resolution and follows what it holds.
        Operation::Resolve(resolve) => resolve.ops.iter().any(follows_money),
        Operation::Movement(_) | Operation::Delete(_) | Operation::Baseline(_) => false,
    }
}

fn payment_target(payment: &PaymentOp) -> Check<Record> {
    match (&payment.sale_id, &payment.purchase_id) {
        (Some(id), None) => Ok(("Sale", id.clone())),
        (None, Some(id)) => Ok(("Purchase", id.clone())),
        _ => Err(Failure::Rejected("a payment needs one sale or purchase")),
    }
}

/// The checks of the changes of one received set, or of one local change. A starting change holds many
/// records and many changes refer to them, so each stored payload is read once. Payloads never change.
pub(super) struct Validator {
    /// The newest body version that can be read. A field so that tests can stand in for an older or a
    /// newer app.
    known_version: u32,
    /// By the row id of the change.
    summaries: HashMap<i64, Rc<Summary>>,
    /// The `seq` up to which each device's changes are all starting changes.
    starting: HashMap<String, u64>,
    /// The touches the last body checked comes to, for [`resolution_touches`].
    computed: Option<Vec<Touch>>,
}

impl Default for Validator {
    fn default() -> Self {
        Self::knowing(KNOWN_BODY_VERSION)
    }
}

impl Validator {
    pub(super) fn knowing(known_version: u32) -> Self {
        Self {
            known_version,
            summaries: HashMap::new(),
            starting: HashMap::new(),
            computed: None,
        }
    }

    /// The status of a change whose previous change and `seen` changes all have one: the ready check,
    /// then whether it needs an update, then the body checks. The result depends only on the change and
    /// on what it had seen (research R3). A rejected change comes with the reason, a fixed text.
    pub(super) fn status_of(
        &mut self,
        connection: &Connection,
        envelope: &Envelope,
    ) -> Result<(Status, Option<&'static str>), AppError> {
        let past = Past { envelope };
        if !clock_is_after(connection, &past)? {
            return Ok((Status::Rejected, Some("clock")));
        }
        // Waiting for an update comes first: the checks below would reject such a change for good.
        if envelope.v > self.known_version
            || self.depends_on_unreadable(connection, &past)?
            || settles_unreadable(connection, &past)?
        {
            return Ok((Status::NeedsUpdate, None));
        }
        // Replay trusts `start` when it follows old money (FR-046), so after a device's starting data
        // a received change that claims it may hold none. The app's own later `start` change, the
        // currency handover, holds none.
        if envelope.start && !self.holds_only_late_safe(connection, envelope)? {
            let reason = "only starting data may hold money in a start change";
            return Ok((Status::Rejected, Some(reason)));
        }
        match self.check_body(connection, &past) {
            Ok(()) => Ok((Status::Ready, None)),
            Err(Failure::Rejected(reason)) => Ok((Status::Rejected, Some(reason))),
            Err(Failure::Database(error)) => Err(error),
        }
    }

    /// Whether a change claiming `start` is its device's starting data, or holds no money.
    fn holds_only_late_safe(
        &mut self,
        connection: &Connection,
        envelope: &Envelope,
    ) -> Result<bool, AppError> {
        if envelope.seen.is_empty() && self.leads(connection, &envelope.device, envelope.seq)? {
            return Ok(true);
        }
        // A body that cannot be read is rejected by the body checks.
        Ok(envelope
            .operations()
            .map_or(true, |operations| !operations.iter().any(follows_money)))
    }

    /// Rule 1 of research R3: the change had seen a change that is `needs_update` here and that it had
    /// applied, and both concern one record. A `child` link counts only when no readable change creates
    /// the record.
    fn depends_on_unreadable(
        &mut self,
        connection: &Connection,
        past: &Past<'_>,
    ) -> Result<bool, AppError> {
        for touch in &past.envelope.touches {
            let had_written = writers(connection, &touch.0, &touch.1, Status::NeedsUpdate)?
                .iter()
                .any(|writer| past.had_applied(&writer.device, writer.seq));
            if had_written
                && (touch.2 != "child"
                    || record_type(&touch.0)
                        .map_or(Ok(None), |kind| {
                            self.stored_parent(connection, past, &(kind, touch.1.clone()))
                        })?
                        .is_none())
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn summary(&mut self, connection: &Connection, row_id: i64) -> Result<Rc<Summary>, AppError> {
        if let Some(summary) = self.summaries.get(&row_id) {
            return Ok(Rc::clone(summary));
        }
        let bytes: Vec<u8> = connection
            .prepare_cached("SELECT payload FROM \"Change\" WHERE id = ?1")?
            .query_row([row_id], |row| row.get(0))?;
        let unreadable = |_| AppError::internal("a stored change cannot be read");
        let change = Change::from_stored(&bytes).map_err(unreadable)?;
        let mut summary = Summary::default();
        if change.envelope.v == v2::VERSION {
            let resolve = change.envelope.resolution().map_err(unreadable)?;
            validate_v2::summarize(self, connection, resolve, &mut summary)?;
        } else {
            for operation in change.operations().map_err(unreadable)? {
                summary.add(operation);
            }
        }
        let summary = Rc::new(summary);
        self.summaries.insert(row_id, Rc::clone(&summary));
        Ok(summary)
    }

    /// The id of the containing record of a record that a readable change in the past creates, or
    /// `None` when there is none. A delete there does not make it unknown, because the delete may be
    /// held. Every device knows the built-in inventory (research R10).
    fn stored_parent(
        &mut self,
        connection: &Connection,
        past: &Past<'_>,
        key: &Record,
    ) -> Result<Option<Option<String>>, AppError> {
        if key.0 == "Inventory" && key.1 == BUILTIN_INVENTORY {
            return Ok(Some(None));
        }
        Ok(self
            .creator(connection, past, key)?
            .and_then(|summary| summary.creates.get(key).cloned()))
    }

    /// The readable change in the past that creates a record.
    fn creator(
        &mut self,
        connection: &Connection,
        past: &Past<'_>,
        key: &Record,
    ) -> Result<Option<Rc<Summary>>, AppError> {
        for writer in writers(connection, key.0, &key.1, Status::Ready)? {
            if past.had_applied(&writer.device, writer.seq) {
                let summary = self.summary(connection, writer.row_id)?;
                if summary.creates.contains_key(key) {
                    return Ok(Some(summary));
                }
            }
        }
        Ok(None)
    }

    /// The lines each readable change in the past gave a sale or purchase. What applies of it is one
    /// of them.
    fn lines_seen(
        &mut self,
        connection: &Connection,
        past: &Past<'_>,
        key: &Record,
    ) -> Result<Vec<Vec<Line>>, AppError> {
        let mut seen = Vec::new();
        for writer in writers(connection, key.0, &key.1, Status::Ready)? {
            if past.had_applied(&writer.device, writer.seq) {
                if let Some(lines) = self.summary(connection, writer.row_id)?.items.get(key) {
                    seen.push(lines.clone());
                }
            }
        }
        Ok(seen)
    }

    /// Whether every change of this device before `seq` is a starting one. An upgrade writes its
    /// starting changes before the device makes any other.
    fn leads(&mut self, connection: &Connection, device: &str, seq: u64) -> Result<bool, AppError> {
        let checked = self.starting.get(device).copied().unwrap_or(0);
        if checked + 1 >= seq {
            return Ok(true);
        }
        let mut statement = connection.prepare_cached(
            "SELECT c.payload FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE d.deviceId = ?1 AND c.seq > ?2 AND c.seq < ?3",
        )?;
        let mut rows = statement.query(params![device, to_stored(checked)?, to_stored(seq)?])?;
        while let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(0)?;
            let change = Change::from_stored(&bytes)
                .map_err(|_| AppError::internal("a stored change cannot be read"))?;
            if !change.envelope.start {
                return Ok(false);
            }
        }
        self.starting.insert(device.to_owned(), seq - 1);
        Ok(true)
    }

    /// The `status = ready` change that `write` names, when the change had seen and applied it.
    fn seen_write(
        &mut self,
        connection: &Connection,
        past: &Past<'_>,
        write: &WriteRef,
    ) -> Check<Rc<Summary>> {
        ensure(
            past.had_applied(&write.0, write.1),
            "a write it had not seen",
        )?;
        let row_id: Option<i64> = connection
            .prepare_cached(
                "SELECT c.id FROM \"Change\" c JOIN Device d ON d.localId = c.device
                 WHERE d.deviceId = ?1 AND c.seq = ?2 AND c.status = 'ready'",
            )?
            .query_row(params![write.0, to_stored(write.1)?], |row| row.get(0))
            .optional()?;
        let row_id = row_id.ok_or(Failure::Rejected("a write that was not applied"))?;
        Ok(self.summary(connection, row_id)?)
    }

    fn check_body(&mut self, connection: &Connection, past: &Past<'_>) -> Check {
        let envelope = past.envelope;
        ensure(envelope.user.is_some() || envelope.start, "no user")?;
        if envelope.v == v2::VERSION {
            return validate_v2::check(self, connection, past);
        }
        // `start` is only a claim, and the currency handover makes it later too (research R12), so it
        // exempts no more than the missing user. The exemptions for old data are for an upgrade's own
        // changes: its device's first, which saw no other device, so they reach only what that
        // device's starting data holds.
        let starting = envelope.start
            && envelope.seen.is_empty()
            && self.leads(connection, &envelope.device, envelope.seq)?;
        let operations = envelope
            .operations()
            .map_err(|_| Failure::Rejected("the body cannot be read"))?;
        let mut body = Body {
            validator: self,
            connection,
            past,
            starting,
            own: Summary::default(),
            created: HashSet::new(),
            baselined: HashMap::new(),
            entries: HashSet::new(),
            touches: BTreeSet::new(),
        };
        for operation in &operations {
            body.collect_creates(operation);
        }
        // Replay opens a resolution only when it is the whole change.
        ensure(
            operations.len() == 1
                || !operations
                    .iter()
                    .any(|operation| matches!(operation, Operation::Resolve(_))),
            "a resolution with other operations",
        )?;
        for operation in operations {
            body.check(operation, false)?;
        }
        body.listed_touches()
    }
}

/// The body checks of one change, in the order of its operations.
struct Body<'a, 'p> {
    validator: &'a mut Validator,
    connection: &'a Connection,
    past: &'a Past<'p>,
    /// Whether this is one of its device's leading starting changes, the only ones exempt for old data.
    starting: bool,
    /// Every record the change creates. A field may refer to one that a later operation creates.
    own: Summary,
    /// The records created by the operations checked so far. Only these can be written to.
    created: HashSet<Record>,
    /// The starting quantity of each batch this change creates.
    baselined: HashMap<String, i64>,
    /// The movement and payment ids of the change.
    entries: HashSet<String>,
    touches: BTreeSet<(&'static str, String, &'static str)>,
}

impl Body<'_, '_> {
    /// The envelope lists exactly what the body touches.
    fn listed_touches(&mut self) -> Check {
        let touches = std::mem::take(&mut self.touches);
        let listed: BTreeSet<(&str, &str, &str)> = self
            .past
            .envelope
            .touches
            .iter()
            .map(|touch| (touch.0.as_str(), touch.1.as_str(), touch.2.as_str()))
            .collect();
        let computed: BTreeSet<(&str, &str, &str)> = touches
            .iter()
            .map(|(kind, id, role)| (*kind, id.as_str(), *role))
            .collect();
        self.validator.computed = Some(
            computed
                .iter()
                .map(|(kind, id, role)| {
                    Touch((*kind).to_owned(), (*id).to_owned(), (*role).to_owned())
                })
                .collect(),
        );
        ensure(listed == computed, "touches differ from the body")
    }

    fn collect_creates(&mut self, operation: &Operation) {
        if matches!(operation, Operation::Create { .. }) {
            self.own.add(operation.clone());
        }
    }

    /// A record the change may refer to, with the id of its containing record.
    fn known(&mut self, key: &Record) -> Check<Option<String>> {
        if let Some(parent) = self.own.creates.get(key) {
            return Ok(parent.clone());
        }
        self.validator
            .stored_parent(self.connection, self.past, key)?
            .ok_or(Failure::Rejected("an unknown record"))
    }

    /// A record an operation may write to: one that exists before this operation.
    fn target(&mut self, key: &Record) -> Check {
        if self.created.contains(key) {
            return Ok(());
        }
        ensure(
            !self.own.creates.contains_key(key),
            "a record used before its creation",
        )?;
        self.known(key).map(|_| ())
    }

    fn inventory_of(&mut self, key: Record) -> Check<String> {
        let mut key = key;
        loop {
            if key.0 == "Inventory" {
                return Ok(key.1);
            }
            let (parent, _) = parent_field(key.0).ok_or(Failure::Rejected("no inventory"))?;
            let id = self.known(&key)?.ok_or(Failure::Rejected("no inventory"))?;
            key = (parent, id);
        }
    }

    /// Lists the records that contain `key` as `child`.
    fn containers(&mut self, key: Record) -> Check {
        let mut key = key;
        while let Some((parent, _)) = parent_field(key.0) {
            let id = self.known(&key)?.ok_or(Failure::Rejected("no container"))?;
            self.touches.insert((parent, id.clone(), "child"));
            key = (parent, id);
        }
        Ok(())
    }

    fn touch(&mut self, key: &Record, role: &'static str) -> Check {
        self.touches.insert((key.0, key.1.clone(), role));
        self.containers(key.clone())
    }

    fn refer(&mut self, kind: &'static str, id: &str) {
        self.touches.insert((kind, id.to_owned(), "refer"));
    }

    /// The id of a new record, movement, payment or line.
    fn new_id(&self, id: &str) -> Check {
        self.old_id(id)?;
        ensure(self.starting || is_uuid(id), "a new id that is not a UUID")
    }

    fn old_id(&self, id: &str) -> Check {
        ensure(
            !id.is_empty() && id.len() <= MAX_ID_BYTES,
            "an id of a wrong length",
        )
    }

    /// A date. A leading starting change keeps a date text of the old data that cannot be read.
    fn date(&self, text: &str) -> Check {
        ensure(self.starting || is_date(text), "a date that cannot be read")
    }

    fn value(&self, kind: Kind, nullable: bool, value: &Json) -> Check {
        let start = self.starting;
        let valid = match (kind, value) {
            (_, Json::Null) => nullable,
            (Kind::Text | Kind::Ref(_), value) => value.is_string(),
            (Kind::Date, Json::String(text)) => start || is_date(text),
            (Kind::Date, Json::Number(found)) => found
                .as_i64()
                .is_some_and(|ms| start || time::parse_db(&SqlValue::Integer(ms)).is_ok()),
            (Kind::Real, Json::Number(found)) => found.as_i64().is_some() || found.is_f64(),
            (Kind::Flag, value) => matches!(value.as_i64(), Some(0 | 1)),
            // Old data may hold another role. The currency has a database check, so none other.
            (Kind::Role, Json::String(role)) => start || ROLES.contains(&role.as_str()),
            (Kind::Currency, Json::String(code)) => CURRENCIES.contains(&code.as_str()),
            (Kind::Date | Kind::Real | Kind::Role | Kind::Currency, _) => false,
        };
        ensure(valid, "a wrong value")
    }

    /// Checks one field value, and that what it refers to is known and in `inventory`.
    fn field(&mut self, field: Field, value: &Json, inventory: Option<&str>) -> Check {
        let (_, kind, nullable) = field;
        self.value(kind, nullable, value)?;
        let (Kind::Ref(target), Json::String(id)) = (kind, value) else {
            return Ok(());
        };
        self.old_id(id)?;
        let key = (target, id.clone());
        self.known(&key)?;
        if matches!(target, "Customer" | "Provider") && !self.starting {
            if let Some(inventory) = inventory {
                ensure(
                    self.inventory_of(key)? == inventory,
                    "a record of another inventory",
                )?;
            }
        }
        Ok(())
    }

    fn check(&mut self, operation: Operation, resolving: bool) -> Check {
        match operation {
            Operation::Create {
                record_type,
                id,
                fields,
            } => self.create(&record_type, id, &fields),
            Operation::Set {
                record_type,
                id,
                fields,
            } => self.set(&record_type, id, &fields, resolving),
            Operation::Items(items) => self.items(items, resolving, false),
            Operation::Movement(movement) => self.movement_op(movement, resolving),
            Operation::Payment(payment) => self.loose_payment(payment, resolving),
            Operation::Delete(delete) => {
                let kind = record_type(&delete.record_type)
                    .ok_or(Failure::Rejected("an unknown record type"))?;
                let key = (kind, delete.id);
                self.target(&key)?;
                // A delete lists only itself, and the batches its movements change.
                self.touches.insert((key.0, key.1.clone(), "write"));
                for movement in &delete.movements {
                    self.movement(movement)?;
                    self.links(movement)?;
                    self.touch(&("ProductBatch", movement.batch_id.clone()), "child")?;
                }
                self.returns(&key, &delete.movements)
            }
            Operation::Baseline(baseline) => {
                ensure(
                    self.past.envelope.start,
                    "a baseline outside a starting change",
                )?;
                ensure(
                    self.past.envelope.seen.is_empty(),
                    "a starting change that had seen others",
                )?;
                ensure(self.starting, "a starting change after an ordinary one")?;
                ensure(in_range(baseline.quantity), "a quantity out of range")?;
                let batch = ("ProductBatch", baseline.batch_id);
                self.target(&batch)?;
                // Only the stock a batch started with: the change that creates it says how much, and
                // the parts of a long history repeat it.
                let started = if self.own.creates.contains_key(&batch) {
                    Some(
                        *self
                            .baselined
                            .entry(batch.1.clone())
                            .or_insert(baseline.quantity),
                    )
                } else {
                    self.validator
                        .creator(self.connection, self.past, &batch)?
                        .and_then(|summary| summary.baselines.get(&batch.1).copied())
                };
                ensure(
                    started == Some(baseline.quantity),
                    "a baseline its batch did not start with",
                )?;
                // Its movements may name a sale or purchase that is created later, or never.
                for movement in &baseline.movements {
                    self.movement(movement)?;
                    ensure(movement.batch_id == batch.1, "a movement of another batch")?;
                }
                self.touch(&batch, "child")
            }
            Operation::Resolve(Resolve {
                conflict_id,
                settles,
                ops,
            }) => {
                ensure(!resolving, "a resolution inside a resolution")?;
                // Not checked against a conflict: the conflicts follow from replaying the whole log,
                // not from one change and what it had seen. An ID that names none closes nothing,
                // and the operations are checked as any edit is.
                self.old_id(&conflict_id)?;
                for write in &settles {
                    self.validator
                        .seen_write(self.connection, self.past, write)?;
                }
                for operation in ops {
                    self.check(operation, true)?;
                }
                Ok(())
            }
        }
    }

    fn create(
        &mut self,
        name: &str,
        id: String,
        fields: &std::collections::BTreeMap<String, Json>,
    ) -> Check {
        let (Some(kind), Some(schema)) = (record_type(name), schema(name)) else {
            return Err(Failure::Rejected("an unknown record type"));
        };
        self.new_id(&id)?;
        let key = (kind, id);
        ensure(
            !self.created.contains(&key)
                && self
                    .validator
                    .stored_parent(self.connection, self.past, &key)?
                    .is_none(),
            "a record created twice",
        )?;
        let inventory = fields.get("inventoryId").and_then(Json::as_str);
        if kind == "Product" {
            self.price(fields.get("unitPrice").and_then(Json::as_f64))?;
        }
        for &field in schema {
            match fields.get(field.0) {
                Some(value) => self.field(field, value, inventory)?,
                None => ensure(field.2, "a missing field")?,
            }
        }
        for (column, value) in fields {
            if schema.iter().all(|field| field.0 != column) {
                ensure(
                    column == PAID_REMAINDER
                        && self.starting
                        && matches!(kind, "Sale" | "Purchase")
                        && value.is_number(),
                    "an unknown field",
                )?;
            }
        }
        self.created.insert(key.clone());
        self.touch(&key, "write")?;
        if matches!(kind, "Sale" | "Purchase") {
            self.refer_fields(fields.iter());
        }
        Ok(())
    }

    fn refer_fields<'f>(&mut self, fields: impl Iterator<Item = (&'f String, &'f Json)>) {
        for (column, value) in fields {
            let kind = match column.as_str() {
                "customerId" => "Customer",
                "providerId" => "Provider",
                "userId" => "User",
                _ => continue,
            };
            if let Json::String(id) = value {
                self.refer(kind, id);
            }
        }
    }

    fn set(
        &mut self,
        name: &str,
        id: String,
        fields: &std::collections::BTreeMap<String, FieldChange>,
        resolving: bool,
    ) -> Check {
        let (Some(kind), Some(schema)) = (record_type(name), schema(name)) else {
            return Err(Failure::Rejected("an unknown record type"));
        };
        let key = (kind, id);
        self.target(&key)?;
        let inventory = match kind {
            "Sale" | "Purchase" => Some(self.inventory_of(key.clone())?),
            _ => None,
        };
        for (column, change) in fields {
            // A record never moves to another container.
            let field = schema
                .iter()
                .find(|field| field.0 == column)
                .filter(|_| parent_field(kind).is_none_or(|(_, parent)| parent != column))
                .ok_or(Failure::Rejected("a field that cannot be set"))?;
            self.field(*field, &change.value, inventory.as_deref())?;
            if column == "unitPrice" {
                self.price(change.value.as_f64())?;
            }
            self.replaces(&change.replaces, &key, column, resolving)?;
        }
        self.touch(&key, "write")?;
        if matches!(kind, "Sale" | "Purchase") {
            self.refer_fields(
                fields
                    .iter()
                    .map(|(column, change)| (column, &change.value)),
            );
        }
        Ok(())
    }

    /// `replaces` names writes of `field` of the record that the change had seen: the change that
    /// created the record, or a later write of the field.
    fn replaces(
        &mut self,
        replaces: &Replaces,
        key: &Record,
        field: &str,
        resolving: bool,
    ) -> Check {
        let writes: &[WriteRef] = match replaces {
            Replaces::Builtin => {
                return ensure(
                    key.0 == "Inventory" && key.1 == BUILTIN_INVENTORY,
                    "builtin for another record",
                );
            }
            Replaces::Write(write) => std::slice::from_ref(write),
            Replaces::Writes(writes) => {
                ensure(resolving && !writes.is_empty(), "a list of writes")?;
                writes
            }
        };
        for write in writes {
            let summary = self
                .validator
                .seen_write(self.connection, self.past, write)?;
            ensure(
                summary.creates.contains_key(key)
                    || summary.writes.contains(&(key.clone(), field.to_owned())),
                "a change that did not write the field",
            )?;
        }
        Ok(())
    }

    /// The columns of a movement, and its batch.
    fn movement(&mut self, movement: &Movement) -> Check {
        self.new_id(&movement.id)?;
        ensure(self.entries.insert(movement.id.clone()), "a repeated id")?;
        self.target(&("ProductBatch", movement.batch_id.clone()))?;
        ensure(
            movement.change != 0 && in_range(movement.change),
            "a change out of range",
        )?;
        ensure(
            MOVEMENT_KINDS.contains(&movement.kind.as_str()),
            "an unknown movement kind",
        )?;
        ensure(
            movement.sale_id.is_none() || movement.purchase_id.is_none(),
            "a sale and a purchase",
        )?;
        self.date(&movement.created_at)
    }

    /// The sale or purchase a movement names is known. It may have been deleted since.
    fn links(&mut self, movement: &Movement) -> Check {
        for (kind, id) in [
            ("Sale", &movement.sale_id),
            ("Purchase", &movement.purchase_id),
        ] {
            if let Some(id) = id {
                self.known(&(kind, id.clone()))?;
            }
        }
        Ok(())
    }

    fn movement_op(&mut self, operation: MovementOp, resolving: bool) -> Check {
        let MovementOp {
            id,
            batch_id,
            change,
            kind,
            sale_id,
            purchase_id,
            note,
            reference,
            created_at,
            user_id,
            user_name,
            before_upgrade,
            replaces,
        } = operation;
        let movement = Movement {
            id,
            batch_id,
            change,
            kind,
            sale_id,
            purchase_id,
            note,
            reference,
            created_at,
            user_id,
            user_name,
            before_upgrade,
        };
        self.movement(&movement)?;
        self.links(&movement)?;
        let batch = ("ProductBatch", movement.batch_id.clone());
        // Only a count correction of an existing batch replaces an earlier write.
        let corrects = movement.kind == "stock_correction" && !self.created.contains(&batch);
        ensure(corrects == replaces.is_some(), "replaces of a movement")?;
        if let Some(replaces) = &replaces {
            self.replaces(replaces, &batch, COUNT_CORRECTION, resolving)?;
        }
        self.touch(&batch, if corrects { "write" } else { "child" })
    }

    /// The columns of a payment, its record and its `replaces`. Returns the record and whether the
    /// payment corrects its paid amount.
    fn payment(&mut self, payment: &PaymentOp, resolving: bool) -> Check<(Record, bool)> {
        self.new_id(&payment.id)?;
        ensure(self.entries.insert(payment.id.clone()), "a repeated id")?;
        let target = payment_target(payment)?;
        self.target(&target)?;
        ensure(
            payment.cents != 0 && payment.cents.unsigned_abs() <= MAX_CENTS.unsigned_abs(),
            "an amount out of range",
        )?;
        ensure(
            PAYMENT_KINDS.contains(&payment.kind.as_str()),
            "an unknown payment kind",
        )?;
        ensure(
            payment.kind != "payment" || payment.cents > 0,
            "a negative payment",
        )?;
        self.date(&payment.created_at)?;
        let corrects = payment.kind == "correction" && !self.created.contains(&target);
        ensure(
            corrects == payment.replaces.is_some(),
            "replaces of a payment",
        )?;
        if let Some(replaces) = &payment.replaces {
            self.replaces(replaces, &target, PAID_CORRECTION, resolving)?;
        }
        Ok((target, corrects))
    }

    fn loose_payment(&mut self, payment: PaymentOp, resolving: bool) -> Check {
        let (target, corrects) = self.payment(&payment, resolving)?;
        self.touch(&target, if corrects { "write" } else { "child" })
    }

    /// The lines of a sale or purchase with the movements and correction payment of the same edit.
    /// With `keeps_merged`, as in a resolution of version 2, a line of any replaced version keeps its
    /// id and batch.
    fn items(&mut self, items: Items, resolving: bool, keeps_merged: bool) -> Check {
        let kind = match items.record_type.as_str() {
            "Sale" => "Sale",
            "Purchase" => "Purchase",
            _ => return Err(Failure::Rejected("items of a record that has none")),
        };
        let key = (kind, items.id);
        self.target(&key)?;
        let inventory = self.inventory_of(key.clone())?;

        // The lines this `items` replaces: one write's, or in a resolution those of one of several.
        let mut old = Vec::new();
        let mut merged = Vec::new();
        if self.created.contains(&key) {
            ensure(
                items.replaces == Replaces::Writes(Vec::new()),
                "a new record replaces nothing",
            )?;
        } else {
            self.replaces(&items.replaces, &key, ITEMS, resolving)?;
            if let Replaces::Write(write) = &items.replaces {
                let summary = self
                    .validator
                    .seen_write(self.connection, self.past, write)?;
                old = summary.items.get(&key).cloned().unwrap_or_default();
            } else if let Replaces::Writes(writes) = &items.replaces {
                for write in writes {
                    let summary = self
                        .validator
                        .seen_write(self.connection, self.past, write)?;
                    merged.extend(summary.items.get(&key).cloned());
                }
            }
        }

        let kept = old
            .iter()
            .chain(merged.iter().flatten().filter(|_| keeps_merged));
        let old_ids: HashSet<&str> = kept.clone().map(|line| line.id.as_str()).collect();
        let old_batches: HashSet<&str> = kept.map(|line| line.batch_id.as_str()).collect();
        let mut line_ids = HashSet::new();
        for line in &items.lines {
            if old_ids.contains(line.id.as_str()) {
                self.old_id(&line.id)?;
            } else {
                self.new_id(&line.id)?;
            }
            ensure(line_ids.insert(line.id.as_str()), "a repeated line")?;
            let product = ("Product", line.product_id.clone());
            let batch = ("ProductBatch", line.batch_id.clone());
            self.known(&product)?;
            self.known(&batch)?;
            // A price from before the upgrade may stay on an edited line.
            if !old
                .iter()
                .chain(merged.iter().flatten())
                .any(|line_before| line_before.unit_price == line.unit_price)
            {
                self.price(Some(line.unit_price))?;
            }
            ensure(
                // A line of nothing can come from before the upgrade.
                in_range(line.quantity) && (self.starting || line.quantity > 0),
                "a quantity out of range",
            )?;
            // Old lines may name what another inventory holds; new ones may not.
            if !self.starting && !old_batches.contains(line.batch_id.as_str()) {
                ensure(
                    self.inventory_of(product)? == inventory
                        && self.inventory_of(batch)? == inventory,
                    "a record of another inventory",
                )?;
            }
            self.refer("Product", &line.product_id);
            self.refer("ProductBatch", &line.batch_id);
        }

        for movement in &items.movements {
            self.movement(movement)?;
            let link = if kind == "Sale" {
                (&movement.sale_id, &movement.purchase_id)
            } else {
                (&movement.purchase_id, &movement.sale_id)
            };
            ensure(
                link.0.as_deref() == Some(key.1.as_str()) && link.1.is_none(),
                "a movement of another record",
            )?;
            self.touch(&("ProductBatch", movement.batch_id.clone()), "child")?;
        }
        // A starting record has none: they are in the batches' `baseline`.
        if !self.starting {
            if merged.is_empty() {
                merged.push(old);
            }
            self.movements_match_one(kind, &merged, &items.lines, &items.movements)?;
        }

        if let Some(payment) = &items.payment {
            let (target, _) = self.payment(payment, resolving)?;
            ensure(target == key, "a payment of another record")?;
        }
        self.touch(&key, "write")
    }

    /// A price is not below 0. Old data may hold one that is.
    fn price(&self, price: Option<f64>) -> Check {
        ensure(
            self.starting || price.is_none_or(|price| price >= 0.0),
            "a negative price",
        )
    }

    /// The movements of a delete are those of the deleted sale or purchase, and take back its lines.
    /// Deleting anything else moves no stock.
    fn returns(&mut self, key: &Record, movements: &[Movement]) -> Check {
        for movement in movements {
            let link = match key.0 {
                "Sale" => (&movement.sale_id, &movement.purchase_id),
                "Purchase" => (&movement.purchase_id, &movement.sale_id),
                _ => (&None, &None),
            };
            ensure(
                link.0.as_deref() == Some(key.1.as_str()) && link.1.is_none(),
                "a movement of another record",
            )?;
        }
        if !matches!(key.0, "Sale" | "Purchase") {
            return Ok(());
        }
        let mut versions = self.validator.lines_seen(self.connection, self.past, key)?;
        if versions.is_empty() {
            versions.push(Vec::new());
        }
        self.movements_match_one(key.0, &versions, &[], movements)
    }

    /// [`Body::movements_match`] against any one of the versions the lines may have had.
    fn movements_match_one(
        &mut self,
        kind: &str,
        versions: &[Vec<Line>],
        new: &[Line],
        movements: &[Movement],
    ) -> Check {
        let mut result = Ok(());
        for old in versions {
            result = self.movements_match(kind, old, new, movements);
            if !matches!(result, Err(Failure::Rejected(_))) {
                break;
            }
        }
        result
    }

    /// The movements take out what the lines gained (a purchase: put in), for each batch of a sale and
    /// each product of a purchase.
    ///
    /// An edited purchase moves the difference by product and dates, so with two batches of the same
    /// dates its lines can move between them without movements.
    fn movements_match(
        &mut self,
        kind: &str,
        old: &[Line],
        new: &[Line],
        movements: &[Movement],
    ) -> Check {
        let sale = kind == "Sale";
        let sign: i128 = if sale { -1 } else { 1 };
        let mut left: HashMap<String, i128> = HashMap::new();
        for (lines, direction) in [(new, sign), (old, -sign)] {
            for line in lines {
                let key = self.matched_by(sale, &line.batch_id)?;
                *left.entry(key).or_default() += direction * i128::from(line.quantity);
            }
        }
        for movement in movements {
            let key = self.matched_by(sale, &movement.batch_id)?;
            *left.entry(key).or_default() -= i128::from(movement.change);
        }
        ensure(
            left.values().all(|&difference| difference == 0),
            "movements that do not match the lines",
        )
    }

    /// The batch itself for a sale, its product for a purchase.
    fn matched_by(&mut self, sale: bool, batch_id: &str) -> Check<String> {
        if sale {
            Ok(batch_id.to_owned())
        } else {
            self.product_of(batch_id)
        }
    }

    fn product_of(&mut self, batch_id: &str) -> Check<String> {
        self.known(&("ProductBatch", batch_id.to_owned()))?
            .ok_or(Failure::Rejected("a batch without a product"))
    }
}

/// Whether a quantity or stock change fits the app's numbers.
fn in_range(quantity: i64) -> bool {
    i32::try_from(quantity).is_ok()
}
