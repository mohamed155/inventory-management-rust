# Tasks: Mobile app (run the inventory app on Android and iOS)

**Input**: Design documents from `/specs/009-mobile-app/`

**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/backup-commands.md](./contracts/backup-commands.md),
[contracts/platform-adapter.md](./contracts/platform-adapter.md), [quickstart.md](./quickstart.md)

**Tests**: required by Constitution VI and SC-008. Every rule gets a failing test first: run each test
task, and see it fail before its implementation task.
- Device-only behavior is checked by hand through quickstart.md: phone layout, the back button,
  printing, keyboard, safe areas, store builds and measurements.
- Results go into `validation.md`. Only real results are recorded there.

**Organization**: by user story, in the spec's order.
- US1–US6 are P1; US7 and US8 are P2.
- A foundational phase makes the crate and the frontend build for Android and iOS. Every story needs
  this.

**Who runs what**:
- Tasks marked **(main)** need network access, toolchain installs or a real device, so the main
  session or the maintainer runs them. Codex lanes have no network.
- Tasks marked **(manual)** are the maintainer's, on real devices or on Windows.

**Spikes**: every spike task records its finding and the fallback it chose in
`specs/009-mobile-app/spikes.md` (research S1–S6).

**Safety**: never open, copy or run anything against the repository's `dev.db` or `app.db.adopted`.
`bun run tauri dev` is not run on this Mac.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1–US8 from spec.md

## Path Conventions

- **Backend**: `src-tauri/src/`, tests in `src-tauri/tests/`; the local plugin is in
  `src-tauri/plugins/native-shell/`; the generated mobile projects are in `src-tauri/gen/android/` and
  `src-tauri/gen/apple/`.
- **Frontend**: `src/`, with tests in `tests/unit/` (Vitest, jsdom).
- **Every new command** needs three entries:
  - `collect_commands!` in `src-tauri/src/lib.rs`;
  - `AppManifest` in `src-tauri/build.rs`;
  - `allow-<command>` in both `src-tauri/capabilities/main.json` and `src-tauri/capabilities/mobile.json`.

  Then regenerate `src/lib/bindings.ts` with `cargo test --manifest-path src-tauri/Cargo.toml --test
  bindings`.

---

## Phase 1: Setup

**Purpose**: toolchains, the generated mobile projects, and the Windows baseline taken before any UI
change.

- [X] T001 (main) Install Java 17, the Android NDK and the five Rust mobile targets. Set `JAVA_HOME`, `ANDROID_HOME` and `NDK_HOME`, as in quickstart.md §0 (research R20). Record the installed versions in `specs/009-mobile-app/spikes.md`.
- [ ] T002 (manual) Capture Windows baseline screenshots of every page and dialog at 1400×800, in English and Arabic, from the current `main` build (research R19). Use the `verify-db` feature with `INVENTORY_DB_PATH` pointing at a scratch copy of `src-tauri/tests/fixtures/electron-dashboard.db`, never `dev.db`. Save them to `specs/009-mobile-app/baseline/`. This must happen before any task in Phase 4 lands.
- [X] T003 (main) Run `bun run tauri android init`, and commit-ready the generated project in `src-tauri/gen/android/` (research R17).
- [X] T004 (main) Run `bun run tauri ios init`, and commit-ready the generated project in `src-tauri/gen/apple/` (research R17).
- [X] T005 [P] Add the scripts `"android:dev": "tauri android dev"` and `"ios:dev": "tauri ios dev"` to `package.json` (FR-032).
- [X] T006 [P] Add `*.jks`, `*.keystore`, `*.p12`, `*.mobileprovision`, `AuthKey_*.p8` and `src-tauri/gen/android/keystore.properties` to `.gitignore` (FR-034).

---

## Phase 2: Foundational (blocks every story)

**Purpose**: one crate and one frontend that build for Windows, Android and iOS, with the same command
list, a mobile database path, backup exclusion, platform detection and no error reporting on mobile.

**Tests first**

- [X] T007 [P] Extend `src-tauri/tests/commands_acl.rs` so every command in `collect_commands!` must appear in both `capabilities/main.json` and a new `capabilities/mobile.json`, and `main.json` must declare desktop `platforms` (research R2). It should fail.
- [X] T008 [P] Add tests in `src-tauri/src/shell.rs` for `platform_name("android")` → `Android` and `"ios"` → `Ios`, and for the mobile no-op values in contracts/platform-adapter.md, through a pure helper that takes the OS name. They should fail.
- [X] T009 [P] Add a test in `src-tauri/src/startup/paths.rs` for a pure `mobile_database_path(app_data_dir)`. It must return `<dir>/app.db` and never look at `INVENTORY_DB_PATH` or `../dev.db` (research R3). It should fail.
- [X] T010 [P] Add a test in `src-tauri/src/startup/mod.rs` that `*.part` files left in the database folder (`restore-*.db.part`, `safety-copy.db.part`) are deleted by a startup cleanup helper, and no other file is (data-model.md Safety copy, "Leftovers"). It should fail.
- [X] T011 [P] Add tests in `tests/unit/lib/backend.test.ts` that `isMobilePlatform()` is true for `TAURI_ENV_PLATFORM` `android` and `ios` and false for `windows`, with `VITE_PLATFORM` as the fallback (contracts/platform-adapter.md). They should fail.
- [X] T012 [P] Add a test in `tests/unit/lib/error-reporting.test.ts` that `Sentry.init` is not called when `isMobilePlatform()` is true (research R1). It should fail.

**Implementation**

- [X] T013 (main) Update `src-tauri/Cargo.toml` (research R1, plan "New dependency justification"):
  - set `crate-type = ["staticlib", "cdylib", "rlib"]`;
  - move `tauri-plugin-single-instance` and `tauri-plugin-updater` to a `cfg(not(any(target_os = "android", target_os = "ios")))` target table;
  - add pinned `argon2`, `chacha20poly1305` (`stream`, `getrandom`), `zeroize` and `tauri-plugin-fs`;
  - add the path dependency `tauri-plugin-native-shell = { path = "plugins/native-shell" }`;
  - add the feature `mobile-smoke = []`.

  Fetching the crates needs network.
