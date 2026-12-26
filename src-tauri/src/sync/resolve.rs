//! Previews and saves one decision about a conflict (spec 012, research R6): the only maker of version
//! 2 resolutions.
//!
//! The effects of a choice run the normal write functions inside a savepoint. What they wrote becomes
//! the operations of the resolution, the savepoint is undone, and the change is written and replayed.
//! A preview drops the transaction there, so what it shows is what a save gives.
//!
//! `shown` is part of the change, its figures exist only after the replay, and a stored change can't be
//! altered (the `change_no_update` and `change_no_delete` triggers). So the preview keeps what it would
//! write, and a save writes that and replays once. When the figures then differ from it, or nothing was
//! kept, the save undoes the write and makes it again with the right ones: two replays. A dispute and
//! answers to a choice's problems stage a part of the decision first, which adds replays to both.
//!
//! A **token** is `<seen>` for what the dialog shows of a conflict, and `<seen>.<result>` after a
//! preview, where `result` covers the choice and its figures.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Mutex;

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value as Json};

use crate::conflicts::view::current_name;
use crate::conflicts::{
    choices, ChoiceOption, ChoiceTarget, DeleteCount, FigureChange, LineValue, Problem,
    ProblemCode, SideValue,
};
use crate::error::{AppError, ErrorCode};
use crate::ledger;
use crate::sync::actor::{acting_user, Actor};
use crate::sync::capture::{before_row, current_row, PendingRow};
use crate::sync::compose::{replaces, to_json, COUNT_CORRECTION, ITEMS, PAID_CORRECTION};
use crate::sync::conflicts::{self, hash, Conflict, ConflictType, NEEDS_REVIEW, OPEN};
use crate::sync::format::v2::{self, canonical_json, decision_key, derived_id, renamed};
use crate::sync::format::{Change, Operation, Replaces, Touch, WriteRef};
use crate::sync::replay::permission;
use crate::sync::transaction::LoggedTransaction;
use crate::sync::validate;

/// The largest `shown` (contracts/resolution-format.md).
const MAX_SHOWN_BYTES: usize = 256 * 1024;

/// How many originals a dispute is followed through (the format's limit).
const MAX_ORIGINALS: usize = 8;

/// What the latest previews would write as `shown`, each under its conflict and token. Only a hint: a
/// save compares it with the figures of its own replay.
static PREVIEWED: Mutex<VecDeque<(String, v2::Shown)>> = Mutex::new(VecDeque::new());

/// How many previews are kept: each is at most [`MAX_SHOWN_BYTES`].
const MAX_PREVIEWED: usize = 16;

fn previewed(key: &str) -> Option<v2::Shown> {
    let kept = PREVIEWED.lock().ok()?;
    kept.iter()
        .find(|one| one.0 == key)
        .map(|one| one.1.clone())
}

fn keep_previewed(key: String, shown: v2::Shown) {
    if let Ok(mut kept) = PREVIEWED.lock() {
        kept.retain(|one| one.0 != key);
        if kept.len() >= MAX_PREVIEWED {
            kept.pop_front();
        }
        kept.push_back((key, shown));
    }
}

/// The record types a delete can take with it.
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

/// Whether the steps end by rolling back or by committing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Preview,
    Save,
}

/// What the effects of a choice work in.
pub struct Context<'a, 'c> {
    pub transaction: &'a LoggedTransaction<'c>,
    pub conflict: &'a Conflict,
    /// The deciding user, with the role they have now.
    pub actor: &'a Actor,
    /// Whether the disputed decisions are set aside under what has been written since.
    aside: Cell<bool>,
}

impl Context<'_, '_> {
    /// Applies `ops` as a part of the decision `choice` and replays, so that normal writes can follow
    /// on the data it gives (R6): choosing a side whose problems are then answered.
    /// [`run`] undoes it with the rest of the effects.
    pub fn stage(&self, choice: v2::Choice, ops: Vec<v2::Op>) -> Result<(), AppError> {
        // A staged decision on a dispute sets the disputed ones aside itself, and a second staged
        // change cannot lie on top of the first one.
        if self.aside.replace(false) {
            self.transaction
                .execute_batch("ROLLBACK TO resolve_unset")?;
        }
        let subject = Subject::load(self.transaction, &self.conflict.id)?;
        let mut effects = Effects::new(choice);
        effects.direct = ops;
        let resolution = build(
            self.transaction,
            &subject,
            &effects,
            Vec::new(),
            &crate::sync::compose::Extras::new(),
            &Applied::new(),
        )?;
        // Half of a decision need not pass the checks, so it names what it writes itself.
        let mut touches = Vec::new();
        if subject.about.original.is_some() {
            for part in &subject.conflict.parts {
                let seq = u64::try_from(part.seq)
                    .map_err(|_| AppError::internal("a change seq is out of range"))?;
                touches.extend(touches_of(
                    self.transaction,
                    &WriteRef(part.device_id.clone(), seq),
                )?);
            }
        }
        for op in &effects.direct {
            match op {
                v2::Op::Pick {
                    record_type, id, ..
                } => touches.push(Touch(record_type.clone(), id.clone(), "write".to_owned())),
                v2::Op::Adopt { write } => touches.extend(touches_of(self.transaction, write)?),
                _ => {}
            }
        }
        touches.sort_by(|a, b| (&a.0, &a.1, &a.2).cmp(&(&b.0, &b.1, &b.2)));
        touches.dedup_by(|a, b| (&a.0, &a.1, &a.2) == (&b.0, &b.1, &b.2));
        let body = body(resolution.resolve)?;
        let change = self.transaction.draft(v2::VERSION, body, touches)?;
        self.transaction.stage_resolution(&change)
    }

    /// For a new decision on a dispute (format contract: all earlier decisions stop counting): the
    /// data without the disputed ones, so that the choice is offered and made on what it will apply
    /// to. Does nothing for any other conflict.
    pub fn set_aside(&self) -> Result<(), AppError> {
        if is_open_dispute(self.conflict) {
            self.transaction.execute_batch("SAVEPOINT resolve_unset")?;
            self.stage(v2::Choice::Keep {}, Vec::new())?;
            // [`run`] comes back to this, so that it sets them aside only once.
            self.transaction.execute_batch("SAVEPOINT resolve_kept")?;
            self.aside.set(true);
        }
        Ok(())
    }

    /// Reads what `read` reads with the disputed decisions set aside, and puts them back.
    fn on_set_aside<T>(&self, read: impl FnOnce() -> Result<T, AppError>) -> Result<T, AppError> {
        if !is_open_dispute(self.conflict) {
            return read();
        }
        self.transaction.execute_batch("SAVEPOINT resolve_aside")?;
        let found = self.set_aside().and_then(|()| read());
        self.transaction
            .execute_batch("ROLLBACK TO resolve_aside; RELEASE resolve_aside")?;
        found
    }
}

fn is_open_dispute(conflict: &Conflict) -> bool {
    conflict.conflict_type == ConflictType::Resolution.as_str() && conflict.state == OPEN
}

/// Reads with `read` the data a choice of `conflict` applies to: for an open dispute, that without
/// the disputed decisions.
pub fn on_data_to_decide<T>(
    connection: &Connection,
    actor: &Actor,
    conflict: &Conflict,
    read: impl FnOnce() -> Result<T, AppError>,
) -> Result<T, AppError> {
    if !is_open_dispute(conflict) {
        return read();
    }
    let transaction = LoggedTransaction::begin(connection, actor)?;
    // Dropping the transaction puts everything back. It holds `connection`, which `read` uses.
    Context {
        transaction: &transaction,
        conflict,
        actor,
        aside: Cell::new(false),
    }
    .on_set_aside(read)
}

/// The choices a dialog shows for `conflict`, which [`run`] accepts.
pub fn offered(
    connection: &Connection,
    actor: &Actor,
    conflict: &Conflict,
) -> Result<Vec<ChoiceOption>, AppError> {
    on_data_to_decide(connection, actor, conflict, || {
        choices::options(connection, conflict, actor)
    })
}

/// What the stored change `write` touches.
fn touches_of(connection: &Connection, write: &WriteRef) -> Result<Vec<Touch>, AppError> {
    let seq =
        i64::try_from(write.1).map_err(|_| AppError::internal("a change seq is too large"))?;
    let payload: Vec<u8> = connection.query_row(
        "SELECT c.payload FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE d.deviceId = ?1 AND c.seq = ?2",
        params![write.0, seq],
        |row| row.get(0),
    )?;
    let change = Change::from_stored(&payload)
        .map_err(|_| AppError::internal("a stored change cannot be read"))?;
    Ok(change.envelope.touches)
}

