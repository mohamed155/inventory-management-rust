# Feature Specification: Mobile app (run the inventory app on Android and iOS)

**Feature Branch**: `009-mobile-app`
**Created**: 2026-12-13
**Status**: Draft
**Input**: User description: "Mobile app: run the inventory app on Android and iOS. Ninth spec of the
Electron → Tauri rewrite. Specs 1–8 are complete on Windows. This spec makes the same app run on
Android and iOS from the same codebase, with the same features and business rules."

## Context

Specs 001–008 are complete on Windows. This spec makes the same app run on Android and iOS, from the
same codebase, with the same features and business rules.

- In this spec each phone has its own local database and works fully offline.
- Connecting a phone to the PC comes later, in specs 010–014 (constitution, Development Workflow).
  Nothing here may block that, and no screen, text or setting may suggest that sync already works.
- Under the constitution's Scope and Phases rule, mobile work MUST NOT ship before cutover, that is
  before the Windows app has replaced the Electron app for users.
- The Windows app MUST NOT change, except for:
  - the new backup and restore option (US6);
  - the number-entry fixes (US3);
  - invoice sharing staying on the system print dialog (US7 changes nothing visible on Windows);
  - the Arabic close-button side and header alignment of dialogs, and the dialog height cap with
    scrolling (accepted 2026-12-15, see below);
  - invoice cell wrapping in printed invoices (accepted 2026-12-15, see below);
  - the logical left/right style change in shared components (accepted 2026-12-15, see below);
  - translated Confirm and Cancel buttons in confirmation dialogs (see below).

Under constitution Principle II (post-cutover), each Windows behavior change is listed below with its
reason. The maintainer accepted the four layout changes on 2026-12-15. Windows evidence for them is
still outstanding; see [validation.md](validation.md):

- **Arabic dialog close button and header**: the close button sits at the end side of the dialog, which is
  the left in Arabic, and the dialog header text aligns to the start side. Both follow the reading direction.
  Before, the close button was fixed to the physical right and the header text to the physical left, which
  is wrong for right-to-left text.
- **Dialog height cap**: a dialog taller than the window scrolls inside itself instead of running past
  the top edge. This matters on short windows and on phones in landscape.
- **Invoice cell wrapping**: long product and customer names wrap inside their cell on printed invoices.
  Before, they ran into the next column, and the quantity and price figures were hard to read.
- **Logical left/right styles**: shared components (pagination, fields, calendar, command, table, select,
  debounced input and soon) use start and end utilities instead of left and right. Before, physical
  utilities could put Arabic layouts on the wrong side, so this can change how an Arabic Windows screen
  looks. Select dropdowns now take their direction from the app language, so Arabic dropdowns lay out
  right to left on Windows.

- **Confirmation buttons**: confirmation dialogs showed the English words "Confirm" and "Cancel" in
  Arabic too. Constitution VII requires every user-facing string in both languages, so Arabic users now
  see Arabic buttons. The maintainer has not yet confirmed this one.
- **Number entry, invalid input**: today an invalid entry is silently replaced by the old value. That
  hides typing mistakes in prices and quantities, so an error is shown instead.
- **Number entry, Save while focused**: today the typed value is applied only when the field loses
  focus. Pressing Save straight from the field can save the previous value. Save now uses the value on
  screen.
- **Number entry, Arabic digits**: Arabic digits and the Arabic decimal separator are accepted. Arabic
  keyboards produce them, and today they are rejected.
- **Backup and restore**: a new admin option. It is the only supported way to move data between
  devices until sync exists.

## Clarifications

### Session 2026-12-13

- Q: How big may the mobile app be when downloaded, and how much memory may it use while idle? → A: No
  fixed numbers now. Measure them on the first mobile release candidate, then record them as the
  budget. Later releases must stay within them.
- Q: Can a mobile user turn the background lock off, or only choose how long it waits? → A: Only
  choose the time: 1, 5, 15, 30 or 60 minutes (default 15). There is no "off".
- Q: What happens to the automatic safety copy after a restore? → A: Only the latest safety copy is
  kept; a new one replaces it. Admins can restore it or delete it in Settings.
- Q: When a different user signs in at the lock screen, what happens to the first user's unfinished
  form? → A: The lock screen says that a form is unfinished. If a different user signs in, the form is
  discarded.
- Q: What database size should the phone start-up test use? → A: A copy of the largest real shop
  database available, with at least 2,000 products, 20,000 sales and 5,000 purchases (padded with
  generated data if it is smaller).

## Users

- A shop owner or worker who uses the app on a phone or tablet.
- A Windows user who wants to copy their data to a phone.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Install and start (Priority: P1)

