# Implementation Plan: Sales (selling stock to customers)

**Branch**: `005-sales` | **Date**: 2026-12-10 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/005-sales/spec.md`

## Summary

Port sales to the Rust backend:

- 7 commands: the paged list, create, edit with items, payment update, delete, the sale's items, and
  a customer's sales. `getAllSales` and `getSaleById` stay "not implemented" (FR-013).
- The paged list sends the same SQL shapes as the current app's Prisma for every sort it supports, so
  rows, totals and tie order stay the same (research R1). Items count, total and remaining sorts run
  in the database; total and remaining get a tie-break that reproduces today's stable in-memory sort
  (D5).
- The filters the current app breaks (items count, total, remaining, status) work as the spec
  defines, including 0, with cent tolerance for money (R2, D1, D2).
- Gross, total, remaining and status are computed once, in SQL, and returned to every screen (FR-005,
  D6).
- Create, edit and delete each run in one immediate transaction that holds every stock read, check
  and write. Allocation copies today's batch order statement verbatim, so batches written by either
  app are ordered as today, legacy dates included (R3, R4).
- A payment update adds the entered amount in one atomic statement. The shared payment dialog accepts
  0.01 up to the remaining and reads "Payment Amount" for sales and purchases (D7, R5).
- Payment and delete get translated error handling; the payment dialog stays open on failure
  (FR-011). Delete reads its items inside the transaction (D3).
- The sale dialog warns per line when expired units would be sold, without changing allocation (D9,
  R7).

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in specs 1–4.

**Primary Dependencies**: no new crates and no new npm packages. Reused: Tauri 2, `rusqlite` (bundled
SQLite), `tauri-specta`, `uuid`, `chrono`, `date-fns` (frontend, already used by the pages). The
fixture script uses the current app's Prisma runtime only to generate fixtures, never at runtime.

**Storage**: the existing `Sale` and `SaleItem` tables, plus writes to `ProductBatch` and `Customer`
(data-model.md). No schema change.

**Testing**:

- `cargo test`: integration tests against real migrated SQLite:
  - the 19 tests of `sales.test.ts`, translated (R9);
  - rules: allocation order (no-date batches, equal dates, equal `createdAt`, legacy-format dates),
    lines spanning batches, two lines for one product, edit with stock returned and re-allocated,
    every filter including 0 and status, items count, total and remaining sorts across page
    boundaries, payment add-up (D7), error codes and the `INSUFFICIENT_STOCK` detail;
  - rollback at every write step of create, edit and delete with a TEMP trigger (SC-002);
  - a concurrency test with two connections selling the same last units (SC-003, R11);
  - golden replay against `sales-golden.json`, including the operation script's batch and item states
    (SC-004, R8);
  - `EXPLAIN QUERY PLAN` pins for the allocation, items and customer-history queries.
- `vitest`: `services/sales.ts` (closed params, number and status mapping, input building, hydration),
  adapter wiring, the sales page (status badge from `status`, delete and payment error handling,
  dialog stays open), the customer details dialog badge, the invoice badge for sales, the payment
  dialog limits and label (both modules), the expired-stock warning in the sale dialog, and
  `toSaleEditData`'s held-stock output, and the `expired-stock.ts` helper (clock frozen).

**Target Platform**: Windows 10/11 x64 (primary), as in spec 1.

**Project Type**: desktop app (Tauri). Backend in `src-tauri/`, frontend in `src/`.

**Performance Goals**: a page of rows, after any sort or filter, no more than 10% slower than the
current app on the same production-sized copy (SC-007, R10).

**Constraints**: no schema change; parity SQL shapes for parity sorts (no tie-break); allocation
ordered by stored text exactly as today; dates written as `…+00:00`; money stays REAL with a 0.005
tolerance in comparisons; sort column only from a closed enum; no raw database text in the UI;
`unwrap`/`expect` forbidden outside tests; no batch quantity below 0.

**Scale/Scope**: up to tens of thousands of sales per inventory. 7 commands, 2 new error codes
(`CUSTOMER_NOT_IN_INVENTORY`, `SALE_NOT_IN_INVENTORY`), 4 new message keys.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-checked after Phase 1 design.*

| Principle | How this plan complies | Status |
|-----------|------------------------|--------|
| **I. Data Continuity** (NON-NEGOTIABLE) | No schema or migration change. Dates written in the stored format, money as REAL, quantities as INTEGER. Allocation orders the stored text exactly as the current app, so mixed old and new batches behave the same (FR-007). A guard keeps every batch at or above 0 | ✅ |
| **II. Behavioral Parity** | SQL shapes copied from the current app's logged queries (R1); create, edit and delete follow today's step order (R3, R4); golden output from the current app's own actions (R8). Only D1–D9 differ, all listed in the spec | ✅ |
| **III. Single IPC Seam** | Only `backend.ts` imports the bindings. Page and dialog changes are limited to filter values, badges, error handling, the payment dialog limits and the expired warning | ✅ |
| **IV. Typed IPC Contract** | 7 commands in `bindings.ts`; closed `SaleListParams`, `SaleInput`, `SalePaymentInput` with `deny_unknown_fields`; sort enum; stable codes with `detail` for insufficient stock; dates hydrated in the service | ✅ (Prisma types remain in pages and dialogs: spec 1 deviation) |
| **V. Transactional Integrity, Safe Rust** | Create, edit, delete in one `BEGIN IMMEDIATE` each, every stock read inside; payment is one atomic statement; all values bound, only enum column/alias names and direction spliced | ✅ |
| **VI. Test-First Parity** (NON-NEGOTIABLE) | Fixtures and golden output first; translated tests, rules, rollback, concurrency and golden replay written red before the repo; frontend tests red before services, adapter, page and dialog changes | ✅ |
| **VII. i18n and RTL** | Four new keys in en and ar, existing keys reused; the warning is a message under the line, no layout change; manual RTL check (quickstart §3.11) | ✅ |
| **VIII. Lightweight** | No new dependencies | ✅ |

**Gate result (pre-research)**: PASS.
**Gate result (post-design)**: PASS. research.md, data-model.md and the contract were checked against
each row. No new deviation.

## Project Structure

### Documentation (this feature)

```text
specs/005-sales/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0: R1–R11
├── data-model.md        # Phase 1: tables, derived values, allocation, rules, list query
├── quickstart.md        # Phase 1: validation guide
├── contracts/
│   └── ipc-commands.md  # Phase 1: 7 commands, shapes, ordering, error codes
├── checklists/
│   └── requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
src-tauri/
├── build.rs                       # + 7 commands in AppManifest
├── capabilities/main.json         # + 7 allow-<command> entries
├── src/
│   ├── lib.rs                     # + 7 commands in collect_commands!, pub mod sales
│   ├── error.rs                   # + 2 codes
│   ├── customers/repo.rs          # pub(crate) in-transaction customer insert (spec 2 rules), reused
│   └── sales/
│       ├── mod.rs                 # NEW: types (params, inputs, rows)
│       ├── list.rs                # NEW: paged list, items, customer history
│       ├── write.rs               # NEW: create, edit, payment, delete, allocation
│       └── commands.rs            # NEW: IPC
└── tests/
    ├── fixtures/electron-sales.db, sales-golden.json   # NEW (R8)
    ├── common/mod.rs              # + sales golden helpers, failure trigger
    ├── sales.rs                   # NEW: translated write tests + allocation rules + rollback + concurrency + operation replay
    └── sales_list.rs              # NEW: read path: golden list/items/customer-history replay, filters, sorts, plans, SC-005 consistency

