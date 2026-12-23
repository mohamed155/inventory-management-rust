use rusqlite::Connection;

use super::StartupError;
use crate::error::{AppError, ErrorCode};

include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

const RECOVERED_MIGRATIONS: [&str; 2] = [
    "20260528001455_multi_inventory",
    "20260528003620_fix_cascade_chain",
];

/// The Rust part of a migration (spec 011, research R10). It runs after the migration's SQL, in the
/// same transaction and before the foreign-key check, with foreign keys off. It must not begin, commit
/// or roll back. Its error text reaches the startup log, so it must never contain row data.
type MigrationStep = fn(&Connection) -> Result<(), AppError>;

/// The migrations that have a Rust step, by name.
const STEPS: &[(&str, MigrationStep)] = &[(
    "20261222000000_change_log",
    crate::sync::start::write_starting_changes,
)];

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
    apply_pending_inner(connection, STEPS, false)
}

/// Applies pending migrations with a deliberate final-migration failure for tests.
#[cfg(feature = "fault-injection")]
pub fn apply_pending_with_fault_injection(connection: &Connection) -> Result<(), StartupError> {
    apply_pending_inner(connection, STEPS, true)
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
            return apply_migration_inner(connection, name, sql, STEPS, true);
        }
    }
    Ok(())
}

fn apply_pending_inner(
    connection: &Connection,
    steps: &[(&str, MigrationStep)],
    inject_failure: bool,
) -> Result<(), StartupError> {
    for (name, sql) in MIGRATIONS {
        if !pending(connection)
            .map_err(|error| migration_error(name, error))?
            .contains(name)
        {
            continue;
        }
        let inject = inject_failure && Some(*name) == MIGRATIONS.last().map(|(last, _)| *last);
        apply_migration_inner(connection, name, sql, steps, inject)?;
    }
    Ok(())
}

/// Applies one migration and its bookkeeping row atomically.
pub fn apply_migration(connection: &Connection, name: &str, sql: &str) -> Result<(), StartupError> {
    apply_migration_inner(connection, name, sql, STEPS, false)
}

