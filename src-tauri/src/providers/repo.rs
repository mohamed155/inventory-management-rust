use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row, Transaction};
use uuid::Uuid;

use crate::contacts::{self, ConstraintKind, FilterClause, Page};
use crate::error::{AppError, ErrorCode};
use crate::sync::actor::acting_user;
use crate::sync::transaction::LoggedTransaction;
use crate::time;

use super::{
    Provider, ProviderFilter, ProviderInput, ProviderListParams, ProviderPick, ProviderSort,
};

struct ProviderRecord {
    id: String,
    name: String,
    phone: Option<String>,
    address: Option<String>,
    inventory_id: String,
    created_at: String,
    updated_at: String,
}

fn read_record(row: &Row<'_>) -> rusqlite::Result<ProviderRecord> {
    Ok(ProviderRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        phone: row.get(2)?,
        address: row.get(3)?,
        inventory_id: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

fn bridge_record(record: ProviderRecord) -> Result<Provider, AppError> {
    let created_at = time::parse_db(&Value::Text(record.created_at))
        .map(time::to_bridge)
        .map_err(|error| AppError::with_detail(ErrorCode::Database, error.to_string()))?;
    let updated_at = time::parse_db(&Value::Text(record.updated_at))
        .map(time::to_bridge)
        .map_err(|error| AppError::with_detail(ErrorCode::Database, error.to_string()))?;
    Ok(Provider {
        id: record.id,
        name: record.name,
        phone: record.phone,
        address: record.address,
        inventory_id: record.inventory_id,
        created_at,
        updated_at,
    })
}

fn get_record(connection: &Connection, id: &str) -> Result<Option<Provider>, AppError> {
    connection
        .query_row(
            "SELECT id, name, phone, address, inventoryId, createdAt, updatedAt \
             FROM Provider WHERE id = ?1",
            [id],
            read_record,
        )
        .optional()?
        .map(bridge_record)
        .transpose()
}

fn filter_clause(inventory_id: &str, filter: &ProviderFilter) -> FilterClause {
    contacts::build_filter_clause(
        inventory_id,
        &[
            ("name", filter.name.as_deref()),
            ("phone", filter.phone.as_deref()),
            ("address", filter.address.as_deref()),
        ],
    )
}

fn sort_clause(sort: Option<ProviderSort>, direction: Option<contacts::SortDirection>) -> String {
    let column = match sort {
        Some(ProviderSort::Name) => Some("name"),
        Some(ProviderSort::Phone) => Some("phone"),
        Some(ProviderSort::Address) => Some("address"),
        None => None,
    };
    let direction = match direction {
        Some(contacts::SortDirection::Asc) => Some("ASC"),
        Some(contacts::SortDirection::Desc) => Some("DESC"),
        None => None,
    };
    match (column, direction) {
        (Some(column), Some(direction)) => format!("{column} {direction}"),
        _ => "id ASC".to_owned(),
    }
}

fn filter_values(clause: &FilterClause) -> Vec<Value> {
    clause.params.iter().cloned().map(Value::Text).collect()
}

/// Returns one inventory-scoped provider page and the matching total count.
pub fn list_paginated(
    connection: &Connection,
    inventory_id: &str,
    params: &ProviderListParams,
) -> Result<Page<Provider>, AppError> {
    let offset = contacts::page_offset(params.page)?;
    let clause = filter_clause(inventory_id, &params.filter);
    let sort = sort_clause(params.sort, params.direction);
    let offset_parameter = clause.params.len() + 1;
    let sql = format!(
        "SELECT id, name, phone, address, inventoryId, createdAt, updatedAt \
         FROM Provider WHERE {} ORDER BY {sort} LIMIT 10 OFFSET ?{offset_parameter}",
        clause.sql
    );
    let mut values = filter_values(&clause);
    values.push(Value::Integer(i64::from(offset)));
    let mut statement = connection.prepare(&sql)?;
    let records = statement
        .query_map(params_from_iter(values.iter()), read_record)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let count_sql = format!(
        "SELECT COUNT(*) FROM (SELECT id FROM Provider WHERE {} LIMIT -1 OFFSET 0)",
        clause.sql
    );
    let total: i64 =
        connection.query_row(&count_sql, params_from_iter(clause.params.iter()), |row| {
            row.get(0)
        })?;
    let total = i32::try_from(total)
        .map_err(|_| AppError::internal("provider count exceeds IPC number range"))?;

    Ok(Page {
        data: records
            .into_iter()
            .map(bridge_record)
            .collect::<Result<Vec<_>, _>>()?,
        total,
    })
}

/// Lists the provider picker rows in the inventory index's natural row order.
pub fn list_all(
    connection: &Connection,
    inventory_id: &str,
) -> Result<Vec<ProviderPick>, AppError> {
    let mut statement = connection
        .prepare("SELECT id, name FROM Provider WHERE inventoryId = ?1 LIMIT -1 OFFSET 0")?;
    let rows = statement
        .query_map([inventory_id], |row| {
            Ok(ProviderPick {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Looks up a provider by id without inventory scoping, matching the current app.
pub fn get_by_id(connection: &Connection, id: &str) -> Result<Option<Provider>, AppError> {
    get_record(connection, id)
}

fn has_phone_conflict(
    connection: &Connection,
    inventory_id: &str,
    phone: &str,
    except_id: Option<&str>,
) -> Result<bool, AppError> {
    let found = if let Some(except_id) = except_id {
        connection
            .query_row(
                "SELECT 1 FROM Provider WHERE inventoryId = ?1 AND phone = ?2 AND id <> ?3 LIMIT 1",
                params![inventory_id, phone, except_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some()
    } else {
        connection
            .query_row(
                "SELECT 1 FROM Provider WHERE inventoryId = ?1 AND phone = ?2 LIMIT 1",
                params![inventory_id, phone],
                |_| Ok(()),
            )
            .optional()?
            .is_some()
    };
    Ok(found)
}

fn map_write_error(error: rusqlite::Error, foreign_key_code: ErrorCode) -> AppError {
    let foreign_key_message = error.to_string() == "FOREIGN KEY constraint failed";
    match contacts::classify_constraint(&error) {
        Some(ConstraintKind::Unique) => AppError::new(ErrorCode::PhoneConflict),
        Some(ConstraintKind::ForeignKey) => AppError::new(foreign_key_code),
        None if foreign_key_message => AppError::new(foreign_key_code),
        None => AppError::from(error),
    }
}

/// Inserts a provider using the caller's transaction and current phone conflict rules.
pub fn create_in_transaction(
    transaction: &Transaction<'_>,
    inventory_id: &str,
    input: &ProviderInput,
) -> Result<Provider, AppError> {
    let phone = contacts::normalize_phone(input.phone.as_deref());
    if let Some(phone) = phone.as_deref() {
        if has_phone_conflict(transaction, inventory_id, phone, None)? {
            return Err(AppError::new(ErrorCode::PhoneConflict));
        }
    }
    let id = Uuid::new_v4().to_string();
    let created_at = time::current_db_time();
    let updated_at = created_at.clone();
    if let Err(error) = transaction.execute(
        "INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            input.name,
            phone,
            input.address,
            inventory_id,
            created_at,
            updated_at
        ],
    ) {
        return Err(map_write_error(error, ErrorCode::NotFound));
    }
    let provider =
        get_record(transaction, &id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    Ok(provider)
}

/// Creates a provider with the current app's phone normalization and conflict rules.
pub fn create(
    connection: &Connection,
    inventory_id: &str,
    input: &ProviderInput,
    user_id: &str,
) -> Result<Provider, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let provider = create_in_transaction(&transaction, inventory_id, input)?;
    transaction.commit()?;
    Ok(provider)
}

/// Updates a provider while preserving its inventory and created timestamp.
pub fn update(
    connection: &Connection,
    id: &str,
    input: &ProviderInput,
    user_id: &str,
) -> Result<Provider, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let provider = update_in(&transaction, id, input)?;
    transaction.commit()?;
    Ok(provider)
}

/// The inner part of [`update`], in the caller's change (spec 012, research R6).
pub fn update_in(
    transaction: &Transaction<'_>,
    id: &str,
    input: &ProviderInput,
) -> Result<Provider, AppError> {
    let inventory_id: Option<String> = transaction
        .query_row(
            "SELECT inventoryId FROM Provider WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    let inventory_id = inventory_id.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    let phone = contacts::normalize_phone(input.phone.as_deref());
    if let Some(phone) = phone.as_deref() {
        if has_phone_conflict(transaction, &inventory_id, phone, Some(id))? {
            return Err(AppError::new(ErrorCode::PhoneConflict));
        }
    }
    let updated_at = time::current_db_time();
    if let Err(error) = transaction.execute(
        "UPDATE Provider SET name = ?1, phone = ?2, address = ?3, updatedAt = ?4 WHERE id = ?5",
        params![input.name, phone, input.address, updated_at, id],
    ) {
        return Err(map_write_error(error, ErrorCode::Database));
    }
    let provider =
        get_record(transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    Ok(provider)
}

/// Deletes an unreferenced provider and returns its deleted row.
pub fn delete(connection: &Connection, id: &str, user_id: &str) -> Result<Provider, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let deleted = delete_in(&transaction, id)?;
    transaction.commit()?;
    Ok(deleted)
}

/// The inner part of [`delete`], in the caller's change (spec 012, research R6).
pub fn delete_in(transaction: &Transaction<'_>, id: &str) -> Result<Provider, AppError> {
    if get_record(transaction, id)?.is_none() {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    let has_purchases: bool = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM Purchase WHERE providerId = ?1)",
        [id],
        |row| row.get(0),
    )?;
    if has_purchases {
        return Err(AppError::new(ErrorCode::ProviderHasPurchases));
    }

    let records = {
        let mut statement = transaction.prepare(
            "DELETE FROM Provider WHERE id = ?1 \
             RETURNING id, name, phone, address, inventoryId, createdAt, updatedAt",
        )?;
        let query_result = statement.query_map([id], read_record);
        match query_result {
            Ok(records) => records.collect::<rusqlite::Result<Vec<_>>>(),
            Err(error) => Err(error),
        }
    };
    let record = match records {
        Ok(mut records) => records
            .pop()
            .ok_or_else(|| AppError::new(ErrorCode::NotFound))?,
        Err(error) => return Err(map_write_error(error, ErrorCode::ProviderHasPurchases)),
    };
    let deleted = bridge_record(record)?;
    Ok(deleted)
}
