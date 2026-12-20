# Implementation Plan: Mobile app (run the inventory app on Android and iOS)

**Branch**: `009-mobile-app` | **Date**: 2026-12-13 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/009-mobile-app/spec.md`

## Summary

The same Tauri 2 app, with the same Rust backend, migrations and React frontend, is built for Android
and iOS as well as Windows.

**Backend**
- It compiles for mobile with desktop-only parts behind `cfg(desktop)`. The IPC command list stays
  identical on every platform, so there is one `bindings.ts`.
- On mobile it keeps the database in private storage, excluded from OS backups.

**Frontend**
- It becomes width-responsive below 768 px:
  - a drawer for navigation;
  - card lists;
  - full-screen dialogs that stay usable with the keyboard;
  - 44 pt touch targets on touch screens;
  - safe-area padding.
- It gains phone behavior: the back button, an unsaved-changes guard, a new-day refresh and a background
  lock.

**New features on all platforms**
- `ArithmeticInput` is replaced by a safe parser that accepts Arabic digits and operator keys. It
  reports errors instead of restoring the old value, and Save uses the value on screen.
- A password-encrypted backup with an all-or-nothing restore and one safety copy is added on all
  platforms.

**Native and release**
- One small local native plugin does printing, backup exclusion, sharing and leaving the app.
- A separate CI workflow signs the mobile builds.

## Technical Context

**Language/Version**: Rust stable (edition 2021); TypeScript 7 / React 19 frontend; Kotlin (Android) and
Swift (iOS) only inside the local plugin.

**Primary Dependencies**:
- Kept: Tauri 2.13, rusqlite 0.43 (bundled), tauri-specta, tauri-plugin-dialog, sentry.
- New (justified under Constitution VIII below): `argon2`, `chacha20poly1305` (`stream`), `zeroize`,
  `tauri-plugin-fs` (Rust API only), and the local path crate `tauri-plugin-native-shell`.
- No new npm package.

**Storage**: the SQLite `app.db` in the app data directory, which is private on mobile. Two new files
sit beside it: `safety-copy.db`, which holds its own metadata in a table; `safety-copy.json` exists only for a copy
made by the layout committed at c24370a, until the first access migrates it (data-model.md, Safety copy). The `.imsbackup` file is written wherever the
user saves it.

**Testing**:
- `cargo test`, with and without `--all-features`. New backup and restore tests, fault-injection
  restore stops, and the `smoke::run` host test.
- Vitest for the parser, the input, the hooks, `data-table` card mode and `WindowFrame`.
- Real-device manual checks per quickstart.md.

**Target Platform**: Windows 10/11 x64 (unchanged); Android 10+ (API 29) with Android System WebView
131+; iOS/iPadOS 16.4+.

**Project Type**: a cross-platform app (Tauri desktop and mobile) with one frontend and one backend.

**Performance Goals**:
- Cold start of 3 s or less on a mid-range Android phone with the SC-005 database (clarification 5).
- Smooth scrolling of server-paginated lists.

**Constraints**:
- Offline only, with no network use. Error reporting is off on mobile in this spec, and Android release
  builds drop the `INTERNET` permission (research R1).
- No device permissions (FR-004).
- No `unsafe`, and no unwrap, expect or panic in non-test code.
- Windows screenshots must be unchanged at the default size (SC-006).
- Mobile size and memory are measured, not fixed (SC-009).

**Scale/Scope**:
- 10 pages and about 14 dialogs made responsive.
- 5 `ArithmeticInput` call sites: `sale-dialog`, `purchase-dialog`, `inventory-dialog`,
  `update-payment-dialog` and `pages/settings`.
- About 8 new commands: 5 for backup, plus `print_webview`, `leave_app` and `startup_status`.

## Constitution Check

*GATE: must pass before Phase 0 research. Re-checked after Phase 1 design (result at the end).*

| Principle | Check | Result |
|-----------|-------|--------|
| **Scope and Phases** | Mobile work MUST NOT ship before cutover. This plan builds and tests it. The release workflow produces store artifacts, and submission stays manual and gated on cutover (quickstart §9). | Pass |
| **I. Data Continuity** | No schema change. `_applied_migrations` is kept and travels in the backup, so restored data runs only the missing migrations. Bcrypt hashes travel unchanged, so the same login works (US6-2). Restore takes a safety copy first and never deletes data without one. The Electron adoption code is unchanged on Windows and absent on mobile. | Pass |
| **II. Parity Before Improvement** | The Windows behavior changes are only those the spec lists in Context: number-entry errors, Save while focused, Arabic digits, and backup. The unsaved guard, the lock and the new-day refresh are mobile-only (FR-021, FR-023, FR-024; research R11, R13, R14), so Windows stays unchanged. The old silent-restore bug in `ArithmeticInput` is intentionally not reproduced, as the spec states. | Pass |
| **III. Single IPC Seam** | All native behavior goes through `backend.ts`: platform, back button, leave app, print, startup status and backup. Only `backend.ts` imports `@tauri-apps/api`. The pages are made responsive through their own spec (this one), as III allows after cutover. The Windows layout stays the same at default size. | Pass |
| **IV. Typed IPC** | The new commands return `Result<T, AppError>` with new codes, each translated. `PlatformValue` gains two values, and `bindings.ts` is regenerated. Dates cross as ISO-8601 (`createdAt`). | Pass |
| **V. Transactions and Safe Rust** | Existing writes are already single transactions, and SQLite rolls back an interrupted one (FR-022). Restore follows a rename-based, all-or-nothing order (research R5). No `unsafe`: native work is in Kotlin and Swift. No unwrap, expect or panic. Parameterized SQL (`VACUUM INTO ?`). | Pass |
| **VI. Test-First Parity** | Tests come first for the parser, the backup format, every error code, restore stops and authorization. Rust tests run on real SQLite files built from the real migrations and the golden fixture databases. No existing test is weakened. The SC-002 smoke test has a host twin. | Pass |
| **VII. i18n and RTL** | Every new string exists in en and ar: backup, lock, unsaved, number error, and starting and old-WebView text. The old-WebView text is a fixed bilingual string, because i18n is not loaded yet. Logical properties are used for safe areas, the drawer side and sticky footers. `ArithmeticInput` is kept as the only number input. | Pass |
| **VIII. Lightweight** | Five new Rust crates are justified below. No npm dependency. The Windows budgets are unaffected, because the plugin code is mobile-only and the crypto crates are small. Mobile budgets are set by SC-005 (3 s) and SC-009 (measured). | Pass |
| **IX. Local-First, No Server** | No network code is added. Error reporting is off on mobile (research R1). Backups move through files the user saves. No store service is called at runtime. | Pass |
| **X. User Resolves Conflicts** | Not applicable: no sync. Restore replaces everything, with an explicit confirmation and a safety copy, and never merges. | Pass (n/a) |
| **XI. Trusted Devices Only** | Not applicable: no pairing. The backup carries no device identity (FR-007), so later specs can give each device its own. | Pass (n/a) |
| **Technology Constraints** | Android and iOS are supported targets. The mobile workflow is separate from `release.yml`, so a mobile failure cannot block Windows. Secrets come only from CI. No networking library is chosen yet (later sync specs). | Pass |

### New dependency justification (VIII)

| Crate | Why | Lighter option rejected |
|-------|-----|-------------------------|
| `argon2` | A memory-hard password KDF for the backup password (FR-026). | `pbkdf2`: weaker against GPU guessing. `scrypt`: similar size, but Argon2id is the current recommendation. |
| `chacha20poly1305` (`stream`) | Authenticated, chunked encryption, so a large database never needs to be fully in memory. Tampering is detected. | `age`: an audited format, but a much larger dependency tree (research R4). AES-GCM: no constant-time guarantee without hardware AES on older phones. |
| `zeroize` | Wipes the password and key from memory (FR-006). Already a transitive dependency of the two crates above. | None |
| `tauri-plugin-fs` (Rust API only) | Reads and writes the file the user picked, including Android `content://` URIs from the system dialogs. No WebView permission is granted. | Hand-written Android `ContentResolver` code: more native code for the same result. |
| `tauri-plugin-native-shell` (local path crate) | Print, backup exclusion, share fallback and leaving the app: four small native calls that have no official plugin (research R9). | Several community plugins: not official, each covering one need. |

