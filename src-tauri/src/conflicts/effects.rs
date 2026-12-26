//! What each choice does (spec 012 T051 to T053, research R6 and R8): the normal writes, run inside
//! [`crate::sync::resolve::run`], and the decision they are to be recorded as.
//!
//! The decision holds what was stored, not what was entered.
//!
//! On a dispute, `adopt` names one of the disputed decisions. Any other choice is one of the
//! original conflict's, made on the data without the disputed decisions. A decision to check again
//! is confirmed, for a shortage with the real counts.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::Value as Json;
use specta::Type;

use crate::contacts::normalize_phone;
use crate::customers::{repo as customers, CustomerInput};
use crate::error::{AppError, ErrorCode};
use crate::handover::preferences::CurrencyCode;
use crate::inventories::repo as inventories;
use crate::ledger::movements::{record_covering, Purpose};
use crate::ledger::payments::{
    record_payment, remove_payment, return_payment, to_cents, PaymentTarget,
};
use crate::ledger::{self, OnProblem, PaymentKind};
use crate::products::repo as products;
use crate::providers::{repo as providers, ProviderInput};
use crate::purchases::{write as purchases, PurchaseInput, PurchaseLineInput};
use crate::sales::{write as sales, SaleInput, SaleLineInput};
use crate::sync::conflicts::{Conflict, ConflictType};
use crate::sync::format::{v2, Change, Operation, WriteRef};
use crate::sync::replay::permission::{self, Class};
use crate::sync::resolve::{column_value, Context, Effects, FieldSet};
use crate::time;
use crate::users::{password, repo as users};

use super::{choices, ChoiceTarget};

/// A value a user chose or entered for one field.
#[derive(Clone, Deserialize, Type)]
#[serde(untagged)]
pub enum FieldValue {
    Flag(bool),
    Number(f64),
    Text(String),
}

/// A line of an edited sale or purchase, as the sale and purchase forms give it. The batches are chosen
/// here, as in a normal edit.
#[derive(Clone, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LineInput {
    /// Empty for a product that the line adds, which has a `name`.
    pub product_id: String,
    /// Of a purchase line that adds a product.
    #[serde(default)]
    pub name: Option<String>,
    pub quantity: i32,
    pub unit_price: f64,
    pub is_expirable: Option<bool>,
    /// Of a purchase line.
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
}

/// One way of covering missing units.
#[derive(Clone, Deserialize, Type)]
#[serde(
    tag = "how",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CoverInput {
    HandedOver {
        batch_id: String,
        units: i32,
    },
    OtherBatch {
        batch_id: String,
        other_batch_id: String,
        units: i32,
    },
    Reduce {
        sale_id: String,
        batch_id: String,
        units: i32,
    },
    Cancel {
        sale_id: String,
    },
}

#[derive(Clone, Copy, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Returned {
    Returned,
}

/// What happens to the extra money of a sale or purchase: `"returned"`, or the payments to remove.
#[derive(Clone, Deserialize, Type)]
#[serde(untagged)]
pub enum MoneyAnswer {
    Returned(Returned),
    Removed(Vec<String>),
}

/// Answers to the problems a choice causes (FR-026).
#[derive(Clone, Default, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct AlsoInput {
    /// Sale or purchase id to what happens to its extra money.
    #[serde(default)]
    pub money: BTreeMap<String, MoneyAnswer>,
    #[serde(default)]
    pub cover: Vec<CoverInput>,
}

/// The choice as the dialog sends it (contracts/ipc-and-ui.md). A side is named by its key. No `Debug`:
/// it can hold a password.
#[derive(Clone, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Choice {
    /// A field: a side's value, a new password, or else `value`, where none is no value.
    Value {
        value: Option<FieldValue>,
        side: Option<String>,
        password: Option<String>,
    },
    Keep {},
    Delete {},
    KeepSide {
        side: String,
        also: Option<AlsoInput>,
    },
    Edit {
        lines: Vec<LineInput>,
        discount: f64,
        also: Option<AlsoInput>,
    },
    Count {
        count: i32,
    },
    /// The paid amount there is to be.
    Amount {
        amount: f64,
    },
    Assign {
        keeper: String,
        others: BTreeMap<String, Option<String>>,
    },
    Promote {
        admin: String,
        user: String,
    },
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
        parts: Vec<CoverInput>,
        also: Option<AlsoInput>,
    },
    /// The decision that counts, of two: the side of a dispute.
    Adopt {
        side: String,
        also: Option<AlsoInput>,
    },
    /// Checked again. For a shortage, the real count of each batch the decision touched.
    Confirm {
        #[serde(default)]
        counts: BTreeMap<String, i32>,
    },
}

impl Choice {
    fn kind(&self) -> &'static str {
        match self {
            Self::Value { .. } => "value",
            Self::Keep {} => "keep",
            Self::Delete {} => "delete",
            Self::KeepSide { .. } => "keep_side",
            Self::Edit { .. } => "edit",
            Self::Count { .. } => "count",
            Self::Amount { .. } => "amount",
            Self::Assign { .. } => "assign",
            Self::Promote { .. } => "promote",
            Self::Swap { .. } => "swap",
            Self::Move { .. } => "move",
            Self::Remove { .. } => "remove",
            Self::Returned {} => "returned",
            Self::Cover { .. } => "cover",
            Self::Adopt { .. } => "adopt",
            Self::Confirm { .. } => "confirm",
        }
    }
}

fn unavailable() -> AppError {
    AppError::new(ErrorCode::ChoiceNotAvailable)
}

/// The conflict being decided, and what the choice offered for it names.
struct Subject<'s, 'a, 'c> {
    context: &'s Context<'a, 'c>,
    /// The conflict whose kinds of choice these are: the decided one, or the original of a dispute.
    about: &'s Conflict,
    /// The type of the record it is about, and its id.
    record_type: String,
    id: &'s str,
    targets: Vec<ChoiceTarget>,
    /// The sales and purchases whose money another conflict was already about before the choice.
    over_before: BTreeSet<String>,
}

impl Subject<'_, '_, '_> {
    fn connection(&self) -> &Connection {
        self.context.transaction
    }

    fn offers(&self, record_type: &str, id: &str) -> bool {
        self.targets
            .iter()
            .any(|target| target.record_type == record_type && target.id == id)
    }

    fn require(&self, record_type: &str, id: &str) -> Result<(), AppError> {
        self.offers(record_type, id)
            .then_some(())
            .ok_or_else(unavailable)
    }

    /// The field the sides of the conflict differ in.
    fn field(&self) -> Result<&str, AppError> {
        self.about.field.as_deref().ok_or_else(unavailable)
    }
}