- [X] T014 Scaffold the local plugin `src-tauri/plugins/native-shell/` (research R9; contracts/platform-adapter.md "Native plugin"):
  - `Cargo.toml`, `build.rs`, `src/lib.rs` with `init()` and `NativeShell<R>` Rust methods. On desktop they return `Ok(())`. On mobile they call `run_mobile_plugin`.
  - `android/` holds a Kotlin `NativeShellPlugin` with `excludeFromBackup` (a no-op) and `leaveApp` (`moveTaskToBack(true)`).
  - `ios/` holds a Swift package `NativeShellPlugin` with `excludeFromBackup(paths)`, which sets `isExcludedFromBackup = true`, and `leaveApp` (a no-op).
  - No `unsafe`.
- [X] T015 Update `src-tauri/src/lib.rs` (research R1):
  - `#[cfg_attr(mobile, tauri::mobile_entry_point)]` on `run`;
  - `#[cfg(desktop)]` on the single-instance and updater `.plugin(...)` calls, on `UpdateManager` management and on the bindings `export(...)`;
  - register `tauri_plugin_fs::init()` and `tauri_plugin_native_shell::init()`.
- [X] T016 [P] In `src-tauri/src/shell.rs`, add `PlatformValue::Android` and `PlatformValue::Ios`. Give `is_maximized` and `restore_window` mobile bodies that return `false` and do nothing (contracts/platform-adapter.md). This makes T008 pass.
- [X] T017 [P] Give `src-tauri/src/updater.rs` mobile bodies:
  - `get_update_status` returns idle;
  - `download_update` and `install_update` return `NOT_SUPPORTED`, added to `src-tauri/src/error.rs` with en/ar text in `src/i18n`;
  - `spawn_schedule` is desktop-only.

  Keep the signatures identical.
- [X] T018 [P] Give `src-tauri/src/handover/` mobile bodies: `preferences.rs` and `old_app.rs` return "nothing to do" values (contracts/platform-adapter.md). Make `win.rs` and the old-app wait in `startup::launch_startup` compile on desktop only.
- [X] T019 In `src-tauri/src/startup/paths.rs`, on `cfg(mobile)`, debug and release both use `mobile_database_path(app.path().app_data_dir())`. `choose_database_dir`, the `../dev.db` branch and `INVENTORY_DB_PATH` stay desktop-only (research R3). This makes T009 pass.
- [X] T020 In `src-tauri/src/startup/mod.rs`:
  - add the `*.part` cleanup helper and call it before opening the database (T010);
  - make the adoption marker desktop-only;
  - add the mobile branch of `launch_startup`: the main window already exists, so it only `manage`s `Db` and records the status.
- [X] T021 Add the command `startup_status` in `src-tauri/src/startup/mod.rs`. It returns `starting`, `ready`, or `failed` with a fixed code (contracts/platform-adapter.md), from a managed status cell. Add the three entries and regenerate the bindings.
- [X] T022 [P] Create `src-tauri/tauri.android.conf.json` and `src-tauri/tauri.ios.conf.json` (research R2):
  - `app.windows` is one `main` window, created at start, with no splash;
  - Android `minSdkVersion` 29;
  - iOS `minimumSystemVersion` "16.4".
- [X] T023 Add `"platforms": ["windows", "macOS", "linux"]` to `src-tauri/capabilities/main.json`. Create `src-tauri/capabilities/mobile.json` with `"platforms": ["android", "iOS"]`, `core:event` listen and unlisten, and every `allow-<command>`, but no window permissions. This makes T007 pass.
- [X] T024 [P] Edit the Android manifest in `src-tauri/gen/android/app/src/main/AndroidManifest.xml` (research R1, R3, R16):
  - `android:allowBackup="false"`, `android:fullBackupContent="false"` and `android:dataExtractionRules="@xml/data_extraction_rules"`;
  - add `res/xml/data_extraction_rules.xml`, excluding every domain for `cloud-backup` and `device-transfer`;
  - `android:windowSoftInputMode="adjustResize"`;
  - add `src/release/AndroidManifest.xml`, which removes `android.permission.INTERNET` with `tools:node="remove"`.
- [X] T025 [P] At iOS startup, call `native_shell.exclude_from_backup([app_data_dir, Library/WebKit])` from `src-tauri/src/startup/mod.rs` before opening the database (research R3). Set the iOS deployment target to 16.4 in `src-tauri/gen/apple/project.yml`.
- [X] T026 Add `envPrefix: ['VITE_', 'TAURI_ENV_']` to `vite.config.ts`. In `src/lib/backend.ts`:
  - add the synchronous `isMobilePlatform()` from `import.meta.env.TAURI_ENV_PLATFORM`, with `VITE_PLATFORM` as the fallback;
  - extend the platform union with `'android' | 'ios'`;
  - add `startupStatus()`.

  This makes T011 pass.
- [X] T027 [P] Disable error reporting on mobile (research R1):
  - `src-tauri/src/reporting.rs`: `init()` returns no guard on `cfg(mobile)`;
  - `src/lib/error-reporting.ts`: skip `Sentry.init` when `isMobilePlatform()`.

  This makes T012 pass.
- [X] T028 (main) Spike S1 (research R1, R2, R16):
  - build `bun run android:dev` on an emulator and `bun run ios:dev` on a simulator;
  - confirm only `main` is created and that `sentry`, `reqwest` and `rustls` cross-compile;
  - confirm `import.meta.env.TAURI_ENV_PLATFORM` is set;
  - record the result and any fallback in `specs/009-mobile-app/spikes.md`.

**Checkpoint**: the gates in CLAUDE.md pass on the host, and both mobile dev builds start on an emulator
or simulator.

---

## Phase 3: User Story 1 - Install and start (Priority: P1) 🎯 MVP

**Goal**: a fresh install creates the database in private storage, applies the migrations and opens
sign-up. An update keeps the data. The app works offline. The Electron migration never runs, and an old
WebView shows a clear message.

**Independent Test**: quickstart.md §4. Install on a real phone in airplane mode, sign up, record a
purchase, install a newer build over it, and check the data is still there.

- [X] T029 [P] [US1] Write `tests/unit/components/startup-gate.test.tsx`:
  - on mobile, children render only after `startupStatus()` is `ready`;
  - `failed` shows the translated message for its code;
  - on Windows the gate renders the children at once and never calls `startupStatus()` (research R2).

  It should fail.
