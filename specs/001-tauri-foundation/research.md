# Research: Tauri Foundation (001)

Decisions for every open technical question in [plan.md](./plan.md). "Current app" means the Electron
app at `/Volumes/external/inventory-management`. Facts marked **(verified)** were checked in its source
or by running its dependencies on 2026-12-08.

## R1. Migration runner and foreign keys (data-loss risk)

**Facts (verified)**

- The current app's runner (`src/electron.ts` `ensureDatabase`) strips `--` comment lines, splits each
  `migration.sql` on `;` and runs every statement on its own in autocommit mode, then inserts the
  `_applied_migrations` record. It has no transaction.
- `@libsql/client` opens connections with `PRAGMA foreign_keys` = 1 (checked with a scratch script).
  So foreign keys are enforced at runtime, and inventory deletion relies on `ON DELETE CASCADE`.
- Several migrations rebuild tables (`CREATE TABLE "new_X"` → copy → `DROP TABLE "X"` → rename). They
  wrap this in `PRAGMA foreign_keys=OFF` / `PRAGMA defer_foreign_keys=ON`. That only works because each
  statement runs outside a transaction.
- SQLite ignores `PRAGMA foreign_keys` inside an open transaction. With foreign keys on, `DROP TABLE`
  does an implicit `DELETE`, which fires `ON DELETE CASCADE` even when `defer_foreign_keys` is set.
  Wrapping a migration file in `BEGIN … COMMIT` without care would delete child rows: dropping `User`
  would take purchases and sales with it.