/// Makes `choice` for the conflict of `context`. Anything the conflict doesn't offer is
/// `CHOICE_NOT_AVAILABLE`.
pub fn apply(context: &Context<'_, '_>, choice: &Choice) -> Result<Effects, AppError> {
    let conflict = context.conflict;
    // A new decision on a dispute replaces the disputed ones, so it is made without them.
    if !matches!(choice, Choice::Adopt { .. } | Choice::Confirm { .. }) {
        context.set_aside()?;
    }
    let option = choices::options(context.transaction, conflict, context.actor)?
        .into_iter()
        .find(|option| option.kind == choice.kind())
        .ok_or_else(unavailable)?;
    if !option.available {
        return Err(option.reason.map_or_else(unavailable, AppError::new));
    }
    let about = choices::innermost(context.transaction, conflict)?;
    let record_type: String = context.transaction.query_row(
        "SELECT recordType FROM Conflict WHERE id = ?1",
        [&about.id],
        |row| row.get(0),
    )?;
    // A text decision causes no money or stock problem to answer (research R2).
    let class = permission::class(
        &about.conflict_type,
        &record_type,
        about.field.as_deref(),
        None,
    );
    let answers = match choice {
        Choice::KeepSide { also, .. }
        | Choice::Edit { also, .. }
        | Choice::Cover { also, .. }
        | Choice::Adopt { also, .. } => also.as_ref(),
        _ => None,
    };
    if class == Class::Text
        && answers.is_some_and(|also| !also.money.is_empty() || !also.cover.is_empty())
    {
        return Err(unavailable());
    }
    let subject = Subject {
        context,
        record_type,
        id: &about.scope_id,
        about: &about,
        targets: option.options,
        over_before: over_before(context, &about)?,
    };
    match choice {
        Choice::Value {
            value,
            side,
            password,
        } => field_value(
            &subject,
            value.as_ref(),
            side.as_deref(),
            password.as_deref(),
        ),
        Choice::Keep {} => Ok(Effects::new(v2::Choice::Keep {})),
        Choice::Delete {} => delete(&subject),
        Choice::KeepSide { side, also } => keep_side(&subject, side, also.as_ref()),
        Choice::Edit {
            lines,
            discount,
            also,
        } => edit(&subject, lines, *discount, also.as_ref()),
        Choice::Count { count } => recount(&subject, *count),
        Choice::Amount { amount } => paid_amount(&subject, *amount),
        Choice::Assign { keeper, others } => assign(&subject, keeper, others),
        Choice::Promote { admin, user } => promote(&subject, admin, user),
        Choice::Swap { inventory } => swap(&subject, inventory),
        Choice::Move { to } => move_records(&subject, to),
        Choice::Remove { payments } => remove(&subject, payments),
        Choice::Returned {} => returned(&subject),
        Choice::Cover { parts, also } => cover(&subject, parts, also.as_ref()),
        Choice::Adopt { side, also } => adopt(&subject, side, also.as_ref()),
        Choice::Confirm { counts } => confirm(&subject, counts),
    }
}

/// The records with an open payment conflict, but for that of the conflict being decided.
fn over_before(context: &Context<'_, '_>, about: &Conflict) -> Result<BTreeSet<String>, AppError> {
    let over = context
        .transaction
        .prepare(
            "SELECT scopeId FROM Conflict
             WHERE type = 'payment_range' AND state = 'open' AND id NOT IN (?1, ?2)",
        )?
        .query_map(params![context.conflict.id, about.id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(over)
}

// ---- reading the log -----------------------------------------------------------------------------

/// The change a side key names.
fn write_ref(key: &str) -> Result<WriteRef, AppError> {
    let (device, seq) = key.rsplit_once(':').ok_or_else(unavailable)?;
    Ok(WriteRef(
        device.to_owned(),
        seq.parse().map_err(|_| unavailable())?,
    ))
}

/// The operations of a stored change.
fn operations(connection: &Connection, device: &str, seq: i64) -> Result<Vec<Operation>, AppError> {
    let payload: Vec<u8> = connection.query_row(
        "SELECT c.payload FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE d.deviceId = ?1 AND c.seq = ?2",
        params![device, seq],
        |row| row.get(0),
    )?;
    let unreadable = |_| AppError::internal("a stored change cannot be read");
    Change::from_stored(&payload)
        .map_err(unreadable)?
        .envelope
        .effects()
        .map_err(unreadable)
}

/// What the change gave `field` of the record, if it wrote it.
fn written(
    connection: &Connection,
    write: &WriteRef,
    record_type: &str,
    id: &str,
    field: &str,
) -> Result<Option<Json>, AppError> {
    let seq = i64::try_from(write.1).map_err(|_| unavailable())?;
    let mut value = None;
    for operation in operations(connection, &write.0, seq)? {
        match operation {
            Operation::Create {
                record_type: kind,
                id: written,
                mut fields,
            } if kind == record_type && written == id => value = fields.remove(field).or(value),
            Operation::Set {
                record_type: kind,
                id: written,
                mut fields,
            } if kind == record_type && written == id => {
                value = fields.remove(field).map(|field| field.value).or(value);
            }
            _ => {}
        }
    }
    Ok(value)
}

// ---- writing one field ---------------------------------------------------------------------------

/// The columns of a record type that a normal edit can write.
const COLUMNS: [(&str, &[&str]); 8] = [
    ("Customer", &["firstname", "lastname", "phone", "address"]),
    ("Provider", &["name", "phone", "address"]),
    (
        "User",
        &["firstname", "lastname", "username", "password", "role"],
    ),
    ("Inventory", &["name", "currency"]),
    (
        "Product",
        &["name", "description", "unitPrice", "isExpirable"],
    ),
    ("ProductBatch", &["productionDate", "expirationDate"]),
    ("Sale", &["date", "payDueDate", "discount", "customerId"]),
    (
        "Purchase",
        &["date", "payDueDate", "discount", "providerId"],
    ),
];

fn text(value: &Json) -> Result<String, AppError> {
    value.as_str().map(str::to_owned).ok_or_else(unavailable)
}

fn optional_text(value: &Json) -> Result<Option<String>, AppError> {
    if value.is_null() {
        Ok(None)
    } else {
        text(value).map(Some)
    }
}

fn storage_date(value: &str) -> Result<String, AppError> {
    time::parse_db(&SqlValue::Text(value.to_owned()))
        .map(time::now_db)
        .map_err(|_| unavailable())
}

/// Writes one field under the rules of a normal edit, and returns what is stored then.
fn write_field(
    subject: &Subject<'_, '_, '_>,
    record_type: &str,
    id: &str,
    field: &str,
    value: &Json,
) -> Result<Json, AppError> {
    let transaction = subject.context.transaction;
    let (table, columns) = COLUMNS
        .into_iter()
        .find(|(table, _)| *table == record_type)
        .ok_or_else(unavailable)?;
    let column = columns
        .iter()
        .find(|column| **column == field)
        .ok_or_else(unavailable)?;
    let current = column_value(transaction, table, id, column)?;
    match (table, *column) {
        ("Customer", _) => {
            let mut input = transaction.query_row(
                "SELECT firstname, lastname, phone, address FROM Customer WHERE id = ?1",
                [id],
                |row| {
                    Ok(CustomerInput {
                        firstname: row.get(0)?,
                        lastname: row.get(1)?,
                        phone: row.get(2)?,
                        address: row.get(3)?,
                    })
                },
            )?;
            match *column {
                "firstname" => input.firstname = text(value)?,
                "lastname" => input.lastname = text(value)?,
                "phone" => input.phone = optional_text(value)?,
                _ => input.address = optional_text(value)?,
            }
            customers::update_in(transaction, id, &input)?;
        }
        ("Provider", _) => {
            let mut input = transaction.query_row(
                "SELECT name, phone, address FROM Provider WHERE id = ?1",
                [id],
                |row| {
                    Ok(ProviderInput {
                        name: row.get(0)?,
                        phone: row.get(1)?,
                        address: row.get(2)?,
                    })
                },
            )?;
            match *column {
                "name" => input.name = text(value)?,
                "phone" => input.phone = optional_text(value)?,
                _ => input.address = optional_text(value)?,
            }
            providers::update_in(transaction, id, &input)?;
        }
        ("User", _) => {
            let mut changes = users::UserUpdate::default();
            let mut hash = None;
            match *column {
                "firstname" => changes.firstname = Some(text(value)?),
                "lastname" => changes.lastname = Some(text(value)?),
                "username" => changes.username = Some(text(value)?),
                "role" => changes.role = Some(text(value)?),
                _ => hash = Some(text(value)?),
            }
            users::update_in(transaction, id, changes, hash)?;
        }
        ("Inventory", "name") => {
            inventories::update_in(transaction, id, Some(&text(value)?), None)?;
        }
        ("Inventory", _) => {
            let currency: CurrencyCode =
                serde_json::from_value(value.clone()).map_err(|_| unavailable())?;
            inventories::update_in(transaction, id, None, Some(currency))?;
        }
        _ => {
            let stored = column_for(transaction, table, column, id, value, &current)?;
            let update = match table {
                "Product" => format!("UPDATE Product SET {column} = ?1 WHERE id = ?2"),
                "ProductBatch" => format!("UPDATE ProductBatch SET {column} = ?1 WHERE id = ?2"),
                "Sale" => format!("UPDATE Sale SET {column} = ?1 WHERE id = ?2"),
                _ => format!("UPDATE Purchase SET {column} = ?1 WHERE id = ?2"),
            };
            transaction.execute(&update, params![stored, id])?;
        }
    }
    column_value(transaction, table, id, column)
}

/// The stored form of `value` for a column of a product, batch, sale or purchase, or the refusal of
/// a normal edit.
fn column_for(
    connection: &Connection,
    table: &str,
    column: &str,
    id: &str,
    value: &Json,
    current: &Json,
) -> Result<SqlValue, AppError> {
    let number = || value.as_f64().ok_or_else(unavailable);
    Ok(match column {
        "description" => optional_text(value)?.map_or(SqlValue::Null, SqlValue::Text),
        "name" => SqlValue::Text(text(value)?),
        "unitPrice" => {
            let price = number()?;
            if price < 0.0 && current.as_f64() != Some(price) {
                return Err(AppError::new(ErrorCode::PriceBelowZero));
            }
            SqlValue::Real(price)
        }
        "isExpirable" => match value.as_i64() {
            Some(flag @ (0 | 1)) => SqlValue::Integer(flag),
            _ => return Err(unavailable()),
        },
        "productionDate" | "expirationDate" => match optional_text(value)? {
            Some(date) => SqlValue::Text(storage_date(&date)?),
            None => SqlValue::Null,
        },
        "date" | "payDueDate" => SqlValue::Text(storage_date(&text(value)?)?),
        "discount" => {
            let discount = number()?;
            let (total, paid) = money(connection, table, id)?;
            let old = current.as_f64().unwrap_or_default();
            let new_total = total + cents(old)? - cents(discount)?;
            if new_total < paid.max(0) {
                return Err(AppError::new(ErrorCode::PaidExceedsTotal));
            }
            SqlValue::Real(discount)
        }
        "customerId" | "providerId" => {
            let other = text(value)?;
            let (kind, refusal) = if column == "customerId" {
                ("Customer", ErrorCode::CustomerNotInInventory)
            } else {
                ("Provider", ErrorCode::ProviderNotInInventory)
            };
            let belongs: bool = connection.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM \"{kind}\" o JOIN \"{table}\" r
                         ON r.inventoryId = o.inventoryId WHERE o.id = ?1 AND r.id = ?2)"
                ),
                params![other, id],
                |row| row.get(0),
            )?;
            if !belongs {
                return Err(AppError::new(refusal));
            }
            SqlValue::Text(other)
        }
        _ => return Err(unavailable()),
    })
}

