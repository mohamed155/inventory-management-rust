<!--
Sync Impact Report
- Version change: 2.0.0 → 2.1.0 (MINOR: Principle V gains one narrow exception; no rule is removed)
- Modified principles:
  V. Transactional Integrity and Safe Rust: a batch that was already negative before stock
     movements were introduced (spec 010) keeps its value until a user corrects it. This
     settles a contradiction with Principle I, which forbids changing it silently.
- Changed sections: Governance (the NON-NEGOTIABLE list names the exception)
- Impact on specs: 010 and 011 already behave this way. No behavior changes.
- Templates: no change needed. CLAUDE.md: no change needed.

Previous report
- Version change: 1.0.0 → 2.0.0 (MAJOR: Principles I, II, III, V, VI and VIII are
  redefined so they also cover the period after cutover, mobile targets and
  device-to-device sync)
- Modified principles:
  I. Data Continuity (NON-NEGOTIABLE): schema changes allowed after cutover through their
     own spec (forward-only, atomic, automatic backup, tested on a real database copy);
     conversion to sync records keeps all totals and reports invalid data
  II. Behavioral Parity Before Improvement: full parity only until cutover; afterwards
     changes only through an approved spec; single-device users need nothing new
  III. Frontend Preservation Through a Single IPC Seam: responsive and sync UI allowed
     after cutover through their own specs; all platforms share the frontend and adapter;
     networking, sync and conflict rules live in Rust
  V. Transactional Integrity and Safe Rust: batch quantity never negative
     (NON-NEGOTIABLE); permanent stock movements; local oversell rejected; business
     change, movements and sync record in one transaction
  VI. Test-First Parity (NON-NEGOTIABLE): sync tested on several real SQLite databases
     before networking; convergence, no lost change, no negative batch
  VIII. Lightweight by Default: budgets apply to Windows; mobile specs set their own;
     sync must not slow the app or drain the battery; no network until a device is linked
- Unchanged principles: IV. Typed, Explicit IPC Contract; VII. Internationalization and RTL
  Integrity
- Added principles: IX. Local-First, No Server; X. The User Resolves Conflicts
  (NON-NEGOTIABLE); XI. Trusted Devices Only
- Added sections: Scope and Phases (when the migration rules apply; no sync or mobile
  before cutover)
- Changed sections: Technology Constraints (Android and iOS targets, mobile builds never
  block Windows, networking library proven on real devices, manual connection fallback);
  Development Workflow & Quality Gates (Constitution Check covers I–XI; five sync specs in
  a fixed order; no sync release before the conflict popup works); Governance
  (NON-NEGOTIABLE list extended; CLAUDE.md is kept in line rather than created)
- Removed sections: none
- Templates:
  ✅ .specify/templates/plan-template.md: no change needed. Its Constitution Check reads
     "[Gates determined based on constitution file]", so plans pick up I–XI at runtime.
  ✅ .specify/templates/spec-template.md: no change needed (no principle references).
  ✅ .specify/templates/tasks-template.md: no change needed (no principle references).
  ✅ .specify/templates/checklist-template.md: no change needed.
- Follow-up TODOs:
  - CLAUDE.md: add sync and mobile guidance when the first sync spec starts (nothing to
    change yet, because no sync or mobile code may exist before cutover).
  - Specs 001–007 are pre-cutover work and stay governed by the migration rules; they need
    no change.
-->

# Inventory Management (Tauri Rewrite) Constitution

This project rewrites the Electron app at `/Volumes/external/inventory-management`
(referred to below as "the Electron app") as a Tauri 2 app with a Rust backend. After that,
it adds mobile support and device-to-device sync without any server.

## Scope and Phases

- **Cutover** means the moment the Tauri Windows app has replaced the Electron app for
  users.
- The Electron migration rules (parity, frozen schema, frozen frontend, Migration & Release)
  stay in force until cutover.
- Sync and mobile work MUST NOT ship before cutover.

## Core Principles

### I. Data Continuity (NON-NEGOTIABLE)

Existing users MUST keep all their data and their login when they move from the Electron
app to the Tauri app, and through every later change.

