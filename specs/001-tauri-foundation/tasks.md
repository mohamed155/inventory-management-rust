---

description: "Task list for 001 Tauri Foundation"
---

# Tasks: Tauri Foundation — App Shell, Existing-Database Adoption, User Accounts and Inventories

**Input**: Design documents from `/specs/001-tauri-foundation/`

**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
[quickstart.md](./quickstart.md)

**Tests**: Included and written first. The constitution makes test-first parity NON-NEGOTIABLE
(Principle VI), and SC-002, SC-004, SC-006 and SC-007 are proven by tests. Within each story, the test
tasks MUST be written and seen failing before the implementation tasks start.

**Organization**: Tasks are grouped by user story. Story phases follow dependency order, not spec
order: US2 (migrations) comes before US1 (adoption), because adoption runs the migration runner. Both
are P1.

**Current app**: `/Volumes/external/inventory-management` (read-only reference; never modify it).

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: US1–US6 from spec.md
- Rust lives in `src-tauri/`, the frontend in `src/`, frontend tests in `tests/`

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Repository, tooling, copied frontend, Tauri skeleton, and the thread-model spike.

- [X] T001 Run `git init` at the repo root and create `.gitignore` covering `target/`, `node_modules/`, `dist/`, `.env*` (but not `.env.example`), `*.db` and `*.db.*` except under `src-tauri/tests/fixtures/`, `/generated/prisma`, and `.claude/settings.local.json` (plan.md "Ordering constraints" step 1)
- [X] T002 [P] Create `CLAUDE.md` at the repo root: the project's purpose (rewrite of the current app), a pointer to `.specify/memory/constitution.md`, the required gates from quickstart.md §1, the source layout from plan.md, and the rule that `src/lib/backend.ts` is the only file that imports `@tauri-apps/api` or `src/lib/bindings.ts`
- [ ] T003 [P] Measure and record the Electron baseline (idle memory after login, installer size, cold start to the login screen) on a typical Windows 10 machine, using the latest current-app release, in `specs/001-tauri-foundation/baseline.md` (constitution Principle VIII; manual task)
- [X] T004 Copy the frontend from the current app into this repo:
  - `src/`, except `src/electron.ts`, `src/preload.ts`, `src/prisma-actions.ts`, `src/prisma-actions/`, `src/splash.html`
  - `src/splash.html` → `public/splash.html`
  - `public/`, `index.html`, `vite.config.ts`, `vitest.config.ts`, `tsconfig.json`, `tsconfig.app.json`, `tsconfig.node.json`, `tsconfig.test.json`, `components.json`, `eslint.config.js`, `biome.json`, `.editorconfig`
  - `tests/`, except `tests/unit/prisma-actions/` and `tests/setup/db.ts` (research R14)
- [X] T005 Write `package.json` from the current app's file:
  - Keep the frontend dependencies.
  - Remove `electron`, `electron-builder`, `electron-updater`, `electron-reload`, `@sentry/electron`, `@prisma/client`, `@prisma/adapter-libsql`, `bcryptjs`, `concurrently`, `wait-on`, `cross-env`, the `main` field and the `build` block.
  - Add `@tauri-apps/api` and the dev dependency `@tauri-apps/cli`. Keep `prisma` as a dev dependency only.
  - Scripts: `dev` (vite), `build` (`bun run db:types && tsc -b && vite build`), `tauri`, `lint`, `test`, `db:types` (`prisma generate`).
  - Copy `prisma/schema.prisma` and `prisma.config.ts` as the type source only (research R14).
  - Run `bun install`.
- [X] T006 [P] In `src/main.tsx`, make `Sentry.init` read its DSN from `import.meta.env.VITE_SENTRY_DSN` and skip it when unset. Add `.env.example` with an empty `VITE_SENTRY_DSN=` (research R15, spec D13)
- [X] T007 Scaffold `src-tauri/`:
  - `Cargo.toml`: crate `inventory_management`; exact-pinned dependencies from the research.md dependency table; features `fault-injection` and `verify-db`, both off by default.
  - Lints: `[lints.clippy]` with `unwrap_used`, `expect_used` and `panic` set to deny; `#![forbid(unsafe_code)]` in `src/lib.rs`.
  - Files: `build.rs` (calls `tauri_build::build()`), `src/main.rs` (calls `inventory_management::run()`), and an empty `src/lib.rs` `run()`.
- [X] T008 Write `src-tauri/tauri.conf.json`:
  - `productName` "Inventory Management", `identifier` `com.mohamed155.inventorymanagement`.
  - `build.devUrl` `http://localhost:5173`, `build.frontendDist` `../dist`, `beforeDevCommand`/`beforeBuildCommand` running bun.
  - Window `splash` (300×300, no decorations, not resizable, always on top, centered, url `splash.html`).
  - Window `main` (1400×800, `decorations: false`, `visible: false`, `create: false`).
  - NSIS bundle target (research R13).
- [X] T009 [P] Write `src-tauri/capabilities/main.json` for window `main` only, with exactly the permissions in the research.md R13 capability table plus the generated app-command permissions
- [X] T010 [P] Copy the 14 `prisma/migrations/<name>/migration.sql` files from the current app **byte-for-byte** into `src-tauri/migrations/<name>/migration.sql`, and write their SHA-256 sums to `src-tauri/migrations/CHECKSUMS` (data-model.md "Embedded migration set")
- [X] T011 [P] Add `.github/workflows/ci.yml` (on a Windows runner) that runs every gate in quickstart.md §1, including `git diff --exit-code src/lib/bindings.ts` after `cargo test`
- [X] T012 Spike in a throwaway branch, using `src-tauri/src/lib.rs`: prove the research.md R13 sequence works in Tauri 2:
  - The splash shows while a worker thread sleeps for 3 s.
  - The worker builds the `create: false` main window from config.
  - The page-load `Finished` event shows `main` and closes `splash`.
  - A failure path shows a blocking `tauri-plugin-dialog` message from the worker and exits with code 1.

  Record the outcome (and any API corrections) under R13 in `specs/001-tauri-foundation/research.md`.