fn body(resolve: v2::Resolve) -> Result<Json, AppError> {
    serde_json::to_value(v2::Body {
        ops: vec![v2::Top::Resolve(Box::new(resolve))],
    })
    .map_err(|error| AppError::internal(error.to_string()))
}

/// The value of one column of a record as a change writes it. `table` and `column` are names from the
/// code, never from the user.
pub(crate) fn column_value(
    connection: &Connection,
    table: &str,
    id: &str,
    column: &str,
) -> Result<Json, AppError> {
    let value: SqlValue = connection
        .query_row(
            &format!("SELECT \"{column}\" FROM \"{table}\" WHERE id = ?1"),
            [id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    to_json(&value)
}

/// A field the choice writes, also when its value does not change.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldSet {
    pub record_type: String,
    pub id: String,
    pub field: String,
    pub value: Json,
}

/// What a choice did, beside the rows it wrote.
#[derive(Debug)]
pub struct Effects {
    pub choice: v2::Choice,
    /// Batch to the missing units seen.
    pub covers: BTreeMap<String, i64>,
    /// The only fields the resolution sets, in order.
    pub sets: Vec<FieldSet>,
    /// `pick`, `restore` and `adopt`, which no normal write expresses.
    pub direct: Vec<v2::Op>,
    pub problems: Vec<ledger::Problem>,
}

impl Effects {
    pub fn new(choice: v2::Choice) -> Self {
        Self {
            choice,
            covers: BTreeMap::new(),
            sets: Vec::new(),
            direct: Vec::new(),
            problems: Vec::new(),
        }
    }
}

/// What a preview shows, or a save did.
#[derive(Debug)]
pub struct Outcome {
    /// What a save of this choice sends.
    pub token: String,
    pub changes: Vec<FigureChange>,
    pub deletes: Vec<DeleteCount>,
    pub removed_payments: f64,
    pub problems: Vec<Problem>,
    /// The history entry of a saved decision.
    pub entry: Option<String>,
}

/// The token of what a conflict's dialog shows (FR-027).
pub fn token(connection: &Connection, actor: &Actor, id: &str) -> Result<String, AppError> {
    let subject = Subject::load(connection, id)?;
    seen_token(connection, actor, &subject)
}

/// What a conflict is about, with its records as they are now: what the dialog shows of it, and a
/// part of what its token holds.
pub(crate) struct Current {
    /// For a dispute, the type and field of the original it began with.
    pub conflict_type: String,
    pub field: Option<String>,
    pub record_type: String,
    pub record_id: String,
    /// The records that exist: type, id, title and fields. A password has no value.
    pub records: Vec<CurrentRecord>,
}

pub(crate) struct CurrentRecord {
    pub record_type: String,
    pub record_id: String,
    pub title: String,
    pub fields: Vec<(String, Option<SideValue>)>,
}

pub(crate) fn current(connection: &Connection, id: &str) -> Result<Current, AppError> {
    let subject = Subject::load(connection, id)?;
    let records = figures(connection, &sides_records(&subject))?
        .into_iter()
        .filter(|one| !one.fields.is_empty())
        .map(|one| CurrentRecord {
            record_type: one.record.0,
            record_id: one.record.1,
            title: one.title,
            fields: one
                .fields
                .into_iter()
                .map(|figure| (figure.field, figure.value))
                .collect(),
        })
        .collect();
    let mut innermost = &subject.about;
    while let Some(original) = &innermost.original {
        innermost = original;
    }
    Ok(Current {
        conflict_type: innermost.conflict_type.clone(),
        field: innermost.field.clone(),
        record_type: subject.about.record_type.clone(),
        record_id: subject.about.id.clone(),
        records,
    })
}

/// The units of `batch` that `parts` cover: those that a `reduce` or `cancel` returns, and those
/// that `handed_over` and `other_batch` cover exactly.
pub(crate) fn covered_units<'a>(
    connection: &Connection,
    batch: &str,
    parts: impl IntoIterator<Item = &'a v2::Cover>,
) -> Result<(i64, i64), AppError> {
    let (mut returned, mut exact) = (0_i64, 0_i64);
    for part in parts {
        match part {
            v2::Cover::HandedOver { batch_id, units }
            | v2::Cover::OtherBatch {
                batch_id, units, ..
            } if batch_id == batch => exact = exact.saturating_add(*units),
            v2::Cover::Reduce {
                batch_id, units, ..
            } if batch_id == batch => returned = returned.saturating_add(*units),
            v2::Cover::Cancel { sale_id } => {
                let sold: i64 = connection.query_row(
                    "SELECT COALESCE(SUM(quantity), 0) FROM SaleItem
                     WHERE saleId = ?1 AND batchId = ?2",
                    params![sale_id, batch],
                    |row| row.get(0),
                )?;
                returned = returned.saturating_add(sold);
            }
            _ => {}
        }
    }
    Ok((returned, exact))
}

/// Steps 1 to 6 of R6.
pub fn run(
    connection: &Connection,
    actor: &Actor,
    id: &str,
    token: &str,
    mode: Mode,
    effects: impl FnOnce(&Context<'_, '_>) -> Result<Effects, AppError>,
) -> Result<Outcome, AppError> {
    let transaction = LoggedTransaction::begin(connection, actor)?;
    // The role the user has now, not the one they signed in with.
    let actor = acting_user(&transaction, &actor.id)?;
    let subject = Subject::load(&transaction, id)?;
    subject.check(&actor)?;
    let seen = seen_token(&transaction, &actor, &subject)?;
    let (given_seen, given_result) = match token.split_once('.') {
        Some((seen, result)) => (seen, Some(result)),
        None => (token, None),
    };
    if given_seen != seen || (mode == Mode::Save && given_result.is_none()) {
        return Err(AppError::new(ErrorCode::ConflictChanged));
    }

    start_effects(&transaction)?;
    let context = Context {
        transaction: &transaction,
        conflict: &subject.conflict,
        actor: &actor,
        aside: Cell::new(false),
    };
    let effects = effects(&context)?;
    let (rows, composed, extras) = transaction.composed_resolution(id)?;
    let mut gone = Gone::read(&transaction, &rows, &composed.ops)?;

    // Both checks and `applied` are judged on the data that the decision applies to: `adopt` and
    // `confirm` on what is, a new decision on a dispute on that without the disputed ones. What the
    // effects wrote is now in `composed`.
    let new_on_dispute = is_open_dispute(&subject.conflict)
        && !matches!(
            effects.choice,
            v2::Choice::Adopt { .. } | v2::Choice::Confirm { .. }
        );
    if context.aside.get() {
        transaction.execute_batch("ROLLBACK TO resolve_kept")?;
    } else {
        undo_effects(&transaction)?;
        if new_on_dispute {
            context.set_aside()?;
        }
    }
    check_offered(&transaction, &actor, &subject.conflict, &effects.choice)?;
    check_cover(&transaction, &effects)?;
    // A new decision on a dispute was made on other data than what is here, so it also replaces
    // what applied there: the lines it worked its movements out from are among those of that write.
    let applied = if new_on_dispute {
        applied_writes(&transaction, &effects.sets, &composed.ops)?
    } else {
        Applied::new()
    };
    // Back to the data as it is.
    undo_effects(&transaction)?;

    // What `adopt` takes away, and what goes because the disputed decisions stop counting, is in no
    // effect, only in what the replay does.
    let replayed = match &effects.choice {
        v2::Choice::Adopt { write, .. } => {
            let mut named = deleted_by(&composed.ops);
            named.extend(decided_deletes(&transaction, write, 0)?);
            Some(named)
        }
        _ if is_open_dispute(&subject.conflict) => Some(deleted_by(&composed.ops)),
        _ => None,
    };
    // Read now: a record the replay deletes has no name afterwards.
    let resolution = build(
        &transaction,
        &subject,
        &effects,
        composed.ops,
        &extras,
        &applied,
    )?;
    // As it is recorded: what a new line made has its final ID here.
    let choice = &resolution.resolve.choice;
    let named = named_records(&transaction, &subject, choice)?;
    let mut names = BTreeMap::new();
    add_names(&transaction, &named, &mut names)?;

    let open_before = open_conflicts(&transaction)?;
    let present = Present::read(&transaction)?;
    let kept = match mode {
        Mode::Save => previewed(&format!("{id}:{token}")),
        Mode::Preview => None,
    };
    let first = kept.clone().unwrap_or_else(|| v2::Shown {
        deletes: gone.deletes.clone(),
        ..v2::Shown::default()
    });
    let change = resolution.draft(&transaction, first)?;
    let records = records_of(&transaction, &subject, &change)?;
    let before = figures(&transaction, &records)?;
    transaction.apply_resolution(&change, &resolution.heads)?;
    check_allowed(&transaction, &change)?;
    if let Some(named) = &replayed {
        gone = Gone::between(&present, &Present::read(&transaction)?, named)?;
    }
    add_names(&transaction, &named, &mut names)?;

    let after = figures(&transaction, &records)?;
    let changes = changes(&before, &after);
    let mut problems = effects.problems.clone();
    problems.extend(new_problems(&transaction, id, &open_before, &present)?);
    let problems = shown_problems(&transaction, problems, &subject.conflict.scope_id)?;
    let result = result_token(choice, &effects.sets, &changes, &gone, &problems)?;
    let mut shown = v2::Shown {
        deletes: gone.deletes.clone(),
        ..v2::Shown::default()
    };
    fill(&mut shown, &changes, &before, &after, &names)?;

    let mut entry = None;
    if mode == Mode::Save {
        if !problems.is_empty() {
            return Err(AppError::new(ErrorCode::ChoiceIncomplete));
        }
        if given_result != Some(result.as_str()) {
            return Err(AppError::new(ErrorCode::ConflictChanged));
        }
        let change = if kept.as_ref() == Some(&shown) {
            change
        } else {
            undo_effects(&transaction)?;
            let change = resolution.draft(&transaction, shown)?;
            transaction.apply_resolution(&change, &resolution.heads)?;
            change
        };
        entry = Some(format!(
            "{}:{}",
            change.envelope.device, change.envelope.seq
        ));
        transaction.commit_applied()?;
    } else {
        keep_previewed(format!("{id}:{seen}.{result}"), shown);
    }

    Ok(Outcome {
        token: format!("{seen}.{result}"),
        changes,
        deletes: gone
            .deletes
            .iter()
            .map(|one| {
                Ok(DeleteCount {
                    record_type: one.record_type.clone(),
                    count: u32::try_from(one.count)
                        .map_err(|_| AppError::internal("a count is out of range"))?,
                })
            })
            .collect::<Result<_, AppError>>()?,
        removed_payments: gone.removed_payments,
        problems,
        entry,
    })
}

