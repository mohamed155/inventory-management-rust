# Research: Release and cutover

All facts below were read from the current app's repository (read-only), its installed
`node_modules` (electron-builder 26, electron-updater 6), the cached Tauri crates, and the Tauri
bundler's NSIS template. Items marked **verify** must be confirmed on a real Windows machine; each has
a quickstart step.

## R1. Where the two apps install, and why the new app needs its own folder

- **Current app**: electron-builder per-machine installs to `$PROGRAMFILES64\<productFilename>`, that
  is `C:\Program Files\Inventory Management\`, unless the user picked another folder. Its main exe is
  `Inventory Management.exe`. Its uninstall entry is
  `HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\fc82edd6-7b54-5f8e-8608-0a18c69841f7`
  (UUID v5 of the app ID `com.mohamed155.inventorymanagement` in electron-builder's namespace
  `50e065bc-3134-11e6-9bab-38c9862bdaf3`). It has `UninstallString` and `QuietUninstallString`
  (`"…\Uninstall Inventory Management.exe" /allusers /S`). Every version with this app ID uses the
  same key.
- **Its uninstaller** removes the whole install folder (`RMDir /r $INSTDIR`). It also deletes the
  desktop and Start-menu shortcuts named `Inventory Management.lnk`, unless its "keep shortcuts" flag
  is set. It deletes `%APPDATA%\Inventory Management` and `%APPDATA%\inventory-management` only when
  given `--delete-app-data` (or built with `deleteAppDataOnUninstall`, which is off).
- **New app**: the Tauri NSIS template installs per machine to `$PROGRAMFILES64\${PRODUCTNAME}`, the
  same `C:\Program Files\Inventory Management\`. Its uninstall entry is
  `…\Uninstall\Inventory Management`, so the two entries never collide. Its uninstaller removes only
  its own files. Its "delete app data" box removes `%APPDATA%\com.mohamed155.inventorymanagement` and
  `%LOCALAPPDATA%\com.mohamed155.inventorymanagement`, which hold the WebView2 storage. It never
  touches the current app's folders.
- **Decision**:
  - Main binary: the new app's main binary is named `inventory-management.exe` (Tauri
    `mainBinaryName`), so no file and no process name is shared with the current app.
  - Install folder: an NSIS `NSIS_HOOK_PREINSTALL` hook sends the new app to a folder of its own when
    the chosen folder holds `Uninstall Inventory Management.exe`. It does this by appending ` App` to
    the folder (`C:\Program Files\Inventory Management App\`) and calling `SetOutPath` again. In the
    template, the hook runs after the first `SetOutPath $INSTDIR` and before any `File` copy, the
    running-app check and every registry write, so all of them use the new folder. Updates then
    reuse it through the template's "previous install location". A fresh install with no current app
    keeps `C:\Program Files\Inventory Management\`.
- **Rationale**: the current app's uninstaller deletes its whole folder. If both apps shared one
  folder, accepting the removal offer (FR-010) would delete the new app.
- **Alternatives considered**:
  - A custom copy of the whole NSIS template: works, but has to be re-synced on every Tauri upgrade.
    It is the fallback if the hook fails quickstart §2.3.
  - Sharing the folder with disjoint file names: rejected because of `RMDir /r`.
- **Verify**: on a machine with 2.2.1 in the default folder, the new app lands in `…\Inventory
  Management App\`, and its uninstall entry points there.

## R2. Shortcuts

- The new app's installer creates `Inventory Management.lnk` in the all-users Start menu always, and
  on the desktop in passive mode. These overwrite the current app's links of the same name, so after
  the move the familiar icons open the new app.
- Removing the current app deletes those same links (R1). The all-users Start menu
  (`C:\ProgramData\Microsoft\Windows\Start Menu\Programs`) and the public desktop are writable only
  with administrator rights. Also, an NSIS uninstaller usually copies itself to `%TEMP%` and
  re-launches from there, so the process first started exits almost at once.
- **Decision**: the removal is **one** elevated PowerShell script (one administrator prompt, through the
  R5 mechanism). The script:
  1. runs the current app's `QuietUninstallString`;
  2. polls until the uninstall entry `…\Uninstall\fc82edd6-7b54-5f8e-8608-0a18c69841f7` is gone (both
     registry views, every 500 ms, for up to 2 minutes);
  3. re-creates `Inventory Management.lnk` in both places with `WScript.Shell`, pointing at the new
     app's exe;
  4. exits with `0` (removed), `2` (the entry is still there at the timeout, so failed), or `3` (the
     shortcuts could not be written, reported as failed). A declined prompt gives `1223` (cancelled).

  The result comes from that exit code only.
- **Alternative considered**: the uninstaller's "keep shortcuts" flag. It was rejected because the flag
  is not documented, and the restore step is needed anyway if a user removes the old app by hand.

## R3. Detecting the other app (FR-009, FR-009a)

- A process name is a reliable signal once the binaries have different names (R1). The current app
  runs as several `Inventory Management.exe` processes (any version, any folder). The new app runs as
  `inventory-management.exe`.
- **Decision**: each app asks Windows for processes with the other app's image name, filtered to the
  current user: `tasklist /FI "IMAGENAME eq <name>" /FI "USERNAME eq <domain>\<user>" /FO CSV /NH`.
  Any CSV row means the other app is running. Lines that are not CSV rows are ignored, including the
  localized "no tasks" message. Both apps run it hidden, with `CREATE_NO_WINDOW` from Rust and
  `windowsHide` from Node.
- **New app at startup**: the check runs on the startup thread, before the database is opened.
  - While the current app is running, it re-checks every 500 ms for up to 5 s, behind the splash
    screen. This lets the bridge release exit after starting the installer (R5).
  - If the current app is still running after that, it shows a native dialog with Retry and Quit,
    and checks again on Retry.
- **Bridge release**: before "Use the old app anyway", it runs the same check for
  `inventory-management.exe`.
- **Rationale**:
  - No new crate and no `unsafe` code (Principle V); `tasklist` ships with every Windows edition.
  - The cost is about 0.1–0.3 s on the startup thread, measured in SC-006.
- **Alternatives considered**:
  - `sysinfo`: a new crate, not needed once the names differ.
  - `windows-sys` process APIs: `unsafe`.
  - A lock file next to `app.db`: Node on Windows cannot open a file without sharing, and a stale file
    after a crash would block users.
  - The single-instance mutex name: reading it from Node needs native code.

## R4. The dialog language before the interface loads (spec amendment A1)

- US3/AC1 asks for the "close the old app" prompt "in the selected language". The prompt appears on the
  startup thread, before the web interface (which holds the language) is loaded. On the move's first
  launch, the preferences have not even been imported yet.
- **Decision**: the prompt is a native dialog showing English and Arabic together. Spec 1's startup
  error does the same (its clarification), and Constitution VII asks native surfaces to follow the
  language "where the platform allows it". This is recorded as amendment A1.

## R5. Running the installer from the bridge release, and coming back on failure (FR-006, FR-007)

- Node's `child_process.spawn` cannot start an exe that requires administrator rights.
  electron-updater uses the bundled `elevate.exe`, but it never waits for the installer (the app quits
  straight away). Whether `elevate.exe` can wait, and report a declined prompt, could not be checked
  here (the binary is not in the local cache).
- **Decision**: one mechanism for both apps. A hidden, non-elevated Windows PowerShell 5.1 process
  runs `Start-Process -FilePath <exe> -ArgumentList … -Verb RunAs -Wait -PassThru` and exits with:
  - the child's exit code when it ran;
  - a fixed code `1223` when the administrator prompt is declined (`Start-Process` throws).

  The caller waits for PowerShell (Node `child_process.spawn` with `windowsHide`; Rust
  `std::process::Command` with `CREATE_NO_WINDOW`). The script is passed with `-EncodedCommand`, so
  quoting and execution policy do not interfere.
- **Decision**: the bridge release runs these steps in its main process.
  1. **Export**: the move screen reads the three stored values and sends them over IPC. The main
     process writes the preferences file with a temp file and a rename.
  2. **Download**: it downloads the pinned installer (R6) to `%TEMP%\inventory-management-move\`. It
     first checks free disk space against the pinned size, and shows progress.
  3. **Verify**: it checks the pinned size and SHA-256 (R6). On a mismatch it deletes the file and
     stops.
  4. **Close**: it closes every window and disconnects the database client, so `app.db` is no longer in
     use. The main process stays alive without windows. Today the main window's `close` handler calls
     `app.quit()`, and Electron also quits when the last window closes. During the move, both are
     suppressed by a "moving" flag, which a `window-all-closed` handler and the `close` handler check;
     otherwise the "re-open on failure" step could never run.
  5. **Install**: it runs the installer with `/P /R` through the PowerShell step above, and waits.
     `/P` is passive mode, with progress and no questions. `/R` starts the new app when the install
     succeeds.
  6. **Check the result**: success means the new app's uninstall entry `…\Uninstall\Inventory
     Management` reports `DisplayVersion` equal to the pinned version, read after PowerShell has
     exited. A declined prompt (1223) is `cancelled`; any other outcome without the version is
     `failed`. On success, the bridge release exits at once, well within the new app's 5-second wait
     (R3). On failure, cancel, or a declined administrator prompt, it re-opens its window with
     `?move=failed`. That shows the translated "the move did not
     finish" message, and the app works normally.
- Each failure before step 4 leaves the app open and unchanged. A failure at steps 5–6 re-opens it
  (US1/AC3, SC-002).
- **Alternatives considered**:
  - `elevate.exe`: its wait and cancel behavior is unverified (see above).
  - Exiting first and letting a detached script relaunch the app on failure: more moving parts, and
    harder to test.
  - Starting the installer through the shell without waiting: cannot detect a cancel.
- **Verify** (quickstart §3): a cancelled administrator prompt, a cancelled installer, and an
  installer failure each re-open the current app. The new app's 5-second grace (R3) covers the moment
  the bridge release is still exiting.

## R6. Installer integrity in the bridge release (FR-006)

- **Decision**: the bridge release is built after the new app's pre-release has been tested (rollout
  step 2). It pins that exact installer: version, URL, byte size and SHA-256, in one committed file,
  `src/bridge/target.ts` in the bridge branch. It downloads over HTTPS from the new repository's
  release and accepts only a file whose size and SHA-256 match.
- **Rationale**: the bytes the maintainer tested are the bytes users run. Node's `crypto` already
  computes SHA-256, so no new dependency is needed.
- **Alternative considered**: checking the updater's minisign signature in Node. It needs a minisign
  verifier in the bridge release, and pinning is strictly stronger for a single, known file.

## R7. Updates of the new app (FR-015–FR-018)

- **Decision**: use `tauri-plugin-updater` (2.14.1, official, requires `tauri ^2.12`) from Rust only,
  behind the four existing adapter methods and one new typed event (contracts/ipc-commands.md). No
  npm updater plugin is added, which keeps Principle III's single seam.
  - **States**: idle → available → downloading → downloaded.
  - **Checks**: one at startup, then every 6 hours, on a background thread started after the main
    window is shown, so cold start is not delayed. A check is skipped while a download is running or
    finished.
  - **Failures**: a failed check is silent and only logged. A failed download, verification or install
    emits `update-error` with its stage and returns the state to "available" (D2).
  - **Late listeners**: `get_update_status` lets the sidebar recover a state announced before it
    subscribed.
- **Signing**: generate a minisign key pair with `tauri signer generate`. The public key is committed
  in `tauri.conf.json`, which is allowed. The private key and its password live only in CI secrets
  `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, with an offline backup
  (FR-018). Set `bundle.createUpdaterArtifacts: true`; the setup exe is the update artifact, with its
  `.sig`.