**Checkpoint**: repository builds an empty Tauri app; the frontend is copied; the startup design is proven.

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Error type, dates, connection, log file, fixtures, generated bindings, the adapter
skeleton, and the startup skeleton. Every story depends on these.

**⚠️ CRITICAL**: No user story work can begin until this phase is complete.

- [X] T013 [P] Implement `AppError` in `src-tauri/src/error.rs`:
  - Every code in contracts/ipc-commands.md "Error codes": `USERNAME_TAKEN`, `LAST_ADMIN_DEMOTE`, `LAST_ADMIN_DELETE`, `LAST_INVENTORY`, `USER_HAS_RECORDS`, `NOT_FOUND`, `NOT_IMPLEMENTED`, `DB_BUSY`, `DATABASE`, `INTERNAL`.
  - Fields `code` and `detail` (data-model.md AppError.code, AppError.detail; `detail` is always `None` for `DATABASE`/`INTERNAL`).
  - Derives `serde::Serialize` and `specta::Type`.
  - `From<rusqlite::Error>` maps `SQLITE_BUSY`/`SQLITE_LOCKED` → `DB_BUSY` and everything else → `DATABASE`. Call sites map constraint errors to specific codes.
- [X] T014 [P] Write failing date tests in `src-tauri/tests/dates.rs` (research R8):
  - Reading: `2026-12-08T10:15:30.123+00:00`, `…Z`, no fractional seconds, `2026-05-28 10:00:00`, and integer milliseconds all parse as the same UTC instants.
  - Writing: produces exactly `YYYY-MM-DDTHH:MM:SS.mmm+00:00`.
  - Bridge: produces `…mmmZ`.