## Project Structure

### Documentation (this feature)

```text
specs/009-mobile-app/
├── spec.md
├── plan.md               # this file
├── research.md           # R1–R20
├── data-model.md         # backup file, safety copy, lock and number-field states
├── quickstart.md         # setup, dev builds, device checks, measurements
├── contracts/
│   ├── backup-commands.md
│   └── platform-adapter.md
├── baseline/             # Windows screenshots before any UI change (R19)
├── checklists/requirements.md
└── tasks.md              # made by /speckit-tasks
```

### Source code (repository root)

```text
src-tauri/
├── Cargo.toml                 # crate-type; desktop-only target deps; new crates; features mobile-smoke
├── tauri.conf.json            # unchanged for Windows
├── tauri.android.conf.json    # NEW: one main window, minSdk 29
├── tauri.ios.conf.json        # NEW: one main window, iOS 16.4
├── capabilities/
│   ├── main.json              # + "platforms": desktop
│   └── mobile.json            # NEW: same allow-<command> list, no window permissions
├── gen/android/               # NEW (committed): manifest backup rules, adjustResize
├── gen/apple/                 # NEW (committed): Info.plist, deployment target 16.4
├── plugins/native-shell/      # NEW local plugin (Rust + android/ Kotlin + ios/ Swift)
├── src/
│   ├── lib.rs                 # mobile entry point; cfg(desktop) plugins and export; new commands
│   ├── shell.rs               # PlatformValue + Android/Ios; mobile no-op bodies; leave_app, print_webview
│   ├── updater.rs, handover/  # mobile no-op bodies (same signatures)
│   ├── startup/               # mobile DB path; startup_status; *.part cleanup
│   ├── backup/                # NEW: format.rs (header, STREAM), export.rs, restore.rs, safety.rs, commands.rs
│   └── smoke.rs               # NEW: shared smoke run (host test + mobile-smoke feature)
└── tests/
    ├── backup_format.rs       # NEW
    ├── backup_restore.rs      # NEW (fault-injection stops, safety copy, NOT_ADMIN)
    ├── smoke.rs               # NEW
    └── commands_acl.rs        # extended to both capability files

index.html                     # viewport-fit, interactive-widget; inline old-WebView check
src/
├── lib/backend.ts             # isMobilePlatform, onBackButton, leaveApp, printWebview, startupStatus, backup calls
├── lib/arithmetic.ts          # NEW parser
├── lib/print.ts               # mobile branch through the adapter
├── services/backup.ts         # NEW
├── store/settings.store.ts    # lockMinutes
├── store/lock.store.ts        # NEW
├── hooks/                     # NEW: use-back-button, use-app-resume, use-unsaved-guard, use-lock
├── components/ui/arithmetic-input.tsx   # rewritten (R15) + operator key row
├── components/ui/dialog.tsx   # full-screen below md, sticky footer, safe areas
├── components/data-table.tsx  # card mode below md
├── components/sidenav.tsx, layout.tsx   # drawer below md
├── components/window-frame.tsx          # frameless on mobile
├── components/lock-screen.tsx           # NEW
├── components/settings/backup-section.tsx   # NEW
├── pages/signup.tsx           # "Restore from a backup" on fresh install
├── pages/settings.tsx         # backup section, lock time (mobile)
├── i18n/{en,ar}               # new keys
└── styles/                    # safe-area helpers; pointer-coarse sizes
tests/unit/                    # parser, input, hooks, data-table, window-frame, backup section
scripts/pad-db.ts              # NEW: pads a scratch database copy to the SC-005 minimum
.github/workflows/mobile-release.yml   # NEW, separate from release.yml
```