/// The savepoint that undoes the effects, and later the first write of the resolution.
fn start_effects(transaction: &LoggedTransaction<'_>) -> Result<(), AppError> {
    transaction.execute_batch("SAVEPOINT resolve_effects")?;
    Ok(())
}

fn undo_effects(transaction: &LoggedTransaction<'_>) -> Result<(), AppError> {
    transaction.execute_batch("ROLLBACK TO resolve_effects")?;
    Ok(())
}

/// The conflict being decided.
struct Subject {
    conflict: Conflict,
    about: v2::About,
}

impl Subject {
    /// `CONFLICT_CLOSED` for one that closed by itself, which leaves only a note.
    fn load(connection: &Connection, id: &str) -> Result<Self, AppError> {
        let exists: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM Conflict WHERE id = ?1)",
            [id],
            |row| row.get(0),
        )?;
        if !exists {
            let noted: bool = connection.query_row(
                "SELECT EXISTS (SELECT 1 FROM ConflictNote WHERE conflictId = ?1)",
                [id],
                |row| row.get(0),
            )?;
            return Err(AppError::new(if noted {
                ErrorCode::ConflictClosed
            } else {
                ErrorCode::NotFound
            }));
        }
        Ok(Self {
            conflict: conflicts::conflict(connection, id)?,
            about: about(connection, id, 0)?,
        })
    }

    /// Visible, unresolved and the user's to decide.
    fn check(&self, actor: &Actor) -> Result<(), AppError> {
        let mut innermost = &self.about;
        while let Some(original) = &innermost.original {
            innermost = original;
        }
        let original = self
            .about
            .original
            .is_some()
            .then_some((innermost.conflict_type.as_str(), innermost.field.as_deref()));
        let class = permission::class(
            &self.about.conflict_type,
            &self.about.record_type,
            self.about.field.as_deref(),
            original,
        );
        if !class.visible_to(actor.is_admin) {
            return Err(AppError::new(ErrorCode::NotFound));
        }
        if self.conflict.state != OPEN && self.conflict.state != NEEDS_REVIEW {
            return Err(AppError::new(ErrorCode::ConflictClosed));
        }
        if !class.resolvable_by(actor.is_admin) {
            return Err(AppError::new(ErrorCode::ResolutionNotAllowed));
        }
        Ok(())
    }
}

/// The `about` of a stored conflict, with those of the originals of a dispute.
fn about(connection: &Connection, id: &str, depth: usize) -> Result<v2::About, AppError> {
    let (mut about, original): (v2::About, Option<(String, String, Option<String>)>) = connection
        .query_row(
        "SELECT type, recordType, scopeId, field, fork, originalId, originalType, originalField
             FROM Conflict WHERE id = ?1",
        [id],
        |row| {
            let about = v2::About {
                conflict_type: row.get(0)?,
                record_type: row.get(1)?,
                id: row.get(2)?,
                field: row.get(3)?,
                fork: row.get(4)?,
                original: None,
            };
            let original = match (row.get(5)?, row.get(6)?) {
                (Some(id), Some(kind)) => Some((id, kind, row.get(7)?)),
                _ => None,
            };
            Ok((about, original))
        },
    )?;
    if let Some((original_id, kind, field)) = original {
        let stored: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM Conflict WHERE id = ?1)",
            [&original_id],
            |row| row.get(0),
        )?;
        let original = if stored && depth < MAX_ORIGINALS {
            self::about(connection, &original_id, depth + 1)?
        } else {
            v2::About {
                conflict_type: kind,
                record_type: about.record_type.clone(),
                id: about.id.clone(),
                field,
                fork: String::new(),
                original: None,
            }
        };
        about.original = Some(Box::new(original));
    }
    Ok(about)
}

/// A record by type and id.
type Record = (String, String);

/// One field of a record as it is now.
#[derive(Debug)]
struct Figure {
    field: String,
    /// What is shown; `None` for a password.
    value: Option<SideValue>,
    /// What tells whether it changed.
    compare: String,
    /// What the token holds of it. Never a password hash, which differs each time one is made.
    token: String,
}

#[derive(Debug)]
struct Figures {
    record: Record,
    title: String,
    /// Empty when the record is gone.
    fields: Vec<Figure>,
}

fn figures(connection: &Connection, records: &[Record]) -> Result<Vec<Figures>, AppError> {
    records
        .iter()
        .map(|record| {
            let (record_type, id) = (record.0.as_str(), record.1.as_str());
            Ok(Figures {
                record: record.clone(),
                title: current_name(connection, record_type, id)?.unwrap_or_default(),
                fields: fields(connection, record_type, id)?,
            })
        })
        .collect()
}

fn figure(field: &str, value: SideValue, extra: &str) -> Result<Figure, AppError> {
    let text = serde_json::to_string(&value)
        .map_err(|_| AppError::internal("a figure cannot be written"))?;
    let compare = format!("{text}{extra}");
    Ok(Figure {
        field: field.to_owned(),
        value: Some(value),
        token: compare.clone(),
        compare,
    })
}

