use std::io::{self, Read, Write};

use aead_stream::{DecryptorBE32, EncryptorBE32, Nonce as StreamNonce, StreamBE32};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::Key;
use chacha20poly1305::XChaCha20Poly1305;
use serde::{Deserialize, Serialize};
use specta::Type;
use zeroize::Zeroizing;

use crate::error::{AppError, ErrorCode};

pub const MAGIC: &[u8; 9] = b"IMSBACKUP";
pub const FORMAT_VERSION: u16 = 1;
pub const CHUNK_SIZE: usize = 64 * 1024;
pub const MANIFEST_MAX: usize = 64 * 1024;
pub const HEADER_LEN: usize = 59;
const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;
const NONCE_PREFIX_LEN: usize = 19;
const TAG_LEN: usize = 16;
const DEFAULT_MEMORY_KIB: u32 = 65_536;
const DEFAULT_ITERATIONS: u32 = 3;
const DEFAULT_PARALLELISM: u32 = 1;
const MAX_MEMORY_KIB: u32 = 262_144;
const MAX_ITERATIONS: u32 = 10;
const MAX_PARALLELISM: u32 = 4;
type DecodedHeader = (Vec<u8>, KdfParams, [u8; SALT_LEN], [u8; NONCE_PREFIX_LEN]);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackupManifest {
    pub format_version: u16,
    pub app_version: String,
    pub migrations: Vec<String>,
    pub created_at: String,
    pub counts: std::collections::BTreeMap<String, i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl KdfParams {
    pub const fn production() -> Self {
        Self {
            memory_kib: DEFAULT_MEMORY_KIB,
            iterations: DEFAULT_ITERATIONS,
            parallelism: DEFAULT_PARALLELISM,
        }
    }

    /// Cheap parameters for integration tests; normal export always uses `production`.
    pub const fn test() -> Self {
        Self {
            memory_kib: 32,
            iterations: 1,
            parallelism: 1,
        }
    }
}

fn damaged() -> AppError {
    AppError::new(ErrorCode::BackupDamaged)
}

fn password_bytes(password: &str) -> Result<Zeroizing<Vec<u8>>, AppError> {
    if password.chars().count() < 8 || password.len() > 1024 {
        return Err(AppError::new(ErrorCode::BackupPasswordTooShort));
    }
    Ok(Zeroizing::new(password.as_bytes().to_vec()))
}

pub fn validate_password(password: &str) -> Result<(), AppError> {
    password_bytes(password).map(|_| ())
}

fn validate_kdf(params: KdfParams) -> Result<Params, AppError> {
    if params.memory_kib > MAX_MEMORY_KIB
        || params.iterations > MAX_ITERATIONS
        || params.parallelism > MAX_PARALLELISM
        || params.memory_kib < params.parallelism.saturating_mul(8)
        || params.iterations == 0
        || params.parallelism == 0
    {
        return Err(damaged());
    }
    Params::new(
        params.memory_kib,
        params.iterations,
        params.parallelism,
        Some(KEY_LEN),
    )
    .map_err(|_| damaged())
}

fn derive_key(
    password: &[u8],
    salt: &[u8],
    params: KdfParams,
) -> Result<Zeroizing<[u8; KEY_LEN]>, AppError> {
    let params = validate_kdf(params)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0_u8; KEY_LEN]);
    argon
        .hash_password_into(password, salt, key.as_mut())
        .map_err(|_| damaged())?;
    Ok(key)
}

fn encode_header(
    params: KdfParams,
    salt: &[u8; SALT_LEN],
    nonce: &[u8; NONCE_PREFIX_LEN],
) -> Vec<u8> {
    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    header.push(1);
    header.extend_from_slice(&params.memory_kib.to_le_bytes());
    header.extend_from_slice(&params.iterations.to_le_bytes());
    header.extend_from_slice(&params.parallelism.to_le_bytes());
    header.extend_from_slice(salt);
    header.extend_from_slice(nonce);
    header
}

fn generate_header(params: KdfParams) -> Result<(Vec<u8>, [u8; SALT_LEN]), AppError> {
    validate_kdf(params)?;
    let mut salt = [0_u8; SALT_LEN];
    let mut nonce = [0_u8; NONCE_PREFIX_LEN];
    let random_a = uuid::Uuid::new_v4();
    let random_b = uuid::Uuid::new_v4();
    let random_c = uuid::Uuid::new_v4();
    salt.copy_from_slice(random_a.as_bytes());
    nonce[..16].copy_from_slice(random_b.as_bytes());
    nonce[16..].copy_from_slice(&random_c.as_bytes()[..3]);
    Ok((encode_header(params, &salt, &nonce), salt))
}