fn set(record_type: &str, id: &str, field: &str, value: Json) -> FieldSet {
    FieldSet {
        record_type: record_type.to_owned(),
        id: id.to_owned(),
        field: field.to_owned(),
        value,
    }
}

fn field_value(
    subject: &Subject<'_, '_, '_>,
    value: Option<&FieldValue>,
    side: Option<&str>,
    new_password: Option<&str>,
) -> Result<Effects, AppError> {
    let field = subject.field()?;
    let record_type = subject.record_type.as_str();
    let is_password = field == "password";
    let mut side_write = None;
    let chosen = match (side, new_password) {
        (Some(key), None) => {
            subject.require("Side", key)?;
            let write = write_ref(key)?;
            let chosen = written(subject.connection(), &write, record_type, subject.id, field)?
                .ok_or_else(unavailable)?;
            side_write = Some(write);
            chosen
        }
        (None, Some(typed)) if is_password && !typed.is_empty() => {
            Json::String(password::hash(typed)?)
        }
        // A password is never taken as a value: that would store it as typed.
        (None, None) if !is_password => match value {
            None => Json::Null,
            Some(FieldValue::Flag(flag)) => Json::from(i64::from(*flag)),
            Some(FieldValue::Number(number)) => Json::from(*number),
            Some(FieldValue::Text(text)) => Json::from(text.as_str()),
        },
        _ => return Err(unavailable()),
    };
    let stored = write_field(subject, record_type, subject.id, field, &chosen)?;
    let choice = match side_write {
        Some(write) if is_password => v2::Choice::Value {
            value: None,
            write: Some(write),
        },
        _ => v2::Choice::Value {
            value: Some(stored.clone()),
            write: None,
        },
    };
    let mut effects = Effects::new(choice);
    effects
        .sets
        .push(set(record_type, subject.id, field, stored));
    Ok(effects)
}

// ---- deletes, duplicates, the last admin and inventory -------------------------------------------

fn delete_record(context: &Context<'_, '_>, record_type: &str, id: &str) -> Result<(), AppError> {
    let (transaction, actor) = (context.transaction, context.actor);
    match record_type {
        "Customer" => drop(customers::delete_in(transaction, id)?),
        "Provider" => drop(providers::delete_in(transaction, id)?),
        "ProductBatch" => drop(products::delete_in(transaction, actor, id)?),
        "Sale" => drop(sales::delete_in(transaction, actor, id)?),
        "Purchase" => drop(purchases::delete_in(transaction, actor, id)?),
        "User" => drop(users::delete_in(transaction, id)?),
        "Inventory" => inventories::delete_in(transaction, id)?,
        // Offered only for a product without batches; normal work has no delete of one to call.
        "Product" => {
            transaction.execute("DELETE FROM Product WHERE id = ?1", [id])?;
        }
        _ => return Err(unavailable()),
    }
    Ok(())
}

