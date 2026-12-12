# Feature Specification: Tauri Foundation — App Shell, Existing-Database Adoption, User Accounts and Inventories

**Feature Branch**: `001-tauri-foundation`

**Created**: 2026-12-08

**Status**: Draft

**Input**: User description: "Tauri foundation: app shell, existing-database adoption, user accounts, and inventories"

## Context

This is the first spec of the rewrite of the "Inventory Management" desktop app (reference
implementation: `/Volumes/external/inventory-management`, called "the current app" below). It sets up
the base that every later domain spec (customers, providers, products, purchases, sales, dashboard,
updater) builds on.

The goal is behavioral parity: users must not notice any difference except that the app is lighter
and faster. There are no new features and no schema changes. Where this spec and the current app
disagree, the current app wins, unless the difference is listed under
[Deliberate Differences From the Current App](#deliberate-differences-from-the-current-app).

**Users**

- **Shop owner/admin**: installs the app, creates the first account, manages other users and
  inventories.
- **Staff user (role "assistant")**: signs in and works inside an inventory.
- **Existing user of the current app**: upgrades and expects all data and the same password to keep
  working.

## Clarifications

### Session 2026-12-08

- Q: In production, should the new app keep its database in the Electron app's folder or move it
  to its own data folder? → A: Use the Electron app's `app.db` in place, permanently. The only copy
  made is the one-time backup next to it.
- Q: Besides the one-time adoption backup, should the app also back up before a startup that has new
  migrations to apply? → A: Yes. A timestamped backup before any startup that applies pending
  migrations; keep the 3 most recent pre-migration backups; never delete the adoption backup.
- Q: When the app can't start, what should the error dialog show, and where should technical details
  go? → A: A plain message in both English and Arabic with a short error code; full technical details
  go to a log file in the same folder as the database, and the dialog shows that file's path.
- Q: What should the new app do if the database is already in use when it starts? → A: Run as a
  single instance (launching again focuses the open window); if the database is busy, wait up to
  5 seconds, then show the startup error with code `DB_BUSY` and leave the file untouched.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Existing user upgrades without losing anything (Priority: P1)

An existing user installs the new version and opens it. The app finds the database the current app
used (`app.db` in the current app's user-data folder, expected to be `%APPDATA%\inventory-management\` on
Windows; spec 007 FR-011 requires confirming it on a real 2.2.1 install),
makes a timestamped backup copy next to it, and opens it. The user signs in with their existing
username and password and sees all their inventories and data.

**Why this priority**: losing or forking users' sales, purchases and stock history would make the
rewrite a failure regardless of anything else (Constitution, Principle I).

**Independent Test**: copy a database produced by the latest release of the current app into the
expected location, launch the new app, and sign in with a known existing account.

**Acceptance Scenarios**:

1. **Given** a database created by the latest release of the current app, **When** the new app
   launches for the first time, **Then** it opens that same data, a timestamped backup copy exists
   next to the original, and no migration already recorded in `_applied_migrations` runs again.
2. **Given** an existing user whose password was stored by the current app, **When** they sign in
   with the correct password, **Then** sign-in succeeds with no reset or rehash prompt.
3. **Given** the database file cannot be opened or a migration fails, **When** the app starts,
   **Then** it shows a clear startup error dialog, leaves the original file and the backup untouched,
   and does not create a new empty database in its place.
4. **Given** the old database has already been adopted once and has no pending migrations, **When**
   the app launches again, **Then** no new backup is made and the adoption is not repeated.
5. **Given** an adopted database and a newer build with pending migrations, **When** the app starts,
   **Then** a timestamped pre-migration backup is written before any migration runs, at most the
   3 most recent pre-migration backups remain, and the adoption backup is still present.

---

### User Story 2 - Database is created and migrated on startup (Priority: P1)

On every launch the app makes sure the database exists and applies, in name order, every migration
from the project's migration set that is not yet recorded in `_applied_migrations`, recording each
one as it is applied.

**Why this priority**: nothing else works without a database at the right schema version, and it
must behave the same as the current app so existing databases stay compatible.

**Independent Test**: launch with no database at all, then launch again; launch with a database that
is missing the latest migrations; launch with an already-migrated database.

**Acceptance Scenarios**:

1. **Given** a fresh install with no database anywhere, **When** the app starts, **Then** a new
   database is created, all migrations apply, and the user is sent to sign-up.
2. **Given** a database where the `Purchase` table exists but has no `inventoryId` column, **When**
   the app starts, **Then** the records for `20260528001455_multi_inventory` and
   `20260528003620_fix_cascade_chain` are removed from `_applied_migrations` and those migrations run
   again (existing recovery rule, kept exactly).
3. **Given** a migration that fails part-way, **When** the app starts, **Then** the database is left
   as it was before that migration, the failed migration is not recorded, and startup stops with an
   error.
4. **Given** an already fully migrated database, **When** the app starts, **Then** nothing changes
   and no rows are added to `_applied_migrations`.
5. **Given** the app runs in development, **When** it starts, **Then** it uses the project-local
   development database, as the current app does.

---

### User Story 3 - First-run sign-up and sign-in (Priority: P1)

A new installation leads the owner to create the first account; afterwards users sign in.
Navigation follows the current routing rules exactly.

**Why this priority**: every other screen sits behind sign-in.

**Independent Test**: on an empty database, open the app and create an account; sign out; sign in
with right and wrong credentials; restart the app while signed in.

**Acceptance Scenarios**:

1. **Given** there are no users, **When** any screen is opened, **Then** the user is redirected to
   sign-up, and the account created there has the admin role.
2. **Given** users exist and nobody is signed in, **When** any screen is opened, **Then** the user is
   redirected to login.
3. **Given** a user is signed in, **When** login or sign-up is opened, **Then** the user is
   redirected to the dashboard.
4. **Given** an unknown username or a wrong password, **When** the user signs in, **Then** sign-in
   fails with the same translated message ("Invalid username or password") in both cases, and the
   time taken does not reveal which case happened.
5. **Given** any response about a user, **When** it reaches the screen, **Then** it never contains
   the password or its hash.
6. **Given** a signed-in user, **When** the app is restarted, **Then** the user is still signed in,
   exactly as today; signing out clears the session and the active inventory.
7. **Given** sign-up with a username that already exists, **When** the form is submitted, **Then**
   the username field shows "Username is already taken, please use another username".

---

### User Story 4 - Admin manages users in Settings (Priority: P2)

An admin can list, create, edit and delete users and change their role and password. Non-admins do
not see user management.

**Why this priority**: needed to run the shop with staff, but the owner can work alone without it.

**Independent Test**: as an admin, create, edit and delete users; try to remove the last admin;
sign in as an assistant and confirm user management is hidden.

**Acceptance Scenarios**:

1. **Given** an admin creates a user or sets a new password, **When** it is saved, **Then** the
   password is stored with the same hashing scheme and strength as today, so either app could verify
   it.
2. **Given** an admin edits a user and leaves the password empty, **When** it is saved, **Then** the
   current password is kept.
3. **Given** a username already in use, **When** a user is created or renamed to it, **Then** the
   username field shows the translated "already taken" error and nothing is saved.
4. **Given** only one admin remains, **When** someone tries to demote or delete that admin, **Then**
   the attempt fails with a translated message and nothing changes.
5. **Given** a signed-in assistant, **When** they open Settings, **Then** user management is not
   shown, as today.
6. **Given** a user who has recorded purchases or sales, **When** an admin tries to delete them,
   **Then** the deletion is refused with a translated message and the user and their records are
   unchanged.

---

### User Story 5 - Native window behaves as today (Priority: P2)

The app window looks and behaves like the current app.

**Why this priority**: visible on every launch, but the app is usable with a plain window.

**Independent Test**: launch the app and use the custom title bar buttons and OS gestures; check
the platform value the frontend receives; trigger the update hooks the UI already uses.

**Acceptance Scenarios**:

1. **Given** the app is starting, **When** the main window is not ready yet, **Then** a splash screen
   is shown, and it closes once the main window is ready.
2. **Given** the main window, **When** the user uses the custom frameless title bar, **Then**
   minimize, maximize/restore and close work, and the maximized state the UI shows stays correct,
   including when maximizing with OS gestures or a double-click on the title bar.
3. **Given** the frontend asks which platform it runs on, **When** the answer arrives, **Then** it
   uses the same values as today (for example `win32`, `darwin`, `linux`).
4. **Given** the user switches the language, **When** they look at the taskbar or Alt-Tab, **Then**
   the window title is shown in the selected language.
5. **Given** the UI subscribes to update-available/update-downloaded events or calls download or
   install, **When** it does, **Then** the call succeeds and does nothing; no event is ever fired.
   Real updating is a later spec.

---

### User Story 6 - Inventories (Priority: P3)

A signed-in user can list, create, rename and delete inventories, and select the active inventory,
with the same rules as today, except that deleting an inventory with history now works (D16).

**Why this priority**: existing databases already contain inventories; managing them is less
frequent than the flows above, but all later domain specs depend on inventory scoping.

**Independent Test**: create, rename, select and delete inventories; delete an inventory that
contains data in every domain and check that exactly that data is gone.

**Acceptance Scenarios**:

1. **Given** inventories exist, **When** they are listed, **Then** they appear oldest first.
2. **Given** a signed-in user and no inventories, **When** the main screen loads, **Then** an
   inventory named "المخزن الرئيسي" is created and selected, as today.
3. **Given** the remembered active inventory no longer exists, **When** the main screen loads,
   **Then** the oldest inventory becomes active.
4. **Given** more than one inventory, **When** one is deleted, **Then** it and all its products,
   batches, customers, providers, purchases, sales and their items are removed in one step, and
   users and data in other inventories are untouched; if it was active, another inventory becomes
   active.
5. **Given** only one inventory, **When** the user tries to delete it, **Then** the attempt fails with
   a translated message and nothing changes.

---

### Edge Cases

- **A database file exists in the new app's own data folder** (for example left by a test build): the
  app ignores it and uses only the database at the current app's location; it never merges two
  databases and never overwrites either one.
- **A backup (adoption or pre-migration) cannot be written** (disk full, no permission): the app does
  not adopt or migrate the database; it shows the startup error and leaves the original untouched.
- **The app is launched while it is already running**: the existing window is focused and no second
  copy opens the database (FR-026a).
- **Database is busy because another program is writing to it at that moment** (for example a
  database tool, or the current app in the middle of saving): the app waits up to 5 seconds, then
  shows the startup error with code `DB_BUSY` and leaves the file untouched (FR-007b); it never waits
  forever or corrupts the file.
- **The current app and the new app are open at the same time**: the current app holds no lock while
  idle, so this is not detected and is not supported. SQLite's own locking keeps each write intact,
  but each app may show data the other changed only after a refresh. Moving users off the current app
  is the job of the bridge release (constitution, Migration & Release), not of this spec.
- **Database comes from a newer build** (records migrations this build does not know): the app opens
  it without running or undoing anything for the unknown migrations, as the current app does.
- **Migration files that are not recorded but were partly applied by the current app** (the current
  app does not apply migrations atomically): handled only by the existing `Purchase.inventoryId`
  recovery rule; no new recovery rules are added.
- **Usernames differing only in letter case**: treated exactly as the current app treats them.
- **Signed-in user is deleted by another admin, or the stored session refers to a user that no
  longer exists**: behaves as today.
- **A method of the old API outside this spec's scope is called**: the screen shows a clear
  "not implemented yet" message; the app does not crash or show a blank screen.

## Requirements *(mandatory)*

### Functional Requirements

**Database adoption and startup**

- **FR-001**: In production the app MUST use, in place and permanently, the database at the location
  the current app uses (`app.db` in the current app's user-data folder, expected to be
  `%APPDATA%\inventory-management\` on Windows; spec 007 research R9 gives the order in which the folder
  is chosen), including on fresh installs. It MUST NOT copy or
  move the database to its own data folder. In development it MUST use the project-local development
  database.
- **FR-002**: The first time the new app opens an existing database from the current app, it MUST
  first write a timestamped adoption backup next to the original. The adoption backup MUST never be
  deleted automatically and MUST NOT be repeated on later launches.
- **FR-002a**: On any later startup that has pending migrations to apply, the app MUST first write a
  timestamped pre-migration backup next to the database. It MUST keep the 3 most recent pre-migration
  backups and MAY delete older ones. Startups with no pending migrations MUST NOT make a backup. On
  the adoption launch the adoption backup also serves as the pre-migration backup. A fresh install
  (no existing database) makes no backup.
- **FR-003**: If no database exists, the app MUST create one and apply all migrations.
- **FR-004**: The app MUST apply, in name order, every migration not yet recorded in
  `_applied_migrations`, record each one after it applies, and never re-run a recorded migration.
- **FR-005**: The app MUST keep the existing recovery rule: when `Purchase` exists without an
  `inventoryId` column, remove the records for `20260528001455_multi_inventory` and
  `20260528003620_fix_cascade_chain` before applying migrations.
- **FR-006**: Each migration MUST apply atomically together with its record. On failure the database
  MUST stay as it was before that migration and startup MUST stop.
- **FR-007**: Any startup failure (cannot open, cannot back up, migration failed) MUST show a clear
  error dialog, MUST leave the original database and any backup untouched, and MUST NOT create a
  replacement database.
- **FR-007a**: The startup error dialog MUST show a plain message in both English and Arabic and a
  short, stable error code (for example `DB_OPEN_FAILED`, `DB_BACKUP_FAILED`,
  `DB_MIGRATION_FAILED`), and MUST NOT show raw internal error text. The full technical details MUST
  be written to a log file in the same folder as the database. If that folder cannot be written, the
  log MUST go to a fallback location (the app's own log folder, then the system temp folder). The
  dialog MUST show the path of the log file actually written, or say that no log could be written.
- **FR-007b**: If the database is busy at startup, the app MUST wait up to 5 seconds for it to become
  available, then fail with the startup error code `DB_BUSY`, leaving the file untouched.
- **FR-007c**: Backend errors that reach the screen only as a generic message (database and internal
  errors) MUST have their technical details written to the same log file, without passwords.
- **FR-008**: The schema MUST NOT change as part of this spec; the migration set MUST be the current
  app's migration set, unchanged.

**Accounts and sign-in**

- **FR-009**: Navigation MUST follow the current routing rules: no users → sign-up; users exist and
  nobody signed in → login; signed in → login and sign-up redirect to the dashboard.
- **FR-010**: The account created at sign-up MUST have the admin role.
- **FR-011**: Sign-in MUST accept passwords stored by the current app with no reset or rehash.
- **FR-012**: Sign-in with an unknown username or a wrong password MUST fail with the same translated
  message, and MUST take a comparable time in both cases.
- **FR-013**: No response MUST ever include a password or password hash.
- **FR-014**: The session MUST persist across restarts exactly as today; signing out MUST clear the
  session and the active inventory.
- **FR-015**: Admins MUST be able to list, create, edit and delete users and change their role and
  password. Roles are `admin` and `assistant`, as today. User management MUST stay hidden from
  non-admins, as today.
- **FR-016**: New and changed passwords MUST be stored with the same hashing scheme and strength as
  the current app. An empty password on edit MUST keep the current password.
- **FR-017**: Usernames MUST be unique. A duplicate on sign-up, create or edit MUST show the
  translated field-level message "Username is already taken, please use another username".
- **FR-018**: Demoting or deleting the last remaining admin MUST fail with a translated message and
  change nothing. The check and the change it guards MUST happen as one atomic step.
- **FR-018a**: Deleting a user who has recorded any purchase or sale MUST fail and change nothing, as
  today, and MUST show the translated message "Cannot delete a user who has purchases or sales".

**Inventories**

- **FR-019**: Signed-in users MUST be able to list (oldest first), create, rename, delete and select
  inventories.
- **FR-020**: Deleting an inventory MUST remove that inventory and all its data, including its
  purchases and sales and their items, in one atomic step, and nothing in other inventories and no
  users. If any part fails, nothing is removed (D16).
- **FR-021**: Deleting the last remaining inventory MUST fail with a translated message and change
  nothing.
- **FR-022**: When no inventory exists, or the remembered active inventory no longer exists, the app
  MUST create or select an inventory exactly as today.

**Native shell**

- **FR-023**: The app MUST show a splash screen during startup and close it once the main window is
  ready.
- **FR-024**: The main window MUST use the existing custom frameless title bar with minimize,
  maximize/restore and close, and MUST report maximized-state changes from any source.
- **FR-024a**: The window title shown by the operating system (taskbar, Alt-Tab) MUST be
  "Inventory Management System" in English and its Arabic translation in Arabic. It MUST follow the
  selected language at startup and whenever the language changes (Constitution Principle VII).
- **FR-025**: The frontend MUST be able to ask which platform it runs on and get the same values as
  today.
- **FR-026**: Every update-related call the UI already makes MUST exist and do nothing safely.
- **FR-026a**: The app MUST run as a single instance. Launching it while it is already running MUST
  bring the existing window to the front (restoring it if minimized) and MUST NOT open the database
  a second time.

**Frontend boundary and errors**

- **FR-027**: The frontend MUST talk to the backend only through its existing services layer and one
  typed adapter that replaces the current app's bridge, keeping the bridge's method names and
  signatures for everything in this spec's scope. No screen or component may call the backend
  directly.
- **FR-028**: Every backend operation MUST return either a result or a typed error with a stable
  error code. The frontend MUST map codes to English and Arabic messages. No raw database or
  internal error text may reach the screen.
- **FR-029**: Dates MUST reach frontend code as the same date values it receives today.
- **FR-030**: The data types shared between backend and frontend for this spec's operations MUST be
  generated from a single source, not written twice by hand.
- **FR-031**: Every new user-facing string MUST have English and Arabic translations, and every new
  or changed layout MUST work right-to-left.
- **FR-032**: Methods of the current bridge outside this spec's scope (customers, providers, products,
  batches, purchases, sales, dashboard) MAY stay unimplemented. Calling one MUST return a typed
  "not implemented yet" error. A page that only loads data opens empty without a notice; an action the
  user triggers shows the error as a translated message. Never a crash or a blank screen.

### Deliberate Differences From the Current App

Per Constitution Principle II, each difference from the current behavior is listed with the reason.

| # | Current app | New app | Why |
|---|-------------|---------|-----|
| D1 | Migration statements run one by one; a failure can leave a migration half-applied. | Each migration is atomic (FR-006). | Required by Constitution Principle I. |
| D2 | Sign-in with an unknown username returns faster than with a wrong password. | Both take a comparable time (FR-012). | Requested in this spec; avoids revealing which usernames exist. The message stays the same. |
| D3 | "Cannot remove the last admin", "Cannot delete the last admin" and "Cannot delete the last inventory" are shown as raw English text. | Shown as translated messages (FR-018, FR-021). | Required by Constitution Principles IV and VII. |
| D4 | The last-admin check and the update/delete are separate steps, so two concurrent changes could remove the last admin. | One atomic step (FR-018). | Required by Constitution Principle V. |
| D5 | A duplicate username is detected by searching the raw error text for "username". | Detected through a stable error code (FR-017, FR-028); the message the user sees is unchanged. | Required by Constitution Principle IV. |
| D6 | No backup is made on startup. | A one-time backup on adoption (FR-002), and a backup before any startup that applies migrations, keeping the 3 most recent (FR-002a). | Adoption backup required by the constitution's Migration & Release section; pre-migration backups chosen in clarification to protect data from later schema specs. |
| D7 | Startup errors show the raw error text in a dialog titled "Startup Error". | A bilingual dialog with a short error code and the path of a log file holding the technical details (FR-007a). |
| D8 | Several copies of the app can run at once, and a busy database is not handled. | Single instance (FR-026a); a busy database is waited on for up to 5 seconds, then reported as `DB_BUSY` (FR-007b). | Chosen in clarification: both apps now share one file, and concurrent migrations or writes could fail or corrupt data. | Required by Constitution Principle IV. |

| D9 | Deleting a user who has purchases or sales fails with Prisma's raw English foreign-key error. | Still refused, with a translated message (FR-018a). | Constitution Principles IV and VII; found while planning. |
| D10 | Other backend failures (record not found, other database errors) show Prisma's raw English text. | A translated generic message with a stable code; details go to the log file (FR-007c, FR-028). | Constitution Principle IV. |
| D11 | Calls for unported domains work (they are implemented). | During this spec only, pages that load them open empty and actions on them show a translated "not available yet" message (FR-032). | Scope of this spec; each later domain spec restores them. Never shipped to users (constitution cutover gate). |
| D12 | The app looks for its data only in the folder Electron's own name rules give. | Probes `Inventory Management` then `inventory-management` until the real folder name is confirmed on an installed copy. | Guards Principle I against the uncertainty in research R4. |
| D13 | Frontend error reporting is always on, with a DSN written into the code. | On only when a DSN is supplied at build time. | Constitution Secrets rule; error reporting itself is a later spec. |
| D14 | Migrations have no rollback condition. | A migration that adds new foreign-key violations is rolled back (`DB_MIGRATION_FAILED`). | Part of making migrations atomic safely (D1, research R1); existing violations never block startup. |
| D15 | The window title is always the English "Inventory Management System". | The title follows the selected language (FR-024a). | Required by Constitution Principle VII (native surfaces respect the selected language). |
| D16 | Deleting an inventory that has any purchase or sale fails with a raw database error, although the confirmation says all its data will be deleted. | The inventory and all its data are deleted atomically (FR-020). | A bug, found during implementation on 2026-12-08. The user chose to fix it in both apps; the current app has the same fix on its branch `fix/delete-inventory-with-history`. |

Known behavior kept as it is:

- The sign-up page shows nothing when creation fails for a reason other than a duplicate username.
  Changing that is a UX change and belongs in a later spec.
- The backend does not check who is calling. Admin-only actions are hidden only in the screens, as
  today. Adding backend permission checks belongs in a later security spec.

### Key Entities

- **Database file**: the single local data store shared with the current app; has a location, an
  optional one-time backup copy, and a set of applied migrations.
- **Applied migration record**: the name of a migration already applied (`_applied_migrations`).
  Its meaning and contents are shared with the current app.
- **User**: first name, last name, unique username, stored password hash (never shown), role
  (`admin` or `assistant`), created/updated timestamps. Linked to purchases and sales they recorded.
- **Session**: the signed-in user kept on the device between restarts, together with the active
  inventory.
- **Inventory**: name and created/updated timestamps. Owns products (and their batches), customers,
  providers, purchases and sales; deleting it removes all of them (FR-020).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: A copy of a real, production-sized database from the current app opens in the new app
  with the same number of inventories and users, and 100% of users can sign in with their existing
  password.
- **SC-002**: Every existing test for users/auth and inventories (backend behavior tests and frontend
  service/store tests) has an equivalent that passes against the new app.
- **SC-003**: A fresh install reaches the sign-up screen with no manual steps, in under 2 seconds on
  a typical Windows 10 machine.
- **SC-004**: Starting the app again on an already-migrated database changes nothing and adds no
  migration records.
- **SC-005**: Login, sign-up, Settings → users, the inventory screens and the window frame look and
  behave the same in English (left-to-right) and Arabic (right-to-left) as in the current app, checked
  side by side.
- **SC-006**: In every injected startup failure (unreadable file, failed migration, no space for the
  backup, file held busy by another program), the original database is byte-for-byte unchanged
  afterwards, the dialog shows the matching error code and log path, and the current app can still
  open the database.
- **SC-007**: Sign-in attempts with an unknown username and with a wrong password for an existing
  username show the same message, and their average durations differ by less than 10% over 50
  attempts each.

## Assumptions

- The current app's latest release is the reference for both behavior and database contents; its
  migration set is final for this spec.
- The splash screen keeps its current look; it has no translatable text that needs changing.
- Session persistence and the default-inventory selection stay in the frontend, as today; the backend
  only provides the operations.
- Real auto-update, error reporting, the installer/release pipeline, the bridge release of the current
  app, and all other domains (customers, providers, products/batches, purchases, sales, dashboard)
  are out of scope and covered by later specs.
- The Electron baseline measurements (memory, installer size, start time) required by Constitution
  Principle VIII are recorded before or alongside this spec; this spec only checks the start-time
  budget (SC-003).