- The Tauri app MUST open the same SQLite database file the Electron app used (`app.db`
  under the user's app-data folder). If the path differs, the app MUST find and adopt the
  old file on first launch.
- The `_applied_migrations` bookkeeping table and its semantics MUST be kept. Migrations
  already recorded MUST NOT run again.
- New schema changes MUST be hand-written, forward-only SQL migration files. They are
  embedded in the binary and applied in order at startup, inside a transaction.
- The database schema MUST NOT be changed as part of the rewrite itself.
- After cutover, schema changes are allowed through their own spec. They MUST be
  forward-only and atomic, MUST be preceded by an automatic backup, and MUST be tested on
  a copy of a real database.
- Converting existing data to sync records MUST keep all stock quantities, sales,
  purchases and payment totals the same. Invalid existing data, such as a negative
  quantity, MUST be reported to the user and never silently changed.
- Existing bcrypt password hashes MUST verify without any rehash or reset step.
- A failed startup migration MUST leave the database unchanged and show a clear error.
  The app MUST NOT delete or recreate the database.

Rationale: users' sales, purchases and stock history are the product. A rewrite or a new
feature that loses or forks their data has failed, no matter how good the code is.

### II. Behavioral Parity Before Improvement

The rewrite MUST reproduce the current app's behavior before it changes any of it.

- Full parity with the Electron app is required until cutover. Every feature, validation
  rule, calculation, error message and edge case in the Electron app is the
  specification. That covers stock and batch handling, payment due dates, dashboard
  figures, and phone uniqueness/conflict handling.
- New features, UX redesigns and "while we're here" refactors are forbidden in rewrite
  specs. They go into separate specs after parity is reached.
- After cutover, behavior may change only where an approved spec says so.
- If the existing behavior has a known bug, the spec MUST say whether it is reproduced
  or fixed, and why.
- A user with one device who never turns on sync MUST NOT need to learn or configure
  anything new.

Rationale: changing language, runtime and behavior at the same time makes regressions
impossible to tell apart from intended changes.

### III. Frontend Preservation Through a Single IPC Seam

The React frontend is kept. Only its boundary to the backend changes.

- React code MUST talk to the backend only through `src/services/*` and one typed API
  adapter that replaces `window.electronAPI`. No component may call `invoke()` or any
  Tauri API directly.
- Pages, components, stores, forms, routing and styling MUST NOT be rewritten as part of
  the migration, except where the IPC change forces it.
- After cutover, responsive and sync-related UI changes are allowed through their own
  specs. Existing Windows layouts stay the same unless a spec says otherwise.
- All platforms use the same frontend and the same typed API adapter. Networking, sync
  and conflict rules live in Rust, never in React.
- Window controls (custom frame, maximize state, platform), updater events and other
  native features MUST be exposed through the same adapter.

Rationale: the frontend is the largest and most stable part of the code. Keeping one
narrow seam keeps the migration small and reviewable, and keeps business rules in one
place on every platform.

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

- **A batch quantity MUST NEVER be negative (NON-NEGOTIABLE):** not in the database, not
  in the interface, and not temporarily during sync. The database enforces this as well
  as the code.
  - The only exception is a batch that was already negative before stock movements were
    introduced (spec 010). It keeps its value and a visible warning until a user corrects it
    (Principle I). It may reach another device as it is, and MUST never be lowered.
- Every stock change is recorded as a permanent movement. A batch's quantity always
  equals the sum of its applied movements. Corrections add new movements and never
  rewrite old ones.
- A local sale that exceeds the stock known to that device is rejected, as today.
- Multi-row mutations (creating, editing or deleting a sale or purchase, adjusting
  batches) MUST run in a single SQLite transaction and roll back fully on any error.
- A business change, its stock movements and its sync record are saved in one
  transaction, or not at all.
- All SQL MUST be parameterized. Building SQL by string concatenation with user input is
  forbidden.
- Command and service code MUST NOT use `unwrap()`, `expect()` or `panic!` on fallible
  paths. Errors MUST propagate as `AppError`.
- `unsafe` Rust is forbidden unless a spec explicitly justifies it.

Rationale: half-applied inventory changes corrupt stock counts, and users only notice
much later. Negative stock hides a real shortage that someone has to deal with.

### VI. Test-First Parity (NON-NEGOTIABLE)

Behavior is proven by tests before and after it is ported or changed.

- Before a backend module is ported, its existing tests in the Electron app
  (`tests/unit/prisma-actions/*`) MUST be translated into Rust integration tests that
  describe the same behavior.
- Rust tests MUST run against a real SQLite database built from the real migration
  files, not mocks.
- Frontend service tests MUST be updated to the new adapter and MUST keep passing.
- A module counts as ported only when its parity tests pass. Any test removed or
  weakened MUST be justified in the spec.
- Sync is tested with several real SQLite databases before any networking is added.
- Sync tests MUST prove that all devices reach the same result whatever the order,
  repetition or interruption of changes, that no change is lost, and that no batch ever
  goes below 0.

Rationale: the existing test suite is the most precise description of how the app
behaves today, and sync bugs only show up under orderings no one tries by hand.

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
- Performance budgets for Windows (checked at release): installer ≤ 20 MB; cold start to
  an interactive login screen ≤ 2 s on a typical Windows 10 machine; idle memory clearly
  below the Electron baseline, which MUST be measured and recorded before the rewrite
  starts. Each mobile spec defines its own budgets.
- Sync MUST NOT noticeably slow the app or drain the battery, and does no network
  activity until the user links a device.

Rationale: a rewrite that ends up as heavy as Electron does not justify its risk.

### IX. Local-First, No Server

Every device has its own complete database and works fully without internet or other
devices.

- Sync runs directly between the user's devices on a local network. It MUST NOT require a
  server, cloud account, hosted relay, paid service or internet connection.
- No device is the master. Changes can reach a device through another linked device.
- Networking libraries MUST NOT contact outside services by default. This MUST be
  verified by a test.
- Live database files are never copied or replaced as a way to sync.

Rationale: the shop must keep selling when the internet is down, and the owner must not
depend on, or pay for, anyone else's service.

### X. The User Resolves Conflicts (NON-NEGOTIABLE)

A conflict is any synced change that cannot be applied without breaking a business rule
or discarding someone's data. Examples: two devices sold the same last units, the same
phone number or username was added twice, the same field was edited differently on two
devices, a record was edited on one device and deleted on another, or the last admin or
last inventory was removed.

- The app MUST NOT guess. It saves the conflicting change, holds back the part that
  cannot be applied, and asks the user.
- Automatic merging is allowed only when nothing is lost and there is one correct
  result, such as edits to different fields, or identical batches of the same product
  and dates.
- **Stock conflicts:** completed sales are always kept. Available stock is applied down
  to 0, and the missing units are recorded as an unresolved shortage linked to the sales
  involved. The shortage is never hidden or shown as negative stock.
- **The popup** explains in plain language what happened, which records and devices are
  involved, and what each choice will do. For a stock shortage, the choices include
  taking the units from another batch, correcting the counted stock, and reducing or
  cancelling a sale. It may suggest a choice but never applies one without confirmation.
- The user can postpone. Postponed conflicts stay visible in a list with a counter until
  they are resolved, and the popup MUST NOT interrupt a sale or purchase being entered.
- An open conflict MUST NOT block unrelated work or the syncing of unrelated changes.
- All devices MUST identify the same conflict in the same way. A resolution syncs to
  every device and closes the conflict there. If two devices resolve it differently, that
  becomes a new conflict to confirm, and is never applied twice.
- Every resolution records who decided, when, on which device, and what changed.

Rationale: only the people in the shop know what physically happened. A wrong automatic
guess damages stock and money records without anyone noticing.

### XI. Trusted Devices Only

- Devices sync only after pairing, with explicit approval on a device that is already
  trusted. Being on the same Wi-Fi grants nothing.
- All connections are encrypted and both devices are authenticated. Pairing codes expire
  quickly and work once.
- Private keys stay in the platform's secure storage and never reach the frontend, logs
  or pairing codes.
- Business data and personal information are never included in discovery messages or
  logs.
- Every received change is treated as untrusted and validated before it is applied.
- Only admins can link or remove devices. The app MUST explain that removing a device
  does not erase data already on it.

Rationale: a shop's sales, prices and customer phone numbers must not leak to whoever
shares the network, and a lost or stolen phone must not become a way in.

## Technology Constraints

- **Shell:** Tauri 2.x. Supported targets are Windows 10/11 (x64) on WebView2, Android
  and iOS. Linux and macOS are best-effort and MUST NOT block a release.
- **Mobile builds:** a failed mobile build MUST NOT block a Windows release.
- **Backend:** Rust (stable toolchain, edition 2021 or later). SQLite through a Rust crate
  that needs no separate engine process. The exact crate (for example `sqlx` or
  `rusqlite`) is chosen and justified in the plan.
- **Networking:** the networking library is chosen in the plan and MUST be proven on real
  devices first, including discovery on a real iPhone. If automatic discovery is
  unavailable, users can still connect manually.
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
  Every plan MUST include a Constitution Check against Principles I–XI.
- The rewrite is split into specs by backend domain (for example users/auth, customers,
  providers, products/inventory, purchases, sales, dashboard, shell/updater). Purchases
  and sales MUST be separate specs because they carry the most risk.
- Sync is delivered as separate specs, in this order:
  1. stock movements and payment records on one device;
  2. change log, merging and conflict detection between local databases;
  3. the conflict popup and list;
  4. pairing and secure connection;
  5. discovery and mobile support.
- Sync MUST NOT be released to users before the conflict popup works.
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
- **NON-NEGOTIABLE rules:** Principles I, VI and X, and the rule in Principle V that a
  batch quantity is never negative, with the one exception stated there.
- **Compliance:** every `/speckit-plan` MUST pass the Constitution Check, or record each
  violation in a Complexity Tracking table with a justification and the simpler
  alternative that was rejected. Any violation of a NON-NEGOTIABLE rule blocks the merge.
- Runtime development guidance for AI agents lives in `CLAUDE.md`, which MUST be kept in
  line with this constitution.

**Version**: 2.1.0 | **Ratified**: 2026-12-08 | **Last Amended**: 2026-12-22