fn delete(subject: &Subject<'_, '_, '_>) -> Result<Effects, AppError> {
    // For the last inventory, the one that is left is deleted.
    let (record_type, id) = if subject.about.conflict_type == ConflictType::LastInventory.as_str() {
        let target = subject.targets.first().ok_or_else(unavailable)?;
        ("Inventory", target.id.as_str())
    } else {
        (subject.record_type.as_str(), subject.id)
    };
    delete_record(subject.context, record_type, id)?;
    Ok(Effects::new(v2::Choice::Delete {}))
}

/// Gives the deleted customer's sales, or provider's purchases, to another and deletes it.
fn move_records(subject: &Subject<'_, '_, '_>, to: &str) -> Result<Effects, AppError> {
    let record_type = subject.record_type.as_str();
    subject.require(record_type, to)?;
    let (table, column) = match record_type {
        "Customer" => ("Sale", "customerId"),
        "Provider" => ("Purchase", "providerId"),
        _ => return Err(unavailable()),
    };
    let connection = subject.connection();
    let records: Vec<String> = connection
        .prepare(&format!(
            "SELECT id FROM \"{table}\" WHERE \"{column}\" = ?1 ORDER BY id"
        ))?
        .query_map([subject.id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut effects = Effects::new(v2::Choice::Move { to: to.to_owned() });
    for record in records {
        let stored = write_field(subject, table, &record, column, &Json::from(to))?;
        effects.sets.push(set(table, &record, column, stored));
    }
    delete_record(subject.context, record_type, subject.id)?;
    Ok(effects)
}

/// The value the sides of a duplicate share, as the change of `id` wrote it.
fn contested(subject: &Subject<'_, '_, '_>, id: &str, field: &str) -> Result<Json, AppError> {
    let mut value = None;
    for part in &subject.about.parts {
        if part.role == "involved" || part.record_id != id {
            continue;
        }
        let seq = u64::try_from(part.seq).map_err(|_| unavailable())?;
        let write = WriteRef(part.device_id.clone(), seq);
        value = written(
            subject.connection(),
            &write,
            &subject.record_type,
            id,
            field,
        )?
        .filter(|value| !value.is_null())
        .or(value);
    }
    value.ok_or_else(unavailable)
}

/// The keeper takes the contested value, after the others have given it up.
fn assign(
    subject: &Subject<'_, '_, '_>,
    keeper: &str,
    others: &BTreeMap<String, Option<String>>,
) -> Result<Effects, AppError> {
    let field = subject.field()?;
    let record_type = subject.record_type.as_str();
    subject.require(record_type, keeper)?;
    for id in others.keys() {
        subject.require(record_type, id)?;
    }
    if others.contains_key(keeper) {
        return Err(unavailable());
    }
    if subject
        .targets
        .iter()
        .any(|target| target.id != keeper && !others.contains_key(&target.id))
    {
        return Err(AppError::new(ErrorCode::ChoiceIncomplete));
    }
    let value = contested(subject, keeper, field)?;
    let mut sets = Vec::new();
    let mut stored_others = BTreeMap::new();
    for (id, other) in others {
        let other = match other {
            Some(other) if field == "phone" => normalize_phone(Some(other)),
            other => other.clone(),
        };
        let other = other.map_or(Json::Null, Json::String);
        let stored = write_field(subject, record_type, id, field, &other)?;
        stored_others.insert(id.clone(), optional_text(&stored)?);
        sets.push(set(record_type, id, field, stored));
    }
    let stored = write_field(subject, record_type, keeper, field, &value)?;
    sets.push(set(record_type, keeper, field, stored));
    let mut effects = Effects::new(v2::Choice::Assign {
        keeper: keeper.to_owned(),
        others: stored_others,
    });
    effects.sets = sets;
    Ok(effects)
}

/// Makes `admin` an admin, then applies the change of `user` that the last-admin rule held.
fn promote(subject: &Subject<'_, '_, '_>, admin: &str, user: &str) -> Result<Effects, AppError> {
    subject.require("User", admin)?;
    subject.require("HeldUser", user)?;
    let connection = subject.connection();
    let mut deletes = false;
    for part in &subject.about.parts {
        if part.role == "held" && part.record_id == user {
            deletes |= operations(connection, &part.device_id, part.seq)?
                .iter()
                .any(|operation| {
                    matches!(operation, Operation::Delete(delete)
                        if delete.record_type == "User" && delete.id == user)
                });
        }
    }
    let mut effects = Effects::new(v2::Choice::Promote {
        admin: admin.to_owned(),
        user: user.to_owned(),
    });
    let stored = write_field(subject, "User", admin, "role", &Json::from("admin"))?;
    effects.sets.push(set("User", admin, "role", stored));
    if deletes {
        delete_record(subject.context, "User", user)?;
    } else {
        let stored = write_field(subject, "User", user, "role", &Json::from("assistant"))?;
        effects.sets.push(set("User", user, "role", stored));
    }
    Ok(effects)
}

/// Brings `inventory` back and deletes the one that was left. The normal delete refuses the only
/// inventory there is, and once the restore replays the held delete of that one applies by itself, so
/// its rows go first: they are then counted for the preview, and the replay orders the two.
fn swap(subject: &Subject<'_, '_, '_>, inventory: &str) -> Result<Effects, AppError> {
    subject.require("Inventory", inventory)?;
    let connection = subject.connection();
    let writers: Vec<(String, i64)> = connection
        .prepare(
            "SELECT DISTINCT d.deviceId, t.seq FROM ChangeTouch t
             JOIN Device d ON d.localId = t.device
             JOIN \"Change\" c ON c.device = t.device AND c.seq = t.seq
             WHERE t.recordType = 'Inventory' AND t.recordId = ?1 AND c.status = 'ready'
             ORDER BY d.deviceId, t.seq",
        )?
        .query_map([inventory], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut deletes = Vec::new();
    for (device, seq) in writers {
        let gone = operations(connection, &device, seq)?
            .iter()
            .any(|operation| {
                matches!(operation, Operation::Delete(delete)
                    if delete.record_type == "Inventory" && delete.id == inventory)
            });
        if gone {
            let seq = u64::try_from(seq).map_err(|_| unavailable())?;
            deletes.push(WriteRef(device, seq));
        }
    }
    // The one the rule held goes. An earlier decision may have removed that one and left another of
    // the conflict's in its place, which then goes instead; it can be the held one that comes back.
    let mut others: Vec<_> = subject
        .about
        .parts
        .iter()
        .filter(|part| {
            part.role != "involved"
                && part.record_type == "Inventory"
                && part.record_id != inventory
        })
        .collect();
    others.sort_by_key(|part| part.role != "held");
    let mut deleted = false;
    for part in others {
        let there: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM Inventory WHERE id = ?1)",
            [&part.record_id],
            |row| row.get(0),
        )?;
        if there {
            inventories::delete_rows_in(subject.context.transaction, &part.record_id)?;
            deleted = true;
            break;
        }
    }
    // A swap is a restore and a delete.
    if !deleted {
        return Err(unavailable());
    }
    let mut effects = Effects::new(v2::Choice::Swap {
        inventory: inventory.to_owned(),
    });
    effects.direct.push(v2::Op::Restore {
        record_type: "Inventory".to_owned(),
        id: inventory.to_owned(),
        deletes,
    });
    Ok(effects)
}

// ---- counts and money ----------------------------------------------------------------------------

fn recount(subject: &Subject<'_, '_, '_>, count: i32) -> Result<Effects, AppError> {
    let context = subject.context;
    let now: i64 = subject.connection().query_row(
        "SELECT quantity FROM ProductBatch WHERE id = ?1",
        [subject.id],
        |row| row.get(0),
    )?;
    record_covering(
        context.transaction,
        context.actor,
        subject.id,
        i64::from(count) - now,
        Purpose::Recount,
        &context.conflict.id,
    )?;
    Ok(Effects::new(v2::Choice::Count {
        count: i64::from(count),
    }))
}

fn cents(amount: f64) -> Result<i64, AppError> {
    // A sum of prices carries float error, so it is rounded before the check of `to_cents`.
    to_cents((amount * 100.0).round() / 100.0)
}

/// The total and the paid amount of a sale or purchase, in cents.
fn money(connection: &Connection, record_type: &str, id: &str) -> Result<(i64, i64), AppError> {
    let (items, column) = match record_type {
        "Sale" => ("SaleItem", "saleId"),
        "Purchase" => ("PurchaseItem", "purchaseId"),
        _ => return Err(unavailable()),
    };
    let (total, paid): (f64, f64) = connection
        .query_row(
            &format!(
                "SELECT COALESCE((SELECT SUM(quantity * unitPrice) FROM {items}
                     WHERE {column} = s.id), 0) - COALESCE(s.discount, 0), s.paidAmount
                 FROM \"{record_type}\" s WHERE s.id = ?1"
            ),
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    Ok((cents(total)?, cents(paid)?))
}