A user installs the app on a phone or tablet, starts it, and creates the first account, exactly as on
a fresh Windows install.

**Why this priority**: nothing else works until the app installs, starts and keeps its data.

**Independent Test**: install a release build on a real Android phone and a real iPhone in airplane
mode, sign up, record a purchase, update the app to a newer build, and check that the data is still
there.

**Acceptance Scenarios**:

1. **Given** a fresh install, **When** the app starts, **Then** it creates its database in private app
   storage, applies all migrations, and opens sign-up.
2. **Given** an installed app with data, **When** it is updated to a newer version, **Then** all data
   is kept, and only new migrations run.
3. **Given** airplane mode, **When** the user uses any feature, **Then** it works.
4. **Given** a mobile install, **When** the app starts, **Then** the Electron data migration (finding
   and adopting an old Electron database) never runs.
5. **Given** a device whose system web view is older than the minimum supported version, **When** the
   app starts, **Then** it shows a clear, translated message instead of a broken screen.

---

### User Story 2 - Use every feature on a small screen (Priority: P1)

Every page and dialog works on a phone 360 px wide and on tablets, in English (left to right) and
Arabic (right to left).

- **Navigation**: on small screens, the fixed sidebar becomes mobile navigation. It reaches every page,
  the inventory switcher, settings and logout.
- **Lists**: rows show the most important fields without sideways page scrolling. All other fields,
  sorting, filters and row actions stay reachable. Sales and purchases always show the date, customer
  or provider, total, remaining amount and status.
- **Dialogs**: every dialog fits the screen and scrolls. Save and the focused field stay reachable while
  the on-screen keyboard is open.
- **Login, sign-up, the product picker and charts** fit the screen.
- **Touch**: touch targets are at least 44×44 points, and no action needs hover.
- **Screen edges**: content avoids the notch, the status bar and the gesture area.
- The window frame, window buttons and update button never appear on mobile, not even briefly at
  startup.

**Why this priority**: the app is only usable on a phone if every existing feature fits and works by
touch.

**Independent Test**: on a 360 px wide phone, in each language, in portrait and landscape, open every
page and dialog and complete its main action with the keyboard open.

**Acceptance Scenarios**:

1. **Given** a 360 px wide phone in Arabic, **When** the user records a sale with three products and a
   new customer, **Then** every field, error and button is reachable with the keyboard open.
2. **Given** a small screen, **When** the user opens navigation, **Then** every page, the inventory
   switcher, settings and logout are reachable.
3. **Given** the sales or purchases list on a phone, **Then** each row shows the date, customer or
   provider, total, remaining amount and status. The page does not scroll sideways, and every other
   field, sort, filter and row action is reachable.
4. **Given** any button, link or row action on a phone, **Then** its touch target is at least 44×44
   points, and nothing depends on hover.
5. **Given** a phone with a notch or gesture bar, **Then** no content or control is hidden behind it.
6. **Given** a mobile app starting, **Then** the window frame, window buttons and update button are never
   shown.
7. **Given** a wide window on Windows (at least the default size), **Then** the layout is the same as
   before this spec.

---

### User Story 3 - Enter numbers (Priority: P1)

**Why this priority**: prices, quantities and payments are entered in every sale and purchase. Errors
here change stock and money records.

**Independent Test**: in a sale and a purchase on each platform, enter sums, Arabic digits and invalid
text, then press Save while the field is still focused.

**Acceptance Scenarios**:

1. **Given** a number field, **When** the user enters `12*5`, **Then** the value becomes 60, on both
   platforms, including on a phone keypad without operator keys. The app offers its own way to enter
   `+ − × ÷` and parentheses there.
2. **Given** a number field, **When** the user enters `١٢٫٥` (Arabic digits and the Arabic decimal
   separator), **Then** the value becomes 12.5.
3. **Given** a number field, **When** the user enters invalid text, **Then** a translated error is shown
   next to the field. The old value is not silently restored, and the form cannot be saved until the
   entry is fixed or cleared.
4. **Given** a number field that is still focused with a new value, **When** the user presses Save,
   **Then** the value shown on screen is saved, not the previous value.

---

### User Story 4 - Behave like a phone app (Priority: P1)

**Why this priority**: phone users expect the back button, interruptions and returning to the app to
behave normally. Losing a half-entered sale or a half-applied save damages records.

**Independent Test**: on Android, use the back button from a dialog, a page and the home page. Close a
changed form. Kill the app during a save. Leave the app open overnight and return.

**Acceptance Scenarios**:

1. **Given** an open dialog on Android, **When** the user presses back, **Then** the dialog closes.
   **Given** no dialog, **Then** back goes to the previous page. **Given** the first page, **Then** the app
   is left.
2. **Given** a form with unsaved changes, **When** the user closes it (by button, back or swipe),
   **Then** the app asks for confirmation first.
3. **Given** a save in progress, **When** the system stops the app, **Then** after restart the save is
   either fully applied or not applied at all.
4. **Given** the app was in the background since an earlier day, **When** the user returns, **Then**
   today's figures, overdue payments and expiry warnings are refreshed for the new day.

---

### User Story 5 - Protect the app on a lost phone (Priority: P1)

**Why this priority**: phones are lost or picked up by others more often than shop PCs. Sales,
prices and customer phone numbers must not be open to whoever holds the phone.

**Independent Test**: on a phone, sign in, start a sale, leave the app for longer than the lock time,
return, and unlock as the same user, then as a different user.

**Acceptance Scenarios**:

1. **Given** a signed-in user on mobile, **When** the app has been in the background for 15 minutes or
   more, **Then** returning to it asks for the password before anything is shown.
2. **Given** Settings on mobile, **When** the user changes the lock time, **Then** the new time is used.
   The choices are 1, 5, 15, 30 and 60 minutes, and there is no option to turn the lock off.
3. **Given** an unfinished form when the app locks, **When** the same user unlocks, **Then** the form
   and its entered values are still there.
4. **Given** the lock screen with an unfinished form, **Then** it shows that a form is unfinished,
   without showing its contents. **When** a different user signs in, **Then** the form is discarded and
   never shown to them.
5. **Given** Windows, **Then** sign-in behavior is unchanged, and there is no background lock.

---

### User Story 6 - Back up and restore (Priority: P1)

**Why this priority**: until sync exists, a backup is the only way to move a shop's data to a phone or
to recover from a lost phone.

**Independent Test**: export a backup on Windows, restore it on a new phone, and compare row counts,
stock and report totals. Then do the same from a phone to Windows.

**Acceptance Scenarios**:

1. **Given** an admin on mobile or Windows, **When** they export a backup and choose a password,
   **Then** a password-protected backup file is created and offered through the system save or share
   screen.
2. **Given** a backup from Windows, **When** it is restored on a new phone, **Then** the user can sign
   in with the same account and sees the same stock, sales and report totals.
3. **Given** a backup from a phone, **When** it is restored on Windows, **Then** the same holds.
4. **Given** a device with data, **When** an admin restores a backup, **Then** the app asks for clear
   confirmation, makes an automatic safety copy of the current data first, and then replaces all data.
   It never merges.
5. **Given** a fresh install with no users, **When** the user restores a backup from the first screen,
   **Then** it is allowed without signing in.
6. **Given** a signed-in user who is not an admin, **Then** restore is not available.
7. **Given** a wrong password, a damaged file, or a file from a newer app version, **When** the user
   restores, **Then** a translated message explains the problem and nothing changes.
8. **Given** the export screen, **Then** it explains that a forgotten backup password cannot be
   recovered.
9. **Given** a restore that replaced data, **When** an admin opens Settings, **Then** they can restore
   the safety copy of the previous data, or delete it. A second restore replaces that safety copy with
   a new one.

---

### User Story 7 - Print or share an invoice (Priority: P2)

From an invoice, the user opens the system print or share screen, and prints it or sends it as a PDF.
The contents match spec 008, including Arabic.

**Why this priority**: useful on a phone, but invoices can already be printed from Windows.

**Independent Test**: on each phone, open a sale invoice in Arabic and in English, share it as a PDF
and print it to a printer the phone can reach.

**Acceptance Scenarios**:

1. **Given** an open invoice on a phone, **When** the user taps Print, **Then** the system print or
   share screen opens with only the invoice.
2. **Given** a shared PDF, **Then** its contents, Arabic direction and page rules match spec 008.
3. **Given** Windows, **Then** printing is unchanged.

---

### User Story 8 - Build and release (Priority: P2)

**Why this priority**: the maintainer needs repeatable builds and safe signing before any phone user
can install the app.

**Independent Test**: run the documented development-build command for each platform on a clean
checkout. Run the CI release job for each platform with test signing keys.

**Acceptance Scenarios**:

1. **Given** a clean checkout and the documented tools, **When** the maintainer runs the one documented
   command for a platform, **Then** a development build is produced for that platform.
2. **Given** a release tag, **When** CI runs, **Then** it produces signed release builds for Android and
   iOS.