fn fields(connection: &Connection, record_type: &str, id: &str) -> Result<Vec<Figure>, AppError> {
    let Some(table) = RECORD_TYPES.into_iter().find(|one| *one == record_type) else {
        return Ok(Vec::new());
    };
    let mut statement = connection.prepare(&format!("SELECT * FROM \"{table}\" WHERE id = ?1"))?;
    let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let row: Option<Vec<SqlValue>> = statement
        .query_row([id], |row| {
            (0..columns.len()).map(|at| row.get(at)).collect()
        })
        .optional()?;
    let Some(row) = row else {
        return Ok(Vec::new());
    };
    let mut fields = Vec::new();
    let mut discount = 0.0;
    for (column, value) in columns.iter().zip(row) {
        if matches!(column.as_str(), "id" | "createdAt" | "updatedAt") {
            continue;
        }
        if table == "User" && column == "password" {
            let head: Option<String> = connection
                .query_row(
                    "SELECT device || ':' || seq FROM FieldHead
                     WHERE recordId = ?1 AND field = 'password'",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            fields.push(Figure {
                field: column.clone(),
                value: None,
                compare: match value {
                    SqlValue::Text(hash) => hash,
                    _ => String::new(),
                },
                token: head.unwrap_or_default(),
            });
            continue;
        }
        let value = match value {
            SqlValue::Integer(number) => SideValue::Number {
                // Stock and flags, far below 2^53.
                value: number as f64,
            },
            SqlValue::Real(number) => SideValue::Number { value: number },
            SqlValue::Text(text) => SideValue::Text { value: Some(text) },
            SqlValue::Null | SqlValue::Blob(_) => SideValue::Text { value: None },
        };
        if let ("discount", SideValue::Number { value }) = (column.as_str(), &value) {
            discount = *value;
        }
        fields.push(figure(column, value, "")?);
    }
    if matches!(table, "Sale" | "Purchase") {
        let mut lines = connection
            .prepare(&format!(
                "SELECT COALESCE(p.name, ''), i.quantity, i.unitPrice, i.batchId
                 FROM \"{table}Item\" i LEFT JOIN Product p ON p.id = i.productId
                 WHERE i.\"{}Id\" = ?1",
                table.to_ascii_lowercase()
            ))?
            .query_map([id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i32>(1)?,
                    row.get::<_, f64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        lines.sort_by(|a, b| {
            (&a.0, &a.3, a.1)
                .cmp(&(&b.0, &b.3, b.1))
                .then(a.2.total_cmp(&b.2))
        });
        let total: f64 = lines
            .iter()
            .map(|line| f64::from(line.1) * line.2)
            .sum::<f64>()
            - discount;
        // The batches tell a line that moved from one that did not.
        let batches: Vec<&str> = lines.iter().map(|line| line.3.as_str()).collect();
        let batches = batches.join(",");
        let lines = lines
            .iter()
            .map(|line| LineValue {
                product_name: line.0.clone(),
                quantity: line.1,
                unit_price: line.2,
            })
            .collect();
        let items = SideValue::Lines {
            lines,
            discount: Some(discount),
        };
        fields.push(figure(ITEMS, items, &batches)?);
        fields.push(figure("total", SideValue::Number { value: total }, "")?);
    }
    Ok(fields)
}

/// The fields that differ, in the order of the records.
fn changes(before: &[Figures], after: &[Figures]) -> Vec<FigureChange> {
    let mut changes = Vec::new();
    for (old, new) in before.iter().zip(after) {
        let mut names: Vec<&str> = old.fields.iter().map(|one| one.field.as_str()).collect();
        names.extend(
            new.fields
                .iter()
                .map(|one| one.field.as_str())
                .filter(|field| old.fields.iter().all(|one| one.field != *field)),
        );
        for field in names {
            let was = old.fields.iter().find(|one| one.field == field);
            let is = new.fields.iter().find(|one| one.field == field);
            if was.map(|one| &one.compare) == is.map(|one| &one.compare) {
                continue;
            }
            changes.push(FigureChange {
                record_type: old.record.0.clone(),
                record_id: old.record.1.clone(),
                title: if new.title.is_empty() {
                    old.title.clone()
                } else {
                    new.title.clone()
                },
                field: field.to_owned(),
                before: was.and_then(|one| one.value.clone()),
                after: is.and_then(|one| one.value.clone()),
            });
        }
    }
    changes
}

/// Fills `shown` with the names and changes, leaving entries out from the end until it is small enough.
/// The first records are the conflict's own, so they stay longest.
fn fill(
    shown: &mut v2::Shown,
    changes: &[FigureChange],
    before: &[Figures],
    after: &[Figures],
    named: &BTreeMap<String, String>,
) -> Result<(), AppError> {
    let mut titles: BTreeMap<&str, &str> = BTreeMap::new();
    for figures in before.iter().chain(after) {
        if !figures.title.is_empty() {
            titles.insert(&figures.record.1, &figures.title);
        }
    }
    let entries: Vec<Json> = changes
        .iter()
        .map(|change| {
            json!({
                "recordType": change.record_type, "recordId": change.record_id,
                "field": change.field, "before": change.before, "after": change.after,
            })
        })
        .collect();
    // The names that are always kept, and those of the first `kept` entries: of their records, and of
    // records their values name.
    let with = |kept: usize, always: &BTreeMap<String, String>| -> Result<v2::Shown, AppError> {
        let mut names: BTreeMap<String, Json> = always
            .iter()
            .map(|(id, name)| (id.clone(), Json::from(name.as_str())))
            .collect();
        for change in &changes[..kept] {
            let mut ids = vec![change.record_id.as_str()];
            if change.field.ends_with("Id") {
                for value in [&change.before, &change.after] {
                    if let Some(SideValue::Text { value: Some(id) }) = value {
                        ids.push(id);
                    }
                }
            }
            for id in ids {
                if let Some(title) = titles.get(id) {
                    names.insert(id.to_owned(), Json::from(*title));
                }
            }
        }
        Ok(v2::Shown {
            names,
            changes: entries[..kept].to_vec(),
            deletes: shown.deletes.clone(),
            cut: u64::try_from(changes.len() - kept)
                .map_err(|_| AppError::internal("a count is out of range"))?,
        })
    };
    let fits = |one: &v2::Shown| -> Result<bool, AppError> {
        let value =
            serde_json::to_value(one).map_err(|_| AppError::internal("shown cannot be written"))?;
        Ok(canonical_json(&value).len() <= MAX_SHOWN_BYTES)
    };
    // So many names that they alone are too large are left out: a size never stops a save.
    let none = BTreeMap::new();
    let always = if fits(&with(0, named)?)? {
        named
    } else {
        &none
    };
    // The most entries that fit.
    let (mut low, mut high) = (0, changes.len());
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if fits(&with(middle, always)?)? {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    *shown = with(low, always)?;
    Ok(())
}

/// What the effects deleted.
struct Gone {
    /// How many records of each type went with a delete, the named ones aside.
    deletes: Vec<v2::DeleteCount>,
    /// The paid amount of the sales and purchases deleted.
    removed_payments: f64,
}

impl Gone {
    /// What a replay took away: `named` are the records it deletes by name, which are not counted.
    fn between(
        before: &Present,
        after: &Present,
        named: &BTreeSet<Record>,
    ) -> Result<Self, AppError> {
        let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
        let mut removed_payments = 0.0;
        for ((table, id), paid) in &before.records {
            if after.records.contains_key(&(*table, id.clone())) {
                continue;
            }
            removed_payments += paid;
            if !named.contains(&((*table).to_owned(), id.clone())) {
                *counts.entry(table).or_default() += 1;
            }
        }
        // The payments removed from a sale or purchase that stays.
        for (entry, (record, cents)) in &after.removals {
            let stays = ["Sale", "Purchase"]
                .iter()
                .any(|table| after.records.contains_key(&(*table, record.clone())));
            if stays && !before.removals.contains_key(entry) {
                removed_payments += cents.unsigned_abs() as f64 / 100.0;
            }
        }
        Ok(Self {
            deletes: delete_counts(counts),
            removed_payments,
        })
    }

    fn read(
        connection: &Connection,
        rows: &[PendingRow],
        operations: &[Operation],
    ) -> Result<Self, AppError> {
        let named: BTreeSet<(&str, &str)> = operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::Delete(delete) => {
                    Some((delete.record_type.as_str(), delete.id.as_str()))
                }
                _ => None,
            })
            .collect();
        let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
        let mut removed_payments = 0.0;
        for row in rows {
            if row.inserted
                || !RECORD_TYPES.contains(&row.table)
                || current_row(connection, row.table, &row.id)?.is_some()
            {
                continue;
            }
            if matches!(row.table, "Sale" | "Purchase") {
                let old = before_row(connection, row.table, &row.id)?;
                match old.as_ref().and_then(|old| old.get("paidAmount")) {
                    Some(SqlValue::Real(paid)) => removed_payments += paid,
                    Some(SqlValue::Integer(paid)) => removed_payments += *paid as f64,
                    _ => {}
                }
            }
            if !named.contains(&(row.table, row.id.as_str())) {
                *counts.entry(row.table).or_default() += 1;
            }
        }
        Ok(Self {
            deletes: delete_counts(counts),
            removed_payments,
        })
    }
}

fn delete_counts(counts: BTreeMap<&str, u64>) -> Vec<v2::DeleteCount> {
    counts
        .into_iter()
        .map(|(record_type, count)| v2::DeleteCount {
            record_type: record_type.to_owned(),
            count,
        })
        .collect()
}

/// The records there are, the paid amount of each sale and purchase, and the payment removals that
/// count.
struct Present {
    records: BTreeMap<(&'static str, String), f64>,
    /// Removing entry to the sale or purchase it is of and the amount it removes, in cents.
    removals: BTreeMap<String, (String, i64)>,
}

impl Present {
    fn read(connection: &Connection) -> Result<Self, AppError> {
        let mut records = BTreeMap::new();
        for table in RECORD_TYPES {
            let paid = if matches!(table, "Sale" | "Purchase") {
                "paidAmount"
            } else {
                "0.0"
            };
            let mut statement =
                connection.prepare(&format!("SELECT id, {paid} FROM \"{table}\""))?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            for row in rows {
                let (id, paid): (String, f64) = row?;
                records.insert((table, id), paid);
            }
        }
        let removals = connection
            .prepare(
                "SELECT p.id, COALESCE(p.saleId, p.purchaseId), p.amountCents FROM Payment p
                 LEFT JOIN AppliedAmount a ON a.recordId = p.id
                 WHERE p.purpose = 'removed' AND COALESCE(a.held, 0) = 0",
            )?
            .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self { records, removals })
    }
}