fn target<'i>(record_type: &str, id: &'i str) -> PaymentTarget<'i> {
    if record_type == "Sale" {
        PaymentTarget::Sale(id)
    } else {
        PaymentTarget::Purchase(id)
    }
}

fn paid_amount(subject: &Subject<'_, '_, '_>, amount: f64) -> Result<Effects, AppError> {
    let context = subject.context;
    let record_type = subject.record_type.as_str();
    let wanted = to_cents(amount)?;
    let (total, paid) = money(subject.connection(), record_type, subject.id)?;
    if wanted < 0 {
        return Err(AppError::new(ErrorCode::PaidBelowZero));
    }
    if wanted > total {
        return Err(AppError::new(ErrorCode::PaidExceedsTotal));
    }
    record_payment(
        context.transaction,
        context.actor,
        target(record_type, subject.id),
        wanted - paid,
        PaymentKind::Correction,
    )?;
    Ok(Effects::new(v2::Choice::Amount { cents: wanted }))
}

/// Records that the money above the total was returned; nothing to return is not offered.
fn return_extra(context: &Context<'_, '_>, record_type: &str, id: &str) -> Result<(), AppError> {
    let (total, paid) = money(context.transaction, record_type, id)?;
    if paid <= total {
        return Err(unavailable());
    }
    return_payment(
        context.transaction,
        context.actor,
        target(record_type, id),
        paid - total,
        &context.conflict.id,
    )
}

fn returned(subject: &Subject<'_, '_, '_>) -> Result<Effects, AppError> {
    return_extra(subject.context, &subject.record_type, subject.id)?;
    Ok(Effects::new(v2::Choice::Returned {}))
}

fn remove(subject: &Subject<'_, '_, '_>, payments: &[String]) -> Result<Effects, AppError> {
    let context = subject.context;
    if payments.is_empty() {
        return Err(AppError::new(ErrorCode::ChoiceIncomplete));
    }
    for payment in payments {
        subject.require("Payment", payment)?;
        remove_payment(
            context.transaction,
            context.actor,
            payment,
            &context.conflict.id,
        )?;
    }
    let (total, paid) = money(subject.connection(), &subject.record_type, subject.id)?;
    if paid < 0 || paid > total {
        return Err(AppError::new(ErrorCode::ChoiceIncomplete));
    }
    Ok(Effects::new(v2::Choice::Remove {
        payments: payments.to_vec(),
    }))
}

// ---- answers to the problems of a choice ---------------------------------------------------------

/// The sale or purchase `id` names.
fn record_of(connection: &Connection, id: &str) -> Result<&'static str, AppError> {
    let sale: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM Sale WHERE id = ?1)",
        [id],
        |row| row.get(0),
    )?;
    Ok(if sale { "Sale" } else { "Purchase" })
}

/// Only the money of a sale or purchase that the choice leaves with more paid than its total is
/// answered (format contract, `also`); any other is `CHOICE_NOT_AVAILABLE`. What another conflict
/// was about before is answered only when the choice reports it (`reported`).
fn answer_money(
    subject: &Subject<'_, '_, '_>,
    answers: &BTreeMap<String, MoneyAnswer>,
    reported: &BTreeSet<(&str, String)>,
) -> Result<BTreeMap<String, v2::Money>, AppError> {
    let context = subject.context;
    let mut stored = BTreeMap::new();
    for (id, answer) in answers {
        let record_type = record_of(context.transaction, id)?;
        let (total, paid) = money(context.transaction, record_type, id)?;
        let anothers =
            subject.over_before.contains(id) && !reported.contains(&(record_type, id.clone()));
        if anothers || paid <= total {
            return Err(unavailable());
        }
        let money = match answer {
            MoneyAnswer::Returned(_) => {
                return_extra(context, record_type, id)?;
                v2::Money::Returned(v2::Returned::Returned)
            }
            MoneyAnswer::Removed(payments) if !payments.is_empty() => {
                for payment in payments {
                    let of_record: bool = context.transaction.query_row(
                        "SELECT EXISTS (SELECT 1 FROM Payment
                             WHERE id = ?1 AND (saleId = ?2 OR purchaseId = ?2))",
                        params![payment, id],
                        |row| row.get(0),
                    )?;
                    if !of_record {
                        return Err(unavailable());
                    }
                    remove_payment(
                        context.transaction,
                        context.actor,
                        payment,
                        &context.conflict.id,
                    )?;
                }
                v2::Money::Removed(payments.clone())
            }
            MoneyAnswer::Removed(_) => return Err(unavailable()),
        };
        stored.insert(id.clone(), money);
    }
    Ok(stored)
}