fn stream_nonce(prefix: &[u8]) -> StreamNonce<XChaCha20Poly1305, StreamBE32<XChaCha20Poly1305>> {
    let mut nonce: StreamNonce<XChaCha20Poly1305, StreamBE32<XChaCha20Poly1305>> =
        Default::default();
    nonce.copy_from_slice(prefix);
    nonce
}

fn write_encrypted_chunk<W: Write>(writer: &mut W, encrypted: &[u8]) -> Result<(), AppError> {
    writer
        .write_all(encrypted)
        .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))
}

fn fill_chunk<R: Read>(
    reader: &mut R,
    buffer: &mut [u8],
    initial: Option<u8>,
) -> io::Result<usize> {
    let mut written = 0;
    if let Some(byte) = initial {
        buffer[0] = byte;
        written = 1;
    }
    while written < buffer.len() {
        match reader.read(&mut buffer[written..])? {
            0 => break,
            size => written += size,
        }
    }
    Ok(written)
}

fn encrypt_stream<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    header: &[u8],
    key: &Zeroizing<[u8; KEY_LEN]>,
    nonce_prefix: &[u8],
) -> Result<(), AppError> {
    let key = Key::<XChaCha20Poly1305>::try_from(key.as_ref()).map_err(|_| damaged())?;
    let nonce = stream_nonce(nonce_prefix);
    let mut encryptor: EncryptorBE32<XChaCha20Poly1305> = EncryptorBE32::new(&key, &nonce);
    let mut buffer = vec![0_u8; CHUNK_SIZE];
    let mut carry = None;
    let mut first = true;
    loop {
        let count = fill_chunk(reader, &mut buffer, carry.take())
            .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
        if count == 0 && !first {
            return Err(AppError::new(ErrorCode::BackupWriteFailed));
        }
        first = false;
        let mut peek = [0_u8; 1];
        let has_more = count == CHUNK_SIZE
            && reader
                .read(&mut peek)
                .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?
                != 0;
        let mut encrypted = buffer[..count].to_vec();
        if has_more {
            carry = Some(peek[0]);
            encryptor
                .encrypt_next_in_place(header, &mut encrypted)
                .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
            write_encrypted_chunk(writer, &encrypted)?;
        } else {
            encryptor
                .encrypt_last_in_place(header, &mut encrypted)
                .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
            write_encrypted_chunk(writer, &encrypted)?;
            break;
        }
    }
    writer
        .flush()
        .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))
}

/// Encrypts a snapshot stream with a serialized manifest and the specified KDF parameters.
pub fn encrypt_backup<R: Read, W: Write>(
    snapshot: R,
    mut output: W,
    manifest: &BackupManifest,
    password: &str,
    kdf: KdfParams,
) -> Result<(), AppError> {
    let password = password_bytes(password)?;
    if manifest.format_version != FORMAT_VERSION {
        return Err(AppError::new(ErrorCode::BackupTooNew));
    }
    let json = serde_json::to_vec(manifest).map_err(|_| damaged())?;
    if json.len() > MANIFEST_MAX {
        return Err(damaged());
    }
    let (header, salt) = generate_header(kdf)?;
    let key = derive_key(&password, &salt, kdf)?;
    output
        .write_all(&header)
        .map_err(|_| AppError::new(ErrorCode::BackupWriteFailed))?;
    let manifest_len = u32::try_from(json.len()).map_err(|_| damaged())?;
    let mut prefix = Vec::with_capacity(4 + json.len());
    prefix.extend_from_slice(&manifest_len.to_le_bytes());
    prefix.extend_from_slice(&json);
    let mut body = io::Cursor::new(prefix).chain(snapshot);
    encrypt_stream(&mut body, &mut output, &header, &key, &header[40..59])
}

fn decode_header<R: Read>(reader: &mut R) -> Result<DecodedHeader, AppError> {
    let mut header = vec![0_u8; HEADER_LEN];
    reader.read_exact(&mut header).map_err(|_| damaged())?;
    if &header[..9] != MAGIC {
        return Err(damaged());
    }
    let version = u16::from_le_bytes([header[9], header[10]]);
    if version > FORMAT_VERSION {
        return Err(AppError::new(ErrorCode::BackupTooNew));
    }
    if version != FORMAT_VERSION || header[11] != 1 {
        return Err(damaged());
    }
    let params = KdfParams {
        memory_kib: u32::from_le_bytes([header[12], header[13], header[14], header[15]]),
        iterations: u32::from_le_bytes([header[16], header[17], header[18], header[19]]),
        parallelism: u32::from_le_bytes([header[20], header[21], header[22], header[23]]),
    };
    validate_kdf(params)?;
    let salt = header[24..40].try_into().map_err(|_| damaged())?;
    let nonce = header[40..59].try_into().map_err(|_| damaged())?;
    Ok((header, params, salt, nonce))
}

