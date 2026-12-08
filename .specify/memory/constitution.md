<!--
Sync Impact Report
- Version change: (unversioned template) → 1.0.0
- Modified principles: template placeholders replaced by
  I. Data Continuity (NON-NEGOTIABLE)
  II. Behavioral Parity Before Improvement
  III. Frontend Preservation Through a Single IPC Seam
  IV. Typed, Explicit IPC Contract
  V. Transactional Integrity and Safe Rust
  VI. Test-First Parity (NON-NEGOTIABLE)
  VII. Internationalization and RTL Integrity
  VIII. Lightweight by Default
- Added sections: Technology Constraints; Migration & Release;
  Development Workflow & Quality Gates (template's two extra sections expanded to three)
- Removed sections: none
- Templates: plan-template.md, spec-template.md, tasks-template.md read the constitution
  at runtime; not modified by this command. Plans must add a Constitution Check covering
  Principles I–VIII.
- Deferred TODOs: none. CLAUDE.md does not exist yet in this repository; it must be
  created to match this constitution when the rewrite starts (see Governance).
-->

# Inventory Management (Tauri Rewrite) Constitution

This project rewrites the Electron app at `/Volumes/external/inventory-management`
(referred to below as "the Electron app") as a Tauri 2 app with a Rust backend.

## Core Principles

### I. Data Continuity (NON-NEGOTIABLE)

Existing users MUST keep all their data and their login when they move from the Electron
app to the Tauri app.

- The Tauri app MUST open the same SQLite database file the Electron app used (`app.db`
  under the user's app-data folder). If the path differs, the app MUST find and adopt the
  old file on first launch.
- The `_applied_migrations` bookkeeping table and its semantics MUST be kept. Migrations
  already recorded MUST NOT run again.
- New schema changes MUST be hand-written, forward-only SQL migration files. They are
  embedded in the binary and applied in order at startup, inside a transaction.
- The database schema MUST NOT be changed as part of the rewrite itself. Schema changes
  need their own spec.
- Existing bcrypt password hashes MUST verify without any rehash or reset step.
- A failed startup migration MUST leave the database unchanged and show a clear error.
  The app MUST NOT delete or recreate the database.

Rationale: users' sales, purchases and stock history are the product. A rewrite that
loses or forks their data has failed, no matter how good the code is.

### II. Behavioral Parity Before Improvement

The rewrite MUST reproduce the current app's behavior before it changes any of it.

- Every feature, validation rule, calculation, error message and edge case in the
  Electron app is the specification. That covers stock and batch handling, payment due
  dates, dashboard figures, and phone uniqueness/conflict handling.
- New features, UX redesigns and "while we're here" refactors are forbidden in rewrite
  specs. They go into separate specs after parity is reached.
- If the existing behavior has a known bug, the spec MUST say whether it is reproduced
  or fixed, and why.

Rationale: changing language, runtime and behavior at the same time makes regressions
impossible to tell apart from intended changes.

### III. Frontend Preservation Through a Single IPC Seam

The React frontend is kept. Only its boundary to the backend changes.

- React code MUST talk to the backend only through `src/services/*` and one typed API
  adapter that replaces `window.electronAPI`. No component may call `invoke()` or any
  Tauri API directly.
- Pages, components, stores, forms, routing and styling MUST NOT be rewritten as part of
  the migration, except where the IPC change forces it.
- Window controls (custom frame, maximize state, platform), updater events and other
  native features MUST be exposed through the same adapter.

Rationale: the frontend is the largest and most stable part of the code. Keeping one
narrow seam keeps the migration small and reviewable.

### IV. Typed, Explicit IPC Contract

Every Tauri command is a public contract between Rust and TypeScript.

- TypeScript types for command arguments, results and errors MUST be generated from Rust
  (for example with `tauri-specta` or `ts-rs`). Hand-maintained duplicate types are
  forbidden.
- Commands MUST return `Result<T, AppError>`. `AppError` is a serializable, typed error
  with a stable machine-readable code so the frontend can show translated (en/ar)
  messages. Raw database error text MUST NOT reach the UI.
- Dates MUST cross the boundary as ISO-8601 strings. The services layer MUST convert them
  back to `Date` objects, because JSON IPC does not preserve dates.
- Numeric and money values MUST keep the exact precision and representation the current
  schema uses.

Rationale: Electron's structured-clone IPC and Prisma's shared types hid these issues.
Tauri's JSON IPC exposes them, and leaving them implicit causes silent bugs.

### V. Transactional Integrity and Safe Rust

Any operation that changes stock, batches, purchases, sales or balances MUST be atomic.

- Multi-row mutations (creating, editing or deleting a sale or purchase, adjusting
  batches) MUST run in a single SQLite transaction and roll back fully on any error.
- All SQL MUST be parameterized. Building SQL by string concatenation with user input is
  forbidden.
- Command and service code MUST NOT use `unwrap()`, `expect()` or `panic!` on fallible
  paths. Errors MUST propagate as `AppError`.
- `unsafe` Rust is forbidden unless a spec explicitly justifies it.

Rationale: half-applied inventory changes corrupt stock counts, and users only notice
much later.

### VI. Test-First Parity (NON-NEGOTIABLE)

Behavior is proven by tests before and after it is ported.

- Before a backend module is ported, its existing tests in the Electron app
  (`tests/unit/prisma-actions/*`) MUST be translated into Rust integration tests that
  describe the same behavior.
- Rust tests MUST run against a real SQLite database built from the real migration
  files, not mocks.
- Frontend service tests MUST be updated to the new adapter and MUST keep passing.
- A module counts as ported only when its parity tests pass. Any test removed or
  weakened MUST be justified in the spec.

Rationale: the existing test suite is the most precise description of how the app
behaves today.

### VII. Internationalization and RTL Integrity

The app MUST remain fully usable in English and Arabic.

- Every user-facing string, including backend error codes mapped to messages, MUST have
  keys in both `en` and `ar`.
- Layout MUST use Tailwind logical properties (`ms-`, `me-`, `ps-`, `pe-`, `start-`,
  `end-`). Physical left/right utilities are forbidden.
- Numeric inputs MUST use `ArithmeticInput`. `<input type="number">` is forbidden.
- Native surfaces (splash screen, window title, error dialogs) MUST respect the selected
  language where the platform allows it.

Rationale: Arabic users are first-class users. RTL regressions are easy to introduce and
easy to miss when testing only in English.

### VIII. Lightweight by Default

The point of the rewrite is a smaller, faster, simpler app. Decisions MUST support that.

- No Node.js sidecar, bundled Chromium or embedded JavaScript runtime in the backend.
- Every new Rust crate or npm dependency MUST be justified in the plan. Prefer the
  standard library and official Tauri plugins.
- Performance budgets (checked at release): installer ≤ 20 MB; cold start to an
  interactive login screen ≤ 2 s on a typical Windows 10 machine; idle memory clearly
  below the Electron baseline, which MUST be measured and recorded before the rewrite
  starts.

Rationale: a rewrite that ends up as heavy as Electron does not justify its risk.

## Technology Constraints

- **Shell:** Tauri 2.x. Primary target is Windows 10/11 (x64) on WebView2. Linux and
  macOS are best-effort and MUST NOT block a release.
- **Backend:** Rust (stable toolchain, edition 2021 or later). SQLite through a Rust crate
  that needs no separate engine process. The exact crate (for example `sqlx` or
  `rusqlite`) is chosen and justified in the plan.
- **Frontend:** the existing stack is kept: React 19, Vite, TypeScript, Tailwind v4,
  shadcn/ui (New York), TanStack Query, Zustand, React Hook Form + Zod, i18next, Bun as
  the package manager.
- **Native features:** custom frameless window, splash screen, auto-update
  (`tauri-plugin-updater` with signed artifacts), error reporting (Sentry for Rust plus
  `@sentry/react`), NSIS installer.
- **Secrets:** updater signing keys and Sentry DSNs/tokens MUST NOT be committed. They
  come from CI secrets or local environment files ignored by git.

## Migration & Release

- **Bridge release:** before the first Tauri release, one final Electron release MUST be
  shipped. It tells users about the change and sends them to the Tauri installer. Its
  only job is moving users over.
- **Data handover:** on first launch, the Tauri app MUST find the Electron database, back
  it up (a timestamped copy next to the original), and then adopt it. The backup MUST NOT
  be deleted automatically.
- **Identity:** product name, app identifier and install location MUST stay consistent
  with the Electron app where Tauri allows it (currently product name
  `Inventory Management`, app ID `com.mohamed155.inventorymanagement`), so shortcuts,
  uninstall entries and data paths stay predictable.
- **Rollback:** if the Tauri app fails to open the database, it MUST leave the original
  file untouched, so reinstalling the Electron version still works.
- **Cutover gate:** the Tauri app goes to users only after every module has passing
  parity tests (Principle VI) and the data handover has been tested on a copy of a real
  production-sized database.

## Development Workflow & Quality Gates

- All work follows the Spec Kit flow: `/speckit-specify` → `/speckit-clarify` (when
  anything is ambiguous) → `/speckit-plan` → `/speckit-tasks` → `/speckit-implement`.
  Every plan MUST include a Constitution Check against Principles I–VIII.
- The rewrite is split into specs by backend domain (for example users/auth, customers,
  providers, products/inventory, purchases, sales, dashboard, shell/updater). Purchases
  and sales MUST be separate specs because they carry the most risk.
- **Required gates before merging:**
  - `cargo fmt --check`
  - `cargo clippy -- -D warnings`
  - `cargo test`
  - `bun run lint`
  - TypeScript type-check (`tsc -b`)
  - `bun run test`
  - generated IPC types are up to date (regenerating them produces no diff)
- Every PR that touches the IPC contract, migrations or data handover MUST say so in its
  description and MUST be reviewed with this constitution in mind.
- Commits follow Conventional Commits (`feat:`, `fix:`, `refactor:`, `test:`, `chore:`).

## Governance

- This constitution overrides other practices, guides and conventions for this project.
  When a plan or task conflicts with it, the constitution wins until it is formally
  amended.
- **Amendments:** propose them in writing with a rationale and an impact note on existing
  specs. Then update this file, the Sync Impact Report and any affected Spec Kit
  templates in the same change.
- **Versioning (semantic):**
  - MAJOR: a principle is removed or redefined in a way that breaks compatibility.
  - MINOR: a new principle or section is added, or guidance is materially expanded.
  - PATCH: clarifications and wording.
- **Compliance:** every `/speckit-plan` MUST pass the Constitution Check, or record each
  violation in a Complexity Tracking table with a justification and the simpler
  alternative that was rejected. Any violation of a NON-NEGOTIABLE principle (I, VI)
  blocks the merge.
- Runtime development guidance for AI agents lives in `CLAUDE.md`, which MUST be updated
  to match this constitution when the rewrite starts.

**Version**: 1.0.0 | **Ratified**: 2026-12-08 | **Last Amended**: 2026-12-08