- [X] T030 [P] [US1] Write `tests/unit/old-webview-check.test.ts`. It loads the inline script from `index.html` in jsdom with Android user agents for Chrome 130 and Chrome 131. Below 131 the body becomes the fixed bilingual message; at 131 nothing changes (research R12). It should fail.
- [X] T031 [US1] Create `src/components/startup-gate.tsx` (a mobile-only gate, research R2) and wrap the router with it in `src/App.tsx`. This makes T029 pass.
- [X] T032 [US1] Edit `index.html` (research R12, R16):
  - set the viewport meta to `width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content`;
  - add the inline ES5 WebView check before the module script, with the fixed Arabic and English message.

  This makes T030 pass.
- [X] T033 [P] [US1] Add the en and ar keys `startup.starting` and `startup.failed.<code>` in `src/i18n/` for the gate.
- [ ] T034 [US1] (manual) Run quickstart.md §4 on a real Android phone and a real iPhone: a fresh install, airplane mode, an update over existing data, and no Electron prompt. Record the results in `specs/009-mobile-app/validation.md`.

**Checkpoint**: US1 works on both phones.

---

## Phase 4: User Story 2 - Use every feature on a small screen (Priority: P1)

**Goal**: every page and dialog works at 360 px, in both languages, by touch, with the keyboard open.
Windows at its default size is unchanged.

**Independent Test**: quickstart.md §5, plus SC-006 against `baseline/`.

**Tests first**

- [X] T035 [P] [US2] Write `tests/unit/components/window-frame.test.tsx`. On mobile there is no title bar, no window buttons and no update button at the first render. On Windows the frame is unchanged. It should fail.
- [X] T036 [P] [US2] Write `tests/unit/components/layout.test.tsx`:
  - below `md` (mock `matchMedia`), a menu button opens a drawer with every nav item, the inventory switcher, settings and logout;
  - at or above `md`, `Sidenav` renders as today.

  It should fail.
- [X] T037 [P] [US2] Write `tests/unit/components/data-table.test.tsx` for card mode below `md` (research R16):
  - `primary` columns show on the card and `secondary` columns only when it is expanded;
  - sorting and filters are reachable from the "Sort and filter" sheet;
  - row actions stay in the card menu.

  It should fail.
- [X] T038 [P] [US2] Write `tests/unit/components/dialog.test.tsx`. Below `md`, `DialogContent` is full-screen with a scrolling body and a sticky footer. A focused input calls `scrollIntoView({block: 'center'})`. It should fail.

**Implementation**

- [X] T039 [US2] In `src/components/window-frame.tsx`, render only the children when `isMobilePlatform()`, and hide the update button (FR-003, research R16). This makes T035 pass.
- [X] T040 [US2] Create `src/components/mobile-nav.tsx`: a start-side drawer on the Radix Dialog primitive, reusing the nav items from `src/components/sidenav.tsx`. Below `md`, `src/layout.tsx` shows a top bar with the menu button and the inventory switcher. Use logical properties only (FR-011). This makes T036 pass.
- [X] T041 [US2] Add card mode to `src/components/data-table.tsx`: the column `meta.mobile`, the expand control, the "Sort and filter" sheet and the card action menu (FR-012). This makes T037 pass.
- [X] T042 [P] [US2] Set `meta.mobile` on the columns in `src/pages/sales.tsx` and `src/pages/purchases.tsx`: date, customer or provider, total, remaining and status are `primary` (FR-012).
- [X] T043 [P] [US2] Set `meta.mobile` on the columns in `src/pages/customers.tsx`, `src/pages/providers.tsx`, `src/pages/inventory.tsx` and `src/components/settings/user-management/`. Name and the main amount are primary.
- [X] T044 [US2] Make `DialogContent` in `src/components/ui/dialog.tsx` full-screen below `md` (`h-dvh`), with a scrolling body, a sticky footer and safe-area padding. Add a focus handler that scrolls the field into view (FR-013). This makes T038 pass.
- [X] T045 [P] [US2] Move the Save and Cancel buttons into the sticky footer slot in every dialog in `src/components/dialogs/` and the user dialogs in `src/components/settings/user-management/`. Keep the desktop look unchanged at or above `md`.
- [X] T046 [P] [US2] Add `pointer-coarse:` minimum sizes of 44×44 (`min-h-11 min-w-11`) in `src/components/ui/button.tsx`, `input.tsx`, `select.tsx`, `pagination.tsx`, `checkbox.tsx` and `tabs.tsx` (FR-014). Fine-pointer sizes are unchanged.
- [X] T047 [P] [US2] Make the five hover-only actions outside `src/components/ui/` always visible on `pointer-coarse` (FR-014). Find them with `grep -rn "hover:" src --include=*.tsx`.
- [X] T048 [P] [US2] Add the safe-area helpers in `src/styles/` (imported from `src/index.css`): `env(safe-area-inset-*)` padding with logical properties for the app root, the drawer, the dialog footer and the toaster (FR-015).
- [X] T049 [P] [US2] Make login, sign-up, the product picker (`src/components/combobox.tsx`) and the charts in `src/pages/dashboard.tsx` and `src/pages/reports.tsx` fit 360 px without sideways scrolling.
- [ ] T050 [US2] (main) Spike S6 (research R16): check the safe areas under Android 15's forced edge-to-edge mode on a real phone. If `env()` is 0, pass the system bar insets as CSS variables through `native-shell`. Record the result in `spikes.md`.
- [ ] T051 [US2] (manual) Run quickstart.md §5 (SC-003) on a 360 px phone, in portrait and landscape, in both languages, with the keyboard open, including acceptance US2-1. Record the results in `validation.md`.

**Checkpoint**: every page and dialog is usable at 360 px, and Windows looks unchanged at 1400×800.

---

## Phase 5: User Story 3 - Enter numbers (Priority: P1)

**Goal**: sums work everywhere, including from a phone keypad. Arabic digits are accepted. Invalid input
shows an error and is never silently replaced. Save uses the value on screen.

**Independent Test**: in a sale and a purchase, enter `12*5`, `١٢٫٥` and invalid text, then press Save
while the field is focused.

- [X] T052 [P] [US3] Write `tests/unit/lib/arithmetic.test.ts` (research R15; data-model.md Number-field value, "Accepted characters"). Cover:
  - `12*5` = 60;
  - `١٢٫٥` = 12.5;
  - `۱۲` = 12, and the mix `١2` = 12;
  - `3×4÷2` = 6, and `−5+2` = -3;
  - parentheses and unary minus;
  - `5/0`, `12*`, `abc` and `1..2` are invalid;
  - empty input is 0.

  It should fail.