3. **Given** a failing mobile build, **Then** the Windows release still completes.
4. **Given** a mobile install, **Then** updates come only from the app stores, and the app never
   offers its own update.
5. **Given** the repository, **Then** no signing key is committed, and an offline backup of each key
   exists.

---

### Edge Cases

- The phone runs out of storage during a save or restore: nothing is half-applied, and a translated
  message explains it.
- The app is stopped during a restore: on the next start the device has either the old data or the
  restored data, never a mix.
- A backup file from an older app version: it is restored, and the newer migrations run on it.
- A backup made while another device's data differed: restore still replaces everything. Restore is
  never a sync or merge.
- Rotating the device with a dialog open keeps the dialog and its entered values.
- Very large fonts (system text size) keep pages usable, with wrapping rather than clipping.
- The keyboard covers the focused field: the field scrolls into view.
- A sum such as `5/0` or `12*` is invalid and shows the translated error.
- A mix of Arabic and Latin digits in one entry (`١2`) is accepted as the same number.
- The lock time is reached while a save is running: the save finishes first, and then the app locks.
- Restore on a fresh install creates no safety copy, because there is no data.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: There MUST be one codebase, one backend and one set of migrations. Business rules MUST be
  the same on every platform.
- **FR-002**: Layout MUST depend on the available width, not on the device type. Platform checks are
  allowed only for native behavior, such as the back button, sharing and the window frame.
- **FR-003**: Window controls, the splash window, the desktop updater, the single-instance check and the
  Electron data migration MUST be excluded from mobile builds.
- **FR-004**: The app MUST ask for no device permissions in this spec.
- **FR-005**: The database MUST stay in private app storage and MUST be excluded from automatic Android
  and iCloud backups. The app's own backup is the supported way to move data.
- **FR-006**: Passwords, backup passwords and customer data MUST NOT appear in logs or error reports.
  The privacy rules of spec 007 apply.
- **FR-007**: A backup MUST contain the business data and the users. It MUST NOT contain anything that
  identifies the device, so later specs can give every device its own identity.
- **FR-008**: Every new text MUST exist in English and Arabic, and layouts MUST use logical properties.
- **FR-009**: The minimum versions are Android 10 with an up-to-date system web view, and iOS 16.4. An
  unsupported web view MUST show a clear message instead of a broken screen.
- **FR-010**: A fresh mobile install MUST create its database, apply all migrations and open sign-up.
  Updates MUST keep all data.
- **FR-011**: On widths below the small-screen breakpoint, the sidebar MUST become mobile navigation that
  reaches every page, the inventory switcher, settings and logout.
- **FR-012**: Lists MUST NOT scroll the page sideways on a 360 px screen. Sales and purchases MUST
  always show the date, customer or provider, total, remaining amount and status. All other fields,
  sorting, filters and row actions MUST stay reachable.
- **FR-013**: Every dialog MUST fit the screen and scroll. Save and the focused field MUST stay
  reachable while the on-screen keyboard is open.
- **FR-014**: Touch targets MUST be at least 44×44 points, and no action MAY require hover.
- **FR-015**: Content MUST stay clear of the notch, status bar and gesture area.
- **FR-016**: Number fields MUST accept sums (`+ − × ÷` and parentheses) on every platform, including
  phone keypads without operator keys.
- **FR-017**: Number fields MUST accept Arabic digits (٠–٩) and the Arabic decimal separator.
- **FR-018**: An invalid number entry MUST show a translated error and block saving. It MUST NOT be
  silently replaced by the old value.
- **FR-019**: Saving a form MUST use the value shown in a focused number field.
- **FR-020**: Android back MUST close the open dialog first, then go to the previous page, then leave
  the app.
- **FR-021**: On mobile, closing a form with unsaved changes MUST ask for confirmation.
- **FR-022**: Every save MUST be fully applied or not applied at all, even if the system stops the app
  (constitution Principle V).
- **FR-023**: On mobile, returning to the app on a new day MUST refresh today's figures, overdue payments and
  expiry warnings.
- **FR-024**: On mobile, the app MUST ask for the password after the app has been in the background
  for the lock time. The lock time is 1, 5, 15, 30 or 60 minutes, 15 by default, set in Settings.
  The lock cannot be turned off. Windows sign-in MUST
  NOT change.
- **FR-025**: Locking MUST keep an unfinished form for the same user, and MUST discard it when a
  different user signs in. The lock screen MUST say that a form is unfinished, without showing its
  contents.
- **FR-026**: Admins MUST be able to export a password-protected backup on mobile and Windows, through
  the system save or share screen.