**Structure decision**: the existing single repository layout is kept: `src-tauri/` for the backend,
`src/` for the frontend, `tests/` for frontend tests. The only new top-level items are the generated
mobile projects under `src-tauri/gen/` and the local plugin under `src-tauri/plugins/`.

## Phasing (for /speckit-tasks)

1. **Setup** (main session, needs network):
   - the toolchains (R20);
   - `tauri android init` and `tauri ios init`;
   - the Windows baseline screenshots (R19) before any UI change.
2. **Foundation**:
   - the crate builds for mobile (R1), with config and capabilities (R2);
   - the mobile DB path and backup exclusion (R3);
   - the startup status;
   - the platform value and the frameless window on mobile;
   - the spikes S1–S6, each with its fallback decided.
3. **US1** install and start, plus the old-WebView check (R12).
4. **US3** number entry (R15). It is independent, and can run alongside US2.
5. **US2** small screens (R16).
6. **US4** back button, unsaved guard and new-day refresh (R10, R11, R13).
7. **US5** lock (R14).
8. **US6** backup and restore (R4–R7). The backend lane can start right after the foundation.
9. **US7** print and share (R8, R9).
10. **US8** build and release (R17), and the smoke test (R18).
11. **Polish**:
    - CLAUDE.md commands and layout;
    - en/ar completeness;
    - validation.md with real results only.

## Risks

| Risk | Mitigation |
|------|------------|
| A device-only behavior differs from research (S1–S6) | Each spike has a named fallback that needs no spec change. |
| Some phones still run Android WebView older than 131 | A clear message (FR-009). The minimum is documented in the store listing. |
| iOS save dialog support (S2) | The share-screen fallback is allowed by the spec. |
| Restore on a nearly full phone | Steps 1–4 fail before anything is replaced, with `RESTORE_FAILED`. |
| A Windows screenshot drift from responsive classes | All new layout classes are below `md` or `pointer-coarse`. Baseline comparison (SC-006). |

## Complexity Tracking

No constitution violations to justify.

**Post-design re-check**: research, the data model and the contracts keep every row of the Constitution
Check at Pass. No new principle conflict was found.
