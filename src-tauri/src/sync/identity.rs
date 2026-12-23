//! This device's identity, its change counter, and the dataset ID (spec 011, research R10 and R11,
//! data-model.md "SyncDataset" and "DeviceSelf"). The change counter is taken in the caller's transaction,
//! so it is given back if the change is not written.
//!
//! `device.json`, beside the database, records the ID and the highest `seq` known outside it. A database
//! that disagrees with it was copied or rolled back by hand, so it takes a new ID: a new ID is always safe,
//! reusing one is not.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::backup::safety::sync_directory;
use crate::error::AppError;
use crate::startup::report;

const RECORD_FILE: &str = "device.json";
const RECORD_PART: &str = "device.json.part";

/// The content of `device.json`.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutsideRecord {
    device_id: String,
    last_seq: i64,
}

/// This device: its number in `Device` and its ID, a lowercase UUID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThisDevice {
    pub local_id: i64,
    pub device_id: String,
}

/// Returns this device, creating its ID and its `DeviceSelf` row the first time. Runs in the caller's
/// transaction, with the data it logs.
pub fn ensure_this_device(transaction: &Transaction<'_>) -> Result<ThisDevice, AppError> {
    let existing = transaction
        .query_row(
            "SELECT d.localId, d.deviceId FROM DeviceSelf s JOIN Device d ON d.localId = s.device WHERE s.id = 1",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    if let Some((local_id, device_id)) = existing {
        return Ok(ThisDevice {
            local_id,
            device_id,
        });
    }
    let device_id = uuid::Uuid::new_v4().to_string();
    transaction.execute("INSERT INTO Device (deviceId) VALUES (?1)", [&device_id])?;
    let local_id = transaction.last_insert_rowid();
    transaction.execute(
        "INSERT INTO DeviceSelf (id, device, lastSeq) VALUES (1, ?1, 0)",
        [local_id],
    )?;
    Ok(ThisDevice {
        local_id,
        device_id,
    })
}

/// Takes this device's next `seq` (`DeviceSelf.lastSeq + 1`) in the caller's transaction. A transaction
/// that is rolled back gives the number back.
pub fn allocate_seq(transaction: &Transaction<'_>) -> Result<u64, AppError> {
    ensure_this_device(transaction)?;
    let last: i64 =
        transaction.query_row("SELECT lastSeq FROM DeviceSelf WHERE id = 1", [], |row| {
            row.get(0)
        })?;
    let next = last
        .checked_add(1)
        .ok_or_else(|| AppError::internal("change sequence is exhausted"))?;
    transaction.execute("UPDATE DeviceSelf SET lastSeq = ?1 WHERE id = 1", [next])?;
    u64::try_from(next).map_err(|_| AppError::internal("change sequence is negative"))
}

/// Gives this database a new ID, counting from 1 again. The old ID stays in `Device`, because past changes
/// name it.
pub fn replace_this_device(transaction: &Transaction<'_>) -> Result<ThisDevice, AppError> {
    transaction.execute("DELETE FROM DeviceSelf", [])?;
    ensure_this_device(transaction)
}

/// This device's ID and last `seq`, or `None` when the database has none, including a database from before
/// the change log.
fn stored_record(connection: &Connection) -> Result<Option<OutsideRecord>, AppError> {
    let has_table: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'DeviceSelf')",
        [],
        |row| row.get(0),
    )?;
    if !has_table {
        return Ok(None);
    }
    Ok(connection
        .query_row(
            "SELECT d.deviceId, s.lastSeq FROM DeviceSelf s JOIN Device d ON d.localId = s.device WHERE s.id = 1",
            [],
            |row| {
                Ok(OutsideRecord {
                    device_id: row.get(0)?,
                    last_seq: row.get(1)?,
                })
            },
        )
        .optional()?)
}

/// Whether the database already has an ID. Startup asks this before the migrations, which can create one.
pub fn has_identity(connection: &Connection) -> Result<bool, AppError> {
    Ok(stored_record(connection)?.is_some())
}

/// Whether `device.json` in `directory` names the database's ID and is not ahead of it. A missing or
/// unreadable file does not match.
fn matches_outside_record(connection: &Connection, directory: &Path) -> Result<bool, AppError> {
    let outside = fs::read(directory.join(RECORD_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<OutsideRecord>(&bytes).ok());
    Ok(match (stored_record(connection)?, outside) {
        (Some(stored), Some(outside)) => {
            stored.device_id == outside.device_id && outside.last_seq <= stored.last_seq
        }
        _ => false,
    })
}

/// Run after the migrations. An ID that the database had before them (`had_identity`) is kept only if
/// `device.json` agrees with it. Then records the ID outside the database.
pub fn check_at_startup(
    connection: &Connection,
    directory: &Path,
    had_identity: bool,
) -> Result<(), AppError> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)?;
    if had_identity && !matches_outside_record(&transaction, directory)? {
        replace_this_device(&transaction)?;
    } else {
        ensure_this_device(&transaction)?;
    }
    transaction.commit()?;
    record_outside(connection, directory)
}

