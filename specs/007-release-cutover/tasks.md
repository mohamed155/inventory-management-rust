# Tasks: Release and cutover (signed updates, error reporting, installer, moving Electron users)

**Input**: Design documents from `/specs/007-release-cutover/`
**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
[contracts/bridge-release.md](./contracts/bridge-release.md), [quickstart.md](./quickstart.md)

**Tests**: required (Constitution VI). The current app has no tests in these areas, so nothing is
translated. Every rule gets a failing test first. Run every test task and see it fail before its
implementation task. Windows-only behavior (installers, administrator prompts, SmartScreen, real
folders) is checked by hand in the Polish phase, through quickstart.md.

**Organization**: by user story, in the spec's order (US1–US4 are P1; US5–US7 are P2).

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1–US7 from spec.md

## Path Conventions

- **New app** (this repository): backend in `src-tauri/` (sources `src-tauri/src/`, tests
  `src-tauri/tests/`), frontend in `src/`, frontend tests in `tests/unit/`, workflows in
  `.github/workflows/`.
- **Bridge release**: `<bridge>` = `/Volumes/external/inventory-management-bridge/`. It is a `git
  worktree` of the current app's repository on branch `bridge-release`, created from tag `v2.2.1`
  (T004). Every bridge task edits only files under `<bridge>`.
  - Never edit, switch, stash or reset anything in `/Volumes/external/inventory-management` itself.
    Its working tree holds the maintainer's own unfinished work.
  - Never push from either repository.

**Registering a command** means three entries: `collect_commands!` in `src-tauri/src/lib.rs`,
`AppManifest` in `src-tauri/build.rs`, and `allow-<command>` in `src-tauri/capabilities/main.json`
(`tests/commands_acl.rs` checks this). Then regenerate `src/lib/bindings.ts` with
`cargo test --manifest-path src-tauri/Cargo.toml --test bindings`. Events are declared with
tauri-specta `collect_events!` in the same builder (contracts/ipc-commands.md).

**Windows commands** (research R3, R5): every `tasklist`, `reg` and PowerShell call goes through the
helper of T008. It hides the window (`CREATE_NO_WINDOW`), never uses `unsafe`, and passes PowerShell
scripts with `-NoProfile -NonInteractive -EncodedCommand`. On non-Windows targets each helper returns
a "not supported" result, so tests and `bun run tauri dev` on macOS still work.

**No secrets** (constitution): never commit a signing private key, its password, or any Sentry
address. The updater's public key is allowed in `tauri.conf.json`.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: dependencies, configuration, documentation and the bridge worktree.

- [X] T001 Add `tauri-plugin-updater = "=2.14.1"` and `sentry = { version = "=0.49.6", default-features = false, features = ["backtrace", "contexts", "panic", "reqwest", "rustls"] }` to `src-tauri/Cargo.toml`, each with a one-line justification comment (plan.md "Primary Dependencies"). Run `cargo build --manifest-path src-tauri/Cargo.toml` and check with `cargo tree -d -e normal` that only one `reqwest` version is built (research R8)
- [X] T002 In `src-tauri/tauri.conf.json` (research R1, R7, R12):
  - set `"mainBinaryName": "inventory-management"`;
  - `bundle.createUpdaterArtifacts: true`;
  - `bundle.windows.nsis`: `installMode: "perMachine"`, `languages: ["English", "Arabic"]`, `installerHooks: "windows/nsis-hooks.nsh"`;
  - `bundle.windows.webviewInstallMode: { "type": "downloadBootstrapper" }`;
  - `plugins.updater`: `pubkey` set to the placeholder `REPLACE_WITH_UPDATER_PUBLIC_KEY`, `endpoints` set to `["https://github.com/mohamed155/inventory-management-desktop/releases/latest/download/latest.json"]`, `windows.installMode: "passive"`.

  Create an empty `src-tauri/windows/nsis-hooks.nsh` (filled in US5). Check that `bun run tauri dev` still starts