- **FR-027**: A backup made on any supported platform MUST restore on any other, and older backups MUST
  restore on newer app versions.
- **FR-028**: Restore MUST replace all data and never merge. It MUST require an admin, or a fresh install
  with no users. When data exists, it MUST require clear confirmation and make an automatic safety copy
  first.
- **FR-029**: A wrong password, a damaged file, or a file from a newer app version MUST be rejected with a
  translated message, and nothing MUST change.
- **FR-030**: The export screen MUST explain that a forgotten backup password cannot be recovered.
- **FR-031**: On mobile, Print on an invoice MUST open the system print or share screen. The contents
  MUST match spec 008.
- **FR-032**: One documented command per platform MUST create a development build. CI MUST create signed
  release builds.
- **FR-033**: Mobile updates MUST come only from the app stores.
- **FR-034**: Signing keys MUST NOT be committed, and MUST have an offline backup.
- **FR-035**: A failed mobile build MUST NOT block a Windows release.
- **FR-036**: No screen, text or setting MAY suggest that sync or device linking exists.
- **FR-037**: Only the latest safety copy MUST be kept. Admins MUST be able to restore it (with the same
  confirmation as any restore) or delete it in Settings.

### Key Entities

- **Backup file**: a password-protected file holding all business data and all users, with password
  hashes. It also records the app version and schema version that made it, and when it was made. It
  holds nothing that identifies the device.
- **Safety copy**: an automatic copy of the current data, made on the device before a restore replaces
  it. Only the latest one is kept: the next restore's safety copy replaces it. Admins can restore it
  or delete it in Settings.
- **Lock setting**: the per-device background time before the app asks for the password again (default
  15 minutes). Mobile only.
- **Unfinished form**: the entered values of an open form, kept in memory across a lock for the same
  user.

## Out of Scope

- Sync, pairing, conflict handling, and changes to how stock or payments are stored (specs 010–014).
- Cloud accounts and servers.
- Barcode scanning, camera, notifications, widgets, and fingerprint or face sign-in.
- A separate native interface, or new business features.
- Copying a live database file between devices. Backups are the supported way.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: A release build runs on a real Android phone, a real iPhone, and one tablet of each
  platform.
- **SC-002**: Backend tests pass on Windows. A smoke test covering migrations, a purchase, a sale, a
  payment and a delete passes on both mobile platforms.
- **SC-003**: Every page and dialog passes a manual check at 360 px wide, in portrait and landscape, in
  both languages, with the keyboard open.
- **SC-004**: Backups restored from Windows to a phone, and from a phone to Windows, have identical row
  counts, stock quantities and report totals.
- **SC-005**: On a mid-range Android phone with a production-sized database, cold start takes at most 3
  seconds. The production-sized database is a copy of the largest real shop database available, with
  at least 2,000 products, 20,000 sales and 5,000 purchases (padded with generated data if smaller).
  Lists scroll smoothly (no visible stutter while scrolling a 1,000-row list).
- **SC-006**: At the default window size, Windows screenshots match the previous release, apart from the
  changes listed in Context.
- **SC-007**: In 10 attempts that stop the app during a save, and 10 during a restore, the data
  afterwards is always either fully old or fully new.
- **SC-008**: Automated tests cover sums, Arabic digits, invalid entries, Save while focused, the back
  button order, the lock time, and backup rejection (wrong password, damaged file, newer version).
- **SC-009**: The download size and idle memory of the first mobile release candidate are measured on
  the SC-001 devices and recorded as the mobile budget. Every later mobile release stays within that
  recorded budget, or the spec that grows it says so and why.

## Assumptions

- Mobile work ships only after cutover (constitution, Scope and Phases). Building and testing it before
  then is allowed.
- "Small screen" is a width breakpoint chosen in the plan. Tablets in landscape at or above it use the
  existing desktop layout.
- The backup format is chosen in the plan. It is one file that works on every platform. Its password
  protection uses standard, authenticated encryption, and the password is never stored.
- Backups include user accounts with their existing password hashes, so the same account signs in
  after restore (constitution Principle I).
- Backup and restore on Windows are admin-only, like on mobile. On Windows they live in Settings.
- The safety copy stays in private app storage, under the same rules as the database (FR-005).
- App store accounts (Google Play and Apple Developer) are provided by the maintainer.
- Mobile budgets (constitution Principle VIII): cold start is fixed by SC-005. Download size and idle
  memory are set by measurement under SC-009 (clarification 1), not by a number chosen in advance.
- The constitution's other rules for later sync specs (pairing, discovery, networking) do not apply
  here, because this spec adds no networking.
