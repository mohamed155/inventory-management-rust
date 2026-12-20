# Data Model: Mobile app (spec 009)

This spec makes **no schema change**. The database tables, migrations and `_applied_migrations` stay as
they are (constitution I). Everything below lives in files next to `app.db`, or in frontend storage
that is kept per device.

## Backup file (`*.imsbackup`)

One file, the same on every platform (FR-007, FR-027). Byte layout:

| Part | Field | Type | Rules |
|------|-------|------|-------|
| Header | `magic` | 9 bytes | Exactly `IMSBACKUP`. Anything else → `BACKUP_DAMAGED`. |
| Header | `format_version` | u16 LE | 1 in this spec. Greater than the reader's version → `BACKUP_TOO_NEW`. |
| Header | `kdf` | u8 + 3 × u32 LE | Algorithm 1 = Argon2id. `m_kib` = 65536, `t` = 3, `p` = 1. The reader refuses values above 262144 / 10 / 4 (`BACKUP_DAMAGED`), so a crafted file cannot exhaust memory. |
| Header | `salt` | 16 bytes | Random for each export. |
| Header | `nonce_prefix` | 19 bytes | Random for each export (XChaCha20-Poly1305 STREAM, BE32). |
| Body | chunks | 64 KiB plaintext + 16-byte tag each | The whole header is the additional data of every chunk. The last chunk is flagged as last, so a truncated file is detected. |

The decrypted body holds, in order:

1. `manifest_len` (u32 LE) and the `manifest` JSON (UTF-8, at most 64 KiB).
2. The SQLite snapshot bytes, made with `VACUUM INTO`.

### Manifest fields

| Field | Type | Rules |
|-------|------|-------|
| `formatVersion` | number | Equals the header's version. |
| `appVersion` | string | The exporting app's version, for messages only. |
| `migrations` | string[] | Names from `_applied_migrations`, in order. Each must be in the reader's embedded set, otherwise `BACKUP_TOO_NEW`. |
| `createdAt` | string | ISO-8601 UTC. |
| `counts` | object | Row count per business table and for `User`. Compared after restore (SC-004). |

**Forbidden in the backup**: device names, hardware IDs, install IDs, file paths, the backup password
and the derived key (FR-006, FR-007).

**Password rules**: at least 8 characters, entered twice on export. There is no upper limit beyond
1024 bytes. The export screen states that a forgotten backup password cannot be recovered (FR-030).

## Safety copy

| Item | Value |
|------|-------|
| File | `<app data dir>/safety-copy.db`, beside `app.db`. Windows uses the folder chosen by spec 007; mobile uses the private app data directory (FR-005). The file is the copy and its metadata together: a table `_safety_copy_info` holds one row, `info` = `{ "createdAt": ISO-8601 UTC, "appVersion": string, "counts": {...} }`. The table is not counted as data and is dropped from a restore's private copy before the swap. |
| Committed pair | Only the layout committed at c24370a predates the table: `safety-copy.db` without the table, beside `<app data dir>/safety-copy.json` holding the same `info` JSON. The first access that finds it moves the metadata into `safety-copy.db` and removes the JSON file. A stale JSON file beside a copy file that has the table is removed on access. No other layout is read. |
| Count | At most one. A new safety copy replaces the old one through a temporary file and a rename of the file itself, which carries its metadata (FR-037). |
| Created | During a restore, but only when the current data holds at least one row in any business table or in `User`. A fresh install gets none (edge case). |
| Used by | "Restore the safety copy" (admin, same confirmation as any restore). The data it replaces becomes the new safety copy. |
| Removed by | "Delete the safety copy" (admin, with confirmation). |
| Leftovers | `*.part` files from a stopped restore or publication (`restore-*.db.part`, `safety-copy.db.part`, `safety-copy.json.part`) are deleted at the next start. |

## Lock settings and state (frontend, per device)

| Key | Where | Type | Rules |
|-----|-------|------|-------|
| `lockMinutes` | `settings.store.ts` (persisted) | `1 \| 5 \| 15 \| 30 \| 60` | Default 15. There is no "off" (clarification 2). Mobile only. Ignored on Windows. |
| `backgroundedAt` | localStorage `lock` | number (epoch ms) \| null | Set when the page becomes hidden. Cleared after a successful unlock or sign-in. |
| `locked` | in memory (`lock.store.ts`) | boolean | True while the lock overlay is shown. |
| `appKey` | in memory | number | Incremented when a different user signs in at the lock screen. This remounts the router subtree and discards unfinished forms (FR-025). |

State changes:

```text
unlocked --(hidden)--> unlocked + backgroundedAt
unlocked + backgroundedAt --(visible or cold start, elapsed >= lockMinutes)--> locked
locked --(same user, correct password)--> unlocked (forms kept)
locked --(different user, correct credentials)--> unlocked, appKey+1, query cache cleared (forms discarded)
locked --(wrong password)--> locked + translated error
```

## Number-field value (frontend)

| State | `onChange` value | Shown text | Save |
|-------|------------------|------------|------|
| Empty | 0 | empty | allowed, as today |
| Valid number or sum | parsed result, on every keystroke | as typed; on blur the result | allowed |
| Invalid | `NaN` | as typed, never replaced | blocked with `number.invalid` |

Accepted characters after normalization: `0-9 . + - * / ( )` and spaces. Normalization maps `٠–٩`
and `۰–۹` to Latin digits, `٫` to `.`, `×` to `*`, `÷` to `/`, and `−` to `-` (research R15).

## Day marker (frontend)

| Key | Where | Type | Rules |
|-----|-------|------|-------|
| `lastActiveDay` | in memory | `yyyy-MM-dd` (local) | Compared on `visible`. A change refetches the dashboard and report queries (FR-023). |