/// The records `operations` delete by name.
fn deleted_by(operations: &[Operation]) -> BTreeSet<Record> {
    operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::Delete(delete) => Some((delete.record_type.clone(), delete.id.clone())),
            _ => None,
        })
        .collect()
}

/// The stored change `write`.
fn stored(connection: &Connection, device: &str, seq: i64) -> Result<Change, AppError> {
    let payload: Vec<u8> = connection.query_row(
        "SELECT c.payload FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE d.deviceId = ?1 AND c.seq = ?2",
        params![device, seq],
        |row| row.get(0),
    )?;
    Change::from_stored(&payload).map_err(|_| AppError::internal("a stored change cannot be read"))
}

/// What a logged decision deletes, and whether it removes a payment, with what the decisions it adopts
/// do.
fn taken_by(
    connection: &Connection,
    device: &str,
    seq: i64,
    depth: usize,
) -> Result<(BTreeSet<Record>, bool), AppError> {
    let change = stored(connection, device, seq)?;
    let unreadable = |_| AppError::internal("a stored change cannot be read");
    if change.envelope.v != v2::VERSION {
        let operations = change.envelope.effects().map_err(unreadable)?;
        return Ok((deleted_by(&operations), false));
    }
    let (mut deleted, mut removes) = (BTreeSet::new(), false);
    for op in change.envelope.resolution().map_err(unreadable)?.ops {
        match op {
            v2::Op::Delete {
                record_type, id, ..
            } => {
                deleted.insert((record_type, id));
            }
            v2::Op::Payment(payment) => {
                removes |= payment.purpose.as_deref() == Some("removed");
            }
            v2::Op::Adopt { write } if depth < MAX_ORIGINALS => {
                let seq = i64::try_from(write.1)
                    .map_err(|_| AppError::internal("a change seq is too large"))?;
                let (more, also) = taken_by(connection, &write.0, seq, depth + 1)?;
                deleted.extend(more);
                removes |= also;
            }
            _ => {}
        }
    }
    Ok((deleted, removes))
}

fn decided_deletes(
    connection: &Connection,
    write: &WriteRef,
    depth: usize,
) -> Result<BTreeSet<Record>, AppError> {
    let seq =
        i64::try_from(write.1).map_err(|_| AppError::internal("a change seq is too large"))?;
    Ok(taken_by(connection, &write.0, seq, depth)?.0)
}

/// Whether a side of `conflict` deletes a record, cancels a sale or removes a payment, so that adopting
/// it is confirmed (FR-028).
pub(crate) fn may_remove(connection: &Connection, conflict: &Conflict) -> Result<bool, AppError> {
    for part in conflict.parts.iter().filter(|part| part.role != "involved") {
        let (deleted, removes) = taken_by(connection, &part.device_id, part.seq, 0)?;
        if removes || !deleted.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The record types that the keys of a choice or of an operation name.
fn type_of_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "productId" => "Product",
        "batchId" | "otherBatchId" => "ProductBatch",
        "saleId" => "Sale",
        "purchaseId" => "Purchase",
        "customerId" => "Customer",
        "providerId" => "Provider",
        "inventoryId" => "Inventory",
        _ => return None,
    })
}

/// Adds the records that `value` names under a key of [`type_of_key`], also as the value of a field.
fn walk(value: &Json, records: &mut BTreeSet<Record>) {
    match value {
        Json::Object(entries) => {
            for (key, value) in entries {
                if let Some(record_type) = type_of_key(key) {
                    let id = value.as_str().or_else(|| value["value"].as_str());
                    if let Some(id) = id {
                        records.insert((record_type.to_owned(), id.to_owned()));
                    }
                }
                walk(value, records);
            }
        }
        Json::Array(values) => values.iter().for_each(|value| walk(value, records)),
        _ => {}
    }
}

/// The records whose names `shown` keeps, whatever the change shows of them: the conflict's own, its
/// inventory, those the choice names and those its sides wrote (FR-050).
fn named_records(
    connection: &Connection,
    subject: &Subject,
    choice: &v2::Choice,
) -> Result<BTreeSet<Record>, AppError> {
    let mut records: BTreeSet<Record> = sides_records(subject).into_iter().collect();
    let inventory: Option<String> = connection.query_row(
        "SELECT inventoryId FROM Conflict WHERE id = ?1",
        [&subject.conflict.id],
        |row| row.get(0),
    )?;
    records.extend(inventory.map(|id| ("Inventory".to_owned(), id)));
    let written = serde_json::to_value(choice)
        .map_err(|_| AppError::internal("a choice cannot be written"))?;
    walk(&written, &mut records);
    let own = subject.about.record_type.as_str();
    let mut add = |record_type: &str, id: &str| {
        records.insert((record_type.to_owned(), id.to_owned()));
    };
    let mut also = None;
    match choice {
        v2::Choice::Assign { keeper, others } => {
            add(own, keeper);
            others.keys().for_each(|id| add(own, id));
        }
        v2::Choice::Promote { admin, user } => {
            add("User", admin);
            add("User", user);
        }
        v2::Choice::Swap { inventory } => add("Inventory", inventory),
        v2::Choice::Move { to } => add(own, to),
        v2::Choice::Confirm { counts } => counts.keys().for_each(|id| add("ProductBatch", id)),
        v2::Choice::Cover {
            parts,
            also: answers,
        } => {
            for part in parts {
                if let v2::Cover::Cancel { sale_id } = part {
                    add("Sale", sale_id);
                }
            }
            also = answers.as_ref();
        }
        v2::Choice::Edit { also: answers, .. }
        | v2::Choice::KeepSide { also: answers, .. }
        | v2::Choice::Adopt { also: answers, .. } => also = answers.as_ref(),
        _ => {}
    }
    for id in also.into_iter().flat_map(|also| also.money.keys()) {
        add("Sale", id);
        add("Purchase", id);
    }
    for part in &subject.conflict.parts {
        let change = stored(connection, &part.device_id, part.seq)?;
        let unreadable = |_| AppError::internal("a stored change cannot be read");
        let operations = change.envelope.effects().map_err(unreadable)?;
        let value = serde_json::to_value(operations)
            .map_err(|_| AppError::internal("a stored change cannot be read"))?;
        walk(&value, &mut records);
    }
    Ok(records)
}

/// Adds the names of `records`, and of the products, batches, customers and providers they hold. A name
/// already there stays.
fn add_names(
    connection: &Connection,
    records: &BTreeSet<Record>,
    names: &mut BTreeMap<String, String>,
) -> Result<(), AppError> {
    let mut held = records.clone();
    for (record_type, id) in records {
        let query = match record_type.as_str() {
            "Sale" => {
                "SELECT 'Product', productId FROM SaleItem WHERE saleId = ?1
                 UNION SELECT 'ProductBatch', batchId FROM SaleItem WHERE saleId = ?1
                 UNION SELECT 'Customer', customerId FROM Sale WHERE id = ?1"
            }
            "Purchase" => {
                "SELECT 'Product', productId FROM PurchaseItem WHERE purchaseId = ?1
                 UNION SELECT 'ProductBatch', batchId FROM PurchaseItem WHERE purchaseId = ?1
                 UNION SELECT 'Provider', providerId FROM Purchase WHERE id = ?1"
            }
            "ProductBatch" => "SELECT 'Product', productId FROM ProductBatch WHERE id = ?1",
            _ => continue,
        };
        let mut statement = connection.prepare_cached(query)?;
        let found = statement.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        for one in found {
            held.insert(one?);
        }
    }
    for (record_type, id) in held {
        if names.contains_key(&id) {
            continue;
        }
        if let Some(name) = current_name(connection, &record_type, &id)? {
            names.insert(id, name);
        }
    }
    Ok(())
}