- [X] T053 [P] [US3] Write `tests/unit/components/arithmetic-input.test.tsx` (data-model.md Number-field value, each state). Check that:
  - `onChange` gets the parsed value on every keystroke;
  - invalid text calls `onChange(NaN)` and the text is kept;
  - typing `12*` is never overwritten by a value-to-display effect;
  - blur shows the result of a valid sum;
  - on `pointer: coarse`, the operator key row inserts at the cursor without blurring.

  It should fail.
- [X] T054 [P] [US3] Write `tests/unit/components/update-payment-dialog.test.tsx`. Type `10+5` and press Save while the field is still focused: the saved amount is 15 (FR-019). Invalid text blocks Save and shows the translated `number.invalid` (FR-018). It should fail.
- [X] T055 [US3] Create `src/lib/arithmetic.ts`: normalization and a recursive-descent parser, with no `new Function` and no dependency (research R15). This makes T052 pass.
- [X] T056 [US3] Rewrite `src/components/ui/arithmetic-input.tsx` on `src/lib/arithmetic.ts`, following the Number-field value states in data-model.md. Remove or guard the value-to-display effect, and add the `pointer-coarse` operator key row (`+ − × ÷ ( )`, 44×44 keys). This makes T053 pass.
- [X] T057 [P] [US3] In `src/components/dialogs/sale-dialog.tsx`, `purchase-dialog.tsx`, `inventory-dialog.tsx` and `update-payment-dialog.tsx`, give the Zod `z.number()` fields fed by `ArithmeticInput` the message key `number.invalid`, so `NaN` blocks submit. This makes T054 pass.
- [X] T058 [P] [US3] In `src/pages/settings.tsx`, the `ArithmeticInput` outside React Hook Form shows `number.invalid` and does not save until the value is valid.
- [X] T059 [P] [US3] Add the en and ar `number.invalid` keys, and the labels for the operator keys, in `src/i18n/`.

**Checkpoint**: the number tests pass. Typing on a phone keypad works in a sale and a purchase.

---

## Phase 6: User Story 4 - Behave like a phone app (Priority: P1)

**Goal**: Android back works in order, unsaved changes are confirmed on mobile, saves are all or
nothing, and a new day refreshes today's figures.

**Independent Test**: quickstart.md §6 (back button, unsaved changes, interrupted save, new day).

- [X] T060 [P] [US4] Write `tests/unit/hooks/use-back-button.test.tsx` (contracts/platform-adapter.md, `useBackButton`). Check that:
  - while locked, nothing happens;
  - with two open layers, only the topmost gets Escape;
  - with no layer, the hook calls `navigate(-1)` when history allows;
  - on the first page, it calls `leaveApp()`.

  It should fail.
- [X] T061 [P] [US4] Write `tests/unit/hooks/use-unsaved-guard.test.tsx`. On mobile, closing a dirty form asks through `ConfirmProvider`, and Cancel keeps it open. A clean form closes at once. On Windows it never asks (FR-021). It should fail.
- [X] T062 [P] [US4] Write `tests/unit/hooks/use-app-resume.test.tsx` (data-model.md Day marker, `lastActiveDay`). On mobile, `visible` on a new local day invalidates the dashboard and report queries, and the same day does not. On Windows it does nothing (FR-023). It should fail.
- [X] T063 [US4] (main) Spike S4 (research R10): confirm that `onBackButtonPress` exists in the pinned `@tauri-apps/api`, and that it stops the default action. If not, add the `on_back` event, using `OnBackPressedCallback`, to `src-tauri/plugins/native-shell/android/`. Record the result in `spikes.md`.
- [X] T064 [US4] Add the command `leave_app` in `src-tauri/src/shell.rs`, calling `native_shell.leave_app()`. Add the three entries and regenerate the bindings. In `src/lib/backend.ts`, add `onBackButton(handler)` and `leaveApp()` (contracts/platform-adapter.md).
- [X] T065 [US4] Create `src/hooks/use-back-button.ts` and mount it in `src/App.tsx`. This makes T060 pass.
- [X] T066 [US4] Create `src/hooks/use-unsaved-guard.ts`, using `isMobilePlatform()` and `ConfirmProvider`. This makes T061 pass.
- [X] T067 [P] [US4] Use `useUnsavedGuard` for `onOpenChange` in the form dialogs in `src/components/dialogs/` (sale, purchase, customer, provider, inventory, update-payment) and the user dialogs in `src/components/settings/user-management/`.
- [X] T068 [US4] Create `src/hooks/use-app-resume.ts` with the day check (research R13), and mount it in `src/App.tsx`. This makes T062 pass.
- [X] T069 [P] [US4] Add the en and ar keys `unsaved.title`, `unsaved.body`, `unsaved.discard` and `unsaved.keep` in `src/i18n/`.
- [ ] T070 [US4] (manual) Run quickstart.md §6: the back order, unsaved changes by button, back and swipe, 10 interrupted saves (SC-007), and the new day. Record the results in `validation.md`.

**Checkpoint**: back, unsaved and new-day behavior work on Android, and Windows is unchanged.

---

## Phase 7: User Story 5 - Protect the app on a lost phone (Priority: P1)

**Goal**: after the lock time in the background, or after a cold start past it, the password is asked.
The same user keeps an unfinished form, and a different user discards it.

**Independent Test**: quickstart.md §6, the "Lock" item.

- [X] T071 [P] [US5] Write `tests/unit/store/lock.test.ts` for the state machine in data-model.md (Lock settings and state). Use `lockMinutes`, `backgroundedAt`, `locked` and `appKey`, including the cold start with a persisted user, and check that the transitions match. It should fail.
- [X] T072 [P] [US5] Write `tests/unit/components/lock-screen.test.tsx`. Check that:
  - with a sale dialog open, the lock dialog is on top and its password field takes focus;
  - Escape, outside taps and back do not close it;
  - the line "A form is unfinished" shows without the form's values;
  - the same user unlocking keeps the sale's values;
  - a different user's sign-in remounts the tree (`appKey`) and clears the query cache, so the form is gone;
  - a wrong password shows a translated error.

  It should fail.
