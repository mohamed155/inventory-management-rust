# Implementation Plan: Release and cutover (signed updates, error reporting, installer, moving Electron users)

**Branch**: `007-release-cutover` | **Date**: 2026-12-12 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/007-release-cutover/spec.md`

## Summary

Make the new app shippable, and build the one release of the current app that moves users to it.

- **Updates** (US4): `tauri-plugin-updater`, driven from Rust behind the four existing adapter methods,
  plus a typed `update-error` event.
  - It checks at startup and then every 6 hours (D1), and downloads only when the user clicks.
  - Updates are minisign-signed and verified before install (D5).
  - A failed download or install shows a translated error and resets the button (D2) (R7).
- **Error reporting** (US6): `sentry` (Rust) and the existing `@sentry/react`.
  - Each event is rebuilt from an allowlist: version, OS, error code and stack. Nothing else is sent
    (R8).
  - Every `ErrorCode` is classified as reported or expected by an exhaustive `match`.
  - Reporting is off in development and when no address was given at build time.
- **Installer** (US5): NSIS, per machine, English and Arabic, not code-signed, with the WebView2
  bootstrapper.
  - The main binary is renamed `inventory-management.exe`.
  - A pre-install hook puts the new app in its own folder when the current app occupies the chosen one
    (R1, R12).
- **Living with the old app** (US3):
  - Before opening the database, the startup thread waits up to 5 s for the current app to close, then
    shows a bilingual Retry/Quit dialog (R3, A1).
  - After the first successful sign-in, the new app offers once to remove the current app. It uses
    its quiet uninstaller with administrator rights, and restores the shortcuts that uninstaller
    deletes (R1, R2).
- **Preferences hand-over** (US1): a validated, two-phase import of `preferences-export.json`. It is
  recorded in `handover-state.json` next to `app.db`, so it runs at most once (R10). The database
  folder choice prefers the folder the bridge release actually used (R9).
- **Publishing** (US7): `release.yml` on version tags runs the CI gates, refuses to build without the
  signing key, checks the 20 MB budget, and publishes a pre-release to the new repository. The
  maintainer promotes it after testing (R11).
- **Bridge release** (US1, US2): version 2.3.0 of the current app, on branch `bridge-release` in a
  separate worktree of its repository, created from `v2.2.1`.
  - It adds a move screen, the move steps (export, download, pinned SHA-256 check, close, elevated
    install, result check, re-open on failure) and the "you've moved" screen.
  - Its publish workflow becomes manual only (R5, R6, R11; contracts/bridge-release.md).

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in specs 1–6. For the bridge
release: TypeScript on Electron 43 (the current app's stack, unchanged).

**Primary Dependencies**: two new crates, both justified under Principle VIII.

| Dependency | Why | Size and alternatives |
|------------|-----|-----------------------|
| `tauri-plugin-updater = "=2.14.1"` | Signed updates are required by the constitution (Native features); it is an official plugin. | Brings `reqwest 0.13`/`rustls` and `minisign-verify`. Rolling our own download and minisign check would be more code and less reviewed. |
| `sentry = "=0.49.6"` (`default-features = false`; `backtrace`, `contexts`, `panic`, `reqwest`, `rustls`) | The constitution names Sentry for Rust. | Shares `reqwest 0.13` with the updater. Defaults off avoids `debug-images`, logs, metrics and release-health. |

- No new npm packages (`@sentry/react` is already present); no `tauri-plugin-process` (R7).
- Process, registry, elevation and shortcut work uses `tasklist`, `reg`, PowerShell and
  `std::process::Command`. There is no `unsafe` code and no `windows-sys` (Principle V).
- The bridge release adds no dependencies: it uses Node `https`, `crypto` and `child_process`, and
  Windows PowerShell for the elevated, waited-for install (R5).

**Storage**: `app.db` is unchanged; no migration. Two new JSON files sit next to it,
`preferences-export.json` (written by the bridge release) and `handover-state.json` (written by the
new app) (data-model.md).

**Testing**:

- `cargo test`:
  - the preferences parser and the per-field fallback for every field (FR-004);
  - the import-once and offer-once state, including the two-phase confirmation;
  - database folder choice (R9);
  - `tasklist` CSV and `reg query` output parsing, including localized "no tasks" lines;
  - the update state machine against a fake update source: no download on check; errors reset to
    `available`; checks skipped while downloading; late-subscriber status;
  - `is_reported` exhaustiveness;
  - the event allowlist with SC-005's sample data (0 matches);
  - the user-profile path rewriting.
- `vitest`:
  - the sidebar returns to "Download update" on `update-error` (D2);
  - the adapter's update methods, with status replay for late subscribers;
  - `beforeSend` produces the allowlisted event only, with no PII;
  - imported preferences are applied before the first render, then confirmed;
  - the removal dialog appears only when `installed && !offerAnswered`, and handles all four results.
- Bridge release (its own vitest):
  - the export holds exactly the allowed fields and never `user`;
  - the launch decision (moved, failed, normal);
  - the hash and size check;
  - the install-result decision from the registry version;
  - English and Arabic keys for every new text.
- Manual (Windows 10 and 11): quickstart §1–§5. Records go in `validation.md`.

**Target Platform**: Windows 10/11 x64 (primary). Linux and macOS are out of scope (spec).

**Project Type**: desktop app (Tauri 2 + React), plus a maintenance release of an Electron app.

**Performance Goals**:

- installer ≤ 20 MB;
- cold start ≤ 2 s to an interactive sign-in screen;
- idle memory below the 2.2.1 baseline (SC-006);
- the old-app check adds about 0.1–0.3 s on the startup thread, and the update check runs after the
  window is shown.

**Constraints**:

- Do not commit secrets (keys, DSNs).
- Do not touch the current app's repository outside its `bridge-release` worktree.
- Do not push.
- Do not open the user's `dev.db` or `app.db.adopted`.

**Scale/Scope**: about 10 Rust files (3 new modules), about 8 frontend files, 2 workflows, the Tauri
config, and about 10 files in the bridge release.

## Constitution Check

*GATE: checked before Phase 0 research and again after Phase 1 design.*

| Principle | How this plan complies | Status |
|-----------|------------------------|--------|
| **I. Data Continuity** | No schema change or migration. The adoption is spec 1's (backup first). Neither uninstaller nor the removal offer deletes `app.db`, backups or the preferences file: `--delete-app-data` is never passed (R1). The original database stays usable by the current app (FR-009a, rollback). The folder choice follows the folder the current app really uses (R9), confirmed on a real 2.2.1 install before release. | ✅ |
| **II. Parity before improvement** | The bridge release changes nothing else (FR-003). Intentional changes D1–D5 are named in the spec, with reasons. | ✅ |
| **III. Single IPC seam** | Updates, the import, old-app status and removal pass only through `backend.ts`. The update methods keep their names; one event is added (FR-001). The updater runs in Rust, with no frontend Tauri plugin. | ✅ |
| **IV. Typed contract** | New commands, result types and event payloads are generated by tauri-specta (contracts/ipc-commands.md). No raw error text reaches the UI. | ✅ |
| **V. Transactional integrity, safe Rust** | No database writes in this spec except spec 1's adoption. No `unwrap`/`expect`/`panic!` on fallible paths. No `unsafe`: OS work goes through `std::process::Command`. | ✅ |
| **VI. Test-first parity** | The current app has no tests in these areas to translate. Every new rule has a failing test first (Testing above). Manual steps cover what only Windows can show. | ✅ |
| **VII. i18n and RTL** | Every new text is in en and ar, in both apps; the bridge screens are right-to-left in Arabic. The native startup dialog is bilingual because the language is not known yet (A1). No physical left/right classes. | ✅ |
| **VIII. Lightweight** | Two justified crates sharing one HTTP stack; no sidecar. The 20 MB budget is enforced in CI; the start-time and memory budgets are measured (SC-006). | ✅ |
| **Technology constraints** | `tauri-plugin-updater` with signed artifacts, Sentry for Rust plus `@sentry/react`, and NSIS, as listed. Keys and DSNs come only from CI secrets. | ✅ |
| **Migration & Release** | The bridge release ships before general release (rollout order). The adoption backup is kept. Product name and app ID are unchanged. The install folder differs only while the current app occupies it (see Complexity Tracking). The cutover gate: all parity tests pass, and the hand-over has been tested on a copy of a real production-sized database (quickstart §3). | ✅ with one recorded deviation |

**Post-design re-check**: unchanged. The design adds no `unsafe`, no schema change and no unlisted
dependency.

## Spec amendments

| ID | Spec text | Plan | Why |
|----|-----------|------|-----|
| A1 | US3/AC1: the close-the-old-app prompt is "in the selected language". | Native dialog in English and Arabic together. | It appears before the interface, and so before the language is known (on the move's first launch, before the import). Spec 1's startup error does the same (R4). |
| A2 | Assumption: the new app installs "in its own folder by default". | `C:\Program Files\Inventory Management\` when free; `…\Inventory Management App\` when the current app is there. | The current app's uninstaller deletes its whole folder (R1). |
| A3 | US3/AC5: removal "if the user accepts". | A cancelled administrator prompt or a failed uninstall is not an answer: a message says the app was not removed, and the offer returns at the next sign-in. | The user agreed but nothing happened; asking again is the safe default. |
| A4 | US7: publishing "under that version". | Every tagged build is published as a pre-release; the maintainer promotes it after testing. | The tested bytes become the shipped bytes, and the bridge release's pinned hash stays valid (R6, R11). |

## Project Structure

### Documentation (this feature)

```text
specs/007-release-cutover/
├── plan.md                  # this file
├── research.md              # R1–R13
├── data-model.md            # preferences file, hand-over state, update states, bridge target
├── quickstart.md            # automated checks, maintainer set-up, Windows scenarios
├── contracts/
│   ├── ipc-commands.md      # new app: commands, events, texts
│   └── bridge-release.md    # bridge release: launch decision, IPC, files, screens, publishing
├── checklists/requirements.md
└── tasks.md                 # /speckit-tasks
```

### Source Code

```text
src-tauri/
├── Cargo.toml                       # + tauri-plugin-updater, sentry
├── tauri.conf.json                  # mainBinaryName, nsis (perMachine, languages, hooks), updater pubkey/endpoint, createUpdaterArtifacts
├── windows/nsis-hooks.nsh           # NSIS_HOOK_PREINSTALL: own folder when the current app is there (R1)
├── build.rs                         # + new commands in AppManifest
├── capabilities/main.json           # + allow-<command> for new commands
└── src/
    ├── lib.rs                       # sentry init first; updater plugin; new commands and events
    ├── error.rs                     # ErrorCode::is_reported (exhaustive)
    ├── reporting.rs                 # sentry init, allowlist before_send, path rewriting, capture helpers
    ├── updater.rs                   # state machine, 6-hour schedule, commands, events
    ├── handover/
    │   ├── mod.rs                   # handover-state.json read/write (atomic)
    │   ├── preferences.rs           # PreferencesExport parsing and per-field validation; import commands
    │   └── old_app.rs               # tasklist check, uninstall entry, removal, shortcut restore, commands
    └── startup/
        ├── paths.rs                 # folder choice R9
        └── mod.rs                   # old-app wait/dialog before the database is opened