/// The token of what the dialog shows: the conflict, its sides, the choices, and the current figures of
/// its records and of the batches its products have.
fn seen_token(
    connection: &Connection,
    actor: &Actor,
    subject: &Subject,
) -> Result<String, AppError> {
    let conflict = &subject.conflict;
    let mut records = sides_records(subject);
    let mut products = BTreeSet::new();
    let mut of_product = connection.prepare(
        "SELECT productId FROM ProductBatch WHERE id = ?1
         UNION SELECT productId FROM SaleItem WHERE saleId = ?1
         UNION SELECT productId FROM PurchaseItem WHERE purchaseId = ?1",
    )?;
    for (_, id) in &records {
        for product in of_product.query_map([id], |row| row.get::<_, String>(0))? {
            products.insert(product?);
        }
    }
    let mut batches =
        connection.prepare("SELECT id FROM ProductBatch WHERE productId = ?1 ORDER BY id")?;
    for product in &products {
        for batch in batches.query_map([product], |row| row.get::<_, String>(0))? {
            add(&mut records, "ProductBatch", &batch?);
        }
    }
    let figures: Vec<Json> = figures(connection, &records)?
        .into_iter()
        .map(|one| {
            let fields: Vec<[String; 2]> = one
                .fields
                .into_iter()
                .map(|figure| [figure.field, figure.token])
                .collect();
            json!([one.record, fields])
        })
        .collect();
    let parts: BTreeSet<(&str, i64, &str, &str, &str)> = conflict
        .parts
        .iter()
        .map(|part| {
            (
                part.device_id.as_str(),
                part.seq,
                part.role.as_str(),
                part.record_type.as_str(),
                part.record_id.as_str(),
            )
        })
        .collect();
    let options = choices::options(connection, conflict, actor)?;
    let seen = json!([
        conflict.id,
        conflict.state,
        conflict.units,
        parts,
        figures,
        options
    ]);
    Ok(hash(&[&canonical_json(&seen)]))
}

/// The part of a token that says what a preview showed.
fn result_token(
    choice: &v2::Choice,
    sets: &[FieldSet],
    changes: &[FigureChange],
    gone: &Gone,
    problems: &[Problem],
) -> Result<String, AppError> {
    let unwritable = |_| AppError::internal("a preview cannot be written");
    // A new password is hashed again for the save, with another salt.
    let password = sets.iter().any(|set| set.field == "password");
    let choice = match choice {
        v2::Choice::Value {
            value: Some(_),
            write: None,
        } if password => &v2::Choice::Value {
            value: Some(Json::Null),
            write: None,
        },
        other => other,
    };
    let choice = choice
        .canonical()
        .map_err(|_| AppError::internal("a choice cannot be written"))?;
    let shown = serde_json::to_value((changes, &gone.deletes, gone.removed_payments, problems))
        .map_err(unwritable)?;
    Ok(hash(&[&choice, &canonical_json(&shown)]))
}

fn add(records: &mut Vec<Record>, record_type: &str, id: &str) {
    if !records
        .iter()
        .any(|one| one.0 == record_type && one.1 == id)
    {
        records.push((record_type.to_owned(), id.to_owned()));
    }
}

/// The conflict's own records: what it is about, then its sides.
fn sides_records(subject: &Subject) -> Vec<Record> {
    let mut records = Vec::new();
    add(&mut records, &subject.about.record_type, &subject.about.id);
    for involved in [false, true] {
        for part in &subject.conflict.parts {
            if (part.role == "involved") == involved {
                add(&mut records, &part.record_type, &part.record_id);
            }
        }
    }
    records
}

/// The records whose figures a resolution can change: the conflict's own, all the change touches, and
/// every batch that a touched sale or purchase has moved, also for a side that loses.
fn records_of(
    connection: &Connection,
    subject: &Subject,
    change: &Change,
) -> Result<Vec<Record>, AppError> {
    let mut records = sides_records(subject);
    for touch in &change.envelope.touches {
        add(&mut records, &touch.0, &touch.1);
    }
    // Whichever way a dispute is decided, what the disputed decisions wrote can change back.
    if is_open_dispute(&subject.conflict) {
        for part in &subject.conflict.parts {
            let seq = u64::try_from(part.seq)
                .map_err(|_| AppError::internal("a change seq is negative"))?;
            for touch in touches_of(connection, &WriteRef(part.device_id.clone(), seq))? {
                add(&mut records, &touch.0, &touch.1);
            }
        }
    }
    let mut moved = connection.prepare(
        "SELECT DISTINCT batchId FROM StockMovement
         WHERE saleId = ?1 OR purchaseId = ?1 ORDER BY batchId",
    )?;
    let units: Vec<String> = records
        .iter()
        .filter(|record| matches!(record.0.as_str(), "Sale" | "Purchase"))
        .map(|record| record.1.clone())
        .collect();
    for unit in units {
        for batch in moved.query_map([unit], |row| row.get::<_, String>(0))? {
            add(&mut records, "ProductBatch", &batch?);
        }
    }
    Ok(records)
}

/// The choice must be one the conflict offers now.
fn check_offered(
    connection: &Connection,
    actor: &Actor,
    conflict: &Conflict,
    choice: &v2::Choice,
) -> Result<(), AppError> {
    let written = serde_json::to_value(choice)
        .map_err(|_| AppError::internal("a choice cannot be written"))?;
    let kind = written["kind"].as_str().unwrap_or_default();
    let offered = choices::options(connection, conflict, actor)?
        .into_iter()
        .find(|option| option.kind == kind);
    match offered {
        Some(option) if option.available => Ok(()),
        Some(option) => Err(AppError::new(
            option.reason.unwrap_or(ErrorCode::ChoiceNotAvailable),
        )),
        None => Err(AppError::new(ErrorCode::ChoiceNotAvailable)),
    }
}

/// Replay has just judged the decision as every other device will: by the role its user had in
/// everything this one holds (research R5). One it refused is never written, or previewed.
fn check_allowed(connection: &Connection, change: &Change) -> Result<(), AppError> {
    let seq = i64::try_from(change.envelope.seq)
        .map_err(|_| AppError::internal("a change seq is too large"))?;
    let refused: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM Decision x JOIN Device d ON d.localId = x.device
             WHERE d.deviceId = ?1 AND x.seq = ?2 AND x.state = 'not_allowed')",
        params![change.envelope.device, seq],
        |row| row.get(0),
    )?;
    if refused {
        return Err(AppError::new(ErrorCode::ResolutionNotAllowed));
    }
    Ok(())
}

/// The parts of a `cover`, checked against current figures, which only the deciding device can:
/// together at least the missing units, and `handed_over` and `other_batch` no more than what
/// `reduce` and `cancel` leave uncovered.
fn check_cover(connection: &Connection, effects: &Effects) -> Result<(), AppError> {
    let parts: Vec<&v2::Cover> = match &effects.choice {
        v2::Choice::Cover { parts, also } => parts
            .iter()
            .chain(also.iter().flat_map(|also| &also.cover))
            .collect(),
        v2::Choice::KeepSide { also, .. }
        | v2::Choice::Edit { also, .. }
        | v2::Choice::Adopt { also, .. } => also.iter().flat_map(|also| &also.cover).collect(),
        _ => Vec::new(),
    };
    for (batch, &missing) in &effects.covers {
        let (returned, exact) = covered_units(connection, batch, parts.iter().copied())?;
        if exact > missing.saturating_sub(returned).max(0) {
            return Err(AppError::new(ErrorCode::ChoiceNotAvailable));
        }
        if returned.saturating_add(exact) < missing {
            return Err(AppError::new(ErrorCode::ChoiceIncomplete));
        }
    }
    Ok(())
}

/// Every open conflict, with its type, record and missing units.
type Open = BTreeMap<String, (String, String, String, Option<i64>)>;