- [X] T073 [US5] Add `lockMinutes` (data-model.md Lock settings and state, `lockMinutes`; default 15; values `1|5|15|30|60`) to `src/store/settings.store.ts`.
- [X] T074 [US5] Create `src/store/lock.store.ts` (data-model.md Lock settings and state: `backgroundedAt` persisted under the localStorage key `lock`; `locked` and `appKey` in memory) and `src/hooks/use-lock.ts`, which listens to `visibilitychange` and runs at a cold start. Do nothing on Windows. This makes T071 pass.
- [X] T075 [US5] Create `src/components/lock-screen.tsx`: a full-screen Radix modal opened last, using the existing `sign_in` through `src/services/auth.ts` (research R14). Mount it in `src/App.tsx`, and key the router subtree with `appKey`. This makes T072 pass.
- [X] T076 [P] [US5] On mobile only, add the lock time control (1, 5, 15, 30, 60 minutes, with no "off") to `src/pages/settings.tsx` (FR-024).
- [X] T077 [P] [US5] Add the en and ar keys `lock.title`, `lock.unfinishedForm`, `lock.otherUser`, `lock.wrongPassword` and `settings.lockTime` in `src/i18n/`.
- [ ] T078 [US5] (main) Spike S5 (research R14): check on both phones whether the task-switcher snapshot is taken before the lock dialog draws. If it is, show the lock on `hidden` instead. Record the result in `spikes.md`.

**Checkpoint**: the lock works on both phones, and Windows sign-in is unchanged.

---

## Phase 8: User Story 6 - Back up and restore (Priority: P1)

**Goal**: an admin exports a password-protected backup and restores it on any platform. Restore
replaces everything, all or nothing, after a safety copy. Every failure leaves the data unchanged.

**Independent Test**: quickstart.md §7 (SC-004, SC-007).

**Tests first (backend)**

- [X] T079 [P] [US6] Write `src-tauri/tests/backup_format.rs`. Cover:
  - a round trip of a fixture database;
  - the header layout: data-model.md Backup file `magic`, `format_version`, `kdf`, `salt`, `nonce_prefix`;
  - chunking, data-model.md Backup file "chunks": the last-chunk flag catches truncation, and the header is the additional data;
  - the manifest fields, data-model.md Manifest fields `formatVersion`, `appVersion`, `migrations`, `createdAt` and `counts`;
  - the error codes: wrong magic → `BACKUP_DAMAGED`, first chunk with the wrong key → `BACKUP_WRONG_PASSWORD`, a flipped byte in a later chunk → `BACKUP_DAMAGED`, a higher `format_version` → `BACKUP_TOO_NEW`, KDF values above the reader's limits → `BACKUP_DAMAGED`;
  - no device identifier or path appears in the plaintext header or the manifest (FR-007).

  It should fail.
- [X] T080 [P] [US6] Write `src-tauri/tests/backup_restore.rs`, run on real database files from the fixtures (research R5, R6; contracts/backup-commands.md). Cover:
  - restore replaces all data, and the row counts match the manifest;
  - an older backup gets the missing migrations;
  - unknown migrations → `BACKUP_TOO_NEW`;
  - with the `fault-injection` feature, a stop after each of steps 2–7 leaves the data fully old or fully new;
  - safety copies, data-model.md Safety copy "Count", "Created" and "Info file": only one is kept, none is made on an empty database, and restoring it swaps;
  - `NOT_ADMIN` for wrong credentials and for a non-admin user, and `admin: null` is allowed only when the user count is 0;
  - authorization is checked again under the lock at swap time;
  - the export password must have at least 8 characters, data-model.md "Password rules" (`BACKUP_PASSWORD_TOO_SHORT`).

  It should fail.

**Implementation (backend)**

- [X] T081 [US6] Create `src-tauri/src/backup/format.rs`. It writes and reads the header and the STREAM body, following data-model.md Backup file (every header field and "chunks") and Manifest fields. It uses Argon2id and XChaCha20-Poly1305 with `Zeroizing` secrets, and has no `unsafe`, unwrap, expect or panic (research R4). This makes the format parts of T079 pass.
- [X] T082 [US6] Add `NOT_ADMIN`, `BACKUP_PASSWORD_TOO_SHORT`, `BACKUP_WRONG_PASSWORD`, `BACKUP_DAMAGED`, `BACKUP_TOO_NEW`, `BACKUP_WRITE_FAILED` and `RESTORE_FAILED` to `src-tauri/src/error.rs`. Reports carry only the code and the step name (FR-006).
- [X] T083 [US6] Create `src-tauri/src/backup/auth.rs`: an admin check with the existing bcrypt verification and the `role = 'admin'` check, plus the zero-users exception (research R6).
- [X] T084 [US6] Create `src-tauri/src/backup/export.rs`: a `VACUUM INTO` snapshot to a temporary file, the manifest, encryption, and writing through `tauri-plugin-fs` to the path or URI from `blocking_save_file()`, run in `spawn_blocking` (research R4, R7).
- [X] T085 [US6] Create `src-tauri/src/backup/restore.rs` and `src-tauri/src/backup/safety.rs`, following research R5. Steps 1–4 run without the database mutex; steps 5–8 hold it. The connection is swapped inside `Db`'s `Arc<Mutex<Connection>>`. Follow data-model.md Safety copy for the file, info file, count and creation rules. Add fault-injection stop points. This makes T080 pass.
- [X] T086 [US6] Create `src-tauri/src/backup/commands.rs` with `export_backup`, `restore_backup`, `get_safety_copy`, `restore_safety_copy` and `delete_safety_copy`, all async (contracts/backup-commands.md). Add `pub mod backup` in `src-tauri/src/lib.rs`, add the three entries for each command, and regenerate `src/lib/bindings.ts`.

**Tests first (frontend)**

- [X] T087 [P] [US6] Write `tests/unit/components/backup-section.test.tsx`. Check that:
  - only admins see the section;
  - export needs the backup password twice, at least 8 characters, and shows the "cannot be recovered" warning (FR-030);
  - restore shows the replace-everything warning and asks for the admin and backup passwords;
  - each error code shows its translated message;
  - after `restored`, the app signs out, clears the query cache and the inventory selection, and navigates to sign-in;
  - the safety copy shows its date, with Restore and Delete;
  - no text mentions sync or other devices (FR-036).

  It should fail.
- [X] T088 [P] [US6] Write `tests/unit/pages/signup.test.tsx`. With zero users, "Restore from a backup" asks only for the backup password and calls `restoreBackup(null, …)`. It should fail.

