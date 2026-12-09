# Quickstart: Validating the Tauri Foundation (001)

How to prove the spec's acceptance scenarios and success criteria. Behavior details live in
[data-model.md](./data-model.md) and [contracts/ipc-commands.md](./contracts/ipc-commands.md).

## Prerequisites

- Rust stable (1.97 checked), Bun 1.3+, the Tauri 2 system prerequisites for your OS (WebView2 on
  Windows), and `sqlite3` for inspecting files.
- The current app checked out at `/Volumes/external/inventory-management` with its dependencies
  installed. It is needed to produce golden fixtures and run the parity comparison.
- For SC-001: a copy of a real, production-sized database. Never use the live file.

## 1. Required gates (run before every merge)

```bash
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml      # includes the bindings export test
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --all-features   # migration fault injection
git diff --exit-code src/lib/bindings.ts              # generated types are up to date
bun run lint
bun run db:types && bun run typecheck   # TypeScript 7 tsc -b
bun run test
```

Expected: all pass with no diff. `cargo test` covers SC-002 (backend parity), SC-004 (idempotent
startup) and the migration checksum test; the `--all-features` run adds SC-006 (fault injection).

## 2. Golden fixtures (made once, committed under `src-tauri/tests/fixtures/`)

Generated with the **current app's own code**, so they hold exactly what the current app writes:

| Fixture | How it is made | Used by |
|---------|----------------|---------|
| `electron-latest.db` | Fixture script runs the current app's runner and actions under Bun: 2 admins, 1 assistant (one with an 80-byte Arabic password), 3 inventories with data in every domain, the seeded `default` inventory | Adoption, sign-in, date parsing, cascade tests |
| `electron-pre-multi-inventory.db` | All migrations applied up to `20260527004038_user_roles`, with rows in every table | Redefining-migration data-safety test (research R1) |
| `electron-broken-multi-inventory.db` | `Purchase` without `inventoryId` but both records present in `_applied_migrations` | Recovery-rule test (FR-005) |
| `credentials.json` | Plain-text test passwords for the fixture users | Sign-in tests |

Check a fixture by hand:

```bash
sqlite3 src-tauri/tests/fixtures/electron-latest.db \
  "select name from _applied_migrations order by name; pragma journal_mode; \
   select id, createdAt from Inventory order by createdAt;"
```

Expected: 14 migration names; journal mode `delete`; the `default` inventory's `createdAt` in
`YYYY-MM-DD HH:MM:SS` form, the others in `…T…+00:00` form.

## 3. Run the app in development

```bash
bun install
bun run tauri dev        # uses <repo>/dev.db
```

## 4. Scenario checks

