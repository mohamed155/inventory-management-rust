# Implementation Plan: Products and Batches (the Inventory page)

**Branch**: `003-products-batches` | **Date**: 2026-12-09 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/003-products-batches/spec.md`

## Summary

Port product and stock-batch management to the Rust backend:

- 6 commands: the paged stock list, the batch picker, the product picker, and create, update and
  delete of a stock row. The six product-level methods no screen calls stay "not implemented"
  (FR-021, D4).
- The paged list sends the same SQL shapes the current app's Prisma sends (joins, condition order,
  no tie-break), so rows, totals, tie order and filter matches stay the same. Research P1 records
  them, captured from the current app's own code.
- The page's free-form filter object is replaced by a closed set of filters and sort columns, built by
  the service from what the page already produces. Date filters stay computed from the user's local
  day on the machine and are compared as stored text exactly as today (P3).
- Every create and edit runs in one transaction; missing records and a product of another inventory
  give typed, translated errors.
- Deleting a batch used by purchases or sales is refused with a translated message instead of
  silently deleting their lines (D5).
- The page's create, update and delete calls get error handling (no unhandled rejections).

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in specs 1 and 2.

**Primary Dependencies**: no new crates and no new npm packages. Reused: Tauri 2, `rusqlite` (bundled
SQLite 3.54.1), `tauri-specta`, `uuid`, `chrono`. The fixture script uses the current app's Prisma
runtime only to generate fixtures, never at runtime.

**Storage**: the existing `Product` and `ProductBatch` tables in `app.db`, no schema change
(data-model.md). `PurchaseItem` and `SaleItem` are read only for the delete check.

**Testing**:

- `cargo test`: integration tests against real migrated SQLite:
  - the 16 in-scope tests of `products.test.ts`, translated (P9);
  - rules: atomic writes with a forced failure (TEMP trigger), missing records, product of another
    inventory, `BATCH_IN_USE`, inventory cascade, storage format of written dates;
  - golden replay against `products-golden.json` (P8), including near-midnight date filters, ties and
    NULLs;
  - `EXPLAIN QUERY PLAN` assertions for both pickers (observed plans).
- `vitest`: `services/products.ts` (closed params, date ranges, input picking, hydration), the
  adapter wiring, and page tests for the create/update/delete error toasts.

**Target Platform**: Windows 10/11 x64 (primary), as in spec 1.

**Project Type**: desktop app (Tauri). Backend in `src-tauri/`, frontend in `src/`.

**Performance Goals**: a page of rows, after any sort or filter, no more than 10% slower than the
current app on the same production-sized copy (SC-006). Four indexed queries per page (P10).

**Constraints**: no schema change; same SQL semantics as Prisma (no escaping, no collation change, no
tie-break, text comparison for dates); dates written as `…+00:00`; sort column only from a closed
enum; no raw database text in the UI; `unwrap`/`expect` forbidden outside tests.

**Scale/Scope**: up to tens of thousands of batches per inventory. 6 commands, 2 new error codes,
2 new message keys.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-checked after Phase 1 design.*

| Principle | How this plan complies | Status |
|-----------|------------------------|--------|
| **I. Data Continuity** (NON-NEGOTIABLE) | No schema or migration change. Dates written in the exact stored format (P3), prices as REAL, quantities as INTEGER, `isExpirable` as 0/1. Deleting a batch never removes purchase or sale lines any more (D5) | ✅ |
| **II. Behavioral Parity** | SQL shapes copied from the current app's logged queries (P1). Golden output from the current app's own actions (P8). Only D1–D5 differ, as listed in the spec. Unscoped edit and delete by id kept for parity (P4) | ✅ |
| **III. Single IPC Seam** | Only `backend.ts` imports the bindings. The page changes only by adding `.catch` handlers; the dialog and pickers are unchanged | ✅ |
| **IV. Typed IPC Contract** | 6 commands in `bindings.ts`. Closed `ProductBatchListParams` and `ProductBatchInput` with `deny_unknown_fields`, sort enum, `DayRange`. Stable codes `PRODUCT_NOT_IN_INVENTORY`, `BATCH_IN_USE`. Dates hydrated in the service | ✅ (Prisma types remain in pages and dialogs: spec 1 deviation) |
| **V. Transactional Integrity, Safe Rust** | Every write in one `BEGIN IMMEDIATE`; FK failures mapped per operation; the delete check and delete share one transaction on the only connection (P4). All values bound; only enum column/alias names and direction are spliced | ✅ |
| **VI. Test-First Parity** (NON-NEGOTIABLE) | Fixtures and golden output first; translated tests, rules and golden replay written red before the repo; frontend tests red before services, adapter and page changes. The 2 skipped tests are justified (P9) | ✅ |
| **VII. i18n and RTL** | Two new keys in en and ar; the rest reuse existing keys; no layout change; manual RTL check (quickstart §3.9) | ✅ |
| **VIII. Lightweight** | No new dependencies | ✅ |

**Gate result (pre-research)**: PASS.
**Gate result (post-design)**: PASS. research.md, data-model.md and the contract were checked against
each row. No new deviation.

## Project Structure

### Documentation (this feature)

```text
specs/003-products-batches/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0: P1–P10
├── data-model.md        # Phase 1: tables, stock row, rules, list query
├── quickstart.md        # Phase 1: validation guide
├── contracts/
│   └── ipc-commands.md  # Phase 1: 6 commands, shapes, error codes
├── checklists/
│   └── requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
src-tauri/
├── build.rs                       # + 6 commands in AppManifest
├── capabilities/main.json         # + 6 allow-<command> entries
├── src/
│   ├── lib.rs                     # + 6 commands in collect_commands!, pub mod products
│   ├── error.rs                   # + ProductNotInInventory, BatchInUse
│   └── products/{mod.rs, repo.rs, commands.rs}   # NEW: types, SQL and rules, IPC
└── tests/
    ├── fixtures/electron-products.db, products-golden.json   # NEW (P8)
    ├── common/mod.rs              # + products golden helpers
    └── products.rs                # NEW: translated tests + rules + golden replay + plan checks

