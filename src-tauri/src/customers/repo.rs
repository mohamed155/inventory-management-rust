use rusqlite::{
    params, params_from_iter, types::Value, Connection, OptionalExtension, Row, Transaction,
};

use crate::contacts::{
    build_filter_clause, classify_constraint, normalize_phone, page_offset, ConstraintKind, Page,
    SortDirection,
};
use crate::error::{AppError, ErrorCode};
use crate::sync::actor::acting_user;
use crate::sync::transaction::LoggedTransaction;
use crate::time;

use super::{Customer, CustomerInput, CustomerListParams, CustomerPick, CustomerSort};

pub fn list_paginated(
    connection: &Connection,
    inventory_id: &str,
    params: &CustomerListParams,
) -> Result<Page<Customer>, AppError> {
    let offset = page_offset(params.page)?;
    let filter = build_filter_clause(
        inventory_id,
        &[
            ("firstname", params.filter.firstname.as_deref()),
            ("lastname", params.filter.lastname.as_deref()),
            ("phone", params.filter.phone.as_deref()),
            ("address", params.filter.address.as_deref()),
        ],
    );
    let (sort_column, direction) = match (params.sort, params.direction) {
        (Some(CustomerSort::Firstname), direction) => ("firstname", direction),
        (Some(CustomerSort::Lastname), direction) => ("lastname", direction),
        (Some(CustomerSort::Phone), direction) => ("phone", direction),
        (Some(CustomerSort::Address), direction) => ("address", direction),
        (None, _) => ("id", Some(SortDirection::Asc)),
    };
    let direction = match direction {
        Some(SortDirection::Desc) => "DESC",
        Some(SortDirection::Asc) | None => "ASC",
    };

    let sql = format!(
        "SELECT id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt FROM Customer WHERE {} ORDER BY {sort_column} {direction} LIMIT 10 OFFSET ?",
        filter.sql
    );
    let mut parameters: Vec<Value> = filter.params.iter().cloned().map(Value::Text).collect();
    parameters.push(Value::Integer(i64::from(offset)));
    let mut statement = connection.prepare(&sql)?;
    let data = statement
        .query_map(params_from_iter(parameters.iter()), row_to_customer)?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(parse_customer_dates)
        .collect::<Result<Vec<_>, _>>()?;

    let count_sql = format!(
        "SELECT COUNT(*) FROM (SELECT id FROM Customer WHERE {} LIMIT -1 OFFSET 0)",
        filter.sql
    );
    let total =
        connection.query_row(&count_sql, params_from_iter(filter.params.iter()), |row| {
            row.get::<_, i64>(0)
        })?;
    let total = i32::try_from(total)
        .map_err(|_| AppError::internal("customer count exceeds IPC number range"))?;

    Ok(Page { data, total })
}