- [X] T015 Implement `src-tauri/src/time.rs` (parse any stored format; `now_db()` in Prisma's write format; `to_bridge()`) so that T014 passes (research R8)
- [X] T016 [P] Implement `src-tauri/src/startup/report.rs` (research R7):
  - Log writer `inventory-management.log`: try the database folder, then `app_log_dir()`, then the temp folder; rotate to `.log.1` above 1 MB; return the path actually written, or `None`.
  - `log_runtime_error(command, &err)`, which never logs argument values.
  - `show_startup_error(code, log_path)`, which hides the splash (research R13 spike outcome) and shows the bilingual `tauri-plugin-dialog` message with the exact texts from contracts/ipc-commands.md "Startup error codes", then exits with code 1.
  - Unit tests for the fallback order and rotation, in the same file under `#[cfg(test)]`.
- [X] T017 Extend `src-tauri/build.rs` to scan `src-tauri/migrations/` and generate `$OUT_DIR/migrations.rs`: a byte-wise name-sorted `&[(&str, &str)]` of (folder name, `include_str!` of `migration.sql`). Include it from `src-tauri/src/startup/migrate.rs` as `MIGRATIONS`, and rerun the build when that folder changes
- [X] T018 Implement `src-tauri/src/db.rs` (research R2, R3; data-model.md "Database file"):
  - `open_existing(path)` uses `SQLITE_OPEN_READ_WRITE` without `CREATE`; `create_new(path)` uses `CREATE`.
  - Both set `foreign_keys=ON` and `busy_timeout(5000)`, leave `journal_mode` alone, and run `SELECT count(*) FROM sqlite_master` right away.
  - `Db(Mutex<Connection>)` managed state.
  - `Db::run(command_name, |conn| …)`: runs on `spawn_blocking`, maps a poisoned lock or a join error to `INTERNAL`, and calls `report::log_runtime_error` for `DATABASE`/`INTERNAL` results (FR-007c).
- [X] T019 Write `scripts/make-fixtures.ts` (run with Bun) that produces the fixtures in quickstart.md §2:
  - **Runner**: `ensureDatabase` in the current app's `src/electron.ts` is not exported and imports Electron, so the script re-implements that loop exactly: `CREATE TABLE IF NOT EXISTS "_applied_migrations"`, the recovery rule, sorted folder names, strip `--` lines, split on `;`, run each statement on its own with `@libsql/client`, then insert the record. It takes an optional "stop after migration X" for partial-schema fixtures.
  - **Data**: it imports only the current app's action modules (`src/prisma-actions/*.ts`) with a `PrismaClient` on the libsql adapter, as the current app's `tests/setup/db.ts` does.
  - **Outputs**:
    - `src-tauri/tests/fixtures/electron-latest.db`: 2 admins and 1 assistant (one with an 80-byte Arabic password), 3 inventories with rows in every domain, the seeded `default` inventory, and at least one purchase and one sale recorded by the assistant.
    - `electron-pre-multi-inventory.db`, `electron-broken-multi-inventory.db`, `credentials.json`.

  It needs `bunx prisma generate` in the current app first; that output (`/generated/prisma`) is gitignored there. Run the script and commit the fixtures.
- [X] T020 [P] Create `src-tauri/tests/common/mod.rs`: `temp_dir()`, `copy_fixture(name) -> PathBuf`, `sha256(path)`, `dump(path) -> String` (a `.dump`-equivalent via rusqlite for before/after comparison), `table_counts(path) -> BTreeMap<String, i64>`, `credentials()`
- [X] T021 Set up binding generation:
  - In `src-tauri/src/lib.rs`, a `tauri_specta::Builder` with an (initially empty) `collect_commands![]`.
  - `src-tauri/tests/bindings.rs` exports TypeScript to `src/lib/bindings.ts`; debug builds also export on startup.
  - Commit the generated `src/lib/bindings.ts` (research R11).
- [X] T022 [P] Create `src/lib/backend-errors.ts` with `class BackendError extends Error { code }` and a code → i18n key map (contracts/ipc-commands.md "Error codes"), translating through the existing `i18n` instance. Add the 6 new keys to `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts`: "Record not found", "This feature is not available yet", "The database is busy, please try again", "Something went wrong, please try again", "Cannot delete a user who has purchases or sales", and "Inventory Management System" (ar "نظام إدارة المخزون", for the window title)
- [X] T023 Create `src/lib/backend.ts` exporting `backend` with every method name and signature of the current app's `src/preload.ts` (research R12, contracts/ipc-commands.md "Return shape"):
  - A helper wraps generated command results into `{ success: true, data }`, or rejects with `BackendError`.
  - Every method not yet implemented rejects with `BackendError('NOT_IMPLEMENTED')`.
  - The update methods are no-ops.
  - This is the only file that imports `@tauri-apps/api` or `./bindings`.
- [X] T024 [P] Write `tests/unit/lib/backend.test.ts`:
  - The list of method names copied from the current app's `src/preload.ts` all exist on `backend`.
  - Each out-of-scope method rejects with code `NOT_IMPLEMENTED` and the translated message.
  - The update callbacks are never called.
  - Mock `@tauri-apps/api` and `./bindings`.
- [X] T025 Replace `tests/setup/electron-api.ts` with `tests/setup/backend.ts`, which mocks `@/lib/backend.ts` with `vi.mock` and keeps the `ok()` helper and the same per-method defaults. Update every file in `tests/unit/services/*.test.ts` to use it, keeping their assertions
- [X] T026 Switch every `src/services/*.ts` from `window.electronAPI.` to `backend.` (keeping `.then(unwrap)`), and remove the `Window.electronAPI` declaration from `src/types.d.ts` (research R12). Then `bunx tsc -b` and `bun run test` pass
- [X] T027 [P] Write `tests/unit/pages/dashboard.test.tsx`: render `src/pages/dashboard.tsx` inside the app's providers, with every out-of-scope `backend` method rejecting `NOT_IMPLEMENTED`. Assert that it renders without throwing and shows its static structure (FR-032; plan.md ordering step 7)
- [X] T028 Implement the startup skeleton (research R13; data-model.md "Startup state machine"):
  - `src-tauri/src/startup/paths.rs`: dev path `<repo>/dev.db` from `CARGO_MANIFEST_DIR` in debug builds; production `config_dir()/Inventory Management/app.db`, with the probe added in US1.
  - `src-tauri/src/startup/mod.rs`: `run(app) -> Result<Db, StartupError>` with a `StartupError` carrying a startup code.
  - `src-tauri/src/lib.rs`: `setup` spawns the worker; on `Ok` it manages `Db` and builds `main`; the page-load `Finished` event shows `main` and closes `splash`; on `Err` it calls `report::show_startup_error`.
  - At this point `run` only opens or creates the database.

**Checkpoint**: `bun run tauri dev` shows the splash, then the app; every gate passes; any data call
shows the translated "not available yet" message.

---

## Phase 3: User Story 2 — Database is created and migrated on startup (Priority: P1)

**Goal**: Every launch brings the database to the latest schema atomically, without re-running
recorded migrations and without losing rows during table rebuilds.

**Independent Test**: delete `dev.db`, launch, and see sign-up with 14 records. Relaunch and nothing
changes. Run the migration tests against the fixtures.

### Tests for User Story 2 (write first, must fail) ⚠️

- [X] T029 [P] [US2] In `src-tauri/tests/migrations.rs`, test the embedded set:
  - The names match the 14 in data-model.md and are byte-wise sorted.
  - Each SHA-256 matches `src-tauri/migrations/CHECKSUMS`.
  - No file contains `BEGIN`, `COMMIT`, `END`, `ROLLBACK` or `CREATE TRIGGER` as statements (research R1 test c).
- [X] T030 [P] [US2] In `src-tauri/tests/migrations.rs`, test the fresh runs:
  - A fresh database gets all 14 migrations and 14 rows in `_applied_migrations` (data-model.md `_applied_migrations.name`).
  - A second run leaves `common::dump` identical and adds no rows (SC-004).
  - Unknown extra records in `_applied_migrations` are left untouched.
- [X] T031 [P] [US2] In `src-tauri/tests/migrations.rs`, test the recovery rule with `electron-broken-multi-inventory.db`: the two named records are removed, both migrations re-run, and `Purchase.inventoryId` exists afterwards (FR-005)
- [X] T032 [P] [US2] In `src-tauri/tests/migrations.rs`, test data safety with `electron-pre-multi-inventory.db`: apply the remaining migrations, then check that per-table row counts match expectations (no cascade loss) and `PRAGMA foreign_key_check` reports no new violations (research R1 test a)
- [X] T033 [P] [US2] In `src-tauri/tests/migrations.rs`, test atomicity under `#[cfg(feature = "fault-injection")]`:
  - A failing statement appended to the last pending migration leaves the file SHA-256 unchanged, leaves the record absent, and returns `DB_MIGRATION_FAILED`.
  - A migration that adds a foreign-key violation is rolled back, while violations that already existed do not block it (research R1 step 4, spec D14).

### Implementation for User Story 2

- [X] T034 [US2] Implement `src-tauri/src/startup/migrate.rs` (research R1; data-model.md `_applied_migrations.name`):
  - `pending(conn) -> Vec<&str>`: read-only, and accounts for the recovery-rule condition without writing.
  - `ensure_bookkeeping(conn)`: `CREATE TABLE IF NOT EXISTS "_applied_migrations"`.
  - `apply_recovery_rule(conn)`.
  - `apply_pending(conn)`: per migration, the 7-step sequence (foreign keys off, `BEGIN IMMEDIATE`, batch, `foreign_key_check` count comparison, record insert, `COMMIT`, foreign keys on in all cases).
  - The `fault-injection` feature hook appends a failing statement.
  - Make T029–T033 pass.
- [X] T035 [US2] Wire the fresh-install and normal paths into `src-tauri/src/startup/mod.rs`:
  - When the file is missing: `db::create_new`, write the marker `app.db.adopted` at once (research R5), `ensure_bookkeeping`, recovery rule, `apply_pending`.
  - When the file exists and the marker is present: the same without the backup (the backup comes in US1).
  - A migration error → `StartupError(DB_MIGRATION_FAILED)` with the migration name in the log.
- [ ] T036 [US2] Manually check quickstart.md scenario 1 (fresh install) and scenario 5 (repeat launch) with `bun run tauri dev`, and record the results in `specs/001-tauri-foundation/validation.md`

**Checkpoint**: US2 is fully functional and testable on its own.

---

## Phase 4: User Story 1 — Existing user upgrades without losing anything (Priority: P1) 🎯 MVP core

**Goal**: The app adopts the Electron `app.db` in place, backs it up first, migrates it, and keeps
existing passwords working. Every startup failure leaves the file untouched and is explained.

**Independent Test**: copy `electron-latest.db` into place with no marker and launch. There is one
adoption backup, the marker exists, and every fixture user's password verifies.

### Tests for User Story 1 (write first, must fail) ⚠️

- [X] T037 [P] [US1] In `src-tauri/tests/adoption.rs`, test the backup lifecycle:
  - Adoption launch on `electron-latest.db`: exactly one `app.db.backup-adoption-*` file, written before any write (its schema and rows equal the original's and it passes `integrity_check`; the online backup API does not promise equal bytes), then the marker; the data is intact (`table_counts` equal).
  - Second launch: no new backup.
  - Pre-migration backup and retention: copy `electron-pre-multi-inventory.db` into place with an `app.db.adopted` marker present, so its pending migrations are real (not re-runs of applied ones). Repeat 4 times in the same folder: each launch adds one `backup-premigration-*`, at most 3 remain, and an adoption backup placed there earlier is never deleted.
  - Backup names never collide (FR-002, FR-002a; research R5, R6).
- [X] T038 [P] [US1] In `src-tauri/tests/adoption.rs`, test the failures (FR-007, FR-007a, FR-007b, SC-006):
  - A random-bytes file gives `DB_OPEN_FAILED`; its SHA-256 is unchanged and no other database is created.
  - A file held by a second connection inside `BEGIN EXCLUSIVE` gives `DB_BUSY` after 5–6 s, with the file unchanged.
  - A read-only folder with a pending migration gives `DB_BACKUP_FAILED`: no partial backup remains, the database is unchanged, and the log is written to the fallback location and that path is returned.
- [X] T039 [P] [US1] In `src-tauri/tests/users.rs`, test passwords: every fixture user's stored bcryptjs hash verifies with its `credentials.json` password, including the 80-byte Arabic one. A hash made by `password::hash` verifies with bcryptjs semantics: `$2b$`, cost 10, truncated at 72 bytes (research R10)

### Implementation for User Story 1

- [X] T040 [P] [US1] Implement `src-tauri/src/startup/backup.rs` (research R6; data-model.md "Sidecar files"): `backup(conn, kind) -> PathBuf` using the rusqlite online backup API; UTC millisecond names with a `-N` suffix on collision; the partial file removed on error; `prune_premigration(dir, keep = 3)` that never matches adoption backups
- [X] T041 [P] [US1] Implement `src-tauri/src/users/password.rs`: `hash(pw)` (cost 10, truncating variant), `verify(pw, hash)`, and a `DUMMY_HASH` computed once with `std::sync::OnceLock` (research R10; data-model.md User.password)
- [X] T042 [US1] Complete `src-tauri/src/startup/mod.rs` with the full state machine in data-model.md. On an existing file, run in this order:
  1. Open without `CREATE`.
  2. Read-only `pending()`.
  3. If the marker is absent: adoption backup, then the marker. Otherwise, if anything is pending: pre-migration backup and prune.
  4. Only then `ensure_bookkeeping`, the recovery rule and `apply_pending`.
  5. Map errors to `DB_OPEN_FAILED`, `DB_BUSY`, `DB_BACKUP_FAILED` or `DB_MIGRATION_FAILED`.

  Make T037 and T038 pass.
- [X] T043 [US1] Extend `src-tauri/src/startup/paths.rs` with the probe: `Inventory Management` first, then `inventory-management`; use the first folder holding `app.db`, otherwise `Inventory Management`; log the folder chosen (research R4, spec D12). Add the `verify-db`-only `INVENTORY_DB_PATH` override (quickstart.md §5). Unit-test the probe order with temporary folders
- [ ] T044 [US1] Manually check quickstart.md scenarios 4, 6 and 7 (a–d), and record the results in `specs/001-tauri-foundation/validation.md`

**Checkpoint**: existing databases are adopted safely; with US2, the data layer is complete.

---

## Phase 5: User Story 3 — First-run sign-up and sign-in (Priority: P1)

**Goal**: The routing rules, sign-up of the first admin, sign-in with the same generic message and
timing for both failure cases, and a persisted session.

**Independent Test**: on an empty database: sign-up, land on the dashboard, sign out, try a wrong
password and an unknown user, sign in, restart while signed in.

**Note**: the router's `/` loader calls `getAllInventories` and `createInventory` right after sign-in,
so this story delivers those two inventory commands. US6 delivers the rest.

### Tests for User Story 3 (write first, must fail) ⚠️

- [X] T045 [P] [US3] In `src-tauri/tests/users.rs`, translate every case of the current app's `tests/unit/prisma-actions/users.test.ts`:
  - `createUser` hashes the password and returns no password; the user can be retrieved by username.
  - `signIn` returns the user, or null for a wrong password or an unknown username.
  - `getUsersCount` is 0, then 1.
  - `getUserById` for known and unknown ids.

  Add:
  - An omitted role defaults to `admin` (data-model.md User.role).
  - A duplicate username gives `USERNAME_TAKEN` (data-model.md User.username).
  - The serialized `SafeUser` has no `password` key (data-model.md User.password).
  - `createdAt`/`updatedAt` are written in Prisma's format (data-model.md User.createdAt, User.updatedAt).
  - Ids are lowercase v4 UUIDs (data-model.md User.id).
- [X] T046 [P] [US3] In `src-tauri/tests/users.rs`, add the `#[ignore]` test `sign_in_timing`: 50 attempts each with an unknown username and with a wrong password; assert the mean durations are within 10% (SC-007, FR-012)
- [X] T047 [P] [US3] In `src-tauri/tests/inventories.rs`, test list and create:
  - On `electron-latest.db`, `get_all` returns rows in SQL `ORDER BY "createdAt" ASC` text order, including the `default` row in `YYYY-MM-DD HH:MM:SS` format, with bridge dates as `…Z`.
  - `create` writes a v4 id and Prisma-format `createdAt`/`updatedAt` (data-model.md Inventory.id, Inventory.createdAt, Inventory.updatedAt).
- [X] T048 [P] [US3] Update `tests/unit/services/auth.test.ts` and add `tests/unit/services/inventory.test.ts`: the services call `backend` with the same arguments and return the unwrapped data, with `createdAt`/`updatedAt` turned into `Date` (FR-029)
- [X] T049 [P] [US3] Write `tests/unit/router.test.ts` covering the loaders in `src/router.tsx`, with `@/lib/backend.ts` mocked (FR-009, FR-022):
  - `signup`: signed in → `/dashboard`; users > 0 → `/login`; otherwise renders.
  - `login`: signed in → `/dashboard`; 0 users → `/signup`; otherwise renders.
  - `/`: not signed in → `/login`; no inventories → creates "المخزن الرئيسي" and selects it; a remembered id that is gone → the first inventory becomes active.

### Implementation for User Story 3

- [X] T050 [US3] Implement `src-tauri/src/users/repo.rs`, `create`, `sign_in`, `count`, `get_by_id` and `get_by_username`, with `SafeUser` (serde + specta) selecting every column except the password (data-model.md User.id, User.firstname, User.lastname, User.username, User.password, User.role, User.createdAt, User.updatedAt):
  - Omitting `role` omits the column so the default applies.
  - A unique-index error on `User.username` maps to `USERNAME_TAKEN`.
  - `sign_in` runs exactly one bcrypt verification (against `DUMMY_HASH` when the user is unknown) and returns `Option<SafeUser>`.
- [X] T051 [US3] Implement `src-tauri/src/users/commands.rs`: `sign_in`, `get_users_count`, `get_user_by_id`, `get_user_by_username` and `create_user` (contracts/ipc-commands.md "Users and auth"), each through `Db::run`. Register them in `src-tauri/src/lib.rs` `collect_commands!` and regenerate `src/lib/bindings.ts`
- [X] T052 [US3] Implement `src-tauri/src/inventories/repo.rs` `get_all` and `create`, and `src-tauri/src/inventories/commands.rs` `get_all_inventories` and `create_inventory` (data-model.md Inventory.id, Inventory.name, Inventory.createdAt, Inventory.updatedAt). Register them and regenerate the bindings
- [X] T053 [US3] In `src/lib/backend.ts`, implement `signIn`, `getUsersCount`, `getUserById`, `getUserByUsername`, `createUser`, `getAllInventories` and `createInventory`. Convert dates in `src/services/auth.ts` and `src/services/inventory.ts`. Switch `src/models/user.ts` and `src/models/inventory.ts` to the generated types from `src/lib/bindings.ts` (with `Date` fields after conversion)
- [X] T054 [US3] In `src/pages/signup.tsx`, replace `error.message.includes('username')` with `error instanceof BackendError && error.code === 'USERNAME_TAKEN'`, keeping the same field message (research R12; spec D5)
- [ ] T055 [US3] Manually check quickstart.md scenarios 2, 3 and 9, plus a restart while signed in, and record the results in `specs/001-tauri-foundation/validation.md`

**Checkpoint**: a new or upgraded user can sign up or sign in and reach the dashboard. **MVP = Phases 1–5.**

---

## Phase 6: User Story 4 — Admin manages users in Settings (Priority: P2)

**Goal**: List, create, edit and delete users, with the last-admin, duplicate-username and
user-with-records rules.

**Independent Test**: quickstart.md scenario 10.

### Tests for User Story 4 (write first, must fail) ⚠️

- [X] T056 [P] [US4] In `src-tauri/tests/users.rs`, test updates (data-model.md User rules "Update"; FR-016, FR-018):
  - A partial update changes only the given fields and moves `updatedAt`.
  - An empty or missing password keeps the hash; a new password is re-hashed.
  - Renaming to a taken username gives `USERNAME_TAKEN`.
  - A missing id gives `NOT_FOUND`.
  - Demoting the only admin gives `LAST_ADMIN_DEMOTE` with the row unchanged; demoting one of two admins succeeds.
- [X] T057 [P] [US4] In `src-tauri/tests/users.rs`, test deletes and the list (FR-018, FR-018a; research R17):
  - Deleting the only admin gives `LAST_ADMIN_DELETE`.
  - Deleting the fixture assistant who has purchases and sales gives `USER_HAS_RECORDS`, with the user, purchases and sales unchanged.
  - A missing id gives `NOT_FOUND`.
  - A successful delete returns `SafeUser`.
  - `get_all` never includes passwords.
- [X] T058 [P] [US4] Extend `tests/unit/services/auth.test.ts` with `getUsers`, `updateUser` and `deleteUser` delegation and date conversion

### Implementation for User Story 4

- [X] T059 [US4] In `src-tauri/src/users/repo.rs`, add `get_all`, `update` and `delete` (data-model.md User.username, User.password, User.role, User.updatedAt):
  - Each check and the write it guards run in one `BEGIN IMMEDIATE` transaction, using the exact last-admin conditions in data-model.md.
  - A foreign-key error on `DELETE FROM "User"` maps to `USER_HAS_RECORDS`; zero affected rows maps to `NOT_FOUND`.
- [X] T060 [US4] In `src-tauri/src/users/commands.rs`, add `get_users`, `update_user` and `delete_user` (contracts/ipc-commands.md). Register them and regenerate `src/lib/bindings.ts`
- [X] T061 [US4] In `src/lib/backend.ts`, implement `getUsers`, `updateUser` and `deleteUser`. In `src/components/settings/user-management/user-form-dialog.tsx`, replace the `error.message.includes('username')` check with `error.code === 'USERNAME_TAKEN'`. Leave `src/components/settings/user-management/user-list.tsx` unchanged (its `toast(error.message)` is now translated)
- [ ] T062 [US4] Manually check quickstart.md scenario 10, and record the result in `specs/001-tauri-foundation/validation.md`

**Checkpoint**: user management matches the current app, plus translated errors.

---

## Phase 7: User Story 5 — Native window behaves as today (Priority: P2)

**Goal**: Frameless window controls, correct maximized state from any source, platform value,
update no-ops, single instance.

**Independent Test**: quickstart.md scenarios 8 and 12.

### Tests for User Story 5 (write first, must fail) ⚠️

- [X] T063 [P] [US5] Add `#[cfg(test)]` tests in `src-tauri/src/shell.rs`: platform mapping (`windows` → `win32`, `macos` → `darwin`, `linux` → `linux`) and the change-only maximized emitter logic (a pure function `next_emit(last, now) -> Option<bool>`)
- [X] T064 [P] [US5] Extend `tests/unit/lib/backend.test.ts`:
  - `onWindowMaximized` subscribes to `window-maximized`.
  - `minimizeWindow`, `maximizeWindow` and `closeWindow` call the Tauri window API.
  - `restoreWindow` and `platform` call their commands.
  - `setWindowTitle` calls the window API `setTitle`.
  - Every window call has its permission listed in `src-tauri/capabilities/main.json` (read the JSON in the test).

### Implementation for User Story 5

- [X] T065 [US5] Implement `src-tauri/src/shell.rs` (research R13):
  - Commands `platform`, `is_maximized` and `restore_window` (un-maximize if maximized, else un-minimize).
  - A `WindowEvent::Resized` handler on `main` that emits `window-maximized` only when the state changes.
  - Register the commands and regenerate `src/lib/bindings.ts`.
- [X] T066 [US5] Register `tauri-plugin-single-instance` first in `src-tauri/src/lib.rs`. Its callback un-minimizes, shows and focuses `main` (when it exists) and opens nothing else (FR-026a, spec D8)
- [X] T067 [US5] In `src/lib/backend.ts`, implement `platform`, `isMaximized`, `onWindowMaximized`, `minimizeWindow`, `maximizeWindow`, `restoreWindow` and `closeWindow`
- [X] T068 [US5] In `src/components/window-frame.tsx` and `src/components/sidenav.tsx`, call `backend` instead of `window.electronAPI`, and add `data-tauri-drag-region` to the title-bar element (`.window-top-bar`) in `src/components/window-frame.tsx`. Keep `src/styles/components/window-controls.css` as it is
- [X] T069 [US5] Implement the localized window title (FR-024a, spec D15, research R12): add `setWindowTitle(title)` to `src/lib/backend.ts` (window API `setTitle`), and in `src/i18n/i18n.ts` call `backend.setWindowTitle(i18n.t('Inventory Management System'))` once after init and on every `languageChanged` event. Add a test in `tests/unit/lib/i18n-title.test.ts` that switching the language calls `setWindowTitle` with the translated text
- [ ] T070 [US5] Manually check quickstart.md scenarios 8 and 12 on Windows, and record the results in `specs/001-tauri-foundation/validation.md`

**Checkpoint**: the window shell matches the current app.

---

## Phase 8: User Story 6 — Inventories (Priority: P3)

**Goal**: Get, count, rename and delete inventories, with the last-inventory rule and an exact
cascade.

**Independent Test**: quickstart.md scenario 11.

### Tests for User Story 6 (write first, must fail) ⚠️

- [X] T071 [P] [US6] In `src-tauri/tests/inventories.rs`, test the remaining operations (data-model.md Inventory rules; FR-019–FR-021):
  - `get_by_id` for known and unknown ids; `count`.
  - Rename changes `name` and `updatedAt` (data-model.md Inventory.name, Inventory.updatedAt); a missing id gives `NOT_FOUND`.
  - Deleting the last inventory gives `LAST_INVENTORY` with no change; a missing id with two or more inventories gives `NOT_FOUND`.
  - Deleting an inventory in `electron-latest.db` removes exactly its rows in `Product`, `ProductBatch`, `Customer`, `Provider`, `Purchase`, `PurchaseItem`, `Sale` and `SaleItem`; other inventories' `table_counts` are unchanged (FR-020).
- [X] T072 [P] [US6] Extend `tests/unit/services/inventory.test.ts` with `getInventoryById`, `getInventoriesCount`, `updateInventory` and `deleteInventory`

### Implementation for User Story 6

- [X] T073 [US6] In `src-tauri/src/inventories/repo.rs`, add `get_by_id`, `count`, `update` and `delete` (data-model.md Inventory.id, Inventory.name, Inventory.updatedAt). `delete` runs the count check, then deletes the inventory's sales, its purchases and the inventory itself in one `BEGIN IMMEDIATE` transaction; the rest follows by foreign-key cascades (`foreign_keys=ON` from T018; FR-020, D16)
- [X] T074 [US6] In `src-tauri/src/inventories/commands.rs`, add `get_inventory_by_id`, `get_inventories_count`, `update_inventory` and `delete_inventory` (contracts/ipc-commands.md "Inventories"). Register them and regenerate `src/lib/bindings.ts`
- [X] T075 [US6] In `src/lib/backend.ts`, implement `getInventoryById`, `getInventoriesCount`, `updateInventory` and `deleteInventory`. Confirm that `src/components/dialogs/manage-inventories-dialog.tsx` needs no change (its toast now shows the translated `LAST_INVENTORY` message)
- [ ] T076 [US6] Manually check quickstart.md scenario 11, and record the result in `specs/001-tauri-foundation/validation.md`

**Checkpoint**: all six stories are complete.

---

## Phase 9: Polish & Cross-Cutting Concerns

- [X] T077 Run every gate in quickstart.md §1 and fix any failure, so that `cargo clippy -- -D warnings` is clean with the deny lints from T007 and `git diff --exit-code src/lib/bindings.ts` passes
- [ ] T078 [P] Run `cargo test --manifest-path src-tauri/Cargo.toml sign_in_timing -- --ignored` on Windows and record the result (SC-007) in `specs/001-tauri-foundation/validation.md`
- [ ] T079 [P] Do the side-by-side English and Arabic (right-to-left) comparison with the current app for login, sign-up, Settings → users, the inventory dialogs and the window frame (quickstart.md scenario 13, SC-005), and record it in `specs/001-tauri-foundation/validation.md`
- [ ] T080 [P] On a typical Windows 10 machine, measure the fresh-install cold start to sign-up (≤ 2 s, SC-003) and the NSIS installer size (≤ 20 MB), compare idle memory with `specs/001-tauri-foundation/baseline.md`, and record the results in `specs/001-tauri-foundation/validation.md`
- [ ] T081 On Windows with the latest Electron release installed, check the real data-folder name (quickstart.md §6). Record it under R4 in `specs/001-tauri-foundation/research.md` and shrink the probe list in `src-tauri/src/startup/paths.rs` to that name (blocks cutover)
- [ ] T082 Run the real-data check in quickstart.md §5 (SC-001) with a `verify-db` build on a copy of a production-sized database, and record the counts and sign-in results in `specs/001-tauri-foundation/validation.md` (blocks cutover)
- [X] T083 [P] Update `CLAUDE.md` with the final module layout, the bindings regeneration command and the fixture regeneration command (`scripts/make-fixtures.ts`)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: no dependencies. T001 first. T012 (spike) gates T028.
- **Foundational (Phase 2)**: depends on Setup and blocks every story.
- **US2 (Phase 3)**: after Foundational.
- **US1 (Phase 4)**: after US2 (it reuses `migrate.rs`). T039/T041 (passwords) can start right after
  Foundational.
- **US3 (Phase 5)**: after Foundational. It uses `password.rs` from T041. End-to-end checks need US2.
- **US4 (Phase 6)**: after US3 (shares `users/repo.rs` and `commands.rs`).
- **US5 (Phase 7)**: after Foundational. Independent of the data stories.
- **US6 (Phase 8)**: after US3 (extends `inventories/repo.rs` and `commands.rs`).
- **Polish (Phase 9)**: after every story. T081 and T082 block the constitution's cutover gate, not
  merging.

### Story Completion Order

```text
Setup → Foundational ─┬→ US2 → US1 ─┐
                      ├→ US3 ───────┼→ US4
                      │             └→ US6
                      └→ US5
                                     → Polish
```

### Within Each Story

- Test tasks first, and they must fail.
- Then the repo, then the commands plus the bindings regeneration, then the adapter and frontend, then
  the manual check.
- Any task that regenerates `src/lib/bindings.ts` must commit the regenerated file.

### Parallel Opportunities

- Setup: T002, T003, T006, T009, T010 and T011 in parallel after T001; T004 → T005 run in order.
- Foundational: T013, T014, T016, T020, T022 and T024 in parallel; T015 after T014; T018 after T013;
  T023 → T025 → T026 → T027 in order.
- With Foundational done, US2, US3 (Rust side) and US5 can proceed in parallel on separate files.
- Inside each story, every test task marked [P] can be written in parallel.

## Parallel Example: User Story 2

```bash
# Write all migration tests together (separate test functions in one file; split across people by function):
Task: "T029 embedded-set checksum/order/no-transaction tests in src-tauri/tests/migrations.rs"
Task: "T031 recovery-rule test in src-tauri/tests/migrations.rs"
Task: "T032 redefinition data-safety test in src-tauri/tests/migrations.rs"
```

## Parallel Example: User Story 3

```bash
Task: "T045 translated users tests in src-tauri/tests/users.rs"
Task: "T047 inventory list/create tests in src-tauri/tests/inventories.rs"
Task: "T048 frontend service tests in tests/unit/services/auth.test.ts and inventory.test.ts"
```

## Implementation Strategy

### MVP first (Phases 1–5)

1. Setup, including the spike (T012), which can change R13 before anything is built on it.
2. Foundational: the app launches; every data call shows "not available yet".
3. US2 + US1: the data layer is safe. **Stop and validate against the fixtures** (T036, T044). This is
   the highest-risk part of the spec.
4. US3: users can sign up or sign in and reach the dashboard. **MVP demo.**

### Incremental delivery

5. US4 (user management) → US5 (window polish; can run in parallel earlier) → US6 (inventories).
6. Polish. T081 and T082 must pass before any build goes to users (constitution cutover gate).

### Notes

- Every PR that touches `src/lib/bindings.ts`, `src-tauri/migrations/` or `src-tauri/src/startup/`
  says so in its description (constitution workflow rule).
- Commit after each task with Conventional Commits (`test:` for red tests, `feat:`, `chore:`).
- Never modify the current app's repository. Fixture generation only reads it, apart from its
  gitignored `prisma generate` output.

## Phase 10: Convergence

- [X] T084 Allow maximize by double-clicking the title bar. First extend the capability test in `tests/unit/lib/backend.test.ts` so the drag region's two commands (`start_dragging`, `internal_toggle_maximize`) must be permitted, and see it fail. Then replace `core:window:allow-toggle-maximize` (nothing calls it) with `core:window:allow-internal-toggle-maximize` in `src-tauri/capabilities/main.json`, and correct the capability table in research.md R13 per FR-024, US5/AC2 (contradicts)
- [X] T085 Rewrite quickstart.md §5 step 4, which requires the adoption backup's SHA-256 to match the original: the online backup does not preserve bytes. Check instead that the backup's schema and rows equal the original's and that it passes `PRAGMA integrity_check`, as in T037. Do this before T082 per SC-001, research R6 (contradicts)
- [X] T086 Make the migration-failure scenario runnable in the app: a `fault-injection` build never injects, because `src-tauri/src/startup/mod.rs` only calls `apply_pending`. Under that feature only, inject when an environment variable set by the tester is present, so `startup_migrations_succeed_when_fault_injection_feature_is_enabled` still passes. In quickstart.md scenario 7(d), name the variable and a starting database whose last migration is pending (for example `electron-pre-multi-inventory.db` with the marker present). Do this before T044 per SC-006, quickstart scenario 7(d), T044 (contradicts)
- [X] T088 Log a warning when `PRAGMA foreign_key_check` already reports violations before a migration, in `src-tauri/src/startup/migrate.rs` or its caller, without blocking startup per research R1 step 4 (partial)
- [X] T089 Log the database's journal mode on a successful startup, not only on failures, without changing the mode per research R3 (partial)
- [X] T090 Write the technical detail of `INTERNAL` errors from `is_maximized` and `restore_window` in `src-tauri/src/shell.rs` to the runtime log; they bypass `Db::run`, and the frontend discards them, so they leave no trace per research R7 "Runtime errors", FR-007c (partial)
- [X] T091 Show one translated "This feature is not available yet" notice, not repeated "Database error" toasts, when a page's queries fail with `NOT_IMPLEMENTED`: a fixed toast id, no retries for that code, every other error unchanged. Done in `src/lib/query-client.ts` and `src/App.tsx`, tested through the real query client on the dashboard in `tests/unit/pages/dashboard.test.tsx` and `tests/unit/lib/query-client.test.tsx`. Reported by the user while using the app, per FR-032, D11 (contradicts)

## Phase 11: Convergence

- [ ] T092 Log the technical detail of the `INTERNAL` error that `get_users_count` (`src-tauri/src/users/commands.rs`) and `get_inventories_count` (`src-tauri/src/inventories/commands.rs`) return when the count does not fit in `i32`: the conversion runs after `Db::run`, so nothing reaches the runtime log. Do the conversion inside the `Db::run` closure or log it with `report::log_runtime_error`, with a test as in T090, per FR-007c, research R7 "Runtime errors" (partial)
- [X] T092 Log the technical detail of the `INTERNAL` error that `get_users_count` (`src-tauri/src/users/commands.rs`) and `get_inventories_count` (`src-tauri/src/inventories/commands.rs`) return when the count does not fit in `i32`. Both now convert through `ipc_count` inside `Db::run`, tested in `src-tauri/tests/count_conversion.rs`, per FR-007c, research R7 "Runtime errors" (partial)
- [X] T093 Stop showing the "not available yet" notice when a page opens: a page query that fails with `NOT_IMPLEMENTED` is silent and not retried, while a failed action shows one notice with a fixed id. Done in `src/lib/query-client.ts`, tested in `tests/unit/lib/query-client.test.tsx` and `tests/unit/pages/dashboard.test.tsx`. Supersedes the on-load notice of T091. Reported by the user while using the app, per FR-032 (contradicts)