fn write_plaintext<W: Write>(
    bytes: &[u8],
    output: &mut W,
    manifest_bytes: &mut Vec<u8>,
    manifest: &mut Option<BackupManifest>,
) -> Result<(), AppError> {
    if manifest.is_some() {
        return output.write_all(bytes).map_err(|_| damaged());
    }
    manifest_bytes.extend_from_slice(bytes);
    if manifest_bytes.len() < 4 {
        return Ok(());
    }
    let manifest_len = u32::from_le_bytes([
        manifest_bytes[0],
        manifest_bytes[1],
        manifest_bytes[2],
        manifest_bytes[3],
    ]) as usize;
    if manifest_len == 0 || manifest_len > MANIFEST_MAX {
        return Err(damaged());
    }
    let full_len = 4 + manifest_len;
    if manifest_bytes.len() < full_len {
        return Ok(());
    }
    let value: BackupManifest =
        serde_json::from_slice(&manifest_bytes[4..full_len]).map_err(|_| damaged())?;
    if value.format_version != FORMAT_VERSION {
        return Err(AppError::new(ErrorCode::BackupTooNew));
    }
    *manifest = Some(value);
    output
        .write_all(&manifest_bytes[full_len..])
        .map_err(|_| damaged())?;
    manifest_bytes.clear();
    Ok(())
}

fn map_decrypt_result<T>(
    result: Result<T, chacha20poly1305::aead::Error>,
    first_chunk: bool,
) -> Result<T, AppError> {
    result.map_err(|_| {
        if first_chunk {
            AppError::new(ErrorCode::BackupWrongPassword)
        } else {
            damaged()
        }
    })
}

/// Decrypts a backup snapshot to `snapshot_output` and returns its manifest.
pub fn decrypt_backup<R: Read, W: Write>(
    mut input: R,
    mut snapshot_output: W,
    password: &str,
) -> Result<BackupManifest, AppError> {
    let password = password_bytes(password)?;
    let (header, kdf, salt, nonce_prefix) = decode_header(&mut input)?;
    let key = derive_key(&password, &salt, kdf)?;
    let key = Key::<XChaCha20Poly1305>::try_from(key.as_ref()).map_err(|_| damaged())?;
    let nonce = stream_nonce(&nonce_prefix);
    let mut decryptor: DecryptorBE32<XChaCha20Poly1305> = DecryptorBE32::new(&key, &nonce);
    let mut manifest_bytes = Vec::with_capacity(4 + MANIFEST_MAX);
    let mut manifest = None;
    let mut buffer = vec![0_u8; CHUNK_SIZE + TAG_LEN];
    let mut carry = None;
    let mut first = true;
    loop {
        let count = fill_chunk(&mut input, &mut buffer, carry.take()).map_err(|_| damaged())?;
        if count == 0 || count < TAG_LEN {
            return Err(damaged());
        }
        let mut peek = [0_u8; 1];
        let has_more = count == buffer.len() && input.read(&mut peek).map_err(|_| damaged())? != 0;
        if has_more {
            carry = Some(peek[0]);
            if count != buffer.len() {
                return Err(damaged());
            }
        }
        if has_more {
            let mut plaintext = buffer[..count].to_vec();
            map_decrypt_result(
                decryptor.decrypt_next_in_place(&header, &mut plaintext),
                first,
            )?;
            write_plaintext(
                &plaintext,
                &mut snapshot_output,
                &mut manifest_bytes,
                &mut manifest,
            )?;
            first = false;
        } else {
            let mut plaintext = buffer[..count].to_vec();
            map_decrypt_result(
                decryptor.decrypt_last_in_place(&header, &mut plaintext),
                first,
            )?;
            write_plaintext(
                &plaintext,
                &mut snapshot_output,
                &mut manifest_bytes,
                &mut manifest,
            )?;
            break;
        }
    }
    if !manifest_bytes.is_empty() || manifest.is_none() {
        return Err(damaged());
    }
    manifest.ok_or_else(damaged)
}
