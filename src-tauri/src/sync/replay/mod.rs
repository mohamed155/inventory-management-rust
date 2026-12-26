//! Computes the business data from the log (spec 011, research R4): [`rebuild_all`] folds every ready
//! change, in agreed order, into an in-memory [`State`], and [`write`] stores what differs from the
//! database.
//!
//! Fields and the items of sales and purchases are settled by [`registers`] (`updatedAt` simply takes
//! the latest write), then deletes by [`deletes`], stock by [`stock`] and paid amounts by
//! [`payments`]; phones and usernames are settled by [`unique`] after the deletes. What these hold is
//! stored with the conflicts found. Held corrections and the combined
//! rules are in [`rules`].
//! Last, what the starting changes show that needs attention is listed (research R7).
//!
//! After a local save or a received set, [`replay_touching`] replays only what [`scope`] selects.

mod access;
mod deletes;
mod payments;
pub mod permission;
mod picks;
mod registers;
mod resolutions;
mod reuse;
mod rules;
mod scope;
mod stock;
mod unique;
mod write;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value as Json;

use crate::error::AppError;
use crate::ledger::issues::{
    close_fixed_negative_stock, close_fixed_paid_out_of_range, raise_starting_issue, StartingIssue,
};
use crate::ledger::payments::PaymentTarget;
use crate::sync::capture::current_row;
use crate::sync::compose::{
    is_derived, BUILTIN_INVENTORY, COUNT_CORRECTION, ITEMS, PAID_CORRECTION,
};
use crate::sync::conflicts::{self, Cause, ConflictType, Found, Part, Role};
use crate::sync::format::{
    v2, Change, Envelope, FieldChange, Items, Line, Mark, Movement, MovementOp, Operation,
    PaymentOp, Replaces, Touch, WriteRef,
};
use crate::sync::replay::deletes::Deletes;
use crate::sync::replay::registers::{Register, Step, UnitValue, Write};
use crate::sync::replay::reuse::Reuse;
use crate::sync::replay::scope::Scope;
use crate::sync::replay::stock::Stock;
use crate::sync::start::{BUILTIN_CURRENCY, BUILTIN_DATE, BUILTIN_NAME, PAID_REMAINDER};

/// Counts the replays made on each thread, for the speed tests (spec 012, research R7). Debug
/// builds only.
#[cfg(debug_assertions)]
pub mod replays {
    use std::cell::Cell;

    thread_local! {
        static MADE: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    pub(super) fn count(full: usize, partial: usize) {
        let (all, part) = MADE.get();
        MADE.set((all + full, part + partial));
    }

    /// The replays of the whole log and of part of it since the last call.
    pub fn take() -> (usize, usize) {
        MADE.take()
    }
}

/// The tables whose rows are records, each after the tables its rows are contained in or refer to.
const RECORD_TABLES: [&str; 8] = [
    "User",
    "Inventory",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Purchase",
    "Sale",
];

/// A record by table and id.
type Key = (&'static str, String);

/// The columns of a record that the log holds, so not the derived ones.
#[derive(Debug)]
struct Record {
    key: Key,
    fields: BTreeMap<String, SqlValue>,
}

/// A stock movement, and whether it changes the batch quantity. The history in a `baseline` does not:
/// its effect is in the baseline quantity.
#[derive(Debug)]
struct Moved {
    movement: Movement,
    counted: bool,
    /// Made by a delete that does not count or by a held edit: the row is kept, with nothing applied.
    held: bool,
    /// The change that made it, and its position in [`Deletes`].
    write: Write,
    position: usize,
    /// What a resolution writes beside it.
    mark: Mark,
    /// An increase that a resolution makes on a batch it covers.
    covering: bool,
}

/// The `items` of one sale or purchase.
#[derive(Debug)]
struct Unit {
    register: Register<UnitValue>,
    /// What each edit made besides its lines, to hold it when the edit is not on the applied branch.
    edits: Vec<Edit>,
}

#[derive(Debug)]
struct Edit {
    write: Write,
    movements: Vec<String>,
    correction: Option<String>,
}

/// What the log says the database holds. Lists keep the order of creation, which is the order rows are
/// inserted in, because lists and histories break ties on `rowid`.
#[derive(Debug, Default)]
struct State {
    /// The records whose results are written, when only part of the log was read. `None` for all.
    affected: Option<HashSet<Key>>,
    /// The ids of `affected`, for what is kept by id alone.
    affected_ids: HashSet<String>,
    /// The columns a change may write, by table.
    columns: HashMap<&'static str, HashSet<String>>,
    records: Vec<Record>,
    index: HashMap<Key, usize>,
    /// The fields written since their record was created.
    registers: HashMap<(Key, String), Register<SqlValue>>,
    /// The local number of each device, by its ID.
    devices: HashMap<String, i64>,
    deletes: Deletes,
    /// The position in `deletes` of each change.
    positions: HashMap<Write, usize>,
    claims: unique::Claims,
    /// Who cannot sign in, filled by [`access::settle`].
    blocks: BTreeMap<String, access::Block>,
    /// The records whose delete applies, filled by [`deletes::settle`].
    deleted: HashSet<Key>,
    /// The lines of each sale and purchase that apply, in the order their first `items` came.
    units: Vec<(Key, Vec<Line>)>,
    unit_index: HashMap<Key, usize>,
    /// By the same position as `units`.
    unit_edits: Vec<Unit>,
    movements: Vec<Moved>,
    /// The first movement with each id.
    movement_index: HashMap<String, usize>,
    payments: Vec<PaymentOp>,
    /// What a resolution writes beside each of `payments`.
    payment_marks: Vec<Mark>,
    /// The first payment with each id.
    payment_index: HashMap<String, usize>,
    /// What is kept to find and leave out changes that use a taken id.
    reuse: Reuse,
    held_payments: HashSet<String>,
    /// The picks that count, in agreed order.
    picks: Vec<picks::Picked>,
    /// The record, change and ID of each paid correction and pick of one, in agreed order.
    corrections: Vec<(Key, Step, Write, Option<String>)>,
    /// The batch, change and movement of each count correction and pick of one, in agreed order.
    counts: Vec<(String, Step, Write, Option<String>)>,
    /// The record, change and ID of every payment.
    payment_writes: Vec<(Key, Write, String)>,
    /// What applies of each movement.
    stock: Stock,
    conflicts: Vec<Found>,
    /// What [`permission::role_at`] found.
    roles: permission::Roles,
    /// The resolutions of the log, and what they close (see [`resolutions`]).
    resolutions: resolutions::Resolutions,
    baselines: BTreeMap<String, i64>,
    remainders: BTreeMap<String, f64>,
    /// The money of each sale and purchase that a starting change made.
    starting: BTreeMap<Key, Money>,
    /// `(recordId, field)` to the local device number and `seq` of its newest write.
    heads: BTreeMap<(String, String), (i64, i64)>,
}

/// The money of a sale or purchase that was there before the change log.
#[derive(Debug, Default)]
struct Money {
    cents: i64,
    total: f64,
    discount: f64,
    remainder: f64,
    /// The paid amount of the starting change.
    paid_at_start: f64,
    /// Whether that was below zero or above the total.
    out_at_start: bool,
    /// Whether a later change brought it back in range. Held writes are not told apart here.
    been_in_range: bool,
}

impl Money {
    fn paid(&self) -> f64 {
        self.cents as f64 / 100.0 + self.remainder
    }

    fn out_of_range(&self) -> bool {
        self.paid() < 0.0 || self.paid() > self.total - self.discount + 0.005
    }
}

/// Replays the whole log and makes the database agree with it, in one transaction. Only what differs is
/// written, so it changes nothing when the database already agrees.
pub fn rebuild_all(connection: &Connection) -> Result<(), AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    rebuild_in(&transaction, Cause::Received)?;
    transaction.commit()?;
    Ok(())
}

/// [`rebuild_all`] inside the caller's transaction, so what changed the log is applied with it.
/// `cause` is what a note says about a conflict that this closes.
pub(super) fn rebuild_in(transaction: &Transaction<'_>, cause: Cause) -> Result<(), AppError> {
    let mut state = State::from_log(transaction)?;
    if !resolutions::vanished(transaction, &mut state)? {
        return Err(invalid("a conflict cannot be checked"));
    }
    store(transaction, &state, cause)
}

/// [`rebuild_in`] for the records that changes touching `touches` affect, which reads and writes only
/// what they need. It replays everything when that cannot be told apart, and when any change uses an id
/// that is taken: which change is left out for it depends on the whole log.
pub(super) fn replay_touching<'a>(
    transaction: &Transaction<'_>,
    touches: impl IntoIterator<Item = &'a Touch>,
    cause: Cause,
) -> Result<(), AppError> {
    if !reuse::any_ignored(transaction)? {
        if let Some(scope) = scope::select(transaction, touches)? {
            let mut state = State::from_scope(transaction, scope)?;
            if !state.meets_reuse(transaction)?
                && !state.moves_a_phone(transaction)?
                && resolutions::vanished(transaction, &mut state)?
            {
                return store(transaction, &state, cause);
            }
        }
    }
    rebuild_in(transaction, cause)
}