**Decision**: for each pending migration, in this order (the same order libsql's own `migrate()` uses):

1. `PRAGMA foreign_keys=OFF` on the connection (outside any transaction).
2. `BEGIN IMMEDIATE`.
3. Run the whole file with SQLite's batch execution. The in-file `PRAGMA foreign_keys` lines become
   harmless no-ops, and the `defer_foreign_keys` lines still work.
4. `PRAGMA foreign_key_check`. If it returns more rows than the same check returned just before
   step 3, roll back and fail with `DB_MIGRATION_FAILED`. Violations that already existed are only
   logged, so that old data cannot block a startup that the current app would have completed.
5. `INSERT INTO "_applied_migrations" (name) VALUES (?)`.
6. `COMMIT`. Any error in steps 2–6 rolls back.
7. `PRAGMA foreign_keys=ON` (always, also after a failure).

The recovery rule (remove the `multi_inventory` and `fix_cascade_chain` records when `Purchase` exists
without `inventoryId`) runs as its own committed statement before the migrations, as it does today.

**Checked (verified)**: none of the 14 migration files contains `BEGIN`, `COMMIT`, `END`, `ROLLBACK`
or `CREATE TRIGGER`, so running a whole file inside the runner's own transaction is safe.

**Tests**:

- (a) A parity test seeds rows in every table at each historical schema version, applies the
  remaining migrations, and checks that row counts and foreign keys are intact.
- (b) A fault-injection test appends a failing statement to a copy of a migration and checks that the
  database is byte-for-byte unchanged and the record is absent.
- (c) The checksum test also asserts that no embedded migration contains transaction-control
  statements or triggers, so a future migration that would break the runner fails CI.

**Alternatives rejected**: running each statement in autocommit as today (breaks FR-006 atomicity);
`BEGIN` without turning foreign keys off first (cascade deletes, see above).

## R2. SQLite access crate

**Decision**: `rusqlite` with the `bundled` feature (SQLite compiled in, no system dependency) and the
`backup` feature (online backup API, R6).

**Rationale**: the workload is one user on one local file. Synchronous access is simpler and smaller
than an async driver. Plain SQL strings keep each query close to what Prisma generated, which makes
parity review easy. Parameter binding is built in (Principle V).

**Alternatives rejected**: `sqlx` (async runtime coupling, compile-time query checking needs a database
at build time, and its connect options default to WAL, which would change users' files, see R3);
`diesel` (ORM and schema DSL duplicate the hand-written migrations); `tauri-plugin-sql` (exposes SQL to
the frontend, which breaks Principle III).

**Concurrency model**: one `rusqlite::Connection` in a `Mutex` in Tauri managed state. Commands are
`async` and run their database work through `tauri::async_runtime::spawn_blocking`, so the main thread
never blocks. A single connection matches the single-user desktop workload.

## R3. Connection settings

**Decision**, applied to every connection the app opens:

- `PRAGMA foreign_keys=ON`, to match libsql's default (R1). Without it inventory cascade silently
  stops.
- `busy_timeout = 5000 ms` (FR-007b). A startup that still cannot get the lock fails with `DB_BUSY`.
- **Do not change `journal_mode`.** The app reads and logs it, and keeps whatever the file already uses
  (libsql uses SQLite's default rollback journal, `delete`). Switching to WAL would permanently change
  users' files and add `-wal`/`-shm` files beside them.
- Open flags: `SQLITE_OPEN_READ_WRITE` without `CREATE` when the file exists, so a file that cannot be
  opened is never replaced. `CREATE` is used only when no file exists (fresh install, FR-003/FR-007).
- Right after opening, run `SELECT count(*) FROM sqlite_master`, so a file that is not a database fails
  early with `DB_OPEN_FAILED`, before any write.

## R4. Database location

**Facts**: in production the current app uses `app.getPath('userData')/app.db` (verified,
`src/electron.ts:25`). Tauri's own `app_data_dir()` is built from the bundle identifier
(`com.mohamed155.inventorymanagement`), not the product name, so it does not match.

**Decision**: build the current app's path explicitly:

| OS | Base folder (Tauri path API) | Path |
|----|------------------------------|------|
| Windows | `config_dir()` = `%APPDATA%` (Roaming) | `%APPDATA%\Inventory Management\app.db` |
| macOS | `config_dir()` = `~/Library/Application Support` | `~/Library/Application Support/Inventory Management/app.db` |
| Linux | `config_dir()` = `~/.config` | `~/.config/Inventory Management/app.db` |

**Open risk, with a mitigation**: Electron's `app.getName()` uses `productName` only if it reaches the
packaged `package.json`. The current `package.json` has `productName` only under `build`, so the folder
on real installs might be `inventory-management`. Mitigation, in order:

1. A required pre-release task checks the actual folder on an installed copy of the latest Electron
   release on Windows (task in tasks.md; blocks the cutover gate).
2. Until then the resolver probes `Inventory Management` first and `inventory-management` second, uses
   the first folder that contains `app.db`, and logs which one it found. With neither present (fresh
   install) it uses `Inventory Management`. When the check in step 1 confirms the name, the probe list
   shrinks to that one name.

**Development**: `<repo root>/dev.db`, found from the crate's manifest directory in debug builds only.
This matches the current app's project-local `dev.db`, which is not shared with the Electron repo.

## R5. Adoption marker (no schema change)

**Decision**: a sidecar file `app.db.adopted` next to the database. It holds the adoption time (ISO-8601)
and the app version as plain text.

- Database exists and marker absent → adoption launch: write the adoption backup, then the marker,
  then continue with migrations.
- Database absent → fresh install: create the database file, write the marker **immediately**, then
  run migrations. No backup. Writing the marker before migrating means a fresh install that fails
  part-way is not mistaken for an adoption on the next launch. That next launch takes the
  pre-migration backup path instead.
- Marker present → normal launch.

**Rejected**: a new table or `PRAGMA user_version` (both change the database, forbidden by
Principle I and FR-008); "an adoption backup exists" as the signal (deleting the backup by hand would
trigger a second adoption).

## R6. Backups

**Decision**: SQLite online backup API (`rusqlite::backup`), run before any write on that launch,
including before the recovery-rule `DELETE` and before `CREATE TABLE IF NOT EXISTS "_applied_migrations"`.

- Names: `app.db.backup-adoption-YYYYMMDD-HHMMSS-mmm` and
  `app.db.backup-premigration-YYYYMMDD-HHMMSS-mmm` (UTC, with milliseconds). The names sort by time.
  If a file with that name already exists, `-1`, `-2`, … is appended. A backup never overwrites
  another file.
- Pre-migration backups are written only when, after evaluating the recovery rule read-only, at least
  one migration is pending (FR-002a). On the adoption launch only the adoption backup is written.
- Retention: after a successful pre-migration backup, delete all but the 3 newest
  `backup-premigration-*` files. Adoption backups are never matched by this rule.
- A failed backup stops startup with `DB_BACKUP_FAILED` and removes the partial backup file. The
  database itself has not been written at that point.

**Rejected**: a raw file copy (unsafe if another process holds the file mid-write, and misses any
journal contents); `VACUUM INTO` (rewrites and compacts the file; the online backup API takes a consistent snapshot without that, though neither promises equal bytes).

## R7. Startup errors and log file

**Decision**

- Errors are classified as `DB_OPEN_FAILED`, `DB_BUSY`, `DB_BACKUP_FAILED` or `DB_MIGRATION_FAILED`.
- Startup runs on a **worker thread** started from Tauri's `setup` hook, never on the main thread
  (thread model in R13). On error the worker hides the splash (not closes it, see R13), shows a native blocking message box
  (`tauri-plugin-dialog`, official plugin, which may block off the main thread) with the English text,
  the Arabic text, the code and the log path, and then exits the app with code 1.
- Log file: `inventory-management.log`. The app appends to it with `std::fs` (timestamp, code, full
  error chain, database path, journal mode, the migration name if any). When the file is over 1 MB at
  startup it is renamed to `inventory-management.log.1` (one old file kept). No logging crate is
  needed.
- **Log location, with fallback**: first the folder that holds the database. If that write fails (for
  example a read-only folder), the app's own log folder (Tauri `app_log_dir()`); if that also fails,
  the OS temp folder. The dialog shows the path that was actually written. If every write failed, it
  says "Log could not be written" instead of a path.
- **Runtime errors**: commands that end in `DATABASE` or `INTERNAL` also append their full detail
  (command name, error chain, no argument values, so no passwords) to the same log. Their detail never
  reaches the UI, and error reporting is out of scope, so without this they would leave no trace.

**Rejected**: `tauri-plugin-log` (writes to its own log directory by default and is more than one
startup log needs); `rfd` (the official dialog plugin already covers it).

## R8. Dates

**Facts (verified)**

- Prisma's libsql adapter writes `DateTime` as `toISOString().replace("Z", "+00:00")`, for example
  `2026-12-08T10:15:30.123+00:00`.
- When it reads, it accepts text and also numbers (milliseconds since the epoch).
- Rows created by SQL defaults or migrations use `CURRENT_TIMESTAMP` / `datetime('now')`, i.e.
  `YYYY-MM-DD HH:MM:SS` in UTC (for example the seeded `default` inventory).

**Decision**

- **Read**: accept all of these as UTC: RFC 3339 with `+00:00` or `Z`, with or without fractional
  seconds; `YYYY-MM-DD HH:MM:SS[.fff]`; integer milliseconds.
- **Write**: always `YYYY-MM-DDTHH:MM:SS.mmm+00:00`, and set `updatedAt` explicitly on every insert and
  update (the column has no default; Prisma's `@updatedAt` did this before). Set `createdAt` explicitly
  on insert (Prisma's `@default(now())` was computed client-side).
- **Bridge**: send `YYYY-MM-DDTHH:MM:SS.mmmZ` strings (what `Date.prototype.toISOString` produces). The
  services layer turns `createdAt`/`updatedAt` back into `Date` (FR-029). `ORDER BY "createdAt"` stays
  plain SQL text ordering, exactly as Prisma issued it. Results are not re-sorted in Rust.
- **Crate**: `chrono` with `default-features = false` and features `std`, `clock`, `serde`. Hand-writing
  date parsing is riskier than the dependency.

## R9. Identifiers

**Decision**: `uuid` crate, v4, lowercase hyphenated, which matches Prisma's `@default(uuid())`. Ids are
opaque strings everywhere. The seeded `default` inventory id stays as it is.

## R10. Passwords

**Facts (verified)**: the current app uses `bcryptjs` with cost 10 (`bcrypt.hash(pw, 10)`). For an
unknown username it calls `bcrypt.compare(pw, '')`, which returns immediately. That is the timing leak
the spec fixes (D2).

**Decision**: the `bcrypt` crate.

- **Verify** accepts `$2a$`, `$2b$` and `$2y$` hashes.
- **Hash** with cost 10, using the variant that silently truncates at 72 bytes, as bcryptjs does.
  Long Arabic passwords reach 72 UTF-8 bytes quickly, so a non-truncating or erroring variant would
  break existing logins.
- **Unknown username**: verify against a dummy cost-10 hash made once at startup, then return "no
  user". Both paths cost one bcrypt verification (SC-007).

**Tests**: hashes produced by bcryptjs (fixture rows) verify; an 80-byte password hashed by bcryptjs
verifies with its first 72 bytes and with the full string; timing test per SC-007.

## R11. Typed IPC contract

**Decision**

- `tauri-specta` 2.x (pinned to an exact version, since the 2.x line is still release-candidate),
  with `specta` and `specta-typescript`.
- Every command and every argument, result and error type derives `specta::Type`.
- Bindings are written to `src/lib/bindings.ts` by a debug-build hook and by a `cargo test` test.
- The CI gate regenerates them and fails on any diff (constitution quality gate).

**Rationale**: it generates both the types and typed command wrappers, so the adapter is thin and has
no hand-written duplicates of argument names (Principle IV).

**Rejected**: `ts-rs` (types only, so command names and arguments would be duplicated by hand in the
adapter).

## R12. Frontend adapter (the single IPC seam)

**Facts (verified)**

- Services call `window.electronAPI.*` and unwrap `{ success, data } | { success: false, error }`.
- Two components call `window.electronAPI` directly: `window-frame.tsx` (window controls) and
  `sidenav.tsx` (update events).
- `signup.tsx` and `user-form-dialog.tsx` detect duplicates with `error.message.includes('username')`.
- `user-list.tsx` and `manage-inventories-dialog.tsx` toast `error.message`.
- en/ar keys already exist for "Invalid username or password", "Username is already taken, please use
  another username", "Cannot remove the last admin", "Cannot delete the last admin" and "Cannot delete
  the last inventory".

**Decision**

- New module `src/lib/backend.ts` exports `backend`, an object with exactly the method names and
  signatures of the old `window.electronAPI`. It is built on the generated bindings and Tauri's
  window/event APIs. It is the only file that imports `@tauri-apps/api` or the bindings.
- **Return shape (one rule for every data method)**: on success the adapter resolves with the same
  `IpcResponse<T>` the old bridge returned, `{ success: true, data }`. So every method keeps its exact
  old signature, services keep `.then(unwrap)`, and the existing service-test mocks (`ok(value)`) keep
  working. On failure the adapter **rejects** with `BackendError` instead of resolving
  `{ success: false, error }`. Callers already catch thrown errors from `unwrap`, so this path changes
  nothing for them.
- Errors: `BackendError extends Error` has `code` (the stable `AppError` code) and `message` (the
  en/ar text for the code through i18next, using the existing keys listed above). Toasts that show
  `error.message` therefore become translated with no component change.
- Forced component edits (allowed by Principle III):
  - `services/*.ts`: `window.electronAPI.` → `backend.`. `.then(unwrap)` stays. The user and
    inventory services convert `createdAt`/`updatedAt` strings to `Date` after unwrapping.
  - `window-frame.tsx` and `sidenav.tsx`: call `backend` instead of `window.electronAPI`; add
    `data-tauri-drag-region` to the title bar (replaces `-webkit-app-region: drag`).
  - `signup.tsx` and `user-form-dialog.tsx`: `error.code === 'USERNAME_TAKEN'` replaces the message
    check.
  - `types.d.ts`: the `Window.electronAPI` declaration is removed.
  - `src/App.tsx` and a small query-client module under `src/lib/`: handle unsupported
    failures centrally: a page query that is not supported yet shows nothing and is not retried (the
    page renders empty), while an action that is not supported yet shows one translated "not available
    yet" notice. Neither shows a generic "Database error".
- Out-of-scope methods: the adapter implements them as functions that reject with
  `BackendError('NOT_IMPLEMENTED')`. That is translated through one new key pair: "This feature is not
  available yet" / "هذه الميزة غير متاحة بعد".
- Update methods (`onUpdateAvailable`, `onUpdateDownloaded`, `downloadUpdate`, `installUpdate`) are
  no-ops in the adapter (FR-026). They have no backend command.
- **Window title (FR-024a, spec D15)**: Tauri does not copy `document.title` to the native window
  title. The adapter adds one method beyond the old bridge, `setWindowTitle(title)`, which calls the
  window API `setTitle`. `src/i18n/i18n.ts` calls it with `t('Inventory Management System')` once
  at start and on every `languageChanged` event. The new key pair is "Inventory Management System" /
  "نظام إدارة المخزون". `tauri.conf.json` keeps the English title as the value before the frontend
  loads.

## R13. Window shell

**Decision**

- **Thread model and order** (the current app shows the splash *before* touching the database, and its
  router's first loader calls `getUsersCount` at once, so the main window must not load before the
  database is ready):
  1. `tauri.conf.json` defines only the `splash` window, created at launch: 300×300, no decorations,
     not resizable, always on top, centered, loads `splash.html` (copied from the current app into
     `public/`). The `main` window is defined with `create: false`.
  2. `setup` registers plugins and starts a worker thread, then returns at once, so the event loop
     runs and the splash paints during long backups or migrations.
  3. The worker runs the startup state machine (data-model.md).
  4. On success: the worker registers the `Db` state with the app, then builds the `main` window from
     its config entry (1400×800, `decorations: false`, `visible: false`). No command can arrive before
     the database is ready, because no page that calls commands exists yet.
  5. **Ready signal**: there is no `ready-to-show` in Tauri. The main window's page-load `Finished`
     event shows `main` and closes `splash`, with no frontend change.
  6. On failure: see R7 (splash hidden, dialog from the worker, exit code 1).
  Tasks MUST check this sequence against the Tauri 2 API (building a config-defined window at runtime,
  page-load events) in a spike before building on it.
- **Spike outcome (T012, run on macOS, Tauri 2.13.0, 2026-12-08)**:
  - The splash stayed visible and the main thread kept handling work while the worker slept 3 s.
  - `WebviewWindowBuilder::from_config(..).on_page_load(..).build()` works from the worker thread;
    `PageLoadEvent::Finished` fired and `show` then `splash.close` worked.
  - **Correction**: closing the splash on the failure path left no window, so Tauri exited with
    **code 0 before the dialog appeared**. `splash.hide()` fixes it: `blocking_show()` from the worker
    stayed up until dismissed and `exit(1)` then gave exit code 1.
  - **Not verified on Windows.** Quickstart scenarios 1 and 7 must confirm both paths there.
- **Maximized state**: on `WindowEvent::Resized`, compare `is_maximized()` with the last known value
  and emit `window-maximized` (bool) only when it changes. That covers buttons, double-click on the
  drag region, Aero Snap and OS shortcuts.
- **Restore**: `restoreWindow` un-maximizes if the window is maximized, otherwise un-minimizes. This
  matches how the title bar uses it today.
- **Platform**: map `std::env::consts::OS` `windows` → `win32`, `macos` → `darwin`, `linux` → `linux`.
- **Capabilities** (Tauri v2), main window only; the splash gets none. Every window call the frontend
  makes needs a matching permission:

  | Frontend call | Permission |
  |---------------|------------|
  | drag region (drag) | `core:window:allow-start-dragging` |
  | drag region (double-click) | `core:window:allow-internal-toggle-maximize` |
  | `minimizeWindow()` | `core:window:allow-minimize` |
  | `maximizeWindow()` | `core:window:allow-maximize` |
  | `closeWindow()` | `core:window:allow-close` |
  | `setWindowTitle()` | `core:window:allow-set-title` |
  | `onWindowMaximized()` | `core:event:allow-listen`, `core:event:allow-unlisten` |

  `platform`, `is_maximized` and `restore_window` are app commands, allowed through the generated
  command permissions. A test or config lint lists the adapter's window calls next to the capability
  file.
- **Single instance**: `tauri-plugin-single-instance` (official), registered first. A second launch
  focuses, un-minimizes and shows `main`, then exits before touching the database (FR-026a).

## R14. Prisma types the frontend still needs

**Facts (verified)**: 43 files in `src/` and `tests/` import from `generated/prisma`. Most belong to
out-of-scope domains (customers, providers, products, purchases, sales). `tests/unit/prisma-actions/*`
exercise the Node actions of every domain.

**Decision (transitional, recorded in Complexity Tracking)**

- Keep `prisma` as a **dev-only** dependency, used only for `prisma generate`. It supplies TypeScript
  types for domains not yet ported.
- In-scope types (`User`, `SafeUser`, `Inventory`, `AppError`) come from `src/lib/bindings.ts`. The
  in-scope frontend files switch to them.
- Each later domain spec moves its types to the bindings and removes its Prisma imports. The last one
  removes `prisma` entirely.
- `tests/unit/prisma-actions/*` for out-of-scope domains are not copied. They stay in the Electron repo
  as the parity reference that each later spec translates (Principle VI). For this spec, `users.test.ts`
  is translated to Rust and inventory parity tests are written fresh, because the current app has no
  inventory action tests.
- No Prisma code runs in the shipped app (Principle VIII).

## R15. Sentry in the copied frontend

`main.tsx` hard-codes a Sentry DSN. Error reporting is out of scope. When the frontend is copied, the
`Sentry.init` call is kept but reads its DSN from `import.meta.env.VITE_SENTRY_DSN` and is skipped when
that is unset, so no secret is committed. The constitution's Secrets rule requires this.

## R16. Backend authorization (known behavior, reproduced)

The current backend has no session or role checks. Any renderer call can create, update or delete
users, and admin-only screens are hidden only in the frontend. Adding backend authorization would be a
behavior change. Under Principle II it is **reproduced** here, and is recorded as a candidate for a
later security spec. The risk is low for a single-user desktop app whose frontend is bundled and local.

## R17. Deleting a user who has purchases or sales

**Facts (verified)**: the latest migrations define `Purchase.userId` and `Sale.userId` as
`REFERENCES "User" ("id") ON DELETE RESTRICT`. So today, deleting a user who recorded any purchase or
sale fails. The UI then toasts Prisma's raw English foreign-key error.

**Decision**: keep the rule (deletion is refused and nothing changes). Map this specific failure, a
foreign-key constraint error from the `DELETE FROM "User"` statement, to a new code
`USER_HAS_RECORDS`, with a new en/ar key "Cannot delete a user who has purchases or sales" / "لا يمكن
حذف مستخدم لديه مشتريات أو مبيعات". It is listed in the spec as a deliberate difference (raw text →
translated message).

**Test**: a fixture user with sales cannot be deleted. The command returns `USER_HAS_RECORDS`, and the
user, the sales and the purchases are unchanged.

## Dependency summary (Principle VIII justification)

| Crate / package | Why | Official / std alternative |
|-----------------|-----|----------------------------|
| `tauri` 2.x | Shell (constitution) | — |
| `tauri-plugin-single-instance` | FR-026a | Official plugin |
| `tauri-plugin-dialog` | Native startup error box (FR-007a) | Official plugin |
| `rusqlite` (`bundled`, `backup`) | SQLite without a separate process; backup API | None in std |
| `serde`, `serde_json` | IPC serialization (Tauri requirement) | — |
| `tauri-specta`, `specta`, `specta-typescript` | Generated TS types and commands (Principle IV) | None |
| `thiserror` | `AppError` definition without boilerplate | Hand-written `impl`s (more code, same result) |
| `bcrypt` | Password parity (R10) | None |
| `uuid` (`v4`) | Prisma-compatible ids | None |
| `chrono` (minimal features) | Mixed-format date parsing/writing (R8) | Hand-written parsing (riskier) |
| `@tauri-apps/api` (npm) | Adapter's window/event calls | — |
| `@tauri-apps/cli` (npm, dev) | Build tooling | — |

Removed from the frontend package: `electron`, `electron-builder`, `electron-updater`, `electron-reload`,
`@sentry/electron`, `@prisma/client`, `@prisma/adapter-libsql`, `bcryptjs`, `concurrently`, `wait-on`,
`cross-env`. `prisma` stays as a dev dependency (R14).

## Implementation notes (setup, 2026-12-08)

- **Versions pinned**: `tauri` 2.13.0, `rusqlite` 0.43.0, `tauri-specta` 2.0.0-rc.29 with `specta`
  2.0.0-rc.28 and `specta-typescript` 0.0.15 (these target Tauri 2; Tauri 3 is still alpha and the
  constitution requires 2.x).
- **`sha2`** (dev-dependency only) was added for the migration checksum test. Nothing ships with it.
- **TypeScript**: `bun run lint` already fails in the current app, because `typescript-eslint` cannot
  load TypeScript 7. Here `typescript` is 6.0 (the linter's API) and `@typescript/native` is 7.0, and
  the type-check gate is `bun run typecheck`, which runs the TypeScript 7 `tsc -b`.
- **Not copied or kept**: `tests/fixtures/*.ts` (helpers used only by the excluded `prisma-actions`
  tests, and they import `bcryptjs`) and the unused `puppeteer` dev dependency.
- **`prisma.config.ts`** has no datasource: it only drives `prisma generate`.
- **Icon**: the current app ships no icon (Electron's default). `src-tauri/icons/` holds a plain
  placeholder until a real one is provided.
- **`jsdom`, `@testing-library/react`, `@testing-library/dom`** (dev-only) were added for the
  dashboard render test (T027). The copied tests all ran in the `node` environment.
