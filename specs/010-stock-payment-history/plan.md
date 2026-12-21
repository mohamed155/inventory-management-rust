# Implementation Plan: Stock movements and payment records

**Branch**: `010-stock-payment-history` | **Date**: 2026-12-21 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/010-stock-payment-history/spec.md`

## Summary

Make stock and payments append-only on one device, with no change to what existing screens show:

- One new migration adds `StockMovement`, `Payment` and `DataIssue`, fills them from existing sale and
  purchase lines and paid amounts, and only then installs triggers (research R8). It runs inside the
  existing atomic migration step, after the existing automatic pre-migration backup.
- `ProductBatch.quantity` and `Sale/Purchase.paidAmount` stay as stored copies, so list, dashboard and
  report queries and the golden fixtures stay unchanged (R1, R6). Triggers are their only writers:
  inserting a movement adjusts the quantity, and inserting a payment recomputes the paid amount from
  integer cents while keeping any sub-cent remainder from before the upgrade (R7).
- Database triggers refuse a batch going below 0, deleting a used batch or product, and editing or
  deleting movements and payments while their parent exists (R3–R5). Batches that were already
  negative are kept, can only go up, and are listed for admins (clarification 1).
- A sale edit allocates against "current + what this sale held", with the spec 5 ORDER BY unchanged,
  and records one net movement per changed batch (R2). Purchases already work out a net change per
  batch; each becomes a movement.
- Payments: Update Payment adds a `payment` row, checked in Rust; the edit form's difference becomes a
  `correction` row; an edit that leaves paid above the total is refused (FR-020–FR-024).
- Every writing command takes the acting `userId`. Admin-only actions check that user's role (R10).
- New screens: batch history, payment history, and an admin "Needs attention" section in Settings,
  plus a warning badge on flagged rows.
- A startup check proves the stored copies equal the sums of their records and lists any mismatch
  (FR-004, R9).

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in specs 1–9.

**Primary Dependencies**: no new crates and no new npm packages. Reused: Tauri 2, `rusqlite`
(bundled SQLite), `tauri-specta`, `uuid`, `chrono`; frontend React 19, TanStack Query, React Hook
Form + Zod, i18next, shadcn/ui.

**Storage**: SQLite `app.db`. Three new tables, new indexes and triggers; no existing table rebuilt
(data-model.md).

**Testing**: `cargo test` against real migrated SQLite (new files listed in quickstart §2), the
existing golden replays for products, purchases, sales and dashboard (must stay green unchanged), an
ignored real-database upgrade test driven by `IM_REAL_DB_DIR` (R11), and `vitest` for services,
dialogs and the settings section.

**Target Platform**: Windows 10/11 x64, Android and iOS (shared backend and frontend, spec 9).

**Project Type**: desktop and mobile app (Tauri). Backend in `src-tauri/`, frontend in `src/`.

**Performance Goals**: lists, dashboard and reports no more than 10% slower on a production-sized copy
(SC-006); startup check under 200 ms on that copy and run after the window is shown (R9).

**Constraints**: no batch ever lowered below 0 (Principle V); movements and payments never edited;
one transaction per business change; spec 5 allocation order unchanged; IPC money stays `number`;
`unwrap`/`expect` forbidden outside tests; no real database committed (public repository).

**Scale/Scope**: up to tens of thousands of sales per inventory, so up to a few hundred thousand
movements. 5 new commands, 11 changed commands, 5 new error codes, 3 new dialogs/sections.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-checked after Phase 1 design.*

| Principle | How this plan complies | Status |
|---|---|---|
| **I. Data Continuity** (NON-NEGOTIABLE) | Post-cutover schema change through its own spec: one new forward-only, hand-written migration, applied atomically by the existing runner after the automatic pre-migration backup, and tested on fixture copies and real copies (R8, R11). Existing migration files stay byte-identical. Quantities, paid amounts and figures are unchanged; invalid data is kept and listed, never changed (FR-044). Paid amounts with more than 2 decimals keep their exact value; only their first payment record is rounded to the cent and they are listed as a notice (R7, revised after analysis finding C1) | ✅ |
| **II. Behavioral Parity** | After cutover; changes only where the spec says so. Allocation order, error codes and messages for stock are unchanged. A single-device user learns nothing new: history and the admin list are optional screens | ✅ |
| **III. Single IPC Seam** | Only `backend.ts` imports bindings; new calls go through `src/services/*`. All stock and payment rules are in Rust (FR-006); the frontend shows the values it receives | ✅ |
| **IV. Typed IPC Contract** | New and changed types generated by `tauri-specta`; stable error codes. Money crosses as `number` as today, but **is stored as integer cents in `Payment`**: see Complexity Tracking | ⚠️ justified |
| **V. Transactional Integrity** (never negative: NON-NEGOTIABLE) | Business change, movements and payments in one `BEGIN IMMEDIATE`; database triggers enforce no new negative, immutability and in-use deletes; local oversell rejected as today. No sync record yet (spec 11) | ✅ |
| **VI. Test-First** (NON-NEGOTIABLE) | Invariant and rule tests written red first; golden replays kept unchanged; one test rule relaxed with a reason (R8: triggers allowed in Tauri-only migrations) | ✅ |
| **VII. i18n and RTL** | All new texts and codes in `en` and `ar`; logical properties only; the note and amounts use `ArithmeticInput` where numeric | ✅ |
| **VIII. Lightweight** | No new dependencies; startup check off the critical path; indexes pinned with `EXPLAIN QUERY PLAN` | ✅ |
| **IX. Local-First** | No networking | ✅ |
| **X. User Resolves Conflicts** | No sync, so no conflicts; invalid old data is shown to an admin, never fixed automatically, which is the same rule applied locally | ✅ |
| **XI. Trusted Devices** | Not affected | ✅ |

**Gate result (pre-research)**: PASS with one justified deviation (IV).
**Gate result (post-design)**: PASS. research.md, data-model.md and the contract were checked against
each row; no new deviation.

## Spec changes made by this plan

- **FR-011** allowed deleting movements only with their inventory, but Story 3 AC3 lets an unused
  batch be deleted, and it has a starting-quantity movement. Movements now also go with their batch,
  which can only happen when no sale or purchase used it (R5). Reword FR-011 to "except when their
  batch or inventory is deleted".
- **FR-045** rewritten after `/speckit-analyze` (finding C1): the upgrade never changes a stored paid
  amount, because Constitution I forbids changing payment totals. Clarification 3 carries a note.
- **Story 1, FR-015, Key Entities**: movements link to the sale or purchase, not the line, because
  lines are re-created on every edit; FR-015 now defines the reference format.
- **FR-005 / SC-006**: a 10% measurement margin, matching the performance goal below.

## Project Structure

### Documentation (this feature)

```text
specs/010-stock-payment-history/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0: R1–R13
├── data-model.md        # Phase 1: tables, triggers, invariants, upgrade backfill
├── quickstart.md        # Phase 1: validation guide
├── contracts/
│   └── ipc-commands.md  # Phase 1: changed and new commands, error codes
├── checklists/
│   └── requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
src-tauri/
├── migrations/
│   ├── 20261221000000_stock_payment_history/migration.sql   # new (R8)
│   └── CHECKSUMS                                           # + new entry
├── build.rs                       # + 5 commands in AppManifest
├── capabilities/main.json         # + 5 allow-<command>
├── capabilities/mobile.json       # + 5 allow-<command>
├── src/
│   ├── lib.rs                     # + 5 commands, pub mod ledger
│   ├── error.rs                   # + 5 codes; NEGATIVE_STOCK/IMMUTABLE trigger text mapped
│   ├── ledger/                    # new: the only code that writes movements and payments
│   │   ├── mod.rs                 #   types (MovementType, PaymentKind, BatchMovement, PaymentRecord, DataIssue)
│   │   ├── movements.rs           #   record_movement, net changes, batch history
│   │   ├── payments.rs            #   cents conversion, record_payment, correction, payment history
│   │   ├── issues.rs              #   list, acknowledge, close-on-fix, admin check
│   │   ├── check.rs               #   startup consistency check (R9)
│   │   └── commands.rs            #   5 new commands
│   ├── products/repo.rs           # starting quantity and corrections via ledger; delete unchanged
│   ├── purchases/write.rs         # movements and payments via ledger
│   ├── sales/write.rs             # effective-quantity allocation (R2); movements and payments via ledger
│   ├── sales|purchases|products/{mod.rs,commands.rs}   # userId inputs, hasIssue on rows (IPC change: say so in the PR)
│   ├── sales/list.rs, purchases/list.rs, products/repo.rs  # + hasIssue EXISTS
│   ├── startup/mod.rs             # run the check after the window is shown
│   └── smoke.rs                   # mobile smoke covers a payment and a correction
└── tests/
    ├── stock_movements.rs, payments.rs, deletion_rules.rs, upgrade.rs, interruption.rs   # new
    ├── upgrade_real.rs            # new, #[ignore], IM_REAL_DB_DIR
    ├── migrations.rs              # new name; trigger rule for Tauri-only migrations
    └── common/                    # invariant helpers: assert_ledger_consistent(conn)

src/
├── lib/backend.ts                 # wire 5 new commands; userId on changed ones
├── services/products.ts, sales.ts, purchases.ts, ledger.ts (new)   # shapes and date hydration
├── components/dialogs/
│   ├── batch-history-dialog.tsx   # new
│   ├── payment-history-dialog.tsx # new
│   ├── update-payment-dialog.tsx  # send userId; show backend error
│   ├── sale-dialog.tsx, purchase-dialog.tsx, inventory-dialog.tsx   # userId; batch note field
├── components/settings/needs-attention.tsx   # new, admins only
├── pages/inventory.tsx, sales.tsx, purchases.tsx   # history actions, warning badge
└── locales (en, ar)               # new keys

tests/unit/…                       # services, dialogs, settings section
```

**Structure Decision**: same layout as specs 3–9. A new `ledger` module owns every write to
`StockMovement`, `Payment` and `DataIssue`, so the domain modules call one API and the "only writer"
rule (R1) is easy to check.

## Complexity Tracking

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| Principle IV: `Payment.amountCents` stores money as integer cents instead of the current `REAL` representation | FR-003: summing many payments must never create rounding errors, and the paid amount is now a sum | Keeping `REAL` for payments fails FR-003. Converting every money column to cents rewrites every money query and fixture for no gain this spec needs. The IPC still carries `number` amounts, and `paidAmount` stays `REAL`, so the frontend and every existing query see the same values |
| Principle VI: `migrations_have_no_transaction_control_or_trigger_statements` relaxed for Tauri-only migrations | The database must enforce "never negative", immutability and in-use deletes (FR-012, FR-030), which needs triggers | `CHECK` constraints and `RESTRICT` foreign keys need table rebuilds, which fail on existing negative rows and would change data |