fn open_conflicts(connection: &Connection) -> Result<Open, AppError> {
    let open = connection
        // A `combined_rule` has no units: it counts what it holds, so holding more is a new problem.
        .prepare(
            "SELECT id, type, recordType, scopeId, CASE WHEN type = 'combined_rule' THEN
                 (SELECT COUNT(*) FROM ConflictPart p WHERE p.conflictId = c.id AND p.role = 'held')
                 ELSE units END
             FROM Conflict c WHERE state = 'open'",
        )?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                (row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(open)
}

/// Whether `before` holds no record of that type and ID. False for a type it does not list.
fn was_absent(before: &Present, record_type: &str, id: &str) -> bool {
    RECORD_TYPES
        .into_iter()
        .find(|table| *table == record_type)
        .is_some_and(|table| !before.records.contains_key(&(table, id.to_owned())))
}

/// Whether the conflict `id` is in an inventory that was not there before the resolution: bringing
/// that back reopens what it held, which the choice does not cause (FR-049).
fn inventory_came_back(
    connection: &Connection,
    id: &str,
    before: &Present,
) -> Result<bool, AppError> {
    let inventory: Option<String> = connection.query_row(
        "SELECT inventoryId FROM Conflict WHERE id = ?1",
        [id],
        |row| row.get(0),
    )?;
    Ok(inventory.is_some_and(|id| was_absent(before, "Inventory", &id)))
}

/// The problems that the replayed resolution causes. `CHOICE_NOT_AVAILABLE` for any other new conflict,
/// and when the decided one stays open. One that comes back with its inventory or record is neither,
/// but the figures of a returned record are still asked about.
fn new_problems(
    connection: &Connection,
    decided: &str,
    before: &Open,
    present: &Present,
) -> Result<Vec<ledger::Problem>, AppError> {
    let mut problems = Vec::new();
    for (id, (kind, record_type, record, units)) in open_conflicts(connection)? {
        let shortage = kind == ConflictType::Shortage.as_str();
        if id == decided {
            return Err(AppError::new(if shortage {
                ErrorCode::ChoiceIncomplete
            } else {
                ErrorCode::ChoiceNotAvailable
            }));
        }
        if before.get(&id).is_some_and(|old| old.3 >= units)
            || inventory_came_back(connection, &id, present)?
        {
            continue;
        }
        if shortage {
            problems.push(ledger::Problem::MissingUnits {
                batch_id: record,
                units: units.unwrap_or_default(),
            });
            continue;
        }
        if kind == ConflictType::PaymentRange.as_str() {
            let table = match record_type.as_str() {
                "Sale" => "Sale",
                _ => "Purchase",
            };
            let extra: f64 = connection.query_row(
                &format!(
                    "SELECT s.paidAmount - (COALESCE((SELECT SUM(i.unitPrice * i.quantity)
                         FROM \"{table}Item\" i WHERE i.\"{}Id\" = s.id), 0) - s.discount)
                     FROM \"{table}\" s WHERE s.id = ?1",
                    table.to_ascii_lowercase()
                ),
                [&record],
                |row| row.get(0),
            )?;
            if extra > 0.0 {
                problems.push(ledger::Problem::ExtraMoney {
                    record_type: table,
                    record_id: record,
                    cents: (extra * 100.0).round() as i64,
                });
                continue;
            }
        }
        // A duplicate is scoped to where the value must be unique, not to one record.
        if !kind.starts_with("duplicate_") && was_absent(present, &record_type, &record) {
            continue;
        }
        return Err(AppError::new(ErrorCode::ChoiceNotAvailable));
    }
    Ok(problems)
}

/// The sales that can give up units of `batch`, those changed last first: each with the units it
/// holds of the batch. `own` is the record being decided, which no answer can change.
fn sales_of_batch(
    connection: &Connection,
    batch: &str,
    own: &str,
) -> Result<Vec<ChoiceTarget>, AppError> {
    let found = connection
        .prepare(
            "SELECT i.saleId, SUM(i.quantity) FROM SaleItem i JOIN Sale s ON s.id = i.saleId
             WHERE i.batchId = ?1 AND i.saleId <> ?2
             GROUP BY i.saleId ORDER BY s.updatedAt DESC, i.saleId",
        )?
        .query_map(params![batch, own], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    found
        .into_iter()
        .map(|(id, units)| choices::sale_target(connection, &id, units))
        .collect()
}

/// The problems as the dialog gets them, one per record and kind; a later one wins.
fn shown_problems(
    connection: &Connection,
    problems: Vec<ledger::Problem>,
    own: &str,
) -> Result<Vec<Problem>, AppError> {
    let mut shown = BTreeMap::new();
    for problem in problems {
        let (code, record_type, record_id, amount) = match problem {
            ledger::Problem::ExtraMoney {
                record_type,
                record_id,
                cents,
            } => (
                ProblemCode::ExtraMoney,
                record_type,
                record_id,
                cents as f64 / 100.0,
            ),
            ledger::Problem::MissingUnits { batch_id, units } => (
                ProblemCode::MissingUnits,
                "ProductBatch",
                batch_id,
                units as f64,
            ),
        };
        let title = current_name(connection, record_type, &record_id)?.unwrap_or_default();
        let sales = match code {
            ProblemCode::MissingUnits => sales_of_batch(connection, &record_id, own)?,
            ProblemCode::ExtraMoney => Vec::new(),
        };
        // As the choice leaves them, which is what an answer can draw from.
        let batches = match code {
            ProblemCode::MissingUnits => choices::other_batches(connection, &record_id)?,
            ProblemCode::ExtraMoney => Vec::new(),
        };
        shown.insert(
            (code == ProblemCode::MissingUnits, record_id.clone()),
            Problem {
                code,
                record_type: record_type.to_owned(),
                record_id,
                title,
                amount,
                sales,
                batches,
            },
        );
    }
    Ok(shown.into_values().collect())
}

/// A resolution without its `shown`, and the field heads it moves.
struct Resolution {
    resolve: v2::Resolve,
    heads: Vec<(String, String)>,
}

impl Resolution {
    /// The change to write, with the touches its body comes to.
    fn draft(
        &self,
        transaction: &LoggedTransaction<'_>,
        shown: v2::Shown,
    ) -> Result<Change, AppError> {
        let mut resolve = self.resolve.clone();
        resolve.shown = shown;
        let draft = transaction.draft(v2::VERSION, body(resolve)?, Vec::new())?;
        let mut envelope = draft.envelope.clone();
        envelope.touches = validate::resolution_touches(transaction, &draft)?;
        Change::from_envelope(envelope).map_err(|error| AppError::internal(error.to_string()))
    }
}

/// The write that applies to each field, by record type, id and field.
type Applied = BTreeMap<(String, String, String), WriteRef>;

/// The writes that apply now to what `sets` and the `items` of `composed` write.
fn applied_writes(
    connection: &Connection,
    sets: &[FieldSet],
    composed: &[Operation],
) -> Result<Applied, AppError> {
    let sets = sets
        .iter()
        .map(|set| (&set.record_type, &set.id, set.field.as_str()));
    let items = composed.iter().filter_map(|operation| match operation {
        Operation::Items(items) => Some((&items.record_type, &items.id, ITEMS)),
        _ => None,
    });
    let mut applied = Applied::new();
    for (record_type, id, field) in sets.chain(items) {
        if let Replaces::Write(write) = replaces(connection, record_type, id, field)? {
            applied.insert((record_type.clone(), id.clone(), field.to_owned()), write);
        }
    }
    Ok(applied)
}

/// What a write of `field` of the record replaces: every side that wrote it, the write that applies
/// and, on a dispute, the one that applied where the decision was made (`aside`). Also the lines
/// those versions had.
fn replaced(
    connection: &Connection,
    subject: &Subject,
    record_type: &str,
    id: &str,
    field: &str,
    aside: &Applied,
) -> Result<(Vec<WriteRef>, BTreeSet<String>), AppError> {
    let mut writes = BTreeSet::new();
    let mut lines = BTreeSet::new();
    let sides = subject
        .conflict
        .parts
        .iter()
        .filter(|part| {
            part.role != "involved" && part.record_type == record_type && part.record_id == id
        })
        .map(|part| {
            let seq = u64::try_from(part.seq)
                .map_err(|_| AppError::internal("a change seq is negative"))?;
            Ok(WriteRef(part.device_id.clone(), seq))
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let applied = match replaces(connection, record_type, id, field)? {
        Replaces::Write(write) => Some(write),
        // A list can not name the built-in inventory's first values.
        Replaces::Builtin | Replaces::Writes(_) => None,
    };
    let aside = aside
        .get(&(record_type.to_owned(), id.to_owned(), field.to_owned()))
        .map(|write| WriteRef(write.0.clone(), write.1));
    for write in sides.into_iter().chain(applied).chain(aside) {
        let (wrote, had) = validate::written_by(connection, &write, record_type, id, field)?;
        if wrote {
            lines.extend(had);
            writes.insert((write.0, write.1));
        }
    }
    let writes = writes
        .into_iter()
        .map(|(device, seq)| WriteRef(device, seq))
        .collect();
    Ok((writes, lines))
}

/// Turns what the effects wrote and declared into the operations of a resolution: the direct ones, the
/// sets, the deletes, then items, movements and payments, with purposes, replaced writes and the IDs
/// that follow from the decision.
fn build(
    connection: &Connection,
    subject: &Subject,
    effects: &Effects,
    composed: Vec<Operation>,
    extras: &crate::sync::compose::Extras,
    aside: &Applied,
) -> Result<Resolution, AppError> {
    let mut heads = Vec::new();
    let mut operations = effects.direct.clone();

    let mut sets: Vec<(Record, BTreeMap<String, v2::SetField>)> = Vec::new();
    for set in &effects.sets {
        let record = (set.record_type.clone(), set.id.clone());
        let (replaces, _) = replaced(connection, subject, &record.0, &record.1, &set.field, aside)?;
        let field = v2::SetField {
            value: set.value.clone(),
            replaces,
        };
        heads.push((set.id.clone(), set.field.clone()));
        match sets.last_mut() {
            Some((last, fields)) if *last == record => {
                fields.insert(set.field.clone(), field);
            }
            _ => sets.push((record, BTreeMap::from([(set.field.clone(), field)]))),
        }
    }
    operations.extend(
        sets.into_iter()
            .map(|((record_type, id), fields)| v2::Op::Set {
                record_type,
                id,
                fields,
            }),
    );

    let entry = |movement: crate::sync::format::Movement| v2::MovementEntry {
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
        purpose: None,
        replaces: None,
    };
    let payment_entry = |payment: crate::sync::format::PaymentOp| {
        let extra = extras.get(&payment.id);
        v2::PaymentEntry {
            purpose: extra.and_then(|extra| extra.purpose.clone()),
            removes: extra.and_then(|extra| extra.removes.clone()),
            id: payment.id,
            sale_id: payment.sale_id,
            purchase_id: payment.purchase_id,
            cents: payment.cents,
            kind: payment.kind,
            created_at: payment.created_at,
            user_id: payment.user_id,
            user_name: payment.user_name,
            replaces: None,
        }
    };

    let (mut deletes, mut units, mut movements, mut payments) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut creates = Vec::new();
    // The lines that the versions an `items` replaces had, which keep their IDs.
    let mut kept = BTreeSet::new();
    for operation in composed {
        match operation {
            // The declared ones stand for these: a chosen value may change no row.
            Operation::Set { .. } => {}
            Operation::Delete(delete) => deletes.push(v2::Op::Delete {
                record_type: delete.record_type,
                id: delete.id,
                movements: delete.movements.into_iter().map(entry).collect(),
            }),
            Operation::Items(items) => {
                let (replaces, lines) = replaced(
                    connection,
                    subject,
                    &items.record_type,
                    &items.id,
                    ITEMS,
                    aside,
                )?;
                kept.extend(lines);
                heads.push((items.id.clone(), ITEMS.to_owned()));
                payments.extend(items.payment.map(payment_entry));
                units.push(v2::Op::Items {
                    record_type: items.record_type,
                    id: items.id,
                    lines: items.lines,
                    movements: items.movements.into_iter().map(entry).collect(),
                    payment: None,
                    replaces,
                });
            }
            Operation::Movement(movement) => {
                let purpose = extras
                    .get(&movement.id)
                    .and_then(|extra| extra.purpose.clone())
                    // A correction of stock in normal work is a count.
                    .or_else(|| Some("recount".to_owned()));
                let replaces = if purpose.as_deref() == Some("recount") {
                    heads.push((movement.batch_id.clone(), COUNT_CORRECTION.to_owned()));
                    let batch = &movement.batch_id;
                    Some(
                        replaced(
                            connection,
                            subject,
                            "ProductBatch",
                            batch,
                            COUNT_CORRECTION,
                            aside,
                        )?
                        .0,
                    )
                } else {
                    None
                };
                movements.push(v2::Op::Movement(v2::MovementEntry {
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
                    purpose,
                    replaces,
                }));
            }
            Operation::Payment(payment) => payments.push(payment_entry(payment)),
            Operation::Create {
                record_type,
                id,
                fields,
            } if matches!(effects.choice, v2::Choice::Edit { .. })
                && matches!(record_type.as_str(), "Product" | "ProductBatch") =>
            {
                creates.push((record_type, id, fields));
            }
            Operation::Create { .. } | Operation::Baseline(_) | Operation::Resolve(_) => {
                return Err(AppError::internal("a resolution cannot create a record"));
            }
        }
    }
    // Products before their batches, each in the order of the lines, on every device.
    creates.sort_by_key(|(record_type, id, _)| {
        let line = match &effects.choice {
            v2::Choice::Edit { lines, .. } => lines
                .iter()
                .position(|line| &line.product_id == id || &line.batch_id == id),
            _ => None,
        };
        (record_type != "Product", line)
    });
    operations.extend(
        creates
            .into_iter()
            .map(|(record_type, id, fields)| v2::Op::Create {
                record_type,
                id,
                fields,
            }),
    );
    operations.extend(deletes);
    operations.extend(units);
    operations.extend(movements);
    for mut payment in payments {
        if payment.purpose.is_none() {
            let target = match (&payment.sale_id, &payment.purchase_id) {
                (Some(id), _) => ("Sale", id.clone()),
                (None, Some(id)) => ("Purchase", id.clone()),
                _ => return Err(AppError::internal("a payment has no sale or purchase")),
            };
            heads.push((target.1.clone(), PAID_CORRECTION.to_owned()));
            payment.replaces = Some(
                replaced(
                    connection,
                    subject,
                    target.0,
                    &target.1,
                    PAID_CORRECTION,
                    aside,
                )?
                .0,
            );
        }
        operations.push(v2::Op::Payment(payment));
    }

    let conflict_id = &subject.conflict.id;
    let round: i64 = connection.query_row(
        "SELECT COALESCE(MAX(round), 0) + 1 FROM Decision WHERE conflictId = ?1",
        [conflict_id],
        |row| row.get(0),
    )?;
    let round = u64::try_from(round).map_err(|_| AppError::internal("a round is negative"))?;
    let key = decision_key(conflict_id, round, &effects.choice, &operations)
        .map_err(|_| AppError::internal("a choice cannot be written"))?;
    // What was made under the effects' own IDs takes the ones that follow from the decision.
    let made: BTreeMap<String, String> = operations
        .iter()
        .enumerate()
        .filter_map(|(at, op)| match op {
            v2::Op::Create { id, .. } => Some((id.clone(), derived_id(&key, at, "record", 0))),
            _ => None,
        })
        .collect();
    let choice = renamed(&effects.choice, &made)
        .map_err(|_| AppError::internal("a choice cannot be written"))?;
    let mut operations: Vec<v2::Op> = renamed(&operations, &made)
        .map_err(|_| AppError::internal("a resolution cannot be written"))?;
    for (at, operation) in operations.iter_mut().enumerate() {
        match operation {
            v2::Op::Movement(movement) => movement.id = derived_id(&key, at, "movement", 0),
            v2::Op::Payment(payment) => payment.id = derived_id(&key, at, "payment", 0),
            v2::Op::Items {
                lines, movements, ..
            } => {
                for (index, line) in lines.iter_mut().enumerate() {
                    if !kept.contains(&line.id) {
                        line.id = derived_id(&key, at, "line", index);
                    }
                }
                for (index, movement) in movements.iter_mut().enumerate() {
                    movement.id = derived_id(&key, at, "movement", index);
                }
            }
            v2::Op::Delete { movements, .. } => {
                for (index, movement) in movements.iter_mut().enumerate() {
                    movement.id = derived_id(&key, at, "movement", index);
                }
            }
            v2::Op::Create { .. }
            | v2::Op::Set { .. }
            | v2::Op::Pick { .. }
            | v2::Op::Restore { .. }
            | v2::Op::Adopt { .. } => {}
        }
    }

    let parts: BTreeSet<v2::SidePart> = subject
        .conflict
        .parts
        .iter()
        .map(|part| {
            let seq = u64::try_from(part.seq)
                .map_err(|_| AppError::internal("a change seq is negative"))?;
            Ok(v2::SidePart(
                part.device_id.clone(),
                seq,
                part.role.clone(),
                part.record_type.clone(),
                part.record_id.clone(),
            ))
        })
        .collect::<Result<_, AppError>>()?;
    let shortage = subject.about.conflict_type == ConflictType::Shortage.as_str();
    Ok(Resolution {
        resolve: v2::Resolve {
            about: subject.about.clone(),
            sides: v2::Sides {
                parts: parts.into_iter().collect(),
                units: subject.conflict.units.filter(|_| shortage),
            },
            round,
            choice,
            covers: effects.covers.clone(),
            ops: operations,
            shown: v2::Shown::default(),
        },
        heads,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn token_of(field: &str, value: &str) -> String {
        let choice = v2::Choice::Value {
            value: Some(value.into()),
            write: None,
        };
        let sets = [FieldSet {
            record_type: "User".to_owned(),
            id: "u".to_owned(),
            field: field.to_owned(),
            value: value.into(),
        }];
        let gone = Gone {
            deletes: Vec::new(),
            removed_payments: 0.0,
        };
        result_token(&choice, &sets, &[], &gone, &[]).unwrap()
    }

    /// A new password is hashed again for the save, with another salt.
    #[test]
    fn a_save_matches_its_preview_whatever_the_password_hash_is() {
        assert_eq!(
            token_of("password", "$2b$one"),
            token_of("password", "$2b$two")
        );
        assert_ne!(token_of("address", "one"), token_of("address", "two"));
    }
}