**Implementation (frontend)**

- [X] T089 [US6] Add `exportBackup`, `restoreBackup`, `getSafetyCopy`, `restoreSafetyCopy` and `deleteSafetyCopy` to `src/lib/backend.ts`, and create `src/services/backup.ts`.
- [X] T090 [US6] Create `src/components/settings/backup-section.tsx` and add it to `src/pages/settings.tsx` for admins, on every platform. This makes T087 pass.
- [X] T091 [US6] Add the fresh-install restore entry to `src/pages/signup.tsx`. This makes T088 pass.
- [X] T092 [P] [US6] Add the en and ar keys for the backup section, the warnings, and every error code in contracts/backup-commands.md, in `src/i18n/` and the backend error mapping in `src/lib/backend-errors.ts`.
- [ ] T093 [US6] (main) Spike S2 (research R7): check `blocking_save_file()` and `blocking_pick_file()` on Android 10 and iOS 16.4 or later. If saving fails, add `share_file` to `src-tauri/plugins/native-shell/` (Kotlin `FileProvider`, Swift `UIActivityViewController`) and use it from `src-tauri/src/backup/export.rs` on that platform. Record the result in `spikes.md`.
- [ ] T094 [US6] (manual) Run quickstart.md §7 (SC-004, SC-007): Windows to phone, phone to Windows, the rejections, the safety copy, and 10 interrupted restores. Record the results in `validation.md`.

**Checkpoint**: backups move both ways with identical figures, and every failure leaves the data
unchanged.

---

## Phase 9: User Story 7 - Print or share an invoice (Priority: P2)

**Goal**: on a phone, Print opens the system print or share screen with only the invoice, matching spec
008, including Arabic.

**Independent Test**: quickstart.md §8.

- [X] T095 [P] [US7] Extend `tests/unit/lib/print.test.ts`:
  - on mobile, `printInvoice()` calls `printWebview` with the job name, the running header and the page labels from `buildInvoice`;
  - on Windows it still calls `window.print()`;
  - the `busy` guard and `PrintResult` behave as in spec 008.

  It should fail.
- [ ] T096 [US7] (main) Spike S3 (research R8): on both phones, confirm that `window.print()` does not work, and that the native print path applies `@media print`. Record the result in `spikes.md`.
- [X] T097 [US7] Implement `print_webview` in `src-tauri/plugins/native-shell/`:
  - Android uses `PrintManager` and `createPrintDocumentAdapter`;
  - iOS uses `UIPrintInteractionController`, `viewPrintFormatter()`, and a `UIPrintPageRenderer` that draws the running header and "page X of Y" from the arguments.
- [X] T098 [US7] Add the command `print_webview` in `src-tauri/src/shell.rs` (contracts/platform-adapter.md), add the three entries, and regenerate the bindings. Add `printWebview(args)` to `src/lib/backend.ts`.
- [X] T099 [US7] Add the mobile branch to `src/lib/print.ts`, and pass the header and labels from `src/components/dialogs/invoice-dialog.tsx`. This makes T095 pass.
- [ ] T100 [US7] (manual) Run quickstart.md §8 on both phones, in Arabic and English, with a long invoice. Record the results in `validation.md`.

**Checkpoint**: invoices print and share from both phones, and Windows printing is unchanged.

---

## Phase 10: User Story 8 - Build and release (Priority: P2)

**Goal**: one dev command per platform, signed CI release builds that never block Windows, store-only
updates, no committed keys, and a mobile smoke test.

**Independent Test**: quickstart.md §3 and §9.

- [X] T101 [P] [US8] Write `src-tauri/tests/smoke.rs`. It calls `inventory_management::smoke::run(path)` on a scratch database and expects success (research R18). It should fail.
- [X] T102 [US8] Create `src-tauri/src/smoke.rs`:
  - it applies the migrations;
  - creates a user, an inventory, a provider, a customer and a product;
  - records a purchase, a sale and a payment, deletes the sale, and checks the stock and totals;
  - logs the backend's local UTC offset.

  Add `pub mod smoke`. On `cfg(all(mobile, feature = "mobile-smoke"))`, run it at startup against a cache-directory database and log `SMOKE PASS` or `SMOKE FAIL <step>`. Desktop startup is unchanged under `--all-features`. This makes T101 pass.
- [X] T103 [US8] Create `.github/workflows/mobile-release.yml`, triggered by `v*` and `workflow_dispatch` (research R17). Do not touch `.github/workflows/release.yml` (FR-035).
  - **Android job**: Java 17 and the NDK. It builds a signed AAB and APK from a keystore decoded from the `ANDROID_KEYSTORE_B64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` and `ANDROID_KEY_PASSWORD` secrets into `$RUNNER_TEMP`.
  - **iOS job**: `tauri ios build --export-method app-store-connect`, with an App Store Connect API key and a certificate from secrets, in a temporary keychain.
  - Both jobs set `VITE_PLATFORM` if S1 needed it, and upload artifacts.
- [X] T104 [P] [US8] Create `scripts/pad-db.ts`. It pads a **scratch copy** of a database to at least `--products`, `--sales` and `--purchases` rows through the app's own rules, and refuses paths named `dev.db` or `app.db` in the repository root (SC-005).
- [ ] T105 [US8] (manual) Run quickstart.md §3 (the smoke test on both platforms) and §9: the signed CI artifacts; a forced mobile failure leaves the Windows release green; `git ls-files` shows no key file; the offline key backup location is recorded. Record the results in `validation.md`.

**Checkpoint**: both mobile builds are produced by CI, and Windows releases are independent.

---

## Phase 11: Polish and cross-cutting concerns

- [X] T106 [P] Update `CLAUDE.md`:
  - add `android:dev` and `ios:dev` to Commands, with the toolchain note;
  - add `backup/`, `smoke.rs`, `plugins/native-shell/`, `gen/android/`, `gen/apple/` and the platform config files to Source layout;
  - note that a new command needs `allow-<command>` in both capability files;
  - add the mobile signing secrets to the secrets list.