fn store(transaction: &Transaction<'_>, state: &State, cause: Cause) -> Result<(), AppError> {
    // Read before the rows change.
    let names = conflicts::open_names(transaction)?;
    let kept_users = write::apply(transaction, state)?;
    // Users are only replayed with everything.
    if state.affected.is_none() {
        let mut blocks = state.blocks.clone();
        for user in kept_users {
            blocks.insert(user, access::Reason::DeleteHeld.into());
        }
        access::store(transaction, &blocks)?;
        reuse::store(transaction, state)?;
    }
    // After the rows, which the capture mode does not guard: these tables are not business data.
    applied_amounts(transaction, state)?;
    let listed = resolutions::listed(transaction, state)?;
    resolutions::store_decisions(transaction, state, &listed)?;
    let within = state.affected.as_ref().map(|_| &state.affected_ids);
    conflicts::store(
        transaction,
        &state.conflicts,
        &state.resolutions.closed,
        &listed,
        within,
        &names,
        cause,
    )?;
    starting_issues(transaction, state)
}

/// Lists what needs attention in the starting data, and closes what has since been fixed (research R7). A sale or purchase that was in range
/// at the start, or has been since, is left to the payment conflicts (FR-046).
fn starting_issues(connection: &Connection, state: &State) -> Result<(), AppError> {
    for (batch, &quantity) in &state.baselines {
        if quantity < 0 && state.wants_id(batch) {
            raise_starting_issue(connection, StartingIssue::NegativeStock(batch))?;
            close_fixed_negative_stock(connection, batch)?;
        }
    }
    for ((table, id), money) in &state.starting {
        if !state.wants_id(id) {
            continue;
        }
        let target = match *table {
            "Sale" => PaymentTarget::Sale(id),
            _ => PaymentTarget::Purchase(id),
        };
        if money.remainder != 0.0 {
            raise_starting_issue(
                connection,
                StartingIssue::Rounded(target, money.paid_at_start),
            )?;
        }
        if money.out_at_start {
            if money.been_in_range {
                close_fixed_paid_out_of_range(connection, target)?;
            } else {
                raise_starting_issue(connection, StartingIssue::PaidOutOfRange(target))?;
            }
        }
    }
    Ok(())
}

