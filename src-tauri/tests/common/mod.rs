#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use inventory_management::db::Db;

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Deserialize)]
pub struct Credential {
    pub username: String,
    pub password: String,
    pub role: String,
}

// contacts-golden.json schema: inventoryA/inventoryB, then customers/providers with list `cases`
// (inventoryId, closed params {page, sort, direction, filter}, ordered expectedIds, total),
// per-inventory `pickers` (ordered ids), and existing/missing `lookups`. Params and expectations
// deserialize only to plain strings, numbers, arrays and nulls for use by later domain tests.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGolden {
    pub inventory_a: String,
    pub inventory_b: String,
    pub customers: ContactsGoldenDomain,
    pub providers: ContactsGoldenDomain,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenDomain {
    pub cases: Vec<ContactsGoldenCase>,
    pub pickers: Vec<ContactsGoldenPicker>,
    pub lookups: Vec<ContactsGoldenLookup>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenCase {
    pub inventory_id: String,
    pub params: ContactsGoldenParams,
    pub expected_ids: Vec<String>,
    pub total: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenParams {
    pub page: u32,
    pub sort: Option<String>,
    pub direction: Option<String>,
    pub filter: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenPicker {
    pub inventory_id: String,
    pub expected_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactsGoldenLookup {
    pub id: String,
    pub expected_id: Option<String>,
}

pub fn contacts_fixture() -> Result<(PathBuf, Db), String> {
    let path = copy_fixture("electron-contacts.db").map_err(|error| error.to_string())?;
    let db = Db::open_existing(&path).map_err(|error| format!("{error:?}"))?;
    Ok((path, db))
}

pub fn contacts_golden() -> io::Result<ContactsGolden> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("contacts-golden.json");
    let contents = fs::read(path)?;
    serde_json::from_slice(&contents).map_err(io::Error::other)
}

pub fn temp_dir() -> io::Result<PathBuf> {
    let root = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    loop {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!(
            "inventory-management-tests-{}-{nanos}-{counter}",
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

pub fn copy_fixture(name: &str) -> io::Result<PathBuf> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name);
    let destination = temp_dir()?.join(name);
    fs::copy(source, &destination)?;
    Ok(destination)
}

pub fn sha256(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub fn dump(path: &Path) -> rusqlite::Result<String> {
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut schema =
        connection.prepare("SELECT name, type, sql FROM sqlite_master ORDER BY name, type, sql")?;
    let schema_rows = schema
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut output = String::new();
    for (name, object_type, sql) in schema_rows {
        output.push_str(&format!("SCHEMA {name} | {object_type} | {sql:?}\n"));
    }

    let mut tables = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let names = tables
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for table in names {
        output.push_str(&format!("TABLE {table}\n"));
        let sql = format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""));
        let mut statement = connection.prepare(&sql)?;
        let column_count = statement.column_count();
        let rows = statement.query_map([], |row| {
            let values = (0..column_count)
                .map(|index| row.get::<_, rusqlite::types::Value>(index))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(format!("{values:?}"))
        })?;
        for row in rows {
            output.push_str(&row?);
            output.push('\n');
        }
    }
    Ok(output)
}

pub fn table_counts(path: &Path) -> rusqlite::Result<BTreeMap<String, i64>> {
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut tables = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let names = tables
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    names
        .into_iter()
        .map(|table| {
            let sql = format!("SELECT count(*) FROM \"{}\"", table.replace('"', "\"\""));
            let count = connection.query_row(&sql, [], |row| row.get(0))?;
            Ok((table, count))
        })
        .collect()
}

pub fn credentials() -> io::Result<Vec<Credential>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("credentials.json");
    let contents = fs::read(path)?;
    serde_json::from_slice(&contents).map_err(io::Error::other)
}
