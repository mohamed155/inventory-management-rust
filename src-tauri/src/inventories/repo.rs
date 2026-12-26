use rusqlite::{Connection, OptionalExtension, Row, Transaction};
use serde::Serialize;
use specta::Type;
use uuid::Uuid;

use crate::error::{AppError, ErrorCode};
use crate::handover::preferences::CurrencyCode;
use crate::sync::actor::acting_user;
use crate::sync::transaction::LoggedTransaction;
use crate::time;

/// An inventory returned across the IPC boundary.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub id: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
    /// Empty only between the upgrade and the currency handover (spec 011, research R12).
    pub currency: Option<CurrencyCode>,
}

struct InventoryRecord {
    id: String,
    name: String,
    created_at: String,
    updated_at: String,
    currency: Option<String>,
}

fn read_inventory(row: &Row<'_>) -> rusqlite::Result<InventoryRecord> {
    Ok(InventoryRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
        currency: row.get(4)?,
    })
}

fn bridge_inventory(record: InventoryRecord) -> Result<Inventory, AppError> {
    let created_at = time::parse_db(&rusqlite::types::Value::Text(record.created_at))
        .map(time::to_bridge)
        .map_err(|error| AppError::with_detail(ErrorCode::Database, error.to_string()))?;
    let updated_at = time::parse_db(&rusqlite::types::Value::Text(record.updated_at))
        .map(time::to_bridge)
        .map_err(|error| AppError::with_detail(ErrorCode::Database, error.to_string()))?;
    Ok(Inventory {
        id: record.id,
        name: record.name,
        created_at,
        updated_at,
        currency: record.currency.as_deref().and_then(CurrencyCode::from_code),
    })
}

/// Lists inventories in the same SQLite text order used by Prisma.
pub fn get_all(connection: &Connection) -> Result<Vec<Inventory>, AppError> {
    let mut statement = connection.prepare(
        "SELECT id, name, createdAt, updatedAt, currency FROM Inventory ORDER BY createdAt ASC",
    )?;
    let records = statement
        .query_map([], read_inventory)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    records.into_iter().map(bridge_inventory).collect()
}

/// Creates an inventory with a Prisma-compatible UUID and timestamps, in `currency` or EGP.
pub fn create(
    connection: &Connection,
    name: &str,
    currency: Option<CurrencyCode>,
    user_id: &str,
) -> Result<Inventory, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let inventory = create_in(&transaction, name, currency)?;
    transaction.commit()?;
    Ok(inventory)
}

/// The inner part of [`create`], in the caller's change (spec 012, research R6).
pub fn create_in(
    transaction: &Transaction<'_>,
    name: &str,
    currency: Option<CurrencyCode>,
) -> Result<Inventory, AppError> {
    let id = Uuid::new_v4().to_string();
    let timestamp = time::current_db_time();
    let currency = currency.unwrap_or(CurrencyCode::Egp).code();
    transaction.execute(
        "INSERT INTO Inventory (id, name, createdAt, updatedAt, currency) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id, name, timestamp, timestamp, currency],
    )?;
    bridge_inventory(InventoryRecord {
        id,
        name: name.to_owned(),
        created_at: timestamp.clone(),
        updated_at: timestamp,
        currency: Some(currency.to_owned()),
    })
}

/// Looks up an inventory by id.
pub fn get_by_id(connection: &Connection, id: &str) -> Result<Option<Inventory>, AppError> {
    connection
        .query_row(
            "SELECT id, name, createdAt, updatedAt, currency FROM Inventory WHERE id = ?1",
            [id],
            read_inventory,
        )
        .optional()?
        .map(bridge_inventory)
        .transpose()
}

/// Returns the number of inventories.
pub fn count(connection: &Connection) -> Result<i64, AppError> {
    Ok(connection.query_row("SELECT count(*) FROM Inventory", [], |row| row.get(0))?)
}

/// Changes the given name and currency and refreshes the Prisma-format update timestamp.
pub fn update(
    connection: &Connection,
    id: &str,
    name: Option<&str>,
    currency: Option<CurrencyCode>,
    user_id: &str,
) -> Result<Inventory, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let updated = update_in(&transaction, id, name, currency)?;
    transaction.commit()?;
    Ok(updated)
}

/// The inner part of [`update`], in the caller's change (spec 012, research R6).
pub fn update_in(
    transaction: &Transaction<'_>,
    id: &str,
    name: Option<&str>,
    currency: Option<CurrencyCode>,
) -> Result<Inventory, AppError> {
    // A resolution writes through here, so the rule of the normal rename form is checked here too.
    let name = name.map(str::trim);
    if name == Some("") {
        return Err(AppError::new(ErrorCode::ChoiceNotAvailable));
    }
    let changed = transaction.execute(
        "UPDATE Inventory SET name = COALESCE(?1, name), currency = COALESCE(?2, currency), updatedAt = ?3 WHERE id = ?4",
        rusqlite::params![name, currency.map(CurrencyCode::code), time::current_db_time(), id],
    )?;
    if changed == 0 {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    let updated = get_by_id(transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    Ok(updated)
}

/// Gives the device's currency to every inventory that has none, once after an upgrade
/// (spec 011, research R12).
///
/// The filled values are one change marked "before upgrade" with no user, and the handover is marked
/// done in the same transaction, so an interrupted call is repeated at the next start.
pub fn adopt_device_currency(
    connection: &Connection,
    currency: CurrencyCode,
) -> Result<(), AppError> {
    let pending: bool = connection.query_row(
        "SELECT currencyPending FROM SyncState WHERE id = 1",
        [],
        |row| row.get(0),
    )?;
    if !pending {
        return Ok(());
    }
    // With no empty currency nothing is captured, so no change is logged.
    let transaction = LoggedTransaction::begin_before_upgrade(connection)?;
    transaction.execute(
        "UPDATE Inventory SET currency = ?1 WHERE currency IS NULL",
        [currency.code()],
    )?;
    transaction.execute("UPDATE SyncState SET currencyPending = 0 WHERE id = 1", [])?;
    transaction.commit()
}

/// Deletes an inventory and all its data, including its sales and purchases, with the
/// last-inventory check in the same immediate transaction (FR-020, D16).
pub fn delete(connection: &Connection, id: &str, user_id: &str) -> Result<(), AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    delete_in(&transaction, id)?;
    transaction.commit()?;
    Ok(())
}

/// The inner part of [`delete`], in the caller's change (spec 012, research R6).
pub fn delete_in(transaction: &Transaction<'_>, id: &str) -> Result<(), AppError> {
    let inventory_count: i64 =
        transaction.query_row("SELECT count(*) FROM Inventory", [], |row| row.get(0))?;
    if inventory_count <= 1 {
        return Err(AppError::new(ErrorCode::LastInventory));
    }
    delete_rows_in(transaction, id)
}

/// [`delete_in`] without the check that another inventory stays, for a resolution that brings one back
/// in the same change (spec 012).
pub(crate) fn delete_rows_in(transaction: &Transaction<'_>, id: &str) -> Result<(), AppError> {
    // Sales and purchases restrict the deletion of their customers and providers, so they go
    // first. Their items cascade with them, and the rest cascades with the inventory itself.
    transaction.execute("DELETE FROM Sale WHERE inventoryId = ?1", [id])?;
    transaction.execute("DELETE FROM Purchase WHERE inventoryId = ?1", [id])?;
    let deleted = transaction.execute("DELETE FROM Inventory WHERE id = ?1", [id])?;
    if deleted == 0 {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    Ok(())
}