/// Makes `AppliedAmount` hold every movement and payment whose applied amount differs from its full
/// one (data-model.md). Written again in a fixed order, so a rebuild gives the same table.
fn applied_amounts(connection: &Connection, state: &State) -> Result<(), AppError> {
    let mut rows: BTreeMap<String, (i64, bool)> = state
        .stock
        .partial
        .iter()
        .map(|(id, applied)| (id.clone(), (*applied, false)))
        .collect();
    let held = state
        .movements
        .iter()
        .filter(|moved| moved.held)
        .map(|moved| &moved.movement.id)
        .chain(&state.held_payments);
    rows.extend(held.map(|id| (id.clone(), (0, true))));

    // Only part of the log says nothing about the rows of the records it did not select.
    if state.affected.is_some() {
        let own = state.own_amounts();
        rows.retain(|id, _| own.contains(id.as_str()));
        let mut statement =
            connection.prepare("SELECT recordId, applied, held FROM AppliedAmount")?;
        let mut stored = statement.query([])?;
        while let Some(row) = stored.next()? {
            let id: String = row.get(0)?;
            if !own.contains(id.as_str()) {
                rows.insert(id, (row.get(1)?, row.get(2)?));
            }
        }
    }

    connection.execute("DELETE FROM AppliedAmount", [])?;
    let mut statement = connection
        .prepare("INSERT INTO AppliedAmount (recordId, applied, held) VALUES (?1, ?2, ?3)")?;
    for (id, (applied, held)) in rows {
        statement.execute(params![id, applied, held])?;
    }
    Ok(())
}

/// Whether the change `later` had seen another one.
fn seen_by<'a>(
    deletes: &'a Deletes,
    positions: &'a HashMap<Write, usize>,
    later: Write,
) -> impl Fn(Write) -> bool + 'a {
    move |earlier| match (positions.get(&later), positions.get(&earlier)) {
        (Some(&later), Some(&earlier)) => deletes.had_seen(later, earlier),
        _ => false,
    }
}

fn invalid(what: &str) -> AppError {
    // Ids and values are left out: these texts reach the log.
    AppError::internal(format!("the change log cannot be replayed: {what}"))
}

pub(super) fn record_table(record_type: &str) -> Result<&'static str, AppError> {
    RECORD_TABLES
        .into_iter()
        .find(|table| *table == record_type)
        .ok_or_else(|| invalid("unknown record type"))
}

/// The table and column of the record that contains a record of `table`.
fn parent_of(table: &str) -> Option<(&'static str, &'static str)> {
    match table {
        "ProductBatch" => Some(("Product", "productId")),
        "Product" | "Customer" | "Provider" | "Sale" | "Purchase" => {
            Some(("Inventory", "inventoryId"))
        }
        _ => None,
    }
}

fn sql_value(value: &Json) -> Result<SqlValue, AppError> {
    match value {
        Json::Null => Ok(SqlValue::Null),
        Json::Number(number) => number
            .as_i64()
            .map(SqlValue::Integer)
            .or_else(|| {
                number
                    .is_f64()
                    .then(|| number.as_f64())
                    .flatten()
                    .map(SqlValue::Real)
            })
            .ok_or_else(|| invalid("a number is out of range")),
        Json::String(text) => Ok(SqlValue::Text(text.clone())),
        _ => Err(invalid("a field value has a wrong type")),
    }
}

impl State {
    fn from_log(connection: &Connection) -> Result<Self, AppError> {
        Self::from_log_of(connection, |_| true)
    }

    /// The state of the changes `keep` chooses, which must hold everything they had seen.
    fn from_log_of(
        connection: &Connection,
        keep: impl Fn(Write) -> bool,
    ) -> Result<Self, AppError> {
        // Who uses an id that a surviving record holds shows only once everything is settled, so the
        // log is read again without them, until nobody does.
        Self::from_log_shared(connection, &keep, &permission::Roles::default(), false)
    }

    /// The admins after the user changes `changes`, for [`permission::role_at`].
    fn admins_of(
        connection: &Connection,
        roles: &permission::Roles,
        changes: &BTreeSet<Write>,
    ) -> Result<HashSet<String>, AppError> {
        let keep = |write| changes.contains(&write);
        let state = Self::from_log_shared(connection, &keep, roles, true)?;
        let admin = SqlValue::Text("admin".to_owned());
        Ok(state
            .records
            .iter()
            .filter(|record| record.key.0 == "User")
            .filter(|record| record.fields.get("role") == Some(&admin))
            .map(|record| record.key.1.clone())
            .collect())
    }

    /// [`Self::from_log_of`] with the roles already found. With `users_only` the changes are those
    /// that write a user, and what they write beside is left out, since its records may be unknown.
    fn from_log_shared(
        connection: &Connection,
        keep: &impl Fn(Write) -> bool,
        roles: &permission::Roles,
        users_only: bool,
    ) -> Result<Self, AppError> {
        let mut left_out = HashSet::new();
        loop {
            let state = Self::read_log(connection, keep, &left_out, roles, users_only)?;
            let found = state.reusers();
            if found.is_empty() {
                return Ok(state);
            }
            left_out.extend(found);
        }
    }

    /// One reading of the log, leaving out the changes of `left_out`.
    fn read_log(
        connection: &Connection,
        keep: &impl Fn(Write) -> bool,
        left_out: &HashSet<Write>,
        roles: &permission::Roles,
        users_only: bool,
    ) -> Result<Self, AppError> {
        #[cfg(debug_assertions)]
        if !users_only {
            replays::count(1, 0);
        }
        let mut state = Self::new(connection)?;
        state.roles = roles.clone();
        if users_only {
            state.affected = Some(HashSet::new());
        }
        state.reuse.left_out = left_out.clone();
        state.resolutions.verdicts = state.read_resolutions(connection, keep)?;
        let mut statement = connection.prepare(
            "SELECT c.payload, c.device, c.seq FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE c.status = 'ready' ORDER BY c.clockMs, c.counter, d.deviceId",
        )?;
        let mut rows = statement.query([])?;
        // The change at each position of `deletes`.
        let mut writes = HashMap::new();
        while let Some(row) = rows.next()? {
            let payload: Vec<u8> = row.get(0)?;
            let write = (row.get(1)?, row.get(2)?);
            if !keep(write) {
                continue;
            }
            let change =
                Change::from_stored(&payload).map_err(|_| invalid("a change cannot be read"))?;
            let unreadable = |_| invalid("a change body cannot be read");
            let operations = change.operations().map_err(unreadable)?;
            let resolve = match change.envelope.v {
                v2::VERSION => Some(change.envelope.resolution().map_err(unreadable)?),
                _ => None,
            };
            state.replay(change.envelope, operations, resolve, write, &mut writes)?;
        }
        state.settle(writes)?;
        Ok(state)
    }