- **Endpoint**: `https://github.com/<owner>/<new-repo>/releases/latest/download/latest.json`.
  GitHub's "latest" never points at a pre-release, which covers US7/AC4.
- **Install on Windows**: the plugin runs the NSIS installer in passive mode and exits the app.
  **Checked in T039** (`tauri-plugin-updater` 2.14.1, `src/updater.rs` and `src/config.rs`): in passive
  mode with the default `restart_after_install = true` it passes `/P /UPDATE /R /ARGS ...`, so the
  app restarts and no `installerArgs` override is needed. The real restart is still checked on
  Windows (quickstart §4). A per-machine install shows an administrator prompt on every update; this
  is expected.
- **Development builds**: debug builds never check, so `bun run tauri dev` stays offline.
- **Alternative considered**: `@tauri-apps/plugin-updater` from the frontend. It would bypass the
  typed seam and put the 6-hour schedule in UI code.
- `tauri-plugin-process` is not needed: the updater exits the app itself, and the installer
  restarts it.

## R8. Error reporting (FR-021–FR-024, SC-005)

- **Crates**: `sentry` 0.49.6 with `default-features = false`, features `backtrace`, `contexts`,
  `panic`, `reqwest` and `rustls`. Its `reqwest ^0.13` is the version the updater already brings, so
  the HTTP stack is shared (Principle VIII). The frontend keeps the existing `@sentry/react`.