scripts/
└── make-products-fixtures.ts      # NEW: current app's actions → products fixture + golden JSON

src/
├── lib/backend.ts                 # 6 methods wired; 6 stay rejectNotImplemented
├── lib/backend-errors.ts          # + 2 codes
├── lib/bindings.ts                # regenerated
├── services/products.ts           # closed params, input picking, hydrateDates
├── pages/inventory.tsx            # .catch → toast on create, update, delete
└── i18n/locales/{en,ar}.ts        # + 2 keys

tests/unit/
├── services/products.test.ts      # updated to the new params, inputs and hydration
├── lib/backend.test.ts            # wiring of the 6 commands
└── pages/inventory.test.tsx       # NEW: error toasts for create, update, delete
```

**Structure Decision**: one `products/` domain folder, as spec 1 set out. It reuses spec 2's
`contacts.rs` helpers only where they fit (`page_offset`, `SortDirection`, `Page`); the LIKE builder is
not reused because the product filter goes through the `j1` join (P1). If a shared module becomes
useful, it is a later refactor, not part of this spec.

## Phase Notes

- **Phase 0**: research.md P1–P10 resolve every unknown. Nothing is marked NEEDS CLARIFICATION.
- **Phase 1**: [data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
  [quickstart.md](./quickstart.md).
- **Ordering constraints for tasks** (Principle VI):
  1. Write `scripts/make-products-fixtures.ts`, generate `electron-products.db` and
     `products-golden.json`. Do not touch spec 1's or spec 2's fixtures.
  2. Add the error codes and the `products` module with stub commands registered in all three places;
     regenerate the bindings (so domain and frontend work can proceed in parallel, as in spec 2).
  3. Write the Rust tests (translated tests, rules, golden replay, plan checks) and see them fail.
  4. Implement the repo (list, pickers, create, update, delete).
  5. Write the frontend tests red, then update the service, adapter, page and locales.
  6. Run the gates. Manual scenarios (quickstart §3) and the real-data check (§4) are separate tasks.
- **Agent context**: add the `products/` folder, the new fixtures and `make-products-fixtures.ts` to
  `CLAUDE.md`'s source layout and commands.

## Complexity Tracking

No new violations. Spec 1's time-boxed deviation continues: the page and the dialogs still import
Prisma types (`Product`, `ProductBatch`). The generated types are used by the adapter and service; the
page's Prisma imports are removed when the deviation ends.
