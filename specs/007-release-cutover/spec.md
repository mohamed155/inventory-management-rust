# Feature Specification: Release and cutover (signed updates, error reporting, installer, moving Electron users)

**Feature Branch**: `007-release-cutover`
**Created**: 2026-12-12
**Status**: Draft
**Input**: User description: "Release and cutover: signed updates, error reporting, installer, and
moving Electron users to the Tauri app. Seventh and final spec of the Electron → Tauri rewrite. It makes
the new app shippable and moves existing users to it without losing data, through two deliverables: the
new app's release features (updates, error reporting, installer, publishing) and one last release of
the current app (the bridge release) whose only job is to move users to the new app."

## Clarifications

### Session 2026-12-12

- Q: After a successful move, what happens to the installed current app? → A: After the first
  successful sign-in in the new app, the new app offers to remove it; it is never removed without the
  user's consent (FR-010, US3/AC5–AC6).
- Q: Will the installer be code-signed? → A: No. The installer is not code-signed; the move screen
  explains the SmartScreen warning and how to continue, in English and Arabic. Update signing is still
  always required (FR-019, FR-008, US5/AC3).
- Q: After the move, what should the old app (still installed until the user accepts the removal offer)
  do when someone opens it? → A: It shows "You've moved" with an "Open the new app" button and a smaller
  "Use the old app anyway" choice, which is blocked while the new app is running (FR-009a, US3/AC7–AC8).
- Q: Should the new app's releases go on the current app's releases page or in a new repository? → A:
  A new repository. The bridge release stays the newest release on the current app's page for good,
  and that page links to the new download (FR-013, FR-014, FR-025).
- Q: Does this spec's implementation include building the bridge release in the current app's
  repository? → A: Yes, on a new branch of that repository used only for the bridge release; nothing is
  pushed, and `master` stays untouched until the maintainer merges (Assumptions, FR-003).

## Context

This is the seventh and final spec of the rewrite of the current (Electron) app. Specs 1–6 ported every
feature. Spec 1 (`001-tauri-foundation`) already adopts the current app's database on first launch
(backup first, then open), runs as a single instance and gives the update buttons safe no-op calls
(spec 1 FR-026). This spec replaces those no-op calls with real updates and adds what is needed to ship.

It has two deliverables:

- **The new app's release features:** updates from the sidebar button, error reporting, the Windows
  installer and the publishing pipeline.
- **The bridge release:** one last version of the current app (after 2.2.1) whose only job is to move
  users to the new app. The constitution (Migration & Release) requires it to ship before the new app
  is generally released.

Facts about the current app (version 2.2.1) that this spec relies on:

- **Installer:** a Windows NSIS installer, installed per machine (administrator rights needed); the user
  can choose the folder. It is 234 MB and is not code-signed.
- **Publishing:** every push to `master` publishes to the releases page of a public repository.
- **Updates:** the app finds updates through the update information file of the repository's latest
  release. It checks at startup and every 60 seconds, downloads only when the user clicks, and silently
  ignores check errors. A failed download is also ignored, so the button stays on "Downloading..."
  for good.