fn row_to_customer(row: &Row<'_>) -> rusqlite::Result<Customer> {
    Ok(Customer {
        id: row.get(0)?,
        firstname: row.get(1)?,
        lastname: row.get(2)?,
        phone: row.get(3)?,
        address: row.get(4)?,
        inventory_id: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn parse_customer_dates(mut customer: Customer) -> Result<Customer, AppError> {
    customer.created_at = parse_date(&customer.created_at)?;
    customer.updated_at = parse_date(&customer.updated_at)?;
    Ok(customer)
}

fn parse_date(value: &str) -> Result<String, AppError> {
    time::parse_db(&Value::Text(value.to_owned()))
        .map(time::to_bridge)
        .map_err(|error| AppError::internal(error.to_string()))
}

fn fetch_by_id(connection: &Connection, id: &str) -> Result<Option<Customer>, AppError> {
    connection
        .query_row(
            "SELECT id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt FROM Customer WHERE id = ?",
            [id],
            row_to_customer,
        )
        .optional()?
        .map(parse_customer_dates)
        .transpose()
}

pub fn list_all(
    connection: &Connection,
    inventory_id: &str,
) -> Result<Vec<CustomerPick>, AppError> {
    let mut statement = connection.prepare(
        "SELECT id, firstname, lastname FROM Customer WHERE inventoryId = ? LIMIT -1 OFFSET 0",
    )?;
    let rows = statement.query_map([inventory_id], |row| {
        Ok(CustomerPick {
            id: row.get(0)?,
            firstname: row.get(1)?,
            lastname: row.get(2)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

pub fn get_by_id(connection: &Connection, id: &str) -> Result<Option<Customer>, AppError> {
    fetch_by_id(connection, id)
}

pub fn create(
    connection: &Connection,
    inventory_id: &str,
    input: &CustomerInput,
    user_id: &str,
) -> Result<Customer, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let customer = create_in_transaction(&transaction, inventory_id, input)?;
    transaction.commit()?;
    Ok(customer)
}

/// Inserts a customer under a caller-owned transaction using the shared phone rules.
pub fn create_in_transaction(
    transaction: &Transaction<'_>,
    inventory_id: &str,
    input: &CustomerInput,
) -> Result<Customer, AppError> {
    let phone = normalize_phone(input.phone.as_deref());
    if let Some(phone) = phone.as_deref() {
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM Customer WHERE inventoryId = ?1 AND phone = ?2)",
            (inventory_id, phone),
            |row| row.get(0),
        )?;
        if exists {
            return Err(AppError::new(ErrorCode::PhoneConflict));
        }
    }

    let id = uuid::Uuid::new_v4().to_string();
    let now = time::current_db_time();
    if let Err(error) = transaction.execute(
        "INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![id, input.firstname, input.lastname, phone, input.address, inventory_id, now, now],
    ) {
        return Err(map_create_error(error));
    }
    fetch_by_id(transaction, &id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))
}

pub fn update(
    connection: &Connection,
    id: &str,
    input: &CustomerInput,
    user_id: &str,
) -> Result<Customer, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let customer = update_in(&transaction, id, input)?;
    transaction.commit()?;
    Ok(customer)
}

/// The inner part of [`update`], in the caller's change (spec 012, research R6).
pub fn update_in(
    transaction: &Transaction<'_>,
    id: &str,
    input: &CustomerInput,
) -> Result<Customer, AppError> {
    let existing = transaction
        .query_row(
            "SELECT inventoryId FROM Customer WHERE id = ?",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let inventory_id = existing.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    let phone = normalize_phone(input.phone.as_deref());
    if let Some(phone) = phone.as_deref() {
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM Customer WHERE inventoryId = ? AND phone = ? AND id <> ?)",
            (&inventory_id, phone, id),
            |row| row.get(0),
        )?;
        if exists {
            return Err(AppError::new(ErrorCode::PhoneConflict));
        }
    }

    let now = time::current_db_time();
    let result = transaction.execute(
        "UPDATE Customer SET firstname = ?, lastname = ?, phone = ?, address = ?, updatedAt = ? WHERE id = ?",
        (&input.firstname, &input.lastname, phone, &input.address, &now, id),
    );
    if let Err(error) = result {
        return Err(map_write_error(error));
    }
    let customer =
        fetch_by_id(transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    Ok(customer)
}

fn map_create_error(error: rusqlite::Error) -> AppError {
    match classify_constraint(&error) {
        Some(ConstraintKind::Unique) => AppError::new(ErrorCode::PhoneConflict),
        Some(ConstraintKind::ForeignKey) => AppError::new(ErrorCode::NotFound),
        None => error.into(),
    }
}

fn map_write_error(error: rusqlite::Error) -> AppError {
    match classify_constraint(&error) {
        Some(ConstraintKind::Unique) => AppError::new(ErrorCode::PhoneConflict),
        Some(ConstraintKind::ForeignKey) => AppError::new(ErrorCode::CustomerHasSales),
        None if error.to_string() == "FOREIGN KEY constraint failed" => {
            AppError::new(ErrorCode::CustomerHasSales)
        }
        None => error.into(),
    }
}

pub fn delete(connection: &Connection, id: &str, user_id: &str) -> Result<Customer, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let deleted = delete_in(&transaction, id)?;
    transaction.commit()?;
    Ok(deleted)
}

/// The inner part of [`delete`], in the caller's change (spec 012, research R6).
pub fn delete_in(transaction: &Transaction<'_>, id: &str) -> Result<Customer, AppError> {
    if fetch_by_id(transaction, id)?.is_none() {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    let has_sales: bool = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM Sale WHERE customerId = ?)",
        [id],
        |row| row.get(0),
    )?;
    if has_sales {
        return Err(AppError::new(ErrorCode::CustomerHasSales));
    }

    let deleted = transaction
        .query_row(
            "DELETE FROM Customer WHERE id = ? RETURNING id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt",
            [id],
            row_to_customer,
        )
        .map_err(map_write_error)
        .and_then(parse_customer_dates)?;
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use rusqlite::{Connection, Transaction, TransactionBehavior};

    use crate::customers::CustomerInput;
    use crate::error::ErrorCode;

    use super::create_in_transaction;

    #[test]
    fn customer_insert_helper_uses_callers_transaction_and_phone_rules() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE Customer (
                    id TEXT PRIMARY KEY,
                    firstname TEXT NOT NULL,
                    lastname TEXT NOT NULL,
                    phone TEXT,
                    address TEXT,
                    inventoryId TEXT NOT NULL,
                    createdAt TEXT NOT NULL,
                    updatedAt TEXT NOT NULL
                );
                CREATE UNIQUE INDEX Customer_inventoryId_phone_key
                    ON Customer(inventoryId, phone);",
            )
            .unwrap();
        let transaction =
            Transaction::new_unchecked(&connection, TransactionBehavior::Immediate).unwrap();
        let input = CustomerInput {
            firstname: "First".to_owned(),
            lastname: "Last".to_owned(),
            phone: Some(" 010 123 ".to_owned()),
            address: None,
        };

        let customer = create_in_transaction(&transaction, "inventory", &input).unwrap();
        assert_eq!(customer.phone.as_deref(), Some("010 123"));
        let duplicate = create_in_transaction(&transaction, "inventory", &input).unwrap_err();
        assert_eq!(duplicate.code, ErrorCode::PhoneConflict);

        transaction.rollback().unwrap();
        let count: i64 = connection
            .query_row("SELECT count(*) FROM Customer", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
}
