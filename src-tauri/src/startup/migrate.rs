use rusqlite::Connection;

use super::StartupError;

include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

const RECOVERED_MIGRATIONS: [&str; 2] = [
    "20260528001455_multi_inventory",
    "20260528003620_fix_cascade_chain",
];

/// Returns embedded migrations not yet recorded, without changing the database.
pub fn pending(connection: &Connection) -> rusqlite::Result<Vec<&'static str>> {
    let recorded = if table_exists(connection, "_applied_migrations")? {
        let mut statement = connection.prepare("SELECT name FROM _applied_migrations")?;
        let names = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        names
    } else {
        Vec::new()
    };
    let recovery_needed = needs_multi_inventory_recovery(connection)?;

    Ok(MIGRATIONS
        .iter()
        .filter_map(|(name, _)| {
            let forced = recovery_needed && RECOVERED_MIGRATIONS.contains(name);
            (!recorded.iter().any(|record| record == name) || forced).then_some(*name)
        })
        .collect())
}

/// Creates the migration bookkeeping table without changing any records.
pub fn ensure_bookkeeping(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS \"_applied_migrations\" (\"name\" TEXT NOT NULL PRIMARY KEY)",
    )
}

/// Removes the two inconsistent migration records when Purchase lacks inventoryId.
pub fn apply_recovery_rule(connection: &Connection) -> rusqlite::Result<()> {
    if needs_multi_inventory_recovery(connection)?
        && table_exists(connection, "_applied_migrations")?
    {
        connection.execute(
            "DELETE FROM _applied_migrations WHERE name IN (?1, ?2)",
            RECOVERED_MIGRATIONS,
        )?;
    }
    Ok(())
}

/// Applies every pending embedded migration in byte-wise name order.
pub fn apply_pending(connection: &Connection) -> Result<(), StartupError> {
    apply_pending_inner(connection, false)
}

/// Applies pending migrations with a deliberate final-migration failure for tests.
#[cfg(feature = "fault-injection")]
pub fn apply_pending_with_fault_injection(connection: &Connection) -> Result<(), StartupError> {
    apply_pending_inner(connection, true)
}

/// Injects a failure into the first pending migration, keeping earlier migrations unapplied.
#[cfg(feature = "fault-injection")]
pub fn apply_pending_with_fault_injection_first_pending(
    connection: &Connection,
) -> Result<(), StartupError> {
    for (name, sql) in MIGRATIONS {
        if pending(connection)
            .map_err(|error| migration_error(name, error))?
            .contains(name)
        {
            return apply_migration_inner(connection, name, sql, true);
        }
    }
    Ok(())
}

fn apply_pending_inner(connection: &Connection, inject_failure: bool) -> Result<(), StartupError> {
    for (name, sql) in MIGRATIONS {
        if !pending(connection)
            .map_err(|error| migration_error(name, error))?
            .contains(name)
        {
            continue;
        }
        let inject = inject_failure && Some(*name) == MIGRATIONS.last().map(|(last, _)| *last);
        apply_migration_inner(connection, name, sql, inject)?;
    }
    Ok(())
}

/// Applies one migration and its bookkeeping row atomically.
pub fn apply_migration(connection: &Connection, name: &str, sql: &str) -> Result<(), StartupError> {
    apply_migration_inner(connection, name, sql, false)
}

fn apply_migration_inner(
    connection: &Connection,
    name: &str,
    sql: &str,
    inject_failure: bool,
) -> Result<(), StartupError> {
    connection
        .pragma_update(None, "foreign_keys", "OFF")
        .map_err(|error| migration_error(name, error))?;

    let result = (|| {
        connection
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|error| migration_error(name, error))?;
        let before = foreign_key_violation_count(connection)
            .map_err(|error| migration_error(name, error))?;
        let batch = if inject_failure {
            format!("{sql}\nINSERT INTO \"_fault_injection_missing_table\" (value) VALUES (1);")
        } else {
            sql.to_owned()
        };
        connection
            .execute_batch(&batch)
            .map_err(|error| migration_error(name, error))?;
        let after = foreign_key_violation_count(connection)
            .map_err(|error| migration_error(name, error))?;
        if after > before {
            return Err(migration_failure(
                name,
                format!("foreign key violations increased from {before} to {after}"),
            ));
        }
        connection
            .execute("INSERT INTO _applied_migrations (name) VALUES (?1)", [name])
            .map_err(|error| migration_error(name, error))?;
        connection
            .execute_batch("COMMIT")
            .map_err(|error| migration_error(name, error))
    })();

    if result.is_err() {
        let _ = connection.execute_batch("ROLLBACK");
    }
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|error| migration_error(name, error))?;
    result
}

fn migration_error(name: &str, error: rusqlite::Error) -> StartupError {
    let code = if matches!(&error, rusqlite::Error::SqliteFailure(failure, _)
        if matches!(failure.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
    {
        "DB_BUSY"
    } else {
        "DB_MIGRATION_FAILED"
    };
    StartupError::new(code, format!("migration {name}: {error}"), None)
}

fn migration_failure(name: &str, cause: String) -> StartupError {
    StartupError::new(
        "DB_MIGRATION_FAILED",
        format!("migration {name}: {cause}"),
        None,
    )
}

fn table_exists(connection: &Connection, table: &str) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )
}

fn needs_multi_inventory_recovery(connection: &Connection) -> rusqlite::Result<bool> {
    if !table_exists(connection, "Purchase")? {
        return Ok(false);
    }
    let mut statement = connection.prepare("PRAGMA table_info(\"Purchase\")")?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(!columns.iter().any(|column| column == "inventoryId"))
}

pub(crate) fn foreign_key_violation_count(connection: &Connection) -> rusqlite::Result<usize> {
    let mut statement = connection.prepare("PRAGMA foreign_key_check")?;
    let rows = statement
        .query_map([], |_| Ok(()))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.len())
}
