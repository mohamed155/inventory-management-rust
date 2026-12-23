use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use specta::Type;
use uuid::Uuid;

use crate::error::{AppError, ErrorCode};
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
}

struct InventoryRecord {
    id: String,
    name: String,
    created_at: String,
    updated_at: String,
}

fn read_inventory(row: &Row<'_>) -> rusqlite::Result<InventoryRecord> {
    Ok(InventoryRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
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
    })
}

/// Lists inventories in the same SQLite text order used by Prisma.
pub fn get_all(connection: &Connection) -> Result<Vec<Inventory>, AppError> {
    let mut statement = connection
        .prepare("SELECT id, name, createdAt, updatedAt FROM Inventory ORDER BY createdAt ASC")?;
    let records = statement
        .query_map([], read_inventory)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    records.into_iter().map(bridge_inventory).collect()
}

/// Creates an inventory with a Prisma-compatible UUID and timestamps.
pub fn create(connection: &Connection, name: &str, user_id: &str) -> Result<Inventory, AppError> {
    let actor = acting_user(connection, user_id)?;
    let id = Uuid::new_v4().to_string();
    let timestamp = time::current_db_time();
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    transaction.execute(
        "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![id, name, timestamp, timestamp],
    )?;
    transaction.commit()?;
    bridge_inventory(InventoryRecord {
        id,
        name: name.to_owned(),
        created_at: timestamp.clone(),
        updated_at: timestamp,
    })
}

/// Looks up an inventory by id.
pub fn get_by_id(connection: &Connection, id: &str) -> Result<Option<Inventory>, AppError> {
    connection
        .query_row(
            "SELECT id, name, createdAt, updatedAt FROM Inventory WHERE id = ?1",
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

/// Renames an inventory and refreshes its Prisma-format update timestamp.
pub fn update(
    connection: &Connection,
    id: &str,
    name: &str,
    user_id: &str,
) -> Result<Inventory, AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let changed = transaction.execute(
        "UPDATE Inventory SET name = ?1, updatedAt = ?2 WHERE id = ?3",
        rusqlite::params![name, time::current_db_time(), id],
    )?;
    if changed == 0 {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    let updated = get_by_id(&transaction, id)?.ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    transaction.commit()?;
    Ok(updated)
}

/// Deletes an inventory and all its data, including its sales and purchases, with the
/// last-inventory check in the same immediate transaction (FR-020, D16).
pub fn delete(connection: &Connection, id: &str, user_id: &str) -> Result<(), AppError> {
    let actor = acting_user(connection, user_id)?;
    let transaction = LoggedTransaction::begin(connection, &actor)?;
    let inventory_count: i64 =
        transaction.query_row("SELECT count(*) FROM Inventory", [], |row| row.get(0))?;
    if inventory_count <= 1 {
        return Err(AppError::new(ErrorCode::LastInventory));
    }
    // Sales and purchases restrict the deletion of their customers and providers, so they go
    // first. Their items cascade with them, and the rest cascades with the inventory itself.
    transaction.execute("DELETE FROM Sale WHERE inventoryId = ?1", [id])?;
    transaction.execute("DELETE FROM Purchase WHERE inventoryId = ?1", [id])?;
    let deleted = transaction.execute("DELETE FROM Inventory WHERE id = ?1", [id])?;
    if deleted == 0 {
        return Err(AppError::new(ErrorCode::NotFound));
    }
    transaction.commit()?;
    Ok(())
}