- **Database:** `app.db` in the current app's user-data folder, expected to be
  `%APPDATA%\inventory-management\`. This corrects spec 1, which names `%APPDATA%\Inventory
  Management\`, and MUST be verified on a real installation of 2.2.1 (FR-011).
- **Preferences:** kept in the current app's browser storage under the keys `lang`, `app-settings`,
  `inventory` (active inventory) and `user` (signed-in session). The new app cannot read that storage
  directly, so the bridge release exports them.
- **Error reporting:** both the backend and the frontend report to Sentry; the frontend sends default
  personal data.

### Terms

- **Current app**: the Electron app, any version up to and including 2.2.1.
- **New app**: the Tauri app; its first public version is 3.0.0 or higher (FR-002).
- **Bridge release**: the last current-app release, published after 2.2.1, that moves users.
- **The move**: the bridge release's steps: export preferences, download and verify the new app's
  installer, close the current app, start the installer. It ends when the new app has adopted the
  database on its first launch.
- **Preferences file**: the file the bridge release writes in the current app's user-data folder,
  next to `app.db`. It holds only language, settings and active inventory.
- **Pre-release**: a published release the current app's updater never offers and that is not the main
  download.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Existing user moves to the new app (Priority: P1)

An existing user, often non-technical, gets the bridge release through the usual "Download update"
button. When it opens, a screen explains in their language (English or Arabic, right-to-left for
Arabic) that the app is moving to a new version and that all their data will be kept. If the user
agrees, the bridge release:

1. exports the preferences (language, settings, active inventory) to the preferences file;
2. downloads the new app's installer and verifies its integrity;
3. closes the current app so the database is no longer in use;
4. starts the installer.

On its first launch, the new app adopts the database (spec 1: backup first, then open) and imports the
preferences once. The user signs in with their existing username and password and finds everything
where they left it.

**Why this priority**: this is the only way existing users reach the new app. A move that loses data,
preferences or the ability to go back fails the constitution's Principle I.

**Independent Test**: on a clean Windows machine with 2.2.1 installed and in use, publish the bridge
release and a pre-release of the new app, update to the bridge release, complete the move, then compare
the row count of every table and the language, settings and active inventory before and after.

**Acceptance Scenarios**:

1. **Given** a 2.2.1 installation with data, **When** the user completes the move and signs in,
   **Then** every record, the language, every setting and the active inventory match what the current
   app showed before the move.
2. **Given** the move screen, **When** the user postpones, **Then** the current app keeps working
   normally and offers the move again at its next launch.
3. **Given** the move has started, **When** the download fails, the verification fails, or the user
   cancels the installer or the administrator prompt, **Then** the current app opens again with its
   data unchanged, shows a translated message saying the move did not finish, and the user can retry.
4. **Given** the preferences file is missing or cannot be read, **When** the new app first launches,
   **Then** it starts with default preferences and still adopts the database.
5. **Given** the preferences file holds an invalid value (for example an unknown language or a
   negative low-stock threshold), **When** the new app imports it, **Then** only that value falls back
   to its default and the other values are imported.
6. **Given** a completed move, **When** the user opens the new app, **Then** they are signed out and
   sign in once with their existing password; the session is never transferred.
7. **Given** the preferences were imported and the user later changes the language in the new app,
   **When** the new app starts again, **Then** the user's later choice is kept and nothing is imported
   again.
8. **Given** an installation of a current-app version older than 2.2.1, **When** it updates, **Then**
   it receives the bridge release and the move works as in scenario 1.

---

### User Story 2 - No user is stranded (Priority: P1)

Users who open the current app weeks or months after the new app ships must still be moved. The new
app is published in its own repository, so the bridge release stays the newest release on the current
app's releases page, and the two apps' update mechanisms never see each other's files.

**Why this priority**: a user whose current app can no longer find the bridge release is stuck on the
old app for good, with no notice.

**Independent Test**: publish the bridge release on the current app's page, then two new-app releases
in the new repository; then start a current-app installation that has been offline since before the bridge
release, and confirm it finds and installs the bridge release.

**Acceptance Scenarios**:

1. **Given** new-app releases are published in the new repository, **When** any
   current-app version that can update checks for updates, **Then** it is offered the bridge release
   and never a new-app file.
2. **Given** the new app checks for updates, **Then** it only ever reads the new repository's update
   information and is only ever offered new-app updates.
3. **Given** a newer new-app version is published after the bridge release, **When** a user does the
   move, **Then** the bridge release installs the tested version it points to, and the new app then
   offers its own update to the newest version.
4. **Given** the bridge release is published, **When** the current app's releases page is viewed,
   **Then** the bridge release is its newest release and the page points visitors to the new app's
   download.

---

### User Story 3 - Old and new app never use the database at the same time (Priority: P1)

Both apps work on the same `app.db` (spec 1). Running them at the same time could corrupt it.

**Why this priority**: concurrent writes or migrations from two apps can damage the users' only copy
of their data.

**Independent Test**: start the current app, then start the new app; then start the new app twice.

**Acceptance Scenarios**:

1. **Given** the current app is running for the same Windows user, **When** the new app starts,
   **Then** it does not open the database; it asks, in the selected language, to close the old app,
   and offers to try again or quit.
2. **Given** the user closes the current app and chooses to try again, **Then** the new app opens the
   database and continues normally.
3. **Given** the new app is running, **When** the user starts it again, **Then** the open window comes
   to the front and no second copy opens the database (spec 1 FR-026a).
4. **Given** either app is uninstalled, **Then** `app.db`, every backup and the preferences file are
   still on disk.
5. **Given** a completed move, **When** the user signs in to the new app for the first time, **Then**
   the new app offers, in the selected language, to remove the current app; if the user accepts, the
   current app is uninstalled and `app.db`, every backup and the preferences file stay on disk.
6. **Given** the user declines the removal offer, **Then** the current app stays installed and the
   offer is not shown again (the user can still remove it through Windows as usual); declining never
   blocks the new app.
7. **Given** a completed move and the old app still installed, **When** the user opens the old app,
   **Then** it shows, in the selected language, that the app has moved, with an "Open the new app"
   button and a smaller "Use the old app anyway" choice; it does not open the database before the user
   chooses.
8. **Given** that screen, **When** the user chooses "Use the old app anyway" while the new app is
   running, **Then** the old app does not open the database and asks the user to close the new app
   first; once the new app is closed, the old app opens normally.

---

### User Story 4 - Update the new app (Priority: P1)

The sidebar update button keeps its current states and texts: "Download update" → "Downloading..." →
"Update now".

**Why this priority**: without working updates the new app can never receive a fix, and every later
release depends on it.

**Independent Test**: install new-app version A, publish version B, use the sidebar button; then
publish a version C whose update file has been altered after signing.

**Acceptance Scenarios**:

1. **Given** a newer version is published, **When** the new app checks at startup or on its 6-hour
   check, **Then** the "Download update" button appears; nothing is downloaded until the user clicks it.
2. **Given** the user clicks "Download update", **When** the download finishes and passes
   verification, **Then** the button shows "Update now"; clicking it installs the update and restarts
   the app.
3. **Given** an update that fails verification, **Then** it is never installed.
4. **Given** the computer is offline or a check fails, **Then** nothing is shown to the user.
5. **Given** a download or install fails (including a failed verification), **Then** a translated
   error is shown and the button returns to "Download update" (**intentional fix**, D2).
6. **Given** the app keeps running, **Then** it checks at startup and then every 6 hours, not every
   60 seconds (**intentional change**, D1).

---

### User Story 5 - Install the app (Priority: P2)

A new user, or an existing user arriving through the bridge release, installs the new app on Windows
10 or 11 (64-bit).

**Why this priority**: needed to ship, but every existing user reaches it through User Story 1.

**Independent Test**: run the installer on clean Windows 10 and Windows 11 machines, one of them
without WebView2.

**Acceptance Scenarios**:

1. **Given** the installer, **Then** it is at most 20 MB, installs per machine with the product name
   "Inventory Management", and creates shortcuts with that name.
2. **Given** a machine without WebView2, **When** the installer runs, **Then** it installs WebView2 or
   clearly explains, in the installer's language, what is needed before the app can run.
3. **Given** the installer is downloaded on a machine with SmartScreen enabled, **Then** Windows may show
   a SmartScreen warning because the installer is not code-signed (FR-019); the move screen has already
   explained, in the user's language, what the warning looks like and how to continue.

---

### User Story 6 - Error reporting without customer data (Priority: P2)

Unexpected errors and crashes in the backend and the frontend reach the maintainer with enough context
to fix them, and without any customer data.

**Why this priority**: the maintainer cannot see users' machines; reports are the only signal that a
release is broken. Customer data must never leave the machine.

**Independent Test**: in a build with reporting enabled, trigger test errors whose messages and context
contain sample names, phone numbers, addresses, usernames, passwords, amounts and file paths; check
what arrives.

**Acceptance Scenarios**:

1. **Given** an unexpected backend or frontend error or a crash, **Then** a report arrives with the app
   version, the operating-system version and the error code.
2. **Given** the error's message or context contains customer data, **Then** none of it is in the
   report (FR-022).
3. **Given** an expected error (phone conflict, insufficient stock, validation, offline, update check),
   **Then** nothing is reported.
4. **Given** adopting the database or importing preferences fails, **Then** the failure is reported
   under the same rules.
5. **Given** a development build, or no reporting address set at build time, **Then** nothing is
   reported.
6. **Given** reporting is slow or unreachable, **Then** the app is not blocked or slowed.

---

### User Story 7 - Publish a release (Priority: P2)

The maintainer publishes a new-app release by pushing a version tag. The pipeline runs every quality
gate, builds, signs the update and publishes the installer with its update information.

**Why this priority**: a repeatable, gated release is how every later fix reaches users safely.

**Independent Test**: push a version tag with all gates passing; then one with a failing gate; then one
with the signing key missing.

**Acceptance Scenarios**:

1. **Given** a version tag is pushed and every gate passes, **Then** the installer and its signed update
   information are published under that version.
2. **Given** any gate fails, or the signing key is missing, **Then** nothing is published.
3. **Given** a push to `master` without a version tag, **Then** nothing is published (**intentional
   change**, D4).
4. **Given** the maintainer marks a release as a pre-release, **Then** neither app's updater offers it
   and it is not the main download.

---

### Edge Cases

- **The user is not an administrator**: the administrator prompt cannot be approved. This is handled
  like a cancelled installer (US1/AC3); the message says an administrator is needed.
- **Not enough disk space or the download is interrupted**: handled like a failed download; nothing
  partial is ever started.
- **The installer is replaced or altered after download**: verification fails; it is not started.
- **The user closes the bridge screen during the download**: the move stops, the current app keeps
  working, and the move is offered again at the next launch.
- **The new app fails to adopt the database** (spec 1 startup error): the original file is untouched,
  and the user can go back to the current app, which is still installed (FR-010).
- **Another Windows user on the same machine** used the current app: the new app is installed for the
  whole machine, but data is per user. When that user first opens the new app, it adopts their own
  database; with no preferences file of theirs, it uses defaults.
- **The new app is installed directly, without the bridge release** (for example from the download
  page): it still adopts the database (spec 1) and starts with default preferences. If the current
  app is running, US3/AC1 applies.
- **The preferences file names an inventory that no longer exists or belongs to nobody**: the active
  inventory falls back to the default behavior of the new app (no active inventory until the user picks
  one).
- **The preferences file has a newer or unknown format version**: it is ignored as a whole, and the
  new app uses defaults.
- **The user later reinstalls or repairs the new app**: preferences are not imported again.
- **An update is published while the new app is mid-download of an older one**: the download in
  progress finishes or fails as usual; the newer version is offered at the next check.
- **The update check returns a version equal to or lower than the installed one**: nothing is offered.
- **Both `%APPDATA%\inventory-management\app.db` and `%APPDATA%\Inventory Management\app.db`
  exist**: the new app adopts the one the current app actually uses, as verified in FR-011, and never
  picks a database by folder name alone when both exist.

## Requirements *(mandatory)*

### Functional Requirements

**Bridge and frontend boundary**

- **FR-001**: The frontend bridge keeps the update methods' names and behavior: `onUpdateAvailable`,
  `onUpdateDownloaded`, `downloadUpdate` and `installUpdate`. A typed update-error event is added
  so the frontend can show the translated error of US4/AC5.
- **FR-002**: The new app's first public version number MUST be higher than every current-app version,
  including the bridge release (for example 3.0.0).

**The bridge release**

- **FR-003**: The bridge release MUST change nothing else in the current app: no feature changes, no
  schema changes, no new migrations. Its only additions are the move screen, the move steps and the "you've moved"
  screen (FR-009a).
- **FR-004**: The preferences file MUST carry a format version and contain only the language, the
  settings and the active inventory. It MUST never contain the session or any other data. When
  imported, each invalid value falls back to its default on its own.
- **FR-005**: The new app MUST import the preferences at most once, and MUST never overwrite a
  preference the user has since changed in the new app.
- **FR-006**: The bridge release MUST download the exact new-app version it was published for, verify
  its integrity before starting it, and never start an installer that failed verification.
- **FR-007**: At each step of the move (export, download, verification, closing, installer,
  administrator prompt), a failure or cancellation MUST leave the current app working with its data
  unchanged, and the move MUST be offered again.
- **FR-008**: The move screen MUST explain, in English and Arabic (right-to-left), that the app is
  moving to a new version, that all data is kept, that the user will sign in once with their existing
  password, and what Windows may show during the install (FR-019).

**Coexistence**

- **FR-009**: The new app MUST detect a running current app (for the same Windows user) before it
  opens the database, ask the user to close it, and not open the database until it has closed.
- **FR-009a**: After a completed move, the bridge release MUST NOT open the database at launch. It
  MUST show that the app has moved, with "Open the new app" as the main action and "Use the old app
  anyway" as a secondary choice. The secondary choice MUST NOT open the database while the new app is
  running (for the same Windows user). This screen is the only change the bridge release makes to the
  old app's normal use (FR-003).
- **FR-010**: After a successful move, the current app MUST stay installed until the user's first
  successful sign-in in the new app. The new app then offers to remove it; it is removed only if the
  user accepts. Declining keeps it installed and never blocks the new app. Removal follows FR-012.
- **FR-011**: The new app MUST adopt the database from the folder the current app actually uses. That
  folder MUST be confirmed on a real 2.2.1 installation (expected `%APPDATA%\inventory-management\`),
  and spec 1's text and folder order corrected to match.
- **FR-012**: Uninstalling either app MUST NOT delete `app.db`, any backup or the preferences file.
- **FR-013**: New-app releases MUST be published in a new repository, never on the current app's
  releases page. After the bridge release, nothing else is published on the current app's page except
  a corrected bridge release, so every current-app version that can update itself is always offered the
  bridge release. The current app's page MUST point visitors to the new app's download.
- **FR-014**: The current app's updater MUST never be offered a new-app file, and the new app's
  updater MUST only read the new repository's update information.

**Updates of the new app**

- **FR-015**: The new app MUST check for updates at startup and then every 6 hours while running (D1),
  and download only when the user clicks "Download update".
- **FR-016**: Every update MUST be signed, and the new app MUST verify it before installing. An update
  that fails verification MUST never be installed.
- **FR-017**: Being offline or a failed check MUST show nothing. A failed download or install MUST
  show a translated error and return the button to "Download update" (D2). Installing restarts the app.
- **FR-018**: The update signing key MUST never be committed, and an offline backup of it MUST exist
  before the first public release, because losing it makes updating installed apps impossible.

**Installer**

- **FR-019**: The installer is not code-signed. The move screen (FR-008) MUST explain, in English and
  Arabic, that Windows may show a SmartScreen warning and how to continue. Update signing (FR-016) is
  separate and always required.
- **FR-020**: The installer MUST target Windows 10 and 11 (64-bit), be at most 20 MB, install per
  machine, keep the product name "Inventory Management" and the app identifier, and install WebView2
  or clearly explain what is needed when it is missing.

**Error reporting**

- **FR-021**: Unexpected errors and crashes in the backend and the frontend MUST be reported with the
  app version, the operating-system version and the error code.
- **FR-022**: Reports MUST NOT contain names, phone numbers, addresses, usernames, passwords, amounts,
  database contents, or file paths that contain the Windows user name. Sending default personal data,
  on today in the frontend, is turned off (D3).
- **FR-023**: Expected errors (phone conflict, insufficient stock, validation, offline, update check)
  MUST NOT be reported. Failures while adopting the database or importing preferences MUST be
  reported under FR-022.
- **FR-024**: Reporting MUST never block or slow the app, MUST be off in development builds, and its
  address MUST come from the build environment, never from committed files.

**Publishing**

- **FR-025**: New-app releases MUST be published to the new repository (FR-013) from the pipeline when a version tag is pushed, not
  on every push to `master` (D4). The pipeline MUST run every constitution quality gate, build, sign the
  update and publish the installer with its update information. A failed gate or a missing signing key
  MUST stop the release before anything is published.
- **FR-026**: The pipeline MUST support publishing a release as a pre-release (rollout step 1).

**Languages**

- **FR-027**: Every new text (move screen, "you've moved" screen, close-the-other-app prompts, update error, move failure
  messages) MUST exist in English and Arabic, and every new screen MUST work right-to-left.

### Rollout order

1. Publish the new app as a pre-release, invisible to current-app users, and test the complete move on
   real machines (SC-001, SC-002).
2. Publish the bridge release, pointing to that tested new-app version.
3. Make the new app the main download: publish it as a normal release in the new repository and point
   the current app's page to it. The bridge release stays the newest release on the current app's page
   (FR-013).

This order satisfies the constitution's rule that the bridge release ships before the new app is
generally released.

### Deliberate differences from the current app

| ID | Current app | New app | Reason |
|----|-------------|---------|--------|
| D1 | Checks for updates at startup and every 60 seconds. | Checks at startup and every 6 hours. | A check every minute is unnecessary load; releases are rare. |
| D2 | A failed download leaves the button on "Downloading..." forever. | A translated error is shown and the button returns to "Download update". | Known bug, fixed: the user could never retry without restarting. |
| D3 | The frontend sends default personal data with error reports. | Default personal data is off, and customer data is removed from reports (FR-022). | Customer data must never leave the machine. |
| D4 | Every push to `master` publishes a release. | Only a version tag publishes, after every quality gate passes. | Releases are deliberate and gated. |
| D5 | The update file is not signed. | Updates are signed and verified before installing (FR-016). | Required by the constitution (signed artifacts). |

### Key Entities

- **Preferences file**: language, settings (primary colour, currency, date format, expiry warning days,
  low-stock threshold, purchase/sale edit mode) and active inventory, with a format version. Written once
  by the bridge release; read once by the new app; never deleted automatically.
- **Removal offer record**: whether the new app has already offered to remove the current app and the
  user's answer, so the offer is not repeated on every start.
- **Import record**: the new app's note that the preferences were already imported (or found missing
  or unreadable), so the import never runs twice.
- **Release**: a version with its installer, signed update information, and whether it is a
  pre-release or the main download. Current-app releases (up to the bridge release) live on the
  current app's page; new-app releases live in the new repository.
- **Error report**: app version, operating-system version, error code and a scrubbed message; never
  customer data.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: The complete move passes on clean Windows 10 and Windows 11 machines, starting from a real
  installation of 2.2.1 and of at least one older version, in English and in Arabic. The row count of
  every table, the language, every setting and the active inventory match before and after.
- **SC-002**: Interrupting the move at each step (download, verification, administrator prompt,
  install, first launch) leaves a working app with all data in 100% of attempts.
- **SC-003**: With new-app releases published in the new repository, including one as the main
  download, an older current-app installation
  still finds and installs the bridge release.
- **SC-004**: A tampered update is rejected in 100% of attempts, and a normal update between two
  new-app versions works from the sidebar button.
- **SC-005**: Test errors containing sample customer data arrive with none of that data (0 matches for
  any sample name, phone, address, username, password, amount or user-name path).
- **SC-006**: The installer is at most 20 MB, and cold start (≤ 2 s to an interactive sign-in screen)
  and idle memory meet the constitution's budgets, measured against 2.2.1 on the same machine.
- **SC-007**: A non-technical tester completes the move from the bridge screen to a signed-in new app,
  without help, in under 5 minutes on a typical connection.

## Assumptions

- **Where releases live**: the current app's releases stay on its existing public page, ending with the
  bridge release; the new app publishes to a new public repository. The new repository's name and
  owner are chosen during planning.
- **The bridge release's code**: the bridge release is built in this spec, on a new branch of the
  current app's repository used only for it. Nothing is pushed and `master` is untouched until the
  maintainer merges; the rest of that repository stays read-only reference material.
- **Bridge version**: the bridge release is a 2.x version higher than 2.2.1 and lower than the new
  app's first version (FR-002).
- **Bridge error reporting**: the bridge release keeps the current app's existing error reporting and
  adds reports for failed move steps, under FR-022's rules.
- **Install folder**: because both apps stay installed until the user accepts the removal offer
  (FR-010), the new app installs per machine in its own folder by default and never overwrites the
  current app's files.
- **Shortcuts**: after the move, the "Inventory Management" shortcuts open the new app.
- **Going back**: moving data from the new app back to the current app is out of scope. Going back
  means using the current app with the untouched original database or the adoption backup; records
  added in the new app may not be included.
- **Defaults**: the new app's defaults are the current app's: Arabic, violet, EGP, `dd/MM/yyyy`, 90
  expiry warning days, low-stock threshold 15, full edit mode, no active inventory.
- **Out of scope**: any change to features, schema or layout beyond the items above; Linux and macOS
  releases.