- [X] T003 [P] Update `CLAUDE.md`:
  - the new modules `reporting.rs`, `updater.rs`, `handover/` and `win.rs`;
  - `windows/nsis-hooks.nsh`, and the release workflow `release.yml`;
  - the bridge worktree path and its rules (Path Conventions above);
  - the main binary name `inventory-management.exe`;
  - where secrets come from (CI secrets `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, `SENTRY_DSN`, `VITE_SENTRY_DSN`);
  - "never commit them".
- [X] T004 Create the bridge worktree without touching the current app's working tree: `git -C /Volumes/external/inventory-management worktree add /Volumes/external/inventory-management-bridge -b bridge-release v2.2.1`. Then run `bun install --frozen-lockfile` in `<bridge>`, and run `bun run test` and `bun run lint` there to record a green baseline. Check that `git -C /Volumes/external/inventory-management status --short` is unchanged before and after (research R11)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: the hand-over state file and the Windows command helper. US1 and US3 both need them.

**⚠️ CRITICAL**: no story work starts before this phase is done.

- [X] T005 [P] In new `src-tauri/tests/handover.rs`, write the red tests for the hand-over state (data-model.md "HandoverState"). Cover:
  - a missing file reads as empty;
  - a write then read round-trips `HandoverState.preferencesImport` (each `outcome`) and `HandoverState.oldAppRemovalOffer` (each `answer`) with their `at` times;
  - writes go through a temp file and a rename, leaving no temp file behind;
  - an existing but unreadable file (invalid JSON) returns an `Unreadable` state, is never treated as empty, and is never overwritten by a read (data-model.md "HandoverState", unreadable rule);
  - a set field is never cleared by a later write of the other field.
- [X] T006 Create `src-tauri/src/handover/mod.rs` with `HandoverState`, its load (`Empty | Loaded(state) | Unreadable`) and its atomic save, next to `app.db` (`pub mod handover;` in `src-tauri/src/lib.rs`), so T005 passes
- [X] T007 [P] In new `src-tauri/tests/win.rs`, write the red tests for the output parsers of the Windows helper (research R3, R5):
  - `tasklist /FO CSV /NH` output with 0, 1 and 3 rows, a localized "INFO: …" no-tasks line, and blank lines;
  - `reg query` output with a value of type `REG_SZ`, a missing key ("ERROR: …" on stderr), and both registry views;
  - the PowerShell RunAs wrapper script maps a declined prompt to exit code `1223` and otherwise passes the child's exit code through (test the generated script text and the exit-code mapping function);
  - `-EncodedCommand` encoding is UTF-16LE base64.
- [X] T008 Create `src-tauri/src/win.rs`:
  - `hidden_command`;
  - `process_running(image_name)`, filtered to the current user from `USERDOMAIN`/`USERNAME`;
  - `reg_query_value(path, name)`, which tries the 64-bit view, then the 32-bit view;
  - `run_powershell_elevated_and_wait(script) -> ElevatedOutcome { exit_code } | Cancelled`;
  - `encode_powershell`.

  Keep the parsers pure and `pub` for the tests. Use `#[cfg(windows)]` with a non-Windows fallback, and no `unsafe` (Constitution V). T007 must pass

**Checkpoint**: the hand-over state and the Windows helper exist and are tested; all gates pass.

---

## Phase 3: User Story 1 - Existing user moves to the new app (Priority: P1) 🎯 MVP (with US2, US3)

**Goal**: the bridge release exports preferences, downloads and verifies the pinned installer, closes,
installs and re-opens on failure. The new app adopts the right database folder and imports the
preferences once.

**Independent Test**: quickstart §3, scenarios 1–12 and 17, on a 2.2.1 machine.

### Tests for User Story 1 ⚠️

- [X] T009 [P] [US1] In new `src-tauri/tests/preferences.rs`, write the red tests for parsing and validation (data-model.md "PreferencesExport"), each field on its own:
  - `PreferencesExport.formatVersion`: missing or not `1` ignores the whole file → `unsupportedVersion`;
  - `PreferencesExport.lang`;
  - `PreferencesExport.settings.primaryColor`, `.currency`, `.dateFormat`, `.expiryWarningDays` (accept `0` and `1000`; reject `-3`, `2.5`, `"90"`, `null`), `.lowStockThreshold` (same cases) and `.purchaseSaleEditMode`;
  - a missing or non-object `settings` gives the default for every setting;
  - `PreferencesExport.activeInventoryId`, kept only when the inventory exists in a fresh migrated database;
  - unknown fields are ignored, including a stray `user`, which is never returned;
  - an unreadable file → `unreadable`; a missing file → `missing`.
- [X] T010 [P] [US1] In `src-tauri/tests/preferences.rs`, write the red tests for the two-phase import (contracts/ipc-commands.md "Preferences import", data-model.md "HandoverState.preferencesImport" transitions):
  - the first `take` with a valid file returns `apply` and records nothing;
  - `confirm` records `imported`;
  - a later `take` returns `none`;
  - `take` with a missing, unreadable or unsupported file records that outcome and returns `none`;
  - without a `confirm`, the next `take` returns `apply` again;
  - an `Unreadable` hand-over state returns `none` and records nothing;
  - nothing is imported after `imported`, even if the file changes (FR-005).
- [X] T011 [P] [US1] In `src-tauri/src/startup/paths.rs` tests, write the red tests for the folder choice (research R9):
  - a folder holding `app.db.adopted` wins;
  - otherwise the folder holding `preferences-export.json` wins;
  - otherwise `inventory-management`, then `Inventory Management`, whichever holds `app.db`;
  - a fresh install uses `inventory-management`;
  - when both hold `app.db` and neither has a marker or the file, `inventory-management` is chosen and the choice is logged.

  Replace the existing test `prefers_inventory_management_when_both_database_folders_exist`
- [X] T012 [P] [US1] In new `tests/unit/lib/preferences-import.test.ts`, write the red tests:
  - `apply` sets the `lang`, `app-settings` and `inventory` stores before the first render, then calls `confirmPreferencesImport` once;
  - `none` changes nothing and does not confirm;
  - a rejected `takePreferencesImport` still renders with the current stores.
- [X] T013 [P] [US1] In `<bridge>/tests/unit/bridge/export.test.ts`, write the red tests:
  - from `localStorage` records `lang`, `app-settings`, `inventory` and `user` (zustand `{state, version}` shape, research R10), the export holds exactly the fields of data-model.md "PreferencesExport", with `formatVersion: 1`, `exportedBy` set to the package version, and no `user` or session data;
  - missing records give `null` or absent fields, never a throw.
- [X] T014 [P] [US1] In `<bridge>/tests/unit/bridge/move.test.ts`, write the red tests for the pure move logic (research R5, R6; contracts/bridge-release.md):
  - the size and SHA-256 check against data-model.md "BridgeTarget.size" and "BridgeTarget.sha256" (match; wrong size; wrong hash; the file is deleted on mismatch);
  - the free-space check against `BridgeTarget.size`;
  - "BridgeTarget.url" must be `https:`;
  - the install-result decision: the registry `DisplayVersion` equals "BridgeTarget.version" → success; a different or missing version → `failed`; exit `1223` → `cancelled`;
  - the failure `reason` mapping for network, disk, verification, cancelled and failed;
  - the step order export → download → verify → close → install, with no later step after a failure.
- [X] T015 [P] [US1] In `<bridge>/tests/unit/bridge/i18n.test.ts`, write the red test that every move-offer, progress and move-failed text of contracts/bridge-release.md "Screens and texts" has a key in both `<bridge>/src/i18n/locales/en.ts` and `ar.ts`

### Implementation for User Story 1

- [X] T016 [US1] Create `src-tauri/src/handover/preferences.rs`:
  - parsing and per-field validation per data-model.md "PreferencesExport" (all fields as cited in T009), returning `ImportedPreferences`;
  - the commands `take_preferences_import` and `confirm_preferences_import`, with the `PreferencesImport` and `ImportedPreferences` types of contracts/ipc-commands.md;
  - the state recorded through `handover::` per data-model.md "HandoverState.preferencesImport".

  Register both commands and regenerate the bindings. T009 and T010 must pass
- [X] T017 [US1] Implement research R9's order in `src-tauri/src/startup/paths.rs` (`production_database_dir`), with the chosen folder logged as today, so T011 passes. Leave a `TODO(FR-011)` comment that names quickstart §1.4, the real-install check
- [X] T018 [US1] Wire the import into the frontend:
  - in `src/lib/backend.ts`: `takePreferencesImport` and `confirmPreferencesImport`;
  - in `src/main.tsx`: await `takePreferencesImport()` before `createRoot(...).render`. On `apply`, set `useCurrentLang`, `useCurrentSettings` and `useInventoryStore`, then confirm. On any error, render anyway;
  - update the adapter mapping in `tests/unit/lib/backend.test.ts`.

  T012 must pass
- [X] T019 [P] [US1] In `<bridge>/src/bridge/target.ts`, add the `BridgeTarget` constant (data-model.md "BridgeTarget.version", "BridgeTarget.url", "BridgeTarget.size", "BridgeTarget.sha256"). Use placeholder values and an `isConfigured` guard that keeps the move offer hidden until real values are set (rollout step 2, quickstart §3)
- [X] T020 [US1] In `<bridge>/src/bridge/export.ts`, implement the export (T013): pure `buildExport(storage)`, plus a main-process `writeExport(userDataDir, data)` that writes `preferences-export.json` through a temp file and a rename
- [X] T021 [US1] Implement the move steps (T014):
  - `<bridge>/src/bridge/move.ts`:
    - download with progress over `https` to `%TEMP%\inventory-management-move\`;
    - the size and SHA-256 check with Node `crypto`;
    - the free-space check;
    - the PowerShell RunAs-and-wait runner (the same script contract as `src-tauri/src/win.rs`; research R5);
    - the registry `DisplayVersion` read via `reg query` in both views;
    - the result decision.
  - `<bridge>/src/bridge/detect.ts`: `isRunning('inventory-management.exe')` via `tasklist`, filtered to the current user, with `windowsHide`.

  T014 must pass
- [X] T022 [US1] Wire the move into the main process, `<bridge>/src/electron.ts` and `<bridge>/src/preload.ts` (contracts/bridge-release.md "IPC added to the preload bridge" and "Closing and the installer run"):
  - `startMove`, `onMoveProgress` and `onMoveFailed`;
  - a `moving` flag that stops the window `close` handler and a new `window-all-closed` handler from quitting;
  - closing every window before the install (the database is not disconnected: contracts/bridge-release.md "Closing and the installer run");
  - quitting on success;
  - on failure, re-creating the window with `?move=failed&reason=<reason>`;
  - closing the window while exporting or downloading cancels the move and quits (U1);
  - on success the old app starts the new app itself, without `/R` (U2).

  Add the new methods to `window.electronAPI`'s type in `<bridge>/src/types.d.ts`
- [X] T023 [US1] Add the move screens, `<bridge>/src/components/bridge/move-dialog.tsx` (offer, progress, failed), mounted in `<bridge>/src/App.tsx`:
  - shown at every launch while the move is not done and `isConfigured` is true;
  - "Move now" reads `localStorage` and calls `startMove`; "Later" closes it;
  - `?move=failed` opens it on the failed state with "Try again".

  Texts per contracts/bridge-release.md "Screens and texts", including the "Unknown publisher" and SmartScreen lines (FR-008, FR-019). Use logical Tailwind properties only (Constitution VII). Add the en and ar texts to `<bridge>/src/i18n/locales/{en,ar}.ts`; T015 must pass
- [X] T024 [US1] Report failed move steps in `<bridge>/src/electron.ts` with the existing Sentry client, as the fixed message `MOVE_<STEP>_<REASON>`, with no paths or data (contracts/bridge-release.md "Error reporting in the bridge release")

**Checkpoint**: the new app imports preferences once and picks the right folder (automated). The
bridge release builds and its tests pass. The end-to-end move waits for Windows (Polish phase).

---

## Phase 4: User Story 2 - No user is stranded (Priority: P1)

**Goal**: the bridge release stays the newest release of the current app for good, and each app reads
only its own update information.

**Independent Test**: quickstart §3, scenarios 3 and 19.

- [X] T025 [P] [US2] In `tests/unit/lib/updater-endpoint.test.ts`, write a red test that reads `src-tauri/tauri.conf.json` and checks that every `plugins.updater.endpoints` entry is an `https://github.com/<owner>/inventory-management-desktop/releases/latest/download/latest.json` URL, and that no endpoint names the current app's repository `inventory-management/` (FR-014). Make it pass by fixing T002's values if needed
- [X] T026 [P] [US2] In `<bridge>/.github/workflows/publish.yml`, change the trigger from `push: branches: [master]` to `workflow_dispatch` only (FR-013, research R11)
- [X] T027 [P] [US2] In `<bridge>/package.json`, set `"version": "2.3.0"` (FR-002, research R11). In `<bridge>/README.md`, add a short notice at the top in English and Arabic: the app has moved, with the link `https://github.com/mohamed155/inventory-management-desktop/releases/latest`

**Checkpoint**: no merge to the current app's `master` can publish a release, and the new app's
endpoint is the new repository only.

---

## Phase 5: User Story 3 - Old and new app never use the database at the same time (Priority: P1)

**Goal**: the new app waits for the current app to close before it opens the database. The bridge
release shows "you've moved" and blocks "Use the old app anyway" while the new app runs. After the
first sign-in, the new app offers once to remove the current app.

**Independent Test**: quickstart §3, scenarios 13–16b.

### Tests for User Story 3 ⚠️

- [X] T028 [P] [US3] In new `src-tauri/tests/old_app.rs`, write the red tests:
  - the startup wait: a fake probe that reports "running" N times then "stopped" lets startup go on with no dialog when N·500 ms ≤ 5 s; past 5 s it asks the dialog. Retry checks again; Quit stops startup without opening the database (research R3);
  - `get_old_app_status`: `installed` comes from the uninstall entry `fc82edd6-7b54-5f8e-8608-0a18c69841f7` (fake registry), and `offerAnswered` from data-model.md "HandoverState.oldAppRemovalOffer"; an `Unreadable` state hides the offer;
  - `answer_old_app_removal(false)` records `declined`;
  - `answer_old_app_removal(true)` maps the script exit codes `0` → `removed` (records `accepted`), `1223` → `cancelled`, and `2`/`3`/other → `failed` (records nothing) (contracts/ipc-commands.md "Old app", plan amendment A3);
  - the generated removal script contains `QuietUninstallString`, never `--delete-app-data`, polls the uninstall entry, and re-creates both `Inventory Management.lnk` files for the new app's exe (research R2).
- [X] T029 [P] [US3] In new `tests/unit/components/old-app-removal-dialog.test.tsx`, write the red tests:
  - shown after a successful sign-in only when `installed && !offerAnswered`;
  - "Keep it" calls `answerOldAppRemoval(false)` and closes;
  - "Remove" shows a toast for each result (`removed` → "The old app was removed."; `cancelled`/`failed` → "The old app was not removed.");
  - never blocks the app (it closes on every result).
- [X] T030 [P] [US3] In `<bridge>/tests/unit/bridge/launch.test.ts`, write the red tests for the launch decision (contracts/bridge-release.md "Launch decision"):
  - `app.db.adopted` present → `moved` without opening the database;
  - `?move=failed` → normal plus the message;
  - otherwise normal;
  - `useOldAppAnyway`: blocked while `inventory-management.exe` runs, allowed otherwise;
  - `openNewApp`: the path comes from the uninstall entry's `DisplayIcon`, falling back to `InstallLocation` + `MainBinaryName`.

### Implementation for User Story 3

- [X] T031 [US3] Create `src-tauri/src/handover/old_app.rs`:
  - the startup wait and dialog loop, with an injectable probe and dialog (research R3);
  - `get_old_app_status` and `answer_old_app_removal`, with the `OldAppStatus` and `OldAppRemoval` types;
  - the removal script per research R2, run through `win::run_powershell_elevated_and_wait`;
  - recording per data-model.md "HandoverState.oldAppRemovalOffer".

  Register both commands and regenerate the bindings. T028 must pass
- [X] T032 [US3] In `src-tauri/src/startup/mod.rs`, call the old-app wait in `launch_startup` before the database is opened. Use the bilingual native dialog of contracts/ipc-commands.md (amendment A1), through `tauri-plugin-dialog`. On Quit, exit cleanly without touching `app.db`. Make sure the probe never runs in tests or debug builds that point at `dev.db`
- [X] T033 [US3] Add the removal dialog:
  - `src/components/dialogs/old-app-removal-dialog.tsx`, opened after a successful sign-in;
  - `src/lib/backend.ts` methods `getOldAppStatus` and `answerOldAppRemoval`;
  - the keys of contracts/ipc-commands.md "New message keys" (the removal ones) in `src/i18n/locales/{en,ar}.ts`, and in `tests/unit/lib/i18n-keys.test.ts` first.

  Use logical properties only. T029 must pass
- [X] T034 [US3] In the bridge release, implement the launch decision and the moved screen (T030):
  - `<bridge>/src/bridge/launch.ts` (pure decision);
  - `<bridge>/src/electron.ts`: check `app.db.adopted` before `ensureDatabase`, and defer the database until `useOldAppAnyway` succeeds;
  - `openNewApp`;
  - `<bridge>/src/components/bridge/moved-screen.tsx`, with "Open the new app" as the main action and the smaller "Use the old app anyway" choice, plus the blocked message;
  - the en and ar texts.

  Extend T015's test with the moved-screen keys

**Checkpoint**: both apps refuse to share the database (automated with fakes). The removal offer works
against fakes.

---

## Phase 6: User Story 4 - Update the new app (Priority: P1)

**Goal**: signed updates from the sidebar button. It checks at startup and every 6 hours, downloads
only on click, and errors reset the button.

**Independent Test**: quickstart §4.

### Tests for User Story 4 ⚠️

- [X] T035 [P] [US4] In new `src-tauri/tests/updater.rs`, write the red tests for the state machine (data-model.md "UpdateState"), against a fake `UpdateSource`:
  - a check finding a newer version → `available` plus `update-available`; nothing is downloaded;
  - a check that fails or is offline → no change and no event;
  - `download_update` only in `available` → `downloading` → `downloaded` plus `update-downloaded`;
  - a download or verification failure → `available` plus `update-error {stage: "download"}`;
  - `install_update` only in `downloaded`; an install failure → `available` plus `update-error {stage: "install"}`;
  - checks are skipped in `downloading`/`downloaded`;
  - the schedule asks for checks at 0 h and then every 6 h, with an injected clock (D1);
  - `get_update_status` returns the current state.
- [X] T036 [P] [US4] In `tests/unit/components/sidenav.test.tsx` (new), write the red tests:
  - the button goes "Download update" → "Downloading..." → "Update now" as today;
  - on `onUpdateError` it shows the toast `Update failed` with `Check your connection and try again.` and returns to "Download update" (D2).

  In `tests/unit/lib/backend.test.ts`: `onUpdateAvailable`/`onUpdateDownloaded` replay the current status for late subscribers; `onUpdateError` passes the typed payload.

### Implementation for User Story 4

- [X] T037 [US4] Create `src-tauri/src/updater.rs`:
  - the `UpdateSource` trait and the real source over `tauri_plugin_updater::UpdaterExt`;
  - the state machine, and the schedule thread started after the main window is shown (not in debug builds);
  - the commands `get_update_status`, `download_update` and `install_update`;
  - the events `update-available`, `update-downloaded` and `update-error`, through tauri-specta (contracts/ipc-commands.md "Updates").

  Register the plugin, commands and events in `src-tauri/src/lib.rs`, and regenerate the bindings. T035 must pass
- [X] T038 [US4] Wire the updates into the frontend:
  - in `src/lib/backend.ts`, replace the four update no-ops with the commands and events, plus the status replay, and add `onUpdateError` to `BackendApi`;
  - in `src/components/sidenav.tsx`, handle the error toast and the reset;
  - add `Update failed` and `Check your connection and try again.` to `tests/unit/lib/i18n-keys.test.ts`, then to `src/i18n/locales/{en,ar}.ts`.

  T036 must pass
- [X] T039 [US4] Verify the restart after install. Read `tauri-plugin-updater` 2.14.1's Windows installer arguments in the cargo registry source. If `/R` is not passed, set `plugins.updater.windows.installerArgs: ["/R"]` in `src-tauri/tauri.conf.json` (research R7). Record the finding in `specs/007-release-cutover/research.md` R7

**Checkpoint**: updates work against the fake source, and the sidebar handles errors.

---

## Phase 7: User Story 5 - Install the app (Priority: P2)

**Goal**: a per-machine NSIS installer of at most 20 MB, in English and Arabic, that installs to its
own folder when the current app is in the default one.

**Independent Test**: quickstart §2.

- [X] T040 [US5] Write `src-tauri/windows/nsis-hooks.nsh` with `NSIS_HOOK_PREINSTALL` (research R1): if `$INSTDIR\Uninstall Inventory Management.exe` exists, then `StrCpy $INSTDIR "$INSTDIR App"` and `SetOutPath $INSTDIR`. In `tests/unit/lib/installer-config.test.ts` (new; red first), check:
  - the hook file contains this rule;
  - `tauri.conf.json` has `installMode: "perMachine"`, both languages, the hooks path, `mainBinaryName: "inventory-management"` and the bootstrapper WebView2 mode (FR-020).
- [ ] T041 [US5] Build the installer locally (`bun run tauri build --bundles nsis`; on macOS only the config checks run) or in CI. Record the setup exe size in `specs/007-release-cutover/validation.md`. If NSIS cannot be built here, note it for the Windows run (quickstart §2.6)

**Checkpoint**: the installer configuration is complete and tested; the real install waits for Windows.

---

## Phase 8: User Story 6 - Error reporting without customer data (Priority: P2)

**Goal**: unexpected errors and crashes reach Sentry with version, OS and code only. Expected errors
are never reported, and reporting is off in development.

**Independent Test**: quickstart §0 (SC-005 test) and §5.

### Tests for User Story 6 ⚠️

- [X] T042 [P] [US6] In new `src-tauri/tests/reporting.rs`, write the red tests (research R8):
  - `ErrorCode::is_reported` is true for exactly `Database`, `Internal` and `DbBusy`;
  - the allowlist `before_send` turns an event filled with SC-005's sample data into one whose JSON contains none of the sample values (in the message, exception value, breadcrumbs, `user`, `request`, `extra`, `server_name`, `device`, tags or frame paths), yet keeps the release, OS name and version, the `error_code` tag, the exception type and the frames;
  - `C:\Users\Sample Person\…` frame paths become `C:\Users\<user>\…`;
  - init returns no client when no address was compiled in, or in debug builds.
- [X] T043 [P] [US6] In new `tests/unit/lib/error-reporting.test.ts`, write the red tests:
  - the frontend `beforeSend` keeps only the allowlisted fields, with the same sample data and 0 matches;
  - errors that carry a backend `code` are dropped (the backend reports them);
  - the init options have `sendDefaultPii: false` and `maxBreadcrumbs: 0`, and are not applied when `import.meta.env.PROD` is false or `VITE_SENTRY_DSN` is empty.

### Implementation for User Story 6

- [X] T044 [US6] Report unexpected backend errors:
  - add the exhaustive `ErrorCode::is_reported` in `src-tauri/src/error.rs`;
  - create `src-tauri/src/reporting.rs` with init from `option_env!("SENTRY_DSN")`, release builds only, the allowlist `before_send`, path rewriting and capture helpers;
  - call init first in `run()` in `src-tauri/src/lib.rs`, keep its guard alive, and flush for at most 2 s on exit;
  - capture reported `AppError`s where they are built, plus panics, startup failures (adoption, migration), an unreadable preferences file and an unreadable hand-over state.

  T042 must pass
- [X] T045 [US6] Create `src/lib/error-reporting.ts` (the options and the allowlist `beforeSend`). Use it from `src/main.tsx`, replacing the current `Sentry.init` that has `sendDefaultPii: true` (D3). T043 must pass
- [X] T046 [US6] Add a release-only test hook behind the existing `fault-injection` feature. It raises one backend `Internal` error and one panic carrying SC-005's sample data, for quickstart §5.1. Its frontend counterpart throws once at startup only when the build sets `VITE_REPORT_TEST=1`; the backend hook also needs `INVENTORY_REPORT_TEST` at run time. Neither is reachable in a normal build

**Checkpoint**: the allowlists are proven by tests with 0 matches; reporting is off in dev.

---

## Phase 9: User Story 7 - Publish a release (Priority: P2)

**Goal**: a version tag runs every gate, checks the signing key and size, and builds, signs and
publishes a pre-release to the new repository.

**Independent Test**: quickstart §2.1–§2.2.

- [X] T047 [US7] Add `workflow_call:` to the triggers in `.github/workflows/ci.yml`. Create `.github/workflows/release.yml` (research R11):
  - on `push: tags: ['v*']`, the job `checks` uses `./.github/workflows/ci.yml`;
  - the job `release` (`needs: checks`, `windows-latest`):
    - fails at once if `TAURI_SIGNING_PRIVATE_KEY` is empty;
    - fails if `tauri.conf.json`'s `pubkey` is still the placeholder;
    - fails if the tag does not equal `v` + `package.json` version;
    - builds with `tauri-apps/tauri-action` (pinned to a version tag), passing `SENTRY_DSN` and `VITE_SENTRY_DSN` from secrets as environment variables, and `prerelease: true`;
    - fails if the setup exe is larger than 20 MB (`20 * 1024 * 1024` bytes).
- [X] T048 [P] [US7] In new `tests/unit/lib/release-workflow.test.ts` (red first), parse both workflow files and check:
  - the tag trigger, with no branch trigger;
  - `needs: checks`;
  - the key, placeholder, tag/version and size guards come before the build step;
  - `prerelease: true`;
  - secrets appear only as `${{ secrets.* }}` references (FR-025, FR-026, A4).

**Checkpoint**: the release pipeline is defined and its guards are tested; the first real run is a
maintainer step.

---

## Phase 10: Polish & Cross-Cutting Concerns

- [X] T049 Run every required gate from `CLAUDE.md`, plus `bun run test` and `bunx tsc -b` in `<bridge>` (its `bun run lint` is already broken at v2.2.1). Confirm that `git -C /Volumes/external/inventory-management status --short` is unchanged from T004's record
- [X] T050 [P] Write `specs/007-release-cutover/validation.md`, with the automated results and one section per quickstart part (§1–§5). Mark each manual scenario "not run yet". Never record a result that was not observed
- [ ] T051 Manual (maintainer): quickstart §1. Create the repository, generate the signing key (with an offline backup) and the secrets, and put the public key in `tauri.conf.json`. Confirm the database folder on a real 2.2.1 install. If the folder is not `inventory-management`, change research R9, `paths.rs` and spec 1's FR-001 and User Story 1 text together. Remove the `TODO(FR-011)`
- [ ] T052 Manual (maintainer, Windows 10 and 11): quickstart §2–§5, recording each result in `validation.md`. Covers SC-001–SC-007; the timing of SC-007 involves a non-technical tester. Rollout order: pre-release `v3.0.0` → set `<bridge>/src/bridge/target.ts` → publish the bridge release with the manual workflow → promote `v3.0.0`

---

## Dependencies & Execution Order

### Phase dependencies

- **Setup (Phase 1)**: T001 → T002. T003 and T004 can run at any time.
- **Foundational (Phase 2)**: after Phase 1. It blocks US1 and US3. US4–US7 only need Phase 1.
- **US1 (Phase 3)**: after Phase 2.
- **US2 (Phase 4)**: after T002 and T004; independent of US1.
- **US3 (Phase 5)**: after Phase 2. T034 extends T015's test, and T022's `electron.ts` changes come first.
- **US4 (Phase 6)**: after T001 and T002.
- **US5 (Phase 7)**: after T002.
- **US6 (Phase 8)**: after T001. T044's capture of an unreadable hand-over state needs T006, and of
  preferences needs T016.
- **US7 (Phase 9)**: after T002. The first real run needs T051.
- **Polish (Phase 10)**: after every story. T052 needs T051, a pre-release, and the bridge release built.

### Within each story

Tests first and failing, then the implementation that makes them pass. Run the gates at each
checkpoint.

### Shared files (do not edit in parallel)

- `src-tauri/src/lib.rs`, `build.rs`, `capabilities/main.json` and `src/lib/bindings.ts`: T016, T031,
  T037 and T044 register things. Run them one at a time, regenerating the bindings each time.
- `src/lib/backend.ts` and `tests/unit/lib/backend.test.ts`: T018, T033, T036 and T038.
- `src/main.tsx`: T018 and T045.
- `src/i18n/locales/{en,ar}.ts` and `tests/unit/lib/i18n-keys.test.ts`: T033 and T038.
- `<bridge>/src/electron.ts`: T022, T024 and T034.
- `<bridge>/src/i18n/locales/{en,ar}.ts`: T023 and T034.

### Parallel opportunities

- T005 ∥ T007 (Phase 2 tests).
- Each story's test tasks marked [P].
- These lanes, in different files, once Phase 2 is done:
  - the bridge lane: T013–T015, T019–T024, T026–T027, T030, T034, all under `<bridge>`;
  - the Rust lane: T009–T011, T016, T017, T028, T031, T032, T035, T037, T042, T044;
  - the frontend lane: T012, T029, T036, T043, T045, T040, T048, kept sequential on the shared files above.

---

## Parallel Example: User Story 1

```text
Rust lane:      T009 + T010 + T011 (red) → T016 → T017
Frontend lane:  T012 (red) → T018 (after T016's bindings)
Bridge lane:    T013 + T014 + T015 (red) → T019 → T020 → T021 → T022 → T023 → T024
```

---

## Implementation Strategy

### MVP first (US1 + US2 + US3)

The move is useless unless nobody is stranded and the apps never share the database. Finish Phases
1–5. Then the bridge release can move a user safely to a new app that, at this point, cannot update
itself yet. That is acceptable only for the pre-release test (rollout step 1).

### Incremental delivery

1. Phases 1–2: foundation.
2. US1, US2, US3: the move, end to end, tested with fakes.
3. US4: updates. They are required before rollout step 3, because users must be able to receive fixes.
4. US5, US6, US7: installer details, reporting, and the pipeline that produces the first pre-release.
5. Polish: maintainer set-up, Windows runs, rollout.

## Notes

- Never run either app against the developer's own `dev.db` or `app.db.adopted`. Use scratch copies.
- The current app's repository: only the `<bridge>` worktree is edited. Its own working tree, `master`
  and other branches are never touched.
- Never push. Never commit secrets.
- Arabic wording in both apps is reviewed by the maintainer (quickstart §5.5).

## Phase 11: Convergence

- [X] T053 Add the operating system to frontend error reports per FR-021 (partial). The browser SDK sends the OS only through the user-agent header, which the allowlist in `src/lib/error-reporting.ts` drops, so a frontend report carries no OS name or version. Write the red test in `tests/unit/lib/error-reporting.test.ts` first: from a Windows user-agent string (`Windows NT 10.0`) the reporting options set an `os` context with `name` and `version`, and no other user-agent data is kept. Then set that context when `Sentry.init` runs in `src/main.tsx`
- [X] T054 Make the preferences import safe when its confirmation fails, per FR-005 (partial). `runPreferencesImport` in `src/lib/preferences-import.ts` swallows a failed `confirmPreferencesImport`, so the next launch applies the old export again over settings the user changed since. Write the red test in `tests/unit/lib/preferences-import.test.ts` first: when confirm rejects, the same import is not applied a second time on a later run. Then record the applied import in the frontend (a local flag set before the confirm) and skip a later `apply` while the flag is set
- [X] T055 Stop the startup-failure report from delaying the error dialog, per FR-024 (partial). `show_startup_failure` in `src-tauri/src/startup/mod.rs` calls `reporting::flush()` (up to 2 s) before the dialog is shown, so an offline machine waits first. The `RunEvent::Exit` handler in `src-tauri/src/lib.rs` already flushes when the dialog closes and the app exits, so remove the flush before the dialog and keep the capture. Check the exit path flushes: `show_startup_error` calls `app.exit(1)` after the dialog