/// Settles what `also` answers of the problems in `effects`, after the writes of the choice itself.
/// `edited` is the record whose lines the choice sets, which an answer can't change.
fn answer(
    subject: &Subject<'_, '_, '_>,
    also: Option<&AlsoInput>,
    edited: Option<&str>,
    effects: &mut Effects,
) -> Result<Option<v2::Also>, AppError> {
    let context = subject.context;
    let mut missing = BTreeMap::new();
    let mut extra = BTreeSet::new();
    for problem in std::mem::take(&mut effects.problems) {
        match problem {
            ledger::Problem::MissingUnits { batch_id, units } => {
                *missing.entry(batch_id).or_insert(0) += units;
            }
            ledger::Problem::ExtraMoney {
                record_type,
                record_id,
                ..
            } => {
                extra.insert((record_type, record_id));
            }
        }
    }
    let stored = match also {
        None => None,
        Some(also) => {
            // Read before the cancels delete the lines.
            let mut cancelled = BTreeSet::new();
            for part in &also.cover {
                if let CoverInput::Cancel { sale_id } = part {
                    let lines = sale_lines(context.transaction, sale_id)?;
                    cancelled.extend(lines.into_iter().map(|line| line.batch_id));
                }
            }
            let cover = cover_parts(
                subject,
                &also.cover,
                Cover::Answer {
                    missing: &missing,
                    edited,
                },
            )?;
            let answered = cover
                .iter()
                .filter_map(|part| match part {
                    v2::Cover::HandedOver { batch_id, .. }
                    | v2::Cover::OtherBatch { batch_id, .. }
                    | v2::Cover::Reduce { batch_id, .. } => Some(batch_id),
                    v2::Cover::Cancel { .. } => None,
                })
                .chain(&cancelled);
            for batch in answered {
                if let Some(&units) = missing.get(batch) {
                    effects.covers.insert(batch.clone(), units);
                }
            }
            Some(v2::Also {
                money: answer_money(subject, &also.money, &extra)?,
                cover,
            })
        }
    };
    for (batch_id, units) in missing {
        if !effects.covers.contains_key(&batch_id) {
            effects
                .problems
                .push(ledger::Problem::MissingUnits { batch_id, units });
        }
    }
    for (record_type, record_id) in extra {
        let (total, paid) = money(context.transaction, record_type, &record_id)?;
        if paid > total {
            effects.problems.push(ledger::Problem::ExtraMoney {
                record_type,
                record_id,
                cents: paid - total,
            });
        }
    }
    Ok(stored)
}

// ---- a side, or new lines ------------------------------------------------------------------------

fn keep_side(
    subject: &Subject<'_, '_, '_>,
    side: &str,
    also: Option<&AlsoInput>,
) -> Result<Effects, AppError> {
    subject.require("Side", side)?;
    let write = write_ref(side)?;
    let pick = v2::Op::Pick {
        record_type: subject.record_type.clone(),
        id: subject.id.to_owned(),
        field: subject.field()?.to_owned(),
        write: write.clone(),
    };
    chosen(subject, pick, also, |also| v2::Choice::KeepSide {
        write: write.clone(),
        also,
    })
}

/// The decision of `side` counts (research R3).
fn adopt(
    subject: &Subject<'_, '_, '_>,
    side: &str,
    also: Option<&AlsoInput>,
) -> Result<Effects, AppError> {
    subject.require("Side", side)?;
    let write = write_ref(side)?;
    let op = v2::Op::Adopt {
        write: write.clone(),
    };
    chosen(subject, op, also, |also| v2::Choice::Adopt {
        write: write.clone(),
        also,
    })
}

/// A choice that only names what applies, with the answers to what that causes.
fn chosen(
    subject: &Subject<'_, '_, '_>,
    op: v2::Op,
    also: Option<&AlsoInput>,
    choice: impl Fn(Option<v2::Also>) -> v2::Choice,
) -> Result<Effects, AppError> {
    let plain = choice(None);
    let mut effects = Effects::new(plain.clone());
    effects.direct.push(op.clone());
    let Some(also) = also else {
        return Ok(effects);
    };
    // The answers are normal writes on the data that the named change gives.
    let before = open_shortages(subject)?;
    subject.context.stage(plain, vec![op])?;
    for (batch_id, units) in open_shortages(subject)? {
        // Only what it brings: other shortages are decided on their own.
        let units = units - before.get(&batch_id).copied().unwrap_or(0);
        if units > 0 {
            effects
                .problems
                .push(ledger::Problem::MissingUnits { batch_id, units });
        }
    }
    let also = answer(subject, Some(also), None, &mut effects)?;
    // What stays unanswered shows as the problem it is when the decision is replayed.
    effects.problems.clear();
    effects.choice = choice(also);
    Ok(effects)
}

// ---- checking again ------------------------------------------------------------------------------

/// The decision stands. For a shortage, `counts` has the real count of every batch it touched, and a
/// count that differs is recorded as a stock correction (FR-047a). If none of those batches is left,
/// there is nothing to count, and the shortage's own batch is recorded with 0: the format asks a
/// count of a shortage.
fn confirm(
    subject: &Subject<'_, '_, '_>,
    counts: &BTreeMap<String, i32>,
) -> Result<Effects, AppError> {
    for (batch, &count) in counts {
        subject.require("ProductBatch", batch)?;
        if count < 0 {
            return Err(unavailable());
        }
    }
    if subject
        .targets
        .iter()
        .any(|target| !counts.contains_key(&target.id))
    {
        return Err(AppError::new(ErrorCode::ChoiceIncomplete));
    }
    if subject.targets.is_empty() && subject.about.conflict_type == ConflictType::Shortage.as_str()
    {
        return Ok(Effects::new(v2::Choice::Confirm {
            counts: BTreeMap::from([(subject.id.to_owned(), 0)]),
        }));
    }
    let context = subject.context;
    for (batch, &count) in counts {
        let now: i64 = subject.connection().query_row(
            "SELECT quantity FROM ProductBatch WHERE id = ?1",
            [batch],
            |row| row.get(0),
        )?;
        if i64::from(count) != now {
            record_covering(
                context.transaction,
                context.actor,
                batch,
                i64::from(count) - now,
                Purpose::Recount,
                &context.conflict.id,
            )?;
        }
    }
    Ok(Effects::new(v2::Choice::Confirm {
        counts: counts
            .iter()
            .map(|(batch, &count)| (batch.clone(), i64::from(count)))
            .collect(),
    }))
}

/// The missing units of each batch that has an open shortage.
fn open_shortages(subject: &Subject<'_, '_, '_>) -> Result<BTreeMap<String, i64>, AppError> {
    let short = subject
        .connection()
        .prepare("SELECT scopeId, units FROM Conflict WHERE type = 'shortage' AND state = 'open'")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(short)
}