/// Writes the database's ID and last `seq` to `device.json`. Call it at startup, after a restore, and before
/// any change is offered to another device. A file that cannot be written is only logged: the old one is
/// removed, so the next start takes a new ID.
pub fn record_outside(connection: &Connection, directory: &Path) -> Result<(), AppError> {
    let Some(record) = stored_record(connection)? else {
        return Ok(());
    };
    if let Err(error) = write_record(directory, &record) {
        let _ = fs::remove_file(directory.join(RECORD_PART));
        let _ = fs::remove_file(directory.join(RECORD_FILE));
        report::log_runtime_error(
            "device_record",
            &AppError::internal(format!("could not write device.json: {}", error.kind())),
        );
    }
    Ok(())
}

fn write_record(directory: &Path, record: &OutsideRecord) -> std::io::Result<()> {
    let part = directory.join(RECORD_PART);
    let mut file = File::create(&part)?;
    file.write_all(&serde_json::to_vec(record)?)?;
    file.sync_all()?;
    fs::rename(&part, directory.join(RECORD_FILE))?;
    // Losing the rename in a power cut only leaves an older record, which is safe.
    let _ = sync_directory(directory);
    Ok(())
}

/// The dataset ID, or `None` for a new install. A missing `SyncDataset` row and an empty value both mean
/// none.
pub fn dataset_id(connection: &Connection) -> Result<Option<String>, AppError> {
    let stored: Option<Option<String>> = connection
        .query_row(
            "SELECT datasetId FROM SyncDataset WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(stored.flatten())
}

/// Sets the dataset ID of a database that has none, as a lowercase UUID. Setting the ID it already has is
/// accepted. Setting a different one is refused, because a database keeps the ID it adopted (FR-047).
pub fn set_dataset_id(transaction: &Transaction<'_>, id: &str) -> Result<(), AppError> {
    let canonical = uuid::Uuid::parse_str(id)
        .map_err(|_| AppError::internal("dataset ID is not a UUID"))?
        .to_string();
    match dataset_id(transaction)? {
        Some(current) if current == canonical => return Ok(()),
        Some(_) => {
            return Err(AppError::internal(
                "database already has a different dataset ID",
            ))
        }
        None => {}
    }
    transaction.execute(
        "INSERT INTO SyncDataset (id, datasetId) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET datasetId = excluded.datasetId",
        [&canonical],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startup::migrate;

    const OTHER_DATASET: &str = "7d444840-9dc0-11d1-b245-5ffdce74fad2";
    const DATASET: &str = "123e4567-e89b-42d3-a456-426614174000";

    /// A migrated in-memory database, the same schema a new install has.
    fn connection() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        migrate::ensure_bookkeeping(&connection).unwrap();
        migrate::apply_pending(&connection).unwrap();
        connection
    }

    fn device_rows(connection: &Connection) -> i64 {
        connection
            .query_row("SELECT COUNT(*) FROM Device", [], |row| row.get(0))
            .unwrap()
    }

    fn last_seq(connection: &Connection) -> i64 {
        connection
            .query_row("SELECT lastSeq FROM DeviceSelf WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    #[test]
    fn this_device_is_created_once_with_a_lowercase_uuid_and_keeps_it() {
        let mut connection = connection();

        let first = {
            let transaction = connection.transaction().unwrap();
            let device = ensure_this_device(&transaction).unwrap();
            transaction.commit().unwrap();
            device
        };
        let second = {
            let transaction = connection.transaction().unwrap();
            let device = ensure_this_device(&transaction).unwrap();
            transaction.commit().unwrap();
            device
        };

        assert_eq!(first, second);
        assert_eq!(device_rows(&connection), 1);
        assert_eq!(first.device_id.len(), 36);
        assert_eq!(first.device_id, first.device_id.to_lowercase());
        assert!(uuid::Uuid::parse_str(&first.device_id).is_ok());
        assert_eq!(last_seq(&connection), 0);
    }

    #[test]
    fn two_new_databases_get_different_device_ids() {
        let mut one = connection();
        let mut two = connection();

        let on_one = {
            let transaction = one.transaction().unwrap();
            let device = ensure_this_device(&transaction).unwrap();
            transaction.commit().unwrap();
            device
        };
        let on_two = {
            let transaction = two.transaction().unwrap();
            let device = ensure_this_device(&transaction).unwrap();
            transaction.commit().unwrap();
            device
        };

        assert_ne!(on_one.device_id, on_two.device_id);
    }

    #[test]
    fn sequence_numbers_count_up_from_one_and_are_saved_with_the_transaction() {
        let mut connection = connection();

        let numbers: Vec<u64> = (0..3)
            .map(|_| {
                let transaction = connection.transaction().unwrap();
                let seq = allocate_seq(&transaction).unwrap();
                transaction.commit().unwrap();
                seq
            })
            .collect();

        assert_eq!(numbers, vec![1, 2, 3]);
        assert_eq!(last_seq(&connection), 3);
    }

    #[test]
    fn a_sequence_number_taken_in_a_rolled_back_transaction_is_given_back() {
        let mut connection = connection();
        {
            let transaction = connection.transaction().unwrap();
            assert_eq!(allocate_seq(&transaction).unwrap(), 1);
            // Dropped without commit: the change was not written.
        }

        let transaction = connection.transaction().unwrap();
        assert_eq!(allocate_seq(&transaction).unwrap(), 1);
        transaction.commit().unwrap();
        assert_eq!(last_seq(&connection), 1);
    }

    #[test]
    fn the_dataset_id_is_none_when_the_row_is_missing_or_empty() {
        let connection = connection();
        assert_eq!(dataset_id(&connection).unwrap(), None);

        // A row with an empty value is the same as no row.
        connection
            .execute(
                "INSERT INTO SyncDataset (id, datasetId) VALUES (1, NULL)",
                [],
            )
            .unwrap();
        assert_eq!(dataset_id(&connection).unwrap(), None);
    }

    #[test]
    fn a_dataset_id_is_set_once_and_read_back_in_lowercase() {
        let mut connection = connection();
        {
            let transaction = connection.transaction().unwrap();
            set_dataset_id(&transaction, &DATASET.to_uppercase()).unwrap();
            transaction.commit().unwrap();
        }

        assert_eq!(dataset_id(&connection).unwrap().as_deref(), Some(DATASET));
    }

    #[test]
    fn setting_the_same_dataset_id_again_is_accepted() {
        let mut connection = connection();
        let transaction = connection.transaction().unwrap();
        set_dataset_id(&transaction, DATASET).unwrap();

        set_dataset_id(&transaction, DATASET).unwrap();

        transaction.commit().unwrap();
        assert_eq!(dataset_id(&connection).unwrap().as_deref(), Some(DATASET));
    }

    #[test]
    fn a_different_dataset_id_is_refused_and_the_stored_one_is_kept() {
        let mut connection = connection();
        {
            let transaction = connection.transaction().unwrap();
            set_dataset_id(&transaction, DATASET).unwrap();
            transaction.commit().unwrap();
        }

        {
            let transaction = connection.transaction().unwrap();
            assert!(set_dataset_id(&transaction, OTHER_DATASET).is_err());
        }

        assert_eq!(dataset_id(&connection).unwrap().as_deref(), Some(DATASET));
    }

    #[test]
    fn a_value_that_is_not_a_uuid_is_refused_and_nothing_is_stored() {
        let mut connection = connection();
        {
            let transaction = connection.transaction().unwrap();
            assert!(set_dataset_id(&transaction, "not-a-dataset").is_err());
        }

        assert_eq!(dataset_id(&connection).unwrap(), None);
    }

    #[test]
    fn a_dataset_id_set_in_a_rolled_back_transaction_is_not_kept() {
        let mut connection = connection();
        {
            let transaction = connection.transaction().unwrap();
            set_dataset_id(&transaction, DATASET).unwrap();
        }

        assert_eq!(dataset_id(&connection).unwrap(), None);
    }

    #[test]
    fn startup_keeps_an_id_created_in_the_same_start_and_replaces_an_unrecorded_one() {
        // An upgrade's starting changes create the ID during the migrations, before there is any record.
        let directory = std::env::temp_dir().join(format!("identity-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut connection = connection();
        let created = {
            let transaction = connection.transaction().unwrap();
            let device = ensure_this_device(&transaction).unwrap();
            transaction.commit().unwrap();
            device
        };

        check_at_startup(&connection, &directory, false).unwrap();
        assert_eq!(this_device(&connection), created);
        check_at_startup(&connection, &directory, true).unwrap();
        assert_eq!(this_device(&connection), created);

        std::fs::remove_file(directory.join("device.json")).unwrap();
        check_at_startup(&connection, &directory, true).unwrap();
        assert_ne!(this_device(&connection), created);
        // The old ID stays known: past changes may name it.
        assert_eq!(device_rows(&connection), 2);
        std::fs::remove_dir_all(directory).unwrap();
    }

    fn this_device(connection: &Connection) -> ThisDevice {
        let transaction = connection.unchecked_transaction().unwrap();
        ensure_this_device(&transaction).unwrap()
    }
}