| # | Scenario (spec reference) | Steps | Expected |
|---|---------------------------|-------|----------|
| 1 | Fresh install (US2-1, SC-003) | Delete `dev.db` and its sidecars, then launch | Splash, then the sign-up screen; `app.db.adopted` exists; no backup files; 14 records in `_applied_migrations` |
| 2 | First account (US3-1) | Sign up | Lands on the dashboard; the user's role is `admin`; the inventory "المخزن الرئيسي" exists and is selected |
| 3 | Dashboard with unported domains (FR-032) | Look at the dashboard after sign-up | Out-of-scope pages open with empty widgets and no notice, "Database error", blank screen or crash; clicking an action on an out-of-scope feature (for example saving a customer) shows one translated "not available yet" notice |
| 4 | Adoption (US1-1, US1-2) | Copy `electron-latest.db` to `dev.db` with no marker, then launch | One `app.db.backup-adoption-*` file; marker written; every fixture user signs in with the passwords in `credentials.json`; the inventory list matches the fixture |
| 5 | Repeat launch (US1-4, SC-004) | Launch again | No new backup; `_applied_migrations` and the database's data unchanged (compare a `sqlite3 .dump` before and after) |
| 6 | Pre-migration backup (US1-5, FR-002a) | 4 times: copy `electron-pre-multi-inventory.db` to `dev.db`, keep an existing `app.db.adopted` marker and the earlier backups in place, then launch | Each launch applies the real pending migrations and adds one `backup-premigration-*`; at most 3 remain; an adoption backup made earlier is still there |
| 7 | Startup failures (US1-3, FR-007/7a/7b, SC-006) | (a) Overwrite `dev.db` with random bytes; (b) open it in `sqlite3` and run `BEGIN EXCLUSIVE;`, then launch; (c) make the folder read-only with a migration pending; (d) copy `electron-pre-multi-inventory.db` to `dev.db`, ensure `app.db.adopted` exists beside it, then run `INVENTORY_FAULT_INJECTION=1 bun run tauri dev -f fault-injection` (PowerShell: `$env:INVENTORY_FAULT_INJECTION = '1'; bun run tauri dev -f fault-injection`) | Bilingual dialog with `DB_OPEN_FAILED` / `DB_BUSY` (after about 5 s) / `DB_BACKUP_FAILED` / `DB_MIGRATION_FAILED` and the path of the log actually written (in (c), the fallback app-log folder, because the database folder is read-only); in (d), injection fails the first pending migration and writes a `backup-premigration-*`; the database file's SHA-256 is unchanged; no new database created; the log file at the shown path has the details; the splash keeps painting during a long migration and is hidden before the dialog |
| 8 | Single instance (FR-026a) | Launch a second time while running, including with the window minimized | The existing window comes to the front; no second window; the log shows no second database open |
| 9 | Sign-in failures (US3-4, SC-007) | Wrong password for an existing user; unknown username | The same translated toast. The timing test (`cargo test sign_in_timing -- --ignored`, 50 attempts each) shows mean durations within 10% |
| 10 | User management (US4) | As admin: create, rename to a taken username, edit with an empty password, demote the only admin, delete the only admin, delete a user who has sales (fixture); then sign in as an assistant | Created; "already taken" on the username field; old password still works; translated last-admin messages and no change; "Cannot delete a user who has purchases or sales" and no change; Settings hides user management for the assistant |
| 11 | Inventories (US6) | Create, rename, switch, delete one that has data, try to delete the last one | Oldest first; the cascade removes exactly that inventory's rows (compare per-table counts); "Cannot delete the last inventory" is translated; the active inventory moves to the remaining one |
| 12 | Window frame (US5) | Minimize, maximize, restore, close; double-click the title bar; Win+Up / Aero Snap; drag the title bar; switch the language and check the taskbar / Alt-Tab title | All work; the maximize icon always matches the real state; the window title follows the language (FR-024a) |
| 13 | Language and direction (SC-005) | Repeat checks 2, 10, 11 and 12 in Arabic | Right-to-left layout matches the current app side by side; every message is in Arabic |

## 5. Real-data check (SC-001), before the cutover gate

1. Copy a production-sized `app.db` from the current app into a scratch folder as `original-app.db`;
   make a working copy named `app.db` for the run.
2. Point a release build at the working copy with the `INVENTORY_DB_PATH` override, which exists only
   in builds made with the `verify-db` feature.
3. Launch once. Compare user and inventory counts with `sqlite3`. Sign in as each user, using
   passwords supplied by the owner.
4. From the scratch folder, compare the schema and rows in the original copy and adoption backup,
   then check the backup's integrity. Substitute the adoption backup's full filename below:

   ```bash
   sqlite3 original-app.db ".dump" > original.sql
   sqlite3 app.db.backup-adoption-YYYYMMDD-HHMMSS-mmm ".dump" > backup.sql
   diff -u original.sql backup.sql
   sqlite3 app.db.backup-adoption-YYYYMMDD-HHMMSS-mmm "PRAGMA integrity_check;"
   ```

   No `diff` output means the schema and rows match; the integrity check should print `ok`.

## 6. Folder-name check (research R4), before the cutover gate

On Windows with the latest Electron release installed and used once, check whether
`%APPDATA%\Inventory Management\app.db` or `%APPDATA%\inventory-management\app.db` exists. Record the
answer in research.md R4 and shrink the probe list to that name.