fn apply_migration_inner(
    connection: &Connection,
    name: &str,
    sql: &str,
    steps: &[(&str, MigrationStep)],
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
        connection
            .execute_batch(sql)
            .map_err(|error| migration_error(name, error))?;
        if let Some((_, step)) = steps.iter().find(|(migration, _)| *migration == name) {
            step(connection).map_err(|error| step_error(name, error))?;
        }
        if inject_failure {
            connection
                .execute_batch("INSERT INTO \"_fault_injection_missing_table\" (value) VALUES (1)")
                .map_err(|error| migration_error(name, error))?;
        }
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

fn step_error(name: &str, error: AppError) -> StartupError {
    let code = if error.code == ErrorCode::DbBusy {
        "DB_BUSY"
    } else {
        "DB_MIGRATION_FAILED"
    };
    let cause = match error.internal_detail() {
        Some(detail) => detail.to_owned(),
        None => format!("{:?}", error.code),
    };
    StartupError::new(code, format!("migration {name}: {cause}"), None)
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const NAME: &str = "test_migration";
    const SQL: &str = "CREATE TABLE made_by_sql (note TEXT NOT NULL);";

    fn database() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        ensure_bookkeeping(&connection).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE parent (id INTEGER PRIMARY KEY);
                 CREATE TABLE child (parent_id INTEGER REFERENCES parent(id));
                 CREATE TABLE kept (note TEXT NOT NULL);
                 INSERT INTO kept (note) VALUES ('before');",
            )
            .unwrap();
        connection
    }

    fn count(connection: &Connection, sql: &str) -> i64 {
        connection.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn assert_rolled_back(connection: &Connection) {
        assert_eq!(
            count(
                connection,
                "SELECT count(*) FROM sqlite_master WHERE name = 'made_by_sql'"
            ),
            0
        );
        assert_eq!(
            count(connection, "SELECT count(*) FROM _applied_migrations"),
            0
        );
        assert_eq!(
            count(
                connection,
                "SELECT count(*) FROM kept WHERE note = 'before'"
            ),
            1
        );
        assert_eq!(count(connection, "SELECT count(*) FROM child"), 0);
        assert_eq!(count(connection, "PRAGMA foreign_keys"), 1);
        assert!(connection.is_autocommit());
    }

    fn writes_into_the_new_table(connection: &Connection) -> Result<(), AppError> {
        assert!(!connection.is_autocommit());
        connection.execute("INSERT INTO made_by_sql (note) VALUES ('step')", [])?;
        Ok(())
    }

    #[test]
    fn the_step_runs_after_the_sql_and_commits_with_it() {
        let connection = database();
        apply_migration_inner(
            &connection,
            NAME,
            SQL,
            &[(NAME, writes_into_the_new_table)],
            false,
        )
        .unwrap();
        assert_eq!(count(&connection, "SELECT count(*) FROM made_by_sql"), 1);
        assert_eq!(
            count(&connection, "SELECT count(*) FROM _applied_migrations"),
            1
        );
    }

    #[test]
    fn a_failing_step_rolls_back_the_sql_and_its_own_writes() {
        fn fails(connection: &Connection) -> Result<(), AppError> {
            writes_into_the_new_table(connection)?;
            connection.execute("UPDATE kept SET note = 'changed'", [])?;
            Err(AppError::internal("step gave up"))
        }
        let connection = database();
        let error =
            apply_migration_inner(&connection, NAME, SQL, &[(NAME, fails)], false).unwrap_err();
        assert_eq!(error.code, "DB_MIGRATION_FAILED");
        assert_eq!(error.cause, "migration test_migration: step gave up");
        assert_rolled_back(&connection);
    }

    #[test]
    fn a_busy_step_is_reported_as_a_busy_database() {
        fn busy(_: &Connection) -> Result<(), AppError> {
            Err(AppError::new(ErrorCode::DbBusy))
        }
        let connection = database();
        let error =
            apply_migration_inner(&connection, NAME, SQL, &[(NAME, busy)], false).unwrap_err();
        assert_eq!(error.code, "DB_BUSY");
        assert_rolled_back(&connection);
    }

    #[test]
    fn the_foreign_key_check_runs_after_the_step() {
        fn orphans(connection: &Connection) -> Result<(), AppError> {
            connection.execute("INSERT INTO child (parent_id) VALUES (77)", [])?;
            Ok(())
        }
        let connection = database();
        let error =
            apply_migration_inner(&connection, NAME, SQL, &[(NAME, orphans)], false).unwrap_err();
        assert!(error.cause.contains("foreign key violations increased"));
        assert_rolled_back(&connection);
    }

    #[test]
    fn the_injected_fault_comes_after_the_step_and_leaves_the_file_unchanged() {
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        fn counted(connection: &Connection) -> Result<(), AppError> {
            writes_into_the_new_table(connection)?;
            connection.execute("UPDATE kept SET note = 'changed'", [])?;
            RUNS.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        let path = std::env::temp_dir().join(format!("migration-step-{}.db", uuid::Uuid::new_v4()));
        let connection = Connection::open(&path).unwrap();
        ensure_bookkeeping(&connection).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE kept (note TEXT NOT NULL); INSERT INTO kept VALUES ('before');",
            )
            .unwrap();
        let before = std::fs::read(&path).unwrap();

        let error =
            apply_migration_inner(&connection, NAME, SQL, &[(NAME, counted)], true).unwrap_err();

        assert_eq!(RUNS.load(Ordering::SeqCst), 1);
        assert!(error.cause.contains("_fault_injection_missing_table"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        drop(connection);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_step_runs_once_with_the_migration_it_is_named_for() {
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        fn counted(_: &Connection) -> Result<(), AppError> {
            RUNS.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        let (name, _) = *MIGRATIONS.last().unwrap();
        let connection = Connection::open_in_memory().unwrap();
        ensure_bookkeeping(&connection).unwrap();

        apply_pending_inner(&connection, &[(name, counted)], false).unwrap();
        apply_pending_inner(&connection, &[(name, counted)], false).unwrap();

        assert_eq!(RUNS.load(Ordering::SeqCst), 1);
    }
}