scripts/
└── make-sales-fixtures.ts         # NEW: current app's actions → sales fixture + golden JSON

src/
├── lib/backend.ts                 # 7 methods wired; 2 stay rejectNotImplemented
├── lib/backend-errors.ts          # + 2 codes
├── lib/bindings.ts                # regenerated
├── services/sales.ts              # closed params, inputs, payment, hydration
├── models/sales-list-result.ts    # soldBy: string, status
├── models/sales-form.ts           # batchId removed from lines; SaleEditData.held
├── util/sale-edit-data.ts         # also returns held stock (product, expiration, quantity)
├── util/expired-stock.ts          # NEW: pure expired-units-per-line helper (research R7)
├── pages/sales.tsx                # filter values, status badge, delete/payment error handling
├── pages/purchases.tsx            # payment dialog's new field name only
├── components/dialogs/sale-dialog.tsx            # expired-stock warning per line
├── components/dialogs/update-payment-dialog.tsx  # min 0.01, "Payment Amount" (both modules)
├── components/dialogs/customer-details-dialog.tsx  # badge from status
├── components/dialogs/invoice-dialog.tsx         # sale badge from status
└── i18n/locales/{en,ar}.ts        # + 4 keys

tests/unit/
├── services/sales.test.ts         # updated (R9)
├── lib/backend.test.ts            # wiring of the 7 commands
├── pages/sales.test.tsx           # NEW: badge, delete and payment errors, dialog stays open
├── pages/purchases.test.tsx       # payment dialog field name and limits
├── components/update-payment-dialog.test.tsx  # NEW: 0.01 accepted, 0 and > remaining rejected, label
├── components/sale-dialog.test.tsx            # NEW: expired warning (create and edit)
├── components/details-dialogs.test.tsx        # customer history badge from status
├── components/invoice-dialog.test.tsx         # sale badge from status
├── util/sale-edit-data.test.ts    # NEW or extended: grouping kept, held stock
└── util/expired-stock.test.ts     # NEW: per-line counts, repeated products, held units, frozen clock
```

**Structure Decision**: one `sales/` domain folder mirroring `purchases/` (`list.rs` reads, `write.rs`
transactions). It reuses `contacts.rs` (`page_offset`, `SortDirection`, `Page`, `normalize_phone`,
`classify_constraint`), spec 3's date helpers through `time.rs`, and a customer insert helper
extracted from `customers/repo.rs` the way spec 4 extracted the provider one (no behavior change
there; its tests keep passing). Purchases code is not refactored; small duplication of the list
helpers is accepted to keep spec 4's verified module untouched.

## Phase Notes

- **Phase 0**: research.md R1–R11 resolve every unknown. Nothing is marked NEEDS CLARIFICATION.
- **Phase 1**: [data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
  [quickstart.md](./quickstart.md).
- **Ordering constraints for tasks** (Principle VI):
  1. Write `scripts/make-sales-fixtures.ts`, generate `electron-sales.db` and `sales-golden.json`. Do
     not touch the fixtures of specs 1–4.
  2. Add the error codes and the `sales` module with stub commands registered in all three places;
     extract the customer insert helper; regenerate the bindings (so backend and frontend work can
     proceed in parallel, as in specs 2–4).
  3. Write the Rust tests (translated tests, rules, rollback, concurrency, golden replay, plan checks)
     and see them fail.
  4. Implement `list.rs`, then `write.rs`.
  5. Write the frontend tests red, then update `backend-errors.ts`, `backend.ts`, the service, the
     models, `sale-edit-data.ts`, the sales page, the dialogs, the purchases page call site and the
     locales.
  6. Run the gates. Manual scenarios (quickstart §3) and the real-data check (§4) are separate tasks.
- **Agent context**: add the `sales/` folder, the new fixtures and `make-sales-fixtures.ts` to
  `CLAUDE.md`'s source layout and commands.

## Complexity Tracking

No new violations. Spec 1's time-boxed deviation continues: the page and dialogs still import Prisma
types (`Sale`). The payment dialog change (D7) also touches the purchases screen; it supersedes spec
4 FR-015's minimum and wording, and spec 4's page tests are updated with it.