/// The lines of a sale or purchase as a choice holds them.
fn stored_lines(
    connection: &Connection,
    record_type: &str,
    id: &str,
) -> Result<Vec<v2::ChoiceLine>, AppError> {
    let (items, column) = if record_type == "Sale" {
        ("SaleItem", "saleId")
    } else {
        ("PurchaseItem", "purchaseId")
    };
    let lines = connection
        .prepare(&format!(
            "SELECT productId, batchId, quantity, unitPrice FROM {items}
             WHERE {column} = ?1 ORDER BY rowid"
        ))?
        .query_map([id], |row| {
            Ok(v2::ChoiceLine {
                product_id: row.get(0)?,
                batch_id: row.get(1)?,
                quantity: row.get(2)?,
                unit_price: row.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(lines)
}

fn edit_sale(
    context: &Context<'_, '_>,
    id: &str,
    lines: &[LineInput],
    discount: f64,
) -> Result<Vec<ledger::Problem>, AppError> {
    // Only a purchase makes products.
    if lines.iter().any(|line| line.name.is_some()) {
        return Err(unavailable());
    }
    let (inventory, input) = context.transaction.query_row(
        "SELECT inventoryId, customerId, date, payDueDate, paidAmount FROM Sale WHERE id = ?1",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                SaleInput {
                    user_id: context.actor.id.clone(),
                    customer_id: Some(row.get(1)?),
                    date: row.get(2)?,
                    pay_due_date: row.get(3)?,
                    paid_amount: row.get(4)?,
                    discount: Some(discount),
                    customer_firstname: None,
                    customer_lastname: None,
                    customer_phone: None,
                    customer_address: None,
                    products: lines
                        .iter()
                        .map(|line| SaleLineInput {
                            id: line.product_id.clone(),
                            quantity: line.quantity,
                            unit_price: line.unit_price,
                        })
                        .collect(),
                },
            ))
        },
    )?;
    let (_, problems) = sales::update_with_items_in(
        context.transaction,
        context.actor,
        &inventory,
        id,
        &input,
        OnProblem::Report,
    )?;
    Ok(problems)
}

fn edit_purchase(
    context: &Context<'_, '_>,
    id: &str,
    lines: &[LineInput],
    discount: f64,
) -> Result<Vec<ledger::Problem>, AppError> {
    let (inventory, input) = context.transaction.query_row(
        "SELECT inventoryId, providerId, date, payDueDate, paidAmount FROM Purchase WHERE id = ?1",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                PurchaseInput {
                    user_id: context.actor.id.clone(),
                    provider_id: Some(row.get(1)?),
                    date: row.get(2)?,
                    pay_due_date: row.get(3)?,
                    paid_amount: row.get(4)?,
                    discount: Some(discount),
                    provider_name: None,
                    provider_phone: None,
                    provider_address: None,
                    products: lines
                        .iter()
                        .map(|line| PurchaseLineInput {
                            id: line.name.is_none().then(|| line.product_id.clone()),
                            name: line.name.clone(),
                            is_expirable: line.is_expirable,
                            quantity: line.quantity,
                            unit_price: line.unit_price,
                            production_date: line.production_date.clone(),
                            expiration_date: line.expiration_date.clone(),
                        })
                        .collect(),
                },
            ))
        },
    )?;
    let (_, problems) = purchases::update_with_items_in(
        context.transaction,
        context.actor,
        &inventory,
        id,
        &input,
        OnProblem::Report,
    )?;
    Ok(problems)
}

fn edit(
    subject: &Subject<'_, '_, '_>,
    lines: &[LineInput],
    discount: f64,
    also: Option<&AlsoInput>,
) -> Result<Effects, AppError> {
    let context = subject.context;
    let (record_type, id) = (subject.record_type.as_str(), subject.id);
    let unnamed = |line: &LineInput| {
        line.name
            .as_deref()
            .is_some_and(|name| name.is_empty() || !line.product_id.is_empty())
    };
    if lines.is_empty() || lines.iter().any(|line| line.quantity <= 0 || unnamed(line)) {
        return Err(unavailable());
    }
    let before = stored_lines(subject.connection(), record_type, id)?;
    let old_discount = column_value(subject.connection(), record_type, id, "discount")?;
    let problems = match record_type {
        "Sale" => edit_sale(context, id, lines, discount)?,
        "Purchase" => edit_purchase(context, id, lines, discount)?,
        _ => return Err(unavailable()),
    };
    let stored = stored_lines(subject.connection(), record_type, id)?;
    let new_discount = column_value(subject.connection(), record_type, id, "discount")?;
    let mut side_wrote = false;
    for part in &subject.about.parts {
        if part.role != "involved" && part.record_id == id {
            let seq = u64::try_from(part.seq).map_err(|_| unavailable())?;
            let write = WriteRef(part.device_id.clone(), seq);
            side_wrote |=
                written(subject.connection(), &write, record_type, id, "discount")?.is_some();
        }
    }
    let mut effects = Effects::new(v2::Choice::Keep {});
    // Without a change of the lines the decision still has to say something.
    if side_wrote || old_discount.as_f64() != new_discount.as_f64() || before == stored {
        effects
            .sets
            .push(set(record_type, id, "discount", new_discount));
    }
    effects.problems = problems;
    let also = answer(subject, also, Some(id), &mut effects)?;
    effects.choice = v2::Choice::Edit {
        lines: stored,
        discount,
        also,
    };
    Ok(effects)
}

// ---- covering missing units ----------------------------------------------------------------------

/// What the parts cover.
#[derive(Clone, Copy)]
enum Cover<'m> {
    /// The shortage of the conflict: its batch, and the sales and batches it offers.
    Conflict,
    /// Units a choice finds missing. `edited` is the record whose lines the choice sets.
    Answer {
        missing: &'m BTreeMap<String, i64>,
        edited: Option<&'m str>,
    },
}