- [X] T107 [P] Add a test in `tests/unit/i18n/keys.test.ts`, if it is not already covered, that every en key has an ar key and the reverse, including all keys added in this spec (FR-008).
- [X] T108 [P] Search all new and changed text for "sync", "link", "pair" and "device" in `src/i18n/` and `src/components/`. No screen may suggest that sync exists (FR-036).
- [X] T109 Run every gate in `CLAUDE.md` (fmt, clippy and test with and without `--all-features`, the bindings diff, lint, `db:types` and typecheck, and test). Record the real results in `specs/009-mobile-app/validation.md`.
- [ ] T110 (manual) Run quickstart.md §10 (SC-005 cold start of 3 s or less on a mid-range Android phone with the padded database, and the SC-009 size and memory budget) and §11 (SC-006 screenshots against `baseline/`). Record the results in `validation.md`.
- [ ] T111 (manual) Confirm SC-001 on real devices (an Android phone, an iPhone, an Android tablet and an iPad), and complete `validation.md`.

---

## Dependencies and execution order

### Phases

- **Setup (Phase 1)**: T001 comes before T003 and T004. T002 must finish before any Phase 4 change
  lands.
- **Foundational (Phase 2)**: depends on T001, T003 and T004, and blocks every story.
- **US1 (Phase 3)**: after Phase 2.
- **US2 (Phase 4), US3 (Phase 5), US4 (Phase 6), US6 backend (T079–T086)**: these can start together
  after Phase 2.
- **US5 (Phase 7)**: after US4's T065, because the back button must ignore the lock, and after the T044
  dialog changes.
- **US6 frontend (T087–T092)**: after T086.
- **US7 (Phase 9)**: after Phase 2. It is independent of the other stories.
- **US8 (Phase 10)**: after Phase 2. T102 uses the existing repositories only.
- **Polish (Phase 11)**: after all the stories wanted for the release.

### Within each story

- Run each test task and see it fail before its implementation task.
- In the backend, the order is: format, then errors, then auth, then export and restore, then commands,
  then bindings.
- Every new command is followed by regenerating `src/lib/bindings.ts`, in one task.

### Shared-file hot spots (run in sequence)

- `src-tauri/src/lib.rs`, `build.rs` and both capability files: T015, T021, T064, T086, T098.
- `src/lib/backend.ts`: T026, T064, T089, T098.
- `src/App.tsx`: T031, T065, T068, T075.
- `src/pages/settings.tsx`: T058, T076, T090.
- `src/i18n/`: T033, T059, T069, T077, T092. Each adds its own keys; merge in sequence.

## Parallel examples

```text
# Phase 2 tests, together:
T007 commands_acl.rs   T008 shell.rs tests   T009 paths.rs test   T010 cleanup test   T011 backend.test.ts   T012 error-reporting.test.ts

# After Phase 2, four lanes:
Lane A (Rust):      T079 → T080 → T081 → T082 → T083 → T084 → T085 → T086
Lane B (numbers):   T052, T053, T054 → T055 → T056 → T057, T058, T059
Lane C (layout):    T035–T038 → T039 → T040 → T041 → T042, T043 → T044 → T045–T049
Lane D (phone):     T060–T062 → T064 → T065 → T066 → T067 → T068 → T069
```

## Implementation strategy

### MVP (US1 only)

1. Phase 1 and Phase 2.
2. Phase 3 (US1): the app installs, starts offline, keeps data across updates, and warns on an old
   WebView.
3. Stop and validate on one real Android phone and one iPhone (T034).

### Incremental delivery

- US3 (numbers) can be merged for Windows users early, because it is independent of mobile.
- Then US2, then US4 and US5 together (phone behavior and the lock), then US6 (backup).
- US7 and US8 come last, before the first store build.
- Mobile ships only after cutover (constitution Scope and Phases).

### Codex lanes (if used)

- Lanes A–D above use private `CARGO_TARGET_DIR=target-codex-<lane>` directories.
- No network, no git changes, no `tasks.md` edits.
- (main) and (manual) tasks stay with the main session and the maintainer.

## Phase 12: Convergence

- [X] T112 CRITICAL — Make the restore swap in `src-tauri/src/backup/restore.rs` recover a usable file-backed connection if reopening fails. Cover failure after promotion and ensure callers cannot continue against the in-memory placeholder per Constitution V, FR-022 and FR-028 (contradicts)
- [X] T113 CRITICAL — Publish and recover the safety-copy database and metadata as one consistent generation in `src-tauri/src/backup/safety.rs`. Exercise interruption between publication steps and preserve a usable latest copy per Constitution V and FR-037 (contradicts)
- [X] T114 CRITICAL — Localize the shared dialog close label in English and Arabic and use logical positioning for the dialog and its close control per Constitution VII and FR-008 (contradicts)
- [X] T115 Give the shared dialog close target a 44×44 minimum on coarse pointers and keep it below the top safe-area inset. Check narrow portrait and landscape layouts per FR-013–015 (partial)
- [X] T116 Route mobile swipe dismissal through the dirty-form guard and use the existing translated Keep Editing and Discard Changes labels. Verify button, swipe and Android Back dismissal per US4/AC2, FR-021 and T069 (partial)
- [X] T117 Preserve the localized running invoice header and page counts when producing multipage Android invoices. Test long Arabic and English previews against the specified invoice page rules per US7/AC2 and FR-031 (partial)
- [X] T118 Make the one-command iOS development setup reproducible from a clean checkout. Declare the compatible Xcode and simulator runtime setup or make the documented command select an installed compatible runtime, then verify it per US8/AC1 and FR-032 (partial)
- [ ] T119 Complete the linked physical installation, release, safe-area and small-screen checks in T034, T050, T051 and T111 and record results in the existing validation files per SC-001, SC-003 and FR-009–015 (partial)
- [ ] T120 Complete T070, T078, T093 and T094 on physical devices. Record Back and resume checks, lock snapshots and any required snapshot fix, backup provider behavior and any required native fallback, Windows round trips, and interrupted saves and restores per US4/AC1–4, US5, US6, SC-004 and SC-007 (partial)
- [ ] T121 Complete T105 with Windows backend and mobile smoke results, signed artifacts, proof that a mobile CI failure does not affect the Windows release, and the maintainer’s offline key-backup record per SC-002 and FR-032–035 (partial)
- [ ] T122 Complete T096 and T100 with long Arabic and English invoice previews on both phone platforms, PDF sharing, and Windows print parity evidence per US7/AC1–3 and FR-031 (partial)
- [ ] T123 Capture the Windows baseline from the pre-mobile build specified by T002 and complete T110 with Windows comparisons and release-candidate cold-start, download-size and idle-memory measurements per SC-005, SC-006 and SC-009 (partial)