    /// The state of the changes `scope` selected, of which only the affected records are complete.
    fn from_scope(connection: &Connection, scope: Scope) -> Result<Self, AppError> {
        #[cfg(debug_assertions)]
        replays::count(0, 1);
        let mut state = Self::new(connection)?;
        state.affected_ids = scope.affected.iter().map(|key| key.1.clone()).collect();
        state.affected = Some(scope.affected);
        let mut writes = HashMap::new();
        let made = scope.changes.iter().map(|change| {
            let resolve = change.resolve.as_ref();
            (
                &change.envelope,
                change.write,
                &change.operations[..],
                resolve,
            )
        });
        let is_admin = |envelope: &Envelope, user: &str| {
            permission::role_at(connection, &state.roles, &state.devices, envelope, user)
        };
        let names_text = |envelope: &Envelope, conflict: &str| {
            permission::names_text(connection, &state.roles, &state.devices, envelope, conflict)
        };
        state.resolutions.verdicts =
            resolutions::read_first(&state.devices, is_admin, names_text, made)?;
        for change in scope.changes {
            // Only a version 2 resolution is ever part of a part.
            state.replay(
                change.envelope,
                change.operations,
                change.resolve,
                change.write,
                &mut writes,
            )?;
        }
        state.settle(writes)?;
        Ok(state)
    }

    /// [`resolutions::read_first`] for the resolutions of the log that `keep` chooses.
    fn read_resolutions(
        &self,
        connection: &Connection,
        keep: &impl Fn(Write) -> bool,
    ) -> Result<resolutions::Verdicts, AppError> {
        let mut statement = connection.prepare(
            "SELECT c.payload, c.device, c.seq FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE c.status = 'ready' AND c.resolves = 1 ORDER BY c.clockMs, c.counter, d.deviceId",
        )?;
        let mut rows = statement.query([])?;
        let mut made = Vec::new();
        while let Some(row) = rows.next()? {
            let payload: Vec<u8> = row.get(0)?;
            let write: Write = (row.get(1)?, row.get(2)?);
            if !keep(write) {
                continue;
            }
            let change =
                Change::from_stored(&payload).map_err(|_| invalid("a change cannot be read"))?;
            let unreadable = |_| invalid("a change body cannot be read");
            let operations = change.operations().map_err(unreadable)?;
            let resolve = match change.envelope.v {
                v2::VERSION => Some(change.envelope.resolution().map_err(unreadable)?),
                _ => None,
            };
            made.push((change.envelope, write, operations, resolve));
        }
        let made = made.iter().map(|(envelope, write, operations, resolve)| {
            (envelope, *write, &operations[..], resolve.as_ref())
        });
        let is_admin = |envelope: &Envelope, user: &str| {
            permission::role_at(connection, &self.roles, &self.devices, envelope, user)
        };
        let names_text = |envelope: &Envelope, conflict: &str| {
            permission::names_text(connection, &self.roles, &self.devices, envelope, conflict)
        };
        resolutions::read_first(&self.devices, is_admin, names_text, made)
    }