- **Addresses**: `SENTRY_DSN` is read at compile time with `option_env!`, and `VITE_SENTRY_DSN` at
  frontend build time. Both come from CI secrets and are never committed. With no address, or in a
  debug or development build, nothing is initialized and nothing is sent.
- **Privacy by allowlist, not scrubbing**: in both runtimes, `before_send` builds a new event that
  keeps only:
  - the event id, timestamp and level;
  - the release (app version) and environment;
  - the OS name and version;
  - the tag `error_code`;
  - the exception type and a fixed value (the error code, or `panic`);
  - stack frames (function, module, line, `in_app`), with file paths rewritten so `C:\Users\<name>\`
    becomes `C:\Users\<user>\`.

  Everything else is dropped: breadcrumbs, `user`, `request`, `extra`, `server_name` (the computer's
  name), `device`, messages, `AppError.detail` and panic payloads. The frontend also sets
  `sendDefaultPii: false` (D3) and `maxBreadcrumbs: 0`.
- **What is reported**:
  - every `ErrorCode` is classified by an exhaustive `match` (`is_reported`), so a new code cannot be
    added without a decision:
    - reported: `Database`, `Internal`, `DbBusy`;
    - expected, never reported: all the others (business rules, validation, `NotFound`,
      `NotImplemented`, `InvalidDashboardSetting`);
  - backend: panics, and startup failures (adoption, migration, preferences import);
  - frontend: render crashes and unhandled errors that do not carry a backend error code (backend
    codes are reported once, by the backend);
  - update checks, offline errors and update download failures are expected and are not reported.
- **Not blocking**: the transport sends from a background thread with a bounded queue. Shutdown
  flushes for at most 2 seconds.

## R9. Database folder (FR-011)

- The current app opens `app.getPath('userData')\app.db`. electron-builder's uninstaller treats both
  `%APPDATA%\Inventory Management` and `%APPDATA%\inventory-management` as possible app-data folders,
  so the name cannot be settled from the code.
- **Decision**: the new app chooses the folder in this order:
  1. the one holding `app.db.adopted` (already adopted; spec 1's marker);
  2. the one holding the preferences file. The bridge release writes it to the folder it really uses;
  3. `inventory-management`, then `Inventory Management`, whichever holds `app.db`;
  4. for a fresh install, `inventory-management`.

  Step 3's order and step 4 follow the user's stated folder. Both MUST be confirmed on a real 2.2.1
  install before release (quickstart §1). This replaces spec 1's order, which tries `Inventory
  Management` first, and spec 1's FR text is corrected in the same change (FR-011).

## R10. Preferences hand-over

- The current app stores Zustand records in `localStorage`: `lang` → `{state:{lang}}`,
  `app-settings` → `{state:{primaryColor, currency, dateFormat, expiryWarningDays, lowStockThreshold,
  purchaseSaleEditMode}}`, and `inventory` → `{state:{activeInventoryId}}`. `user` holds the session
  and is never read.
- **Decision**: a two-phase import (data-model.md).
  1. At first launch, the backend reads and validates the file field by field, and returns the result
     once.
  2. The frontend applies the values to its stores before the first render, then confirms.
  3. The confirmation writes `handover-state.json` next to `app.db`.

  The record lives next to `app.db`, not in WebView2 storage, so a reinstall, a repair, or the "delete
  app data" box never triggers a second import (FR-005).
- A missing or unreadable file, or an unsupported format version, is recorded at once. An unreadable
  file and an adoption failure are reported (FR-023).

## R11. Releases and the bridge release's repository (FR-013, FR-025, FR-026)

- **New repository**: proposed name `inventory-management-desktop`, under the same owner as the
  current one; the maintainer creates it. The name appears in exactly two places: the updater endpoint
  in `tauri.conf.json`, and the bridge release's `target.ts`. Its existing `ci.yml` becomes reusable
  (`workflow_call`).
- **Release workflow**: a new `release.yml`.
  - It runs on `v*` tags and runs `ci.yml`'s gates first.
  - It refuses to build when `TAURI_SIGNING_PRIVATE_KEY` is empty.
  - It builds and signs with the official `tauri-apps/tauri-action`, which also writes `latest.json`.
  - It always publishes as a **pre-release**. The maintainer promotes it to a normal release after
    testing, which keeps the tested bytes identical to the shipped bytes (rollout steps 1 and 3).
- **Bridge release**:
  - It is built on the branch `bridge-release` of the current app's repository. That branch is
    created as a separate `git worktree` from tag `v2.2.1`, because the main working tree is on
    another branch with uncommitted work, and nothing there may be switched, stashed or touched.
  - Version: `2.3.0`.
  - Its `publish.yml` changes from "every push to `master`" to manual (`workflow_dispatch`) only. The
    maintainer publishes the bridge release once, and nothing else is published there by accident
    afterwards (FR-013).
  - Its README points to the new download.
  - Nothing is pushed by the agent.
- **Rationale**: tags plus manual promotion are deliberate, gated and reversible (D4).

## R12. Installer settings (FR-020)

- **Settings**: `bundle.windows.nsis.installMode: "perMachine"`, `languages: ["English", "Arabic"]`,
  and `webviewInstallMode: downloadBootstrapper` (the default). This fetches and installs WebView2
  only when it is missing, and adds no size. The offline WebView2 installer would add over 100 MB.
- **No code signing** (FR-019). The bridge release's move screen explains the SmartScreen "Windows
  protected your PC" screen: choose "More info", then "Run anyway". SmartScreen applies only to files
  carrying the downloaded-from-internet mark. The bridge release downloads with Node, which does not
  add that mark, so movers may not see the warning at all. Users who download from the browser will.
  **Verify** both cases (quickstart §2).
- **Size**: the 20 MB budget is checked on every release build in `release.yml`, which fails if the
  setup exe is larger.

## R13. Tests (Principle VI)

- The current app has no tests for updates, packaging or error reporting, so there is nothing to
  translate. New behavior is tested first:
  - **Rust**:
    - preferences parsing and per-field fallback;
    - hand-over state and the import-once rule;
    - folder choice (R9);
    - `tasklist` and `reg query` output parsing;
    - the update state machine, with a fake update source;
    - `is_reported` coverage;
    - the event allowlist, with SC-005's sample data.
  - **Frontend**:
    - the update error resetting the button (D2);
    - the adapter's update events and status replay;
    - the `beforeSend` allowlist;
    - applying imported preferences before render;
    - the removal-offer dialog.
  - **Bridge release** (the current app's own vitest setup):
    - the preferences export, including that no session is written;
    - the moved-marker check;
    - the hash check;
    - the install-result decision;
    - English and Arabic keys.
- The end-to-end move, interruptions, SmartScreen, real install folders and the real update are
  checked by hand on Windows 10 and 11 (quickstart; SC-001–SC-007).