## Phase 13: Convergence

- [X] T124 CRITICAL — Translate the default button labels in `src/components/dialogs/confirm-dialog.tsx` (English `Confirm`/`Cancel`, shown by the backup restore and safety-copy confirmations and by the delete confirmations) and the English `aria-label` and screen-reader text in `src/components/ui/pagination.tsx`, with keys in `en` and `ar` per Constitution VII and FR-008 (contradicts)
- [X] T125 CRITICAL — Replace the physical left/right utilities with logical ones in `src/components/ui/pagination.tsx`, `field.tsx`, `calendar.tsx`, `command.tsx`, `table.tsx`, `select.tsx`, `src/components/debounced-input.tsx` and `src/components/soon.tsx`. All of these predate spec 009 and the change can alter the Arabic layout on Windows, so record it with the maintainer's decision in T126 per Constitution VII and FR-008 (contradicts)
- [ ] T126 Resolve the desktop-visible changes made by T114, T115 and T117: the RTL close-button position and header alignment and the height cap and scrolling in `src/components/ui/dialog.tsx`, and the cell wrapping in `src/styles/print.css`. Either limit them to mobile or record them with the maintainer's approval as accepted Windows changes, with Windows evidence per spec Context, US2/AC7, US7/AC3 and SC-006 (contradicts)
- [ ] T127 Align the iOS job in `.github/workflows/mobile-release.yml` with the signing variables the Tauri CLI reads (`APPLE_API_KEY`, `APPLE_API_ISSUER`, `APPLE_API_KEY_PATH`, `APPLE_DEVELOPMENT_TEAM`, or the `IOS_CERTIFICATE*` and `IOS_MOBILE_PROVISION` set); the CLI does not reference the exported `APP_STORE_CONNECT_*` names and no development team is configured. Confirm with a `workflow_dispatch` run per FR-032 and US8/AC2 (contradicts)
- [X] T128 Give a 44×44 coarse-pointer minimum to `CommandItem` (product and customer picker), `SelectItem`, the calendar day cells and the password inputs in `src/components/settings/backup-section.tsx` per FR-014 and US2/AC4 (partial)
- [X] T129 Recompute the expiry labels in `src/pages/inventory.tsx` when the app resumes on a new day; its `products` query is not refreshed by `use-app-resume.ts` per FR-023 and US4/AC4 (partial)
- [X] T130 Remove, or record the maintainer's reason to keep, the slot, generation and manifest safety-copy compatibility code (with the `supersedes` list and startup cleanup that serve it), which handles layouts no committed build wrote; keep migration from the committed `safety-copy.db` plus `safety-copy.json` layout, and record the final layout in `data-model.md` per plan: Storage and data-model.md "Safety copy" (unrequested)
- [X] T131 Evaluate the background lock before the first render on cold start; `use-lock.ts` checks it in an effect, so content can paint before the lock screen per FR-024 and US5/AC1 (partial)
- [X] T132 Show the unfinished-form message in `src/components/lock-screen.tsx` only when a form is open, not for invoice, details or filter dialogs per FR-025 and US5/AC4 (partial)
- [X] T133 Show row actions once on expanded cards in `src/components/data-table.tsx`; the `id` action column also appears among the secondary fields per US2/AC3 (partial)

## Phase 14: Convergence

- [X] T134 CRITICAL Add the `Loading...` key to `src/i18n/locales/en.ts` and `ar.ts`; `src/components/settings/backup-section.tsx` passes it to `t()` and neither file has it, so Arabic shows English. Add a test that every literal `t()` key exists in both locales, which T107's en/ar comparison cannot catch, per Constitution VII and FR-008 (missing)
- [X] T135 Give the tabs in the sale, purchase and inventory dialogs a 44 px coarse-pointer minimum. They come from `src/components/animate-ui/components/animate/tabs.tsx`, whose list is `h-9`; T046 changed `src/components/ui/tabs.tsx`, which nothing imports. Raise the list height under `pointer-coarse:` so the triggers do not overflow it per FR-014, US2/AC4 and T046 (partial)
- [X] T136 Give a 44×44 coarse-pointer minimum to the colour swatches in `src/components/color-swatch.tsx` (32 px), the clear control in `src/components/date-picker.tsx` (a 16 px icon), the sort headers in `src/components/data-table.tsx` at tablet widths, and the previous, next, month and year controls in `src/components/ui/calendar.tsx` (32 px; they use `buttonVariants`, which carries no minimum). Change coarse pointers only and keep the calendar inside a 360 px dialog per FR-014 and US2/AC4 (partial)
- [X] T137 Recompute the days-left badges in `src/pages/dashboard.tsx` when the app resumes on a new day. They are computed from `Date.now()` during render, and a refetch that returns equal data does not render again. Cover it with a test per FR-023 and US4/AC4 (partial)
- [X] T138 Guard `src/components/dialogs/manage-inventories-dialog.tsx` against losing a typed new name or rename on close, and mark it as a form for the lock screen, or record why its inline edits are not a form per FR-021, FR-025, US4/AC2 and US5/AC4 (partial)

## Phase 15: Convergence

- [X] T139 Keep every week and control of the date picker in `src/components/date-picker.tsx` and `src/components/ui/calendar.tsx` reachable on a phone in landscape (360 px tall). With a coarse pointer a six-week month is 401 px tall (333 px with a mouse), and the popover has no height limit or scrolling. Limit it to the available height and let it scroll, or lay it out more compactly, keeping 44×44 targets and leaving the Windows layout unchanged per FR-013, FR-014, SC-003 and US2/AC4 (partial)

## Phase 16: Convergence

- [X] T140 Make the product, customer and provider picker in `src/components/combobox.tsx` usable on a phone inside the sale, purchase and inventory dialogs. In headless Chrome with touch, a finger drag inside a dialog does not scroll the list (it does outside a dialog), and at 640×360 the 338 px popover opens 157 px above the screen with the search field hidden. On mobile, let the list scroll by touch, cap the popover to the available height with the search field visible, and give the search field (`src/components/ui/command.tsx`, 40 px) a 44 px coarse-pointer minimum. Leave the mouse/Windows layout and behaviour unchanged per FR-013, FR-014, SC-003 and US2/AC1 (partial)