src/
├── main.tsx                         # sentry allowlist + sendDefaultPii false; await preferences import before render
├── lib/backend.ts                   # update methods, onUpdateError, import, old-app methods
├── lib/error-reporting.ts           # beforeSend allowlist (frontend)
├── components/sidenav.tsx           # update-error toast and reset
├── components/dialogs/old-app-removal-dialog.tsx
└── i18n/locales/{en,ar}.ts          # + 8 keys
.github/workflows/
├── ci.yml                           # + workflow_call
└── release.yml                      # tag → gates → key check → build/sign → size check → pre-release
tests/unit/...                       # frontend tests listed above
src-tauri/tests/...                  # handover, updater, reporting, old_app tests

# Current app's repository, worktree on branch bridge-release (from v2.2.1), outside this repository
src/electron.ts                      # launch decision; move steps; elevated install via PowerShell; result check
src/preload.ts                       # startMove, onMoveProgress, onMoveFailed, openNewApp, useOldAppAnyway
src/bridge/{target.ts,move.ts,detect.ts,export.ts}
src/components/bridge/{move-dialog.tsx,moved-screen.tsx}
src/i18n/locales/{en,ar}.ts
tests/unit/bridge/*.test.ts
package.json (2.3.0), .github/workflows/publish.yml (workflow_dispatch), README.md
```

**Structure Decision**: the new app keeps the layout of specs 1–6. Hand-over logic gets its own
`handover/` module because it serves startup, the frontend and the old app together. The bridge
release lives only in the current app's repository, on its own branch and worktree (R11).

## Complexity Tracking

| Deviation | Why needed | Simpler alternative rejected because |
|-----------|------------|--------------------------------------|
| Install location differs from the current app's when the current app occupies `C:\Program Files\Inventory Management\` (Migration & Release: "install location MUST stay consistent… where Tauri allows it"). | The current app's uninstaller removes its whole folder (`RMDir /r`). Sharing the folder would delete the new app when the user accepts the removal offer (FR-010). | Same folder: breaks FR-010 and FR-012's intent. Renaming the product: breaks the identity rule more visibly. A full custom NSIS template: same result, but needs re-syncing on every Tauri upgrade (kept as the fallback). |