    /// Whether the phone of an affected customer or provider would change. A phone also depends on
    /// what others hold, which part of the log does not say (spec 012, research R7).
    fn moves_a_phone(&self, connection: &Connection) -> Result<bool, AppError> {
        let contacts = self.affected.iter().flatten();
        for (table, id) in contacts.filter(|key| matches!(key.0, "Customer" | "Provider")) {
            let Some(record) = self.record(table, id) else {
                continue;
            };
            let wanted = record.fields.get("phone").unwrap_or(&SqlValue::Null);
            let stored = current_row(connection, table, id)?;
            let stored = stored.as_ref().and_then(|row| row.get("phone"));
            if stored.unwrap_or(&SqlValue::Null) != wanted {
                return Ok(true);
            }
            let head: Option<(i64, i64)> = connection
                .prepare_cached(
                    "SELECT device, seq FROM FieldHead WHERE recordId = ?1 AND field = 'phone'",
                )?
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            if head != self.heads.get(&(id.clone(), "phone".to_owned())).copied() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Adds one change, the next in agreed order.
    fn replay(
        &mut self,
        mut envelope: Envelope,
        mut operations: Vec<Operation>,
        resolve: Option<v2::Resolve>,
        write: Write,
        writes: &mut HashMap<usize, Write>,
    ) -> Result<(), AppError> {
        let start = envelope.start;
        let touches = std::mem::take(&mut envelope.touches);
        let position = self.deletes.change(envelope);
        writes.insert(position, write);
        self.positions.insert(write, position);
        // A version 2 resolution is replayed as the operations it makes.
        if let Some(resolve) = &resolve {
            operations = resolve.ops.iter().filter_map(v2::Op::operation).collect();
        }
        // A decision that was made before, or one that is not allowed, is skipped, so what it names
        // again is not taken.
        let refused = resolutions::is_refused(self, write);
        let same = match &resolve {
            Some(resolve) => resolutions::is_same(self, resolve, write, position)?,
            None => false,
        };
        if self.reuse.left_out.contains(&write)
            || (!same && !refused && self.uses_a_taken_record(&operations, position))
        {
            self.leave_out(operations, write, position);
            return Ok(());
        }
        let unapplied = resolve.is_none() && resolutions::note_edit(self, write, &operations);
        let mut opened = resolutions::open(self, operations, resolve, write, position)?;
        // An edit on top of a decision that is not allowed applies nothing and holds no delete.
        if unapplied {
            resolutions::hold(self);
            opened.touches = false;
        }
        if opened.touches {
            self.deletes.touches(position, touches);
        }
        if !self.lost() {
            self.follow_money(start, &opened.operations);
        }
        for operation in opened.operations {
            if self.reads(&operation) {
                self.apply(operation, write, position)?;
            }
        }
        for pick in opened.picks {
            self.pick(pick, write);
        }
        self.join_picks(&opened.joined, write);
        for restore in opened.restores {
            self.restore(restore)?;
        }
        Ok(())
    }

    /// Whether the change being replayed is a resolution that lost to another one.
    fn lost(&self) -> bool {
        self.resolutions
            .current
            .as_ref()
            .is_some_and(|current| current.lost)
    }

    /// Whether the change being replayed is a version 2 resolution.
    fn resolving_v2(&self) -> bool {
        self.resolutions
            .current
            .as_ref()
            .is_some_and(|current| current.marks.is_some())
    }

    /// What the change being replayed writes beside the movement or payment `id`.
    fn mark(&self, id: &str) -> Mark {
        self.resolutions
            .current
            .as_ref()
            .and_then(|current| current.marks.as_ref())
            .and_then(|marks| marks.get(id))
            .cloned()
            .unwrap_or_default()
    }

    /// Whether the change being replayed is a resolution that covers missing units of `batch`.
    fn covers(&self, batch: &str) -> bool {
        self.resolutions
            .current
            .as_ref()
            .is_some_and(|current| !current.lost && current.covers.contains(batch))
    }

    /// The entry a correction that replaces `replaces` makes in its register.
    fn step(&self, replaces: &Replaces) -> Step {
        if self.resolving_v2() {
            Step::Resolution
        } else {
            Step::Write(self.replaced(replaces))
        }
    }

    /// A skipped decision's writes are those of the one that counts (spec 012, research R3).
    fn counting(&self, write: Write) -> Write {
        let alias = self.resolutions.aliases.get(&write);
        alias.copied().unwrap_or(write)
    }

    /// A version 2 `restore`: the deletes it names never applied.
    fn restore(&mut self, restore: resolutions::Restore) -> Result<(), AppError> {
        let table = record_table(&restore.record_type)?;
        for WriteRef(device, seq) in restore.deletes {
            if let (Some(&device), Ok(seq)) = (self.devices.get(&device), i64::try_from(seq)) {
                self.deletes
                    .restore((table, restore.id.clone()), (device, seq));
            }
        }
        Ok(())
    }

    /// Whether the record an operation is about was read. A selected change may also write records that
    /// were not, which are left out.
    fn reads(&self, operation: &Operation) -> bool {
        if self.affected.is_none() {
            return true;
        }
        let (record_type, id) = match operation {
            Operation::Set {
                record_type, id, ..
            } => (record_type.as_str(), id),
            Operation::Items(items) => (items.record_type.as_str(), &items.id),
            Operation::Delete(delete) => (delete.record_type.as_str(), &delete.id),
            Operation::Baseline(baseline) => ("ProductBatch", &baseline.batch_id),
            _ => return true,
        };
        record_table(record_type).is_ok_and(|table| self.record(table, id).is_some())
    }

    fn wants(&self, table: &'static str, id: &str) -> bool {
        self.affected
            .as_ref()
            .is_none_or(|affected| affected.contains(&(table, id.to_owned())))
    }

    fn wants_id(&self, id: &str) -> bool {
        self.affected.is_none() || self.affected_ids.contains(id)
    }

    /// The movements of the affected batches and the payments of the affected sales and purchases.
    fn own_amounts(&self) -> HashSet<&str> {
        let movements = self
            .movements
            .iter()
            .filter(|moved| self.wants_id(&moved.movement.batch_id))
            .map(|moved| moved.movement.id.as_str());
        let payments = self
            .payments
            .iter()
            .filter(|payment| {
                payment
                    .sale_id
                    .as_deref()
                    .or(payment.purchase_id.as_deref())
                    .is_some_and(|record| self.wants_id(record))
            })
            .map(|payment| payment.id.as_str());
        movements.chain(payments).collect()
    }

    /// Settles what the changes add up to, once all are in. `writes` maps a position of `deletes` to
    /// its change.
    fn settle(&mut self, writes: HashMap<usize, Write>) -> Result<(), AppError> {
        let state = self;
        state.take_picked_out();
        state.add_left_out();
        state.floor_reused_stock();
        // What the rules bar, before anything is settled.
        rules::settle_edits(state, &writes);
        // Both name what a record refers to, which the deletes need.
        state.settle_fields()?;
        state.settle_units()?;
        deletes::settle(state, &writes);
        // After the deletes, since keeping an admin can still bar a role.
        state.field_forks();
        let usernames = access::usernames(state);
        unique::settle(state, &writes);
        // A conflict goes with what it holds: once every record with a held part is removed.
        let removed: Vec<bool> = state
            .conflicts
            .iter()
            .map(|conflict| {
                let mut held = conflict
                    .parts
                    .iter()
                    .filter(|part| part.role == Role::Held)
                    .peekable();
                held.peek().is_some()
                    && held.all(|part| state.is_removed(part.record_type, &part.record_id))
            })
            .collect();
        let mut removed = removed.into_iter();
        state.conflicts.retain(|_| !removed.next().unwrap_or(false));
        payments::removals(state);
        payments::out_of_range(state)?;
        stock::settle(state)?;
        resolutions::settle(state);
        access::settle(state, &usernames, &writes);
        Ok(())
    }

    /// A state holding only the built-in inventory, which every device has (research R10).
    fn new(connection: &Connection) -> Result<Self, AppError> {
        let mut state = Self::default();
        let mut statement = connection.prepare("SELECT name FROM pragma_table_info(?1, 'main')")?;
        for table in RECORD_TABLES {
            let columns = statement
                .query_map([table], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter(|column| column != "id" && !is_derived(table, column))
                .collect();
            state.columns.insert(table, columns);
        }
        let builtin = [
            ("name", BUILTIN_NAME),
            ("createdAt", BUILTIN_DATE),
            ("updatedAt", BUILTIN_DATE),
            ("currency", BUILTIN_CURRENCY),
        ]
        .into_iter()
        .map(|(column, value)| (column.to_owned(), SqlValue::Text(value.to_owned())))
        .collect();
        state.insert(("Inventory", BUILTIN_INVENTORY.to_owned()), builtin)?;
        state.devices = connection
            .prepare("SELECT deviceId, localId FROM Device")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(state)
    }

    /// Follows the money of the starting data through one change.
    fn follow_money(&mut self, start: bool, operations: &[Operation]) {
        let key = |record_type: &str, id: &str| match record_type {
            "Sale" => Some(("Sale", id.to_owned())),
            "Purchase" => Some(("Purchase", id.to_owned())),
            _ => None,
        };
        let paid_by = |payment: &PaymentOp| match (&payment.sale_id, &payment.purchase_id) {
            (Some(id), _) => Some(("Sale", id.clone())),
            (_, Some(id)) => Some(("Purchase", id.clone())),
            _ => None,
        };
        let mut touched = BTreeSet::new();
        let pay = |starting: &mut BTreeMap<Key, Money>, payment: &PaymentOp| {
            let key = paid_by(payment)?;
            let money = starting.get_mut(&key)?;
            money.cents = money.cents.saturating_add(payment.cents);
            Some(key)
        };
        for operation in operations {
            match operation {
                Operation::Create {
                    record_type,
                    id,
                    fields,
                } => {
                    if let Some(key) = key(record_type, id).filter(|_| start) {
                        let number = |field| fields.get(field).and_then(Json::as_f64);
                        let money = Money {
                            discount: number("discount").unwrap_or_default(),
                            remainder: number(PAID_REMAINDER).unwrap_or_default(),
                            ..Money::default()
                        };
                        self.starting.insert(key.clone(), money);
                        touched.insert(key);
                    }
                }
                Operation::Set {
                    record_type,
                    id,
                    fields,
                } => {
                    let Some(key) = key(record_type, id) else {
                        continue;
                    };
                    if let Some(money) = self.starting.get_mut(&key) {
                        if let Some(discount) = fields
                            .get("discount")
                            .and_then(|change| change.value.as_f64())
                        {
                            money.discount = discount;
                        }
                        touched.insert(key);
                    }
                }
                Operation::Items(items) => {
                    if let Some(key) = key(&items.record_type, &items.id) {
                        if let Some(money) = self.starting.get_mut(&key) {
                            money.total = items
                                .lines
                                .iter()
                                .map(|line| line.quantity as f64 * line.unit_price)
                                .sum();
                            touched.insert(key);
                        }
                    }
                    if let Some(payment) = &items.payment {
                        touched.extend(pay(&mut self.starting, payment));
                    }
                }
                Operation::Payment(payment) => touched.extend(pay(&mut self.starting, payment)),
                _ => {}
            }
        }
        // After the whole change: its lines and payments belong together.
        for key in touched {
            if let Some(money) = self.starting.get_mut(&key) {
                if start {
                    money.paid_at_start = money.paid();
                    money.out_at_start = money.out_of_range();
                } else if !money.out_of_range() {
                    money.been_in_range = true;
                }
            }
        }
    }

    fn insert(&mut self, key: Key, fields: BTreeMap<String, SqlValue>) -> Result<(), AppError> {
        if self.index.contains_key(&key) {
            return Err(invalid("a record is created twice"));
        }
        self.index.insert(key.clone(), self.records.len());
        self.records.push(Record { key, fields });
        Ok(())
    }

    fn record(&self, table: &'static str, id: &str) -> Option<&Record> {
        self.index
            .get(&(table, id.to_owned()))
            .and_then(|&position| self.records.get(position))
    }

    fn require(&self, table: &'static str, id: &str) -> Result<(), AppError> {
        self.record(table, id)
            .map(|_| ())
            .ok_or_else(|| invalid("an operation names an unknown record"))
    }

    /// Whether the record is deleted, itself or with a record that contains it.
    fn is_removed(&self, table: &'static str, id: &str) -> bool {
        if self.deleted.contains(&(table, id.to_owned())) {
            return true;
        }
        let Some((parent, column)) = parent_of(table) else {
            return false;
        };
        match self
            .record(table, id)
            .and_then(|record| record.fields.get(column))
        {
            Some(SqlValue::Text(parent_id)) => self.is_removed(parent, parent_id),
            _ => false,
        }
    }

    fn head(&mut self, record_id: &str, field: &str, write: (i64, i64)) {
        self.heads
            .insert((record_id.to_owned(), field.to_owned()), write);
    }

    fn fields(
        &self,
        table: &'static str,
        fields: impl IntoIterator<Item = (String, Json)>,
    ) -> Result<BTreeMap<String, SqlValue>, AppError> {
        fields
            .into_iter()
            .map(|(column, value)| {
                if !self
                    .columns
                    .get(table)
                    .is_some_and(|columns| columns.contains(&column))
                {
                    return Err(invalid("unknown field"));
                }
                Ok((column, sql_value(&value)?))
            })
            .collect()
    }

    fn movement(
        &mut self,
        movement: Movement,
        counted: bool,
        write: Write,
        position: usize,
    ) -> Result<(), AppError> {
        if self.affected.is_some() && self.record("ProductBatch", &movement.batch_id).is_none() {
            return Ok(());
        }
        self.require("ProductBatch", &movement.batch_id)?;
        let first = self.movement_index.get(&movement.id).copied();
        // The same row again counts once. Another one under its id is kept until it is known whether
        // both batches survive ([`Self::reusers`]).
        let mark = self.mark(&movement.id);
        if first.is_none_or(|first| {
            self.movements[first].movement != movement || self.movements[first].mark != mark
        }) {
            self.movement_index
                .entry(movement.id.clone())
                .or_insert(self.movements.len());
            let covering = movement.change > 0 && self.covers(&movement.batch_id);
            self.movements.push(Moved {
                movement,
                counted,
                held: false,
                write,
                position,
                mark,
                covering,
            });
        }
        Ok(())
    }

    /// Keeps the row of a movement, with nothing applied.
    fn hold_movement(&mut self, id: &str) {
        if let Some(&position) = self.movement_index.get(id) {
            self.movements[position].held = true;
        }
    }

    fn payment(&mut self, mut payment: PaymentOp, write: (i64, i64)) -> Result<(), AppError> {
        let (table, id) = match (&payment.sale_id, &payment.purchase_id) {
            (Some(id), None) => ("Sale", id.clone()),
            (None, Some(id)) => ("Purchase", id.clone()),
            _ => return Err(invalid("a payment needs one sale or purchase")),
        };
        if self.affected.is_some() && self.record(table, &id).is_none() {
            return Ok(());
        }
        self.require(table, &id)?;
        let lost = self.lost();
        if lost {
            self.held_payments.insert(payment.id.clone());
        }
        if let Some(replaces) = payment.replaces.take().filter(|_| !lost) {
            let step = self.step(&replaces);
            self.corrections
                .push(((table, id.clone()), step, write, Some(payment.id.clone())));
        }
        self.payment_writes
            .push(((table, id), write, payment.id.clone()));
        let first = self.payment_index.get(&payment.id).copied();
        let mark = self.mark(&payment.id);
        if first.is_none_or(|first| {
            self.payments[first] != payment || self.payment_marks[first] != mark
        }) {
            self.payment_index
                .entry(payment.id.clone())
                .or_insert(self.payments.len());
            self.reuse.payments.push(write);
            self.payments.push(payment);
            self.payment_marks.push(mark);
        }
        Ok(())
    }

    fn items(&mut self, items: Items, write: Write, position: usize) -> Result<(), AppError> {
        let table = match items.record_type.as_str() {
            "Sale" => "Sale",
            "Purchase" => "Purchase",
            _ => return Err(invalid("items of a record that has none")),
        };
        self.require(table, &items.id)?;
        for line in &items.lines {
            self.reuse
                .lines
                .entry(((table, items.id.clone()), line.id.clone()))
                .or_insert(position);
        }
        let value = UnitValue::new(items.lines, items.payment.as_ref());
        let edit = Edit {
            write,
            movements: items
                .movements
                .iter()
                .map(|movement| movement.id.clone())
                .collect(),
            correction: items
                .payment
                .as_ref()
                .filter(|payment| payment.replaces.is_some())
                .map(|payment| payment.id.clone()),
        };
        for movement in items.movements {
            self.movement(movement, true, write, position)?;
        }
        if let Some(payment) = items.payment {
            self.payment(payment, write)?;
        }
        if self.lost() {
            for movement in &edit.movements {
                self.hold_movement(movement);
            }
        }
        // A resolution creates no sale or purchase.
        let created = !self.resolving_v2() && items.replaces == Replaces::Writes(Vec::new());
        let replaced = self.replaced(&items.replaces);
        let key = (table, items.id);
        let unit = match self.unit_index.get(&key) {
            Some(&unit) => unit,
            None => {
                let created_with = if created {
                    UnitValue::new(value.lines.clone(), None)
                } else {
                    UnitValue::new(Vec::new(), None)
                };
                self.unit_index.insert(key.clone(), self.units.len());
                self.units.push((key, Vec::new()));
                self.unit_edits.push(Unit {
                    register: Register::new(created_with),
                    edits: Vec::new(),
                });
                self.units.len() - 1
            }
        };
        if !created {
            let unit = &mut self.unit_edits[unit];
            let seen = seen_by(&self.deletes, &self.positions, write);
            match self
                .resolutions
                .current
                .as_ref()
                .map(|current| current.lost)
            {
                Some(lost) => unit.register.resolve(value, write, seen, lost),
                None => unit.register.write(replaced, value, write, seen),
            }
            unit.edits.push(edit);
        }
        Ok(())
    }

    /// Gives every sale and purchase the lines that apply, and holds the movements and correction of
    /// every edit that is not on the applied branch (FR-022). Equal edits count once (FR-023).
    fn settle_units(&mut self) -> Result<(), AppError> {
        for (unit, settled) in std::mem::take(&mut self.unit_edits).into_iter().enumerate() {
            let key = self.units[unit].0.clone();
            self.units[unit].1 = settled.register.value().lines.clone();
            if let Some((_, write)) = settled.register.applied() {
                self.head(&key.1, ITEMS, write);
            }
            let path = settled.register.path();
            for edit in settled.edits {
                if path.contains(&edit.write) {
                    continue;
                }
                for movement in &edit.movements {
                    if let Some(&position) = self.movement_index.get(movement) {
                        self.movements[position].held = true;
                    }
                }
                self.held_payments.extend(edit.correction);
            }
            self.fork_conflicts(&key, "items", ConflictType::Items, &settled.register);
        }
        Ok(())
    }

    fn fork_conflicts<V: registers::Value>(
        &mut self,
        key: &Key,
        field: &str,
        conflict_type: ConflictType,
        register: &Register<V>,
    ) {
        let forks = register
            .forks(|later, earlier| seen_by(&self.deletes, &self.positions, later)(earlier));
        for fork in forks {
            let part = |(device, seq): Write, role| Part {
                device,
                seq,
                role,
                record_type: key.0,
                record_id: key.1.clone(),
            };
            let mut parts = BTreeSet::from([part(fork.applied, Role::Applied)]);
            parts.extend(fork.held.into_iter().map(|write| part(write, Role::Held)));
            self.conflicts.push(Found {
                conflict_type,
                scope_id: key.1.clone(),
                field: Some(field.to_owned()),
                fork: fork.point,
                units: None,
                parts,
            });
        }
    }

    /// Gives every written field the value that applies, and `FieldHead` the write that made it.
    fn settle_fields(&mut self) -> Result<(), AppError> {
        let written: Vec<(Key, String)> = self.registers.keys().cloned().collect();
        for (key, column) in written {
            if !self.index.contains_key(&key) {
                return Err(invalid("an operation names an unknown record"));
            }
            self.apply_register(&key, &column);
        }
        Ok(())
    }

    /// [`Self::settle_fields`] for one field, again after a write of it was barred.
    fn apply_register(&mut self, key: &Key, column: &str) {
        let Some(register) = self.registers.get(&(key.clone(), column.to_owned())) else {
            return;
        };
        let value = register.value().clone();
        let applied = register.applied().map(|(_, write)| write);
        match applied {
            Some(write) => self.head(&key.1, column, write),
            None => {
                self.heads.remove(&(key.1.clone(), column.to_owned()));
            }
        }
        if let Some(&position) = self.index.get(key) {
            self.records[position]
                .fields
                .insert(column.to_owned(), value);
        }
    }

    fn field_forks(&mut self) {
        for ((key, column), register) in std::mem::take(&mut self.registers) {
            self.fork_conflicts(&key, &column, ConflictType::Field, &register);
        }
    }

    /// The write that `replaces` names, when it is one of a change this database holds.
    fn replaced(&self, replaces: &Replaces) -> Option<(i64, i64)> {
        let Replaces::Write(WriteRef(device, seq)) = replaces else {
            return None;
        };
        let write = (*self.devices.get(device)?, i64::try_from(*seq).ok()?);
        Some(self.counting(write))
    }

    /// A `set`: each column is a register, but the latest `updatedAt` wins without a conflict.
    fn set(
        &mut self,
        table: &'static str,
        id: String,
        changes: BTreeMap<String, FieldChange>,
        write: (i64, i64),
    ) -> Result<(), AppError> {
        let key = (table, id);
        let position = *self
            .index
            .get(&key)
            .ok_or_else(|| invalid("an operation names an unknown record"))?;
        let values = self.fields(
            table,
            changes
                .iter()
                .map(|(column, change)| (column.clone(), change.value.clone())),
        )?;
        // Both maps have the same columns in the same order.
        let resolving = self
            .resolutions
            .current
            .as_ref()
            .map(|current| current.lost);
        for ((column, value), change) in values.into_iter().zip(changes.into_values()) {
            if column == "updatedAt" && resolving != Some(true) {
                self.head(&key.1, &column, write);
                self.records[position].fields.insert(column, value);
                continue;
            }
            let replaced = self.replaced(&change.replaces);
            let created_with = self.records[position]
                .fields
                .get(&column)
                .cloned()
                .unwrap_or(SqlValue::Null);
            let seen = seen_by(&self.deletes, &self.positions, write);
            let register = |register: &mut Register<SqlValue>, value| match resolving {
                Some(lost) => register.resolve(value, write, &seen, lost),
                None => register.write(replaced, value, write, &seen),
            };
            // A lost resolution claims nothing.
            if resolving != Some(true) {
                self.claims.write(
                    (&key, &column),
                    &created_with,
                    &value,
                    write,
                    replaced,
                    register,
                );
            }
            register(
                self.registers
                    .entry((key.clone(), column))
                    .or_insert_with(|| Register::new(created_with)),
                value,
            );
        }
        Ok(())
    }

    fn apply(
        &mut self,
        operation: Operation,
        write: (i64, i64),
        position: usize,
    ) -> Result<(), AppError> {
        match operation {
            Operation::Create {
                record_type,
                id,
                mut fields,
            } => {
                self.deletes.creates(position);
                let table = record_table(&record_type)?;
                self.reuse.created.insert((table, id.clone()), position);
                if matches!(table, "Sale" | "Purchase") {
                    if let Some(remainder) = fields.remove(PAID_REMAINDER) {
                        let remainder = remainder
                            .as_f64()
                            .ok_or_else(|| invalid("a paid remainder is not a number"))?;
                        self.remainders.insert(id.clone(), remainder);
                    }
                }
                let fields = self.fields(table, fields)?;
                self.insert((table, id), fields)?;
            }
            Operation::Set {
                record_type,
                id,
                fields,
            } => {
                let table = record_table(&record_type)?;
                self.set(table, id, fields, write)?;
            }
            Operation::Items(items) => self.items(items, write, position)?,
            Operation::Movement(MovementOp {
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
            }) => {
                let lost = self.lost();
                if let Some(replaces) = replaces.as_ref().filter(|_| !lost) {
                    let step = self.step(replaces);
                    self.counts
                        .push((batch_id.clone(), step, write, Some(id.clone())));
                }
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
                let id = movement.id.clone();
                self.movement(movement, true, write, position)?;
                if lost {
                    self.hold_movement(&id);
                }
            }
            Operation::Payment(payment) => self.payment(payment, write)?,
            Operation::Delete(delete) => {
                let table = record_table(&delete.record_type)?;
                self.require(table, &delete.id)?;
                let movements: Vec<String> = delete
                    .movements
                    .iter()
                    .map(|movement| movement.id.clone())
                    .collect();
                for movement in delete.movements {
                    self.movement(movement, true, write, position)?;
                }
                if self.lost() {
                    for movement in &movements {
                        self.hold_movement(movement);
                    }
                } else {
                    self.deletes
                        .delete((table, delete.id), position, write, movements);
                }
            }
            Operation::Baseline(baseline) => {
                for movement in baseline.movements {
                    self.movement(movement, false, write, position)?;
                }
                self.require("ProductBatch", &baseline.batch_id)?;
                // Set, not added: a long history repeats the whole quantity in several changes.
                self.baselines.insert(baseline.batch_id, baseline.quantity);
            }
            Operation::Resolve(_) => return Err(invalid("a resolution inside a resolution")),
        }
        Ok(())
    }
}
