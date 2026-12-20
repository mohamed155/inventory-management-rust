# Contract: backup and restore commands (IPC)

All commands are new Tauri commands with typed arguments and `Result<T, AppError>`. Each one needs the
three usual entries:
- `collect_commands!` in `lib.rs`;
- `AppManifest` in `build.rs`;
- `allow-<command>` in **both** `capabilities/main.json` and `capabilities/mobile.json`.

Only `src/lib/backend.ts` calls them. `src/services/backup.ts` wraps them for React.

The frontend never sends a file path: the backend shows the system dialogs itself (research R7). The
admin password is checked in Rust on every call (research R6).

## Types

```ts
type AdminCredentials = { username: string; password: string };

type BackupOutcome =
  | { status: 'saved' }        // the file was written
  | { status: 'cancelled' };   // the user closed the save or open screen; nothing changed

type RestoreOutcome =
  | { status: 'restored'; counts: Record<string, number> }
  | { status: 'cancelled' };

type SafetyCopyInfo = { createdAt: string; appVersion: string; counts: Record<string, number> } | null;
```

## Commands

| Command | Arguments | Result | Notes |
|---------|-----------|--------|-------|
| `export_backup` | `admin: AdminCredentials, backupPassword: string` | `BackupOutcome` | Checks the admin first, then opens the system save screen. The suggested name is `inventory-backup-<yyyy-MM-dd>.imsbackup`. |
| `restore_backup` | `admin: AdminCredentials \| null, backupPassword: string` | `RestoreOutcome` | `admin` may be `null` only when the user count is 0. Opens the system file picker, then runs the restore steps in research R5. Only the final swap holds the database lock, and the authorization is checked again there. |
| `get_safety_copy` | none | `SafetyCopyInfo` | Read-only. Returns no file paths. |
| `restore_safety_copy` | `admin: AdminCredentials` | `RestoreOutcome` | Swaps: the current data becomes the new safety copy. |
| `delete_safety_copy` | `admin: AdminCredentials` | `void` | Does nothing if there is no safety copy. |

## Errors (`AppError.code`, each translated in en and ar)

| Code | When | Data changed? |
|------|------|---------------|
| `NOT_ADMIN` | The credentials are wrong, or the user is not an admin. A restore with `admin: null` while users exist also gets this. | No |
| `BACKUP_PASSWORD_TOO_SHORT` | The backup password has fewer than 8 characters (export). | No |
| `BACKUP_WRONG_PASSWORD` | The first encrypted chunk fails authentication. The message says the password is wrong or the file is damaged. | No |
| `BACKUP_DAMAGED` | Wrong magic, a truncated file, a later chunk fails, a bad manifest, a failed integrity check, or out-of-range KDF settings. | No |
| `BACKUP_TOO_NEW` | A newer format version, or unknown migrations. | No |
| `BACKUP_WRITE_FAILED` | The destination cannot be written, for example because storage is full (export). | No; the partial file is removed where the platform allows it |
| `RESTORE_FAILED` | Storage is full, or the migration of the temporary copy failed. | No (research R5, steps 1–4) |

Error reports and logs carry only the code and the step name. They never carry passwords, file names,
paths or row data (FR-006, spec 007).

## Frontend flow (Settings → Backup, admin only; first-run sign-up page for restore)

1. **Export**:
   - Enter the backup password twice.
   - Read the warning that a forgotten backup password cannot be recovered.
   - Enter the admin password, then choose Export.
   - The system save screen opens, then a toast shows "Backup saved".
2. **Restore**:
   - Choose Restore. A warning says that everything on this device is replaced and a safety copy is
     made first.
   - Enter the admin password and the backup password, then choose Restore.
   - The system open screen appears.
   - On success, the app signs out, clears its caches and opens sign-in.
3. **Fresh install**: sign-up shows "Restore from a backup", which asks only for the backup password.
4. **Safety copy**: Settings shows its date, with "Restore" and "Delete". Both ask for the admin
   password and a confirmation.
5. **Wording**: no screen mentions sync, linking or another device (FR-036).