/// The sales that can give up units of `batch`, those that ran short first.
fn short_sales(
    subject: &Subject<'_, '_, '_>,
    batch: &str,
    cover: Cover<'_>,
) -> Result<Vec<String>, AppError> {
    let conflict = subject.about;
    let connection = subject.connection();
    let sides = |held: bool| -> Result<Vec<String>, AppError> {
        let found = connection
            .prepare(
                "SELECT p.recordId FROM ConflictPart p
                 JOIN \"Change\" c ON c.device = p.device AND c.seq = p.seq
                 WHERE p.conflictId = ?1 AND p.recordType = 'Sale' AND p.role <> 'involved'
                     AND (p.role = 'held') = ?2
                 ORDER BY c.clockMs, c.counter",
            )?
            .query_map(params![conflict.id, held], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(found)
    };
    Ok(match cover {
        Cover::Conflict => {
            let mut sales = sides(true)?;
            // Without a short sale the shortage is of a purchase or a correction.
            if !sales.is_empty() {
                sales.extend(sides(false)?);
            }
            sales
        }
        Cover::Answer { edited, .. } => connection
            .prepare(
                "SELECT i.saleId FROM SaleItem i JOIN Sale s ON s.id = i.saleId
                 WHERE i.batchId = ?1 AND i.saleId <> ?2
                 GROUP BY i.saleId ORDER BY s.updatedAt DESC, i.saleId",
            )?
            .query_map(params![batch, edited.unwrap_or_default()], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?,
    })
}

fn sale_lines(connection: &Connection, sale: &str) -> Result<Vec<sales::ExactLine>, AppError> {
    stored_lines(connection, "Sale", sale)?
        .into_iter()
        .map(|line| {
            Ok(sales::ExactLine {
                product_id: line.product_id,
                batch_id: line.batch_id,
                quantity: i32::try_from(line.quantity)
                    .map_err(|_| AppError::internal("a quantity is out of range"))?,
                unit_price: line.unit_price,
            })
        })
        .collect()
}

/// Takes up to `units` of `batch` off the lines, the last first. Returns the lines' parts taken.
fn take_off(lines: &mut [sales::ExactLine], batch: &str, units: i32) -> Vec<sales::ExactLine> {
    let mut left = units;
    let mut taken = Vec::new();
    for line in lines.iter_mut().rev().filter(|line| line.batch_id == batch) {
        let part = line.quantity.min(left);
        if part <= 0 {
            continue;
        }
        line.quantity -= part;
        left -= part;
        taken.push(sales::ExactLine {
            quantity: part,
            ..line.clone()
        });
    }
    taken
}

fn quantity_of(lines: &[sales::ExactLine]) -> i32 {
    lines.iter().map(|line| line.quantity).sum()
}

/// Cancels, then the new lines of each sale at once, then the movements.
fn cover_parts(
    subject: &Subject<'_, '_, '_>,
    parts: &[CoverInput],
    cover: Cover<'_>,
) -> Result<Vec<v2::Cover>, AppError> {
    let context = subject.context;
    let connection = subject.connection();
    let check_batch = |batch: &str, units: i32| -> Result<(), AppError> {
        let short = match cover {
            Cover::Conflict => batch == subject.id,
            Cover::Answer { missing, .. } => missing.contains_key(batch),
        };
        (short && units > 0).then_some(()).ok_or_else(unavailable)
    };
    let check_sale = |sale: &str| -> Result<(), AppError> {
        let offered = match cover {
            Cover::Conflict => subject.offers("Sale", sale),
            Cover::Answer { edited, .. } => edited != Some(sale),
        };
        offered.then_some(()).ok_or_else(unavailable)
    };

    let mut stored = Vec::new();
    let mut named = BTreeSet::new();
    for part in parts {
        if let CoverInput::Cancel { sale_id } = part {
            check_sale(sale_id)?;
            if !named.insert(sale_id.as_str()) {
                return Err(unavailable());
            }
            // An answer takes back units that are missing, so the sale must hold some.
            if let Cover::Answer { missing, .. } = cover {
                if !sale_lines(connection, sale_id)?
                    .iter()
                    .any(|line| missing.contains_key(&line.batch_id))
                {
                    return Err(unavailable());
                }
            }
            sales::delete_in(context.transaction, context.actor, sale_id)?;
            stored.push(v2::Cover::Cancel {
                sale_id: sale_id.clone(),
            });
        }
    }

    // The new lines of each sale that changes.
    let mut edits: BTreeMap<String, Vec<sales::ExactLine>> = BTreeMap::new();
    for part in parts {
        if let CoverInput::Reduce {
            sale_id,
            batch_id,
            units,
        } = part
        {
            check_batch(batch_id, *units)?;
            check_sale(sale_id)?;
            if !named.insert(sale_id.as_str()) {
                return Err(unavailable());
            }
            let mut lines = sale_lines(connection, sale_id)?;
            let taken = take_off(&mut lines, batch_id, *units);
            // A sale that would be left empty is cancelled instead.
            if quantity_of(&taken) != *units || quantity_of(&lines) == 0 {
                return Err(unavailable());
            }
            edits.insert(sale_id.clone(), lines);
            stored.push(v2::Cover::Reduce {
                sale_id: sale_id.clone(),
                batch_id: batch_id.clone(),
                units: i64::from(*units),
            });
        }
    }

    let mut taken_from: BTreeMap<&str, i64> = BTreeMap::new();
    let mut movements = Vec::new();
    for part in parts {
        match part {
            CoverInput::HandedOver { batch_id, units } => {
                check_batch(batch_id, *units)?;
                movements.push((batch_id, i64::from(*units), Purpose::HandedOver));
                stored.push(v2::Cover::HandedOver {
                    batch_id: batch_id.clone(),
                    units: i64::from(*units),
                });
            }
            CoverInput::OtherBatch {
                batch_id,
                other_batch_id,
                units,
            } => {
                check_batch(batch_id, *units)?;
                if batch_id == other_batch_id {
                    return Err(unavailable());
                }
                if matches!(cover, Cover::Conflict) {
                    subject.require("ProductBatch", other_batch_id)?;
                }
                let stock: i64 = connection
                    .query_row(
                        "SELECT o.quantity FROM ProductBatch o JOIN ProductBatch b
                             ON b.productId = o.productId WHERE o.id = ?1 AND b.id = ?2",
                        params![other_batch_id, batch_id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .ok_or_else(unavailable)?;
                let used = taken_from.entry(other_batch_id).or_default();
                *used += i64::from(*units);
                if *used > stock {
                    return Err(AppError::new(ErrorCode::InsufficientStock));
                }
                let sales = short_sales(subject, batch_id, cover)?;
                if sales.is_empty() {
                    movements.push((other_batch_id, -i64::from(*units), Purpose::OtherBatch));
                    movements.push((batch_id, i64::from(*units), Purpose::OtherBatch));
                } else {
                    let mut left = *units;
                    for sale in sales {
                        if left == 0
                            || parts.iter().any(|part| {
                                matches!(part,
                            CoverInput::Cancel { sale_id } if *sale_id == sale)
                            })
                        {
                            continue;
                        }
                        let mut lines = match edits.get(&sale) {
                            Some(lines) => lines.clone(),
                            None => sale_lines(connection, &sale)?,
                        };
                        let moved = take_off(&mut lines, batch_id, left);
                        if moved.is_empty() {
                            continue;
                        }
                        left -= quantity_of(&moved);
                        lines.extend(moved.into_iter().map(|line| sales::ExactLine {
                            batch_id: other_batch_id.clone(),
                            ..line
                        }));
                        edits.insert(sale, lines);
                    }
                    if left > 0 {
                        return Err(unavailable());
                    }
                }
                stored.push(v2::Cover::OtherBatch {
                    batch_id: batch_id.clone(),
                    other_batch_id: other_batch_id.clone(),
                    units: i64::from(*units),
                });
            }
            CoverInput::Reduce { .. } | CoverInput::Cancel { .. } => {}
        }
    }

    for (sale, lines) in edits {
        // A lower total can leave more paid than it; `run` reports it from the replay.
        sales::replace_exact_lines_in(
            context.transaction,
            context.actor,
            &sale,
            &lines,
            OnProblem::Report,
        )?;
    }
    for (batch, change, purpose) in movements {
        record_covering(
            context.transaction,
            context.actor,
            batch,
            change,
            purpose,
            &context.conflict.id,
        )?;
    }
    Ok(stored)
}

fn cover(
    subject: &Subject<'_, '_, '_>,
    parts: &[CoverInput],
    also: Option<&AlsoInput>,
) -> Result<Effects, AppError> {
    let units = subject.about.units.ok_or_else(unavailable)?;
    let parts = cover_parts(subject, parts, Cover::Conflict)?;
    let also = match also {
        // More parts belong in `parts`; only the money of the sales is answered here.
        Some(also) if also.cover.is_empty() => Some(v2::Also {
            money: answer_money(subject, &also.money, &BTreeSet::new())?,
            cover: Vec::new(),
        }),
        Some(_) => return Err(unavailable()),
        None => None,
    };
    let mut effects = Effects::new(v2::Choice::Cover { parts, also });
    effects.covers.insert(subject.id.to_owned(), units);
    Ok(effects)
}
