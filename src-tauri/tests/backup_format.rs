#![allow(clippy::expect_used)]

mod common;

use std::fs;
use std::io::Cursor;

use inventory_management::backup::export;
use inventory_management::backup::format::{
    self, BackupManifest, KdfParams, CHUNK_SIZE, FORMAT_VERSION, HEADER_LEN, MAGIC,
};
use inventory_management::db::Db;
use inventory_management::error::ErrorCode;

const PASSWORD: &str = "backup-password";

fn encrypted_fixture() -> (std::path::PathBuf, Vec<u8>) {
    let fixture = common::copy_fixture("electron-latest.db").expect("copy fixture");
    let db = Db::open_existing(&fixture).expect("open fixture");
    let connection = db.0.lock().expect("lock fixture");
    let backup = fixture.with_extension("imsbackup");
    export::export_to_with_kdf(
        &connection,
        &backup,
        PASSWORD,
        "test-version",
        KdfParams::test(),
    )
    .expect("encrypt fixture snapshot");
    drop(connection);
    let encrypted = fs::read(&backup).expect("read encrypted fixture");
    let _ = fs::remove_file(backup);
    (fixture, encrypted)
}

#[test]
fn encrypted_backup_round_trips_a_fixture_snapshot_and_manifest() {
    let (fixture, encrypted) = encrypted_fixture();
    assert!(fixture.exists());
    let snapshot_path = fixture.with_extension("restored.db");
    let snapshot_output = fs::File::create(&snapshot_path).expect("create restored snapshot");
    let actual = format::decrypt_backup(Cursor::new(encrypted), snapshot_output, PASSWORD)
        .expect("decrypt backup");
    let restored = rusqlite::Connection::open(&snapshot_path).expect("open restored database");
    let inventory_count: i64 = restored
        .query_row("SELECT count(*) FROM Inventory", [], |row| row.get(0))
        .expect("read restored inventory count");
    assert!(inventory_count > 0);
    assert_eq!(actual.format_version, FORMAT_VERSION);
    assert_eq!(actual.app_version, "test-version");
    assert!(actual.created_at.ends_with('Z'));
    assert!(actual
        .counts
        .get("Inventory")
        .is_some_and(|count| *count > 0));
    drop(restored);
    let _ = fs::remove_file(snapshot_path);
    let _ = fs::remove_file(fixture);
}

#[test]
fn backup_header_has_the_documented_layout_and_manifest_has_only_portable_fields() {
    let (_, bytes) = encrypted_fixture();
    assert!(bytes.len() > HEADER_LEN);
    assert_eq!(&bytes[..9], MAGIC);
    assert_eq!(u16::from_le_bytes([bytes[9], bytes[10]]), FORMAT_VERSION);
    assert_eq!(bytes[11], 1);
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 32);
    assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(bytes[20..24].try_into().unwrap()), 1);
    assert_eq!(bytes[24..40].len(), 16);
    assert_eq!(bytes[40..59].len(), 19);

    let parsed = format::decrypt_backup(Cursor::new(bytes), std::io::sink(), PASSWORD)
        .expect("read manifest");
    let manifest = serde_json::to_string(&parsed).expect("serialize manifest");
    for field in [
        "formatVersion",
        "appVersion",
        "migrations",
        "createdAt",
        "counts",
    ] {
        assert!(manifest.contains(field));
    }
    assert!(!manifest.contains("device"));
    assert!(!manifest.contains("/private/") && !manifest.contains("\\Users\\"));
    assert!(!manifest.contains(PASSWORD));
}

#[test]
fn stream_chunk_boundaries_authenticate_the_header_and_detect_truncation() {
    let long_snapshot = vec![0x5a; CHUNK_SIZE * 2 + 17];
    let mut encrypted = Vec::new();
    format::encrypt_backup(
        Cursor::new(long_snapshot),
        &mut encrypted,
        &BackupManifest {
            format_version: FORMAT_VERSION,
            app_version: "test-version".to_owned(),
            migrations: Vec::new(),
            created_at: "2026-01-01T00:00:00Z".to_owned(),
            counts: Default::default(),
        },
        PASSWORD,
        KdfParams::test(),
    )
    .expect("encrypt long stream");

    let mut truncated = encrypted.clone();
    truncated.truncate(truncated.len() - 1);
    assert_eq!(
        format::decrypt_backup(Cursor::new(truncated), &mut Vec::new(), PASSWORD)
            .expect_err("truncated last chunk is rejected")
            .code,
        ErrorCode::BackupDamaged
    );

    let mut altered_header = encrypted.clone();
    altered_header[40] ^= 1;
    assert_eq!(
        format::decrypt_backup(Cursor::new(altered_header), &mut Vec::new(), PASSWORD)
            .expect_err("header is authenticated")
            .code,
        ErrorCode::BackupWrongPassword
    );

    let mut altered_later_chunk = encrypted;
    altered_later_chunk[HEADER_LEN + CHUNK_SIZE + 16] ^= 1;
    assert_eq!(
        format::decrypt_backup(Cursor::new(altered_later_chunk), &mut Vec::new(), PASSWORD)
            .expect_err("later chunk is authenticated")
            .code,
        ErrorCode::BackupDamaged
    );
}

#[test]
fn backup_reader_maps_invalid_magic_versions_and_kdf_bounds() {
    let (_, valid) = encrypted_fixture();
    let mut bad_magic = valid.clone();
    bad_magic[0] ^= 1;
    assert_eq!(
        format::decrypt_backup(Cursor::new(bad_magic), &mut Vec::new(), PASSWORD)
            .expect_err("invalid magic")
            .code,
        ErrorCode::BackupDamaged
    );

    let mut newer = valid.clone();
    newer[9..11].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
    assert_eq!(
        format::decrypt_backup(Cursor::new(newer), &mut Vec::new(), PASSWORD)
            .expect_err("newer format")
            .code,
        ErrorCode::BackupTooNew
    );

    let mut excessive_kdf = valid;
    excessive_kdf[12..16].copy_from_slice(&(262_145_u32).to_le_bytes());
    assert_eq!(
        format::decrypt_backup(Cursor::new(excessive_kdf), &mut Vec::new(), PASSWORD)
            .expect_err("excessive KDF setting")
            .code,
        ErrorCode::BackupDamaged
    );
}

#[test]
fn wrong_password_is_distinguished_from_later_stream_damage() {
    let (_, encrypted) = encrypted_fixture();
    assert_eq!(
        format::decrypt_backup(Cursor::new(encrypted), &mut Vec::new(), "wrong-password")
            .expect_err("wrong password")
            .code,
        ErrorCode::BackupWrongPassword
    );
}

#[test]
fn export_password_must_be_between_eight_and_1024_bytes() {
    for password in ["short", &"x".repeat(1025)] {
        assert_eq!(
            format::encrypt_backup(
                Cursor::new(b"snapshot"),
                &mut Vec::new(),
                &BackupManifest {
                    format_version: FORMAT_VERSION,
                    app_version: "test-version".to_owned(),
                    migrations: Vec::new(),
                    created_at: "2026-01-01T00:00:00Z".to_owned(),
                    counts: Default::default(),
                },
                password,
                KdfParams::test(),
            )
            .expect_err("reject invalid password")
            .code,
            ErrorCode::BackupPasswordTooShort
        );
    }
}
