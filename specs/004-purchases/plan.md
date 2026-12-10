# Implementation Plan: Purchases (buying stock from providers)

**Branch**: `004-purchases` | **Date**: 2026-12-09 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/004-purchases/spec.md`

## Summary

Port purchases to the Rust backend:

- 7 commands: the paged list, create, edit with items, payment update, delete, the purchase's items,
  and a provider's purchases. `getAllPurchases` and `getPurchaseById` stay "not implemented" (FR-014).
- The paged list sends the same SQL shapes as the current app's Prisma for every sort it supports, so
  rows, totals and tie order stay the same (research R1). Total cost and remaining sorts move into the
  database with a tie-break that reproduces today's stable in-memory sort (D5).
- The filters the current app breaks (provider name, items count, total cost, remaining, status) work
  as the spec defines, including 0, with cent tolerance for money (R2, D1, D2).
- Total cost, remaining and status are computed once, in SQL, and returned to every screen; the
  discount always counts (FR-005, D6).
- Create, edit and delete each run in one immediate transaction that holds every check and write;
  edit reconciles stock by batch key with today's algorithm and error number (R3, R4).
- A payment update adds the entered amount in one atomic statement (D7). Payment and delete get
  translated error handling; the payment dialog stays open on failure (FR-012).
- Delete sums items that share a batch and checks inside the transaction (D3).

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in specs 1–3.

**Primary Dependencies**: no new crates and no new npm packages. Reused: Tauri 2, `rusqlite` (bundled
SQLite 3.54.1), `tauri-specta`, `uuid`, `chrono`. The fixture script uses the current app's Prisma
runtime only to generate fixtures, never at runtime.

**Storage**: the existing `Purchase` and `PurchaseItem` tables, plus writes to `ProductBatch`,
`Product` and `Provider` (data-model.md). No schema change.

**Testing**:

- `cargo test`: integration tests against real migrated SQLite:
  - the 24 tests of `purchases.test.ts`, translated (R9);
  - rules: every filter including 0 and status, total cost and remaining sorts across page
    boundaries, edit and delete with partly sold stock, shared-batch delete (D3), payment add-up (D7),
    the legacy-date edit quirk (R4), error codes and `INSUFFICIENT_STOCK` detail;
  - rollback at every write step of create, edit and delete with a TEMP trigger (SC-002);
  - golden replay against `purchases-golden.json`, including the operation script's batch states
    (SC-003, R8);
  - `EXPLAIN QUERY PLAN` pins for the items and provider-history queries (observed plans).
- `vitest`: `services/purchases.ts` (closed params, number and status mapping, input building,
  hydration), adapter wiring, `parseInsufficientStockError` with a `BackendError`, the purchases page
  (status badge from `status`, delete and payment error handling, dialog stays open), the provider
  details dialog badge and the invoice badge for purchases.

**Target Platform**: Windows 10/11 x64 (primary), as in spec 1.

**Project Type**: desktop app (Tauri). Backend in `src-tauri/`, frontend in `src/`.

**Performance Goals**: a page of rows, after any sort or filter, no more than 10% slower than the
current app on the same production-sized copy (SC-006, R10).

**Constraints**: no schema change; parity SQL shapes for parity sorts (no tie-break); dates written as
`…+00:00` and compared as text; batch keys grouped by instant but looked up by text (R4); money stays
REAL with a 0.005 tolerance in comparisons; sort column only from a closed enum; no raw database text
in the UI; `unwrap`/`expect` forbidden outside tests.

**Scale/Scope**: up to tens of thousands of purchases per inventory. 7 commands, 4 new error codes
(`PROVIDER_NOT_IN_INVENTORY`, `PURCHASE_NOT_IN_INVENTORY`, `PURCHASE_STOCK_SOLD`,
`INSUFFICIENT_STOCK`), 3 new message keys (the insufficient-stock key exists).

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-checked after Phase 1 design.*

| Principle | How this plan complies | Status |
|-----------|------------------------|--------|
| **I. Data Continuity** (NON-NEGOTIABLE) | No schema or migration change. Dates written in the stored format, money as REAL, quantities as INTEGER. Batch lookup by stored text keeps batches written by either app matching (FR-007). Opening a database changes no batch (SC-003 check) | ✅ |
| **II. Behavioral Parity** | SQL shapes copied from the current app's logged queries (R1); create and edit follow today's step order and error number (R3, R4), quirks included; golden output from the current app's own actions (R8). Only D1–D7 differ, all listed in the spec | ✅ |
| **III. Single IPC Seam** | Only `backend.ts` imports the bindings. Page and dialog changes are limited to the filter values, status badge and error handling | ✅ |
| **IV. Typed IPC Contract** | 7 commands in `bindings.ts`; closed `PurchaseListParams`, `PurchaseInput`, `PurchasePaymentInput` with `deny_unknown_fields`; sort enum; stable codes with `detail` for insufficient stock; dates hydrated in the service | ✅ (Prisma types remain in pages and dialogs: spec 1 deviation) |
| **V. Transactional Integrity, Safe Rust** | Create, edit, delete in one `BEGIN IMMEDIATE` each, checks inside; payment is one atomic statement; all values bound, only enum column/alias names and direction spliced | ✅ |
| **VI. Test-First Parity** (NON-NEGOTIABLE) | Fixtures and golden output first; translated tests, rules, rollback and golden replay written red before the repo; frontend tests red before services, adapter, page and dialog changes | ✅ |
| **VII. i18n and RTL** | Three new keys in en and ar, existing keys reused; no layout change; manual RTL check (quickstart §3.10) | ✅ |
| **VIII. Lightweight** | No new dependencies | ✅ |

**Gate result (pre-research)**: PASS.
**Gate result (post-design)**: PASS. research.md, data-model.md and the contract were checked against
each row. No new deviation.

## Project Structure

### Documentation (this feature)

```text
specs/004-purchases/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0: R1–R10
├── data-model.md        # Phase 1: tables, derived values, batch key, rules, list query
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
│   ├── lib.rs                     # + 7 commands in collect_commands!, pub mod purchases
│   ├── error.rs                   # + 4 codes
│   ├── providers/repo.rs          # pub(crate) in-transaction provider insert (spec 2 rules), reused
│   └── purchases/
│       ├── mod.rs                 # NEW: types (params, inputs, rows)
│       ├── list.rs                # NEW: paged list, items, provider history
│       ├── write.rs               # NEW: create, edit, payment, delete
│       └── commands.rs            # NEW: IPC
└── tests/
    ├── fixtures/electron-purchases.db, purchases-golden.json   # NEW (R8)
    ├── common/mod.rs              # + purchases golden helpers
    ├── purchases.rs               # NEW: translated write tests + rules + rollback + concurrent sale + operation replay
    └── purchases_list.rs          # NEW: read path: golden list/items/provider-history replay, filters, sorts, plans, SC-004 consistency

scripts/
└── make-purchases-fixtures.ts     # NEW: current app's actions → purchases fixture + golden JSON

src/
├── lib/backend.ts                 # 7 methods wired, BackendError detail kept; 2 stay rejectNotImplemented
├── lib/backend-errors.ts          # + 4 codes, optional detail
├── lib/bindings.ts                # regenerated
├── util/stock-error.ts            # also parses BackendError INSUFFICIENT_STOCK detail
├── services/purchases.ts          # closed params, inputs, payment, hydration
├── models/purchases-list-result.ts  # purchasedBy: string, status
├── pages/purchases.tsx            # filter values, status badge, delete/payment error handling
├── components/dialogs/provider-details-dialog.tsx  # badge from status
├── components/dialogs/invoice-dialog.tsx           # purchase badge from status
└── i18n/locales/{en,ar}.ts        # + 3 keys

tests/unit/
├── services/purchases.test.ts     # updated (R9)
├── lib/backend.test.ts            # wiring of the 7 commands, detail kept
├── util/stock-error.test.ts       # NEW or extended: BackendError path
├── pages/purchases.test.tsx       # NEW: badge, delete and payment errors
└── components/details-dialogs.test.tsx  # provider history badge from status
```

**Structure Decision**: one `purchases/` domain folder; the repo is split into `list.rs` (reads) and
`write.rs` (transactions) because together they would exceed the size of the other repos. It reuses
`contacts.rs` (`page_offset`, `SortDirection`, `Page`, `normalize_phone`, `classify_constraint`),
spec 3's date helpers through `time.rs`, and a provider insert helper extracted from
`providers/repo.rs` (no behavior change there; its tests keep passing).

## Phase Notes

- **Phase 0**: research.md R1–R10 resolve every unknown. Nothing is marked NEEDS CLARIFICATION.
- **Phase 1**: [data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
  [quickstart.md](./quickstart.md).
- **Ordering constraints for tasks** (Principle VI):
  1. Write `scripts/make-purchases-fixtures.ts`, generate `electron-purchases.db` and
     `purchases-golden.json`. Do not touch the fixtures of specs 1–3.
  2. Add the error codes and the `purchases` module with stub commands registered in all three places;
     extract the provider insert helper; regenerate the bindings (so backend and frontend work can
     proceed in parallel, as in specs 2–3).
  3. Write the Rust tests (translated tests, rules, rollback, golden replay, plan checks) and see them
     fail.
  4. Implement `list.rs`, then `write.rs`.
  5. Write the frontend tests red, then update `backend-errors.ts`, `backend.ts`, `stock-error.ts`, the
     service, the page, the provider dialog and the locales.
  6. Run the gates. Manual scenarios (quickstart §3) and the real-data check (§4) are separate tasks.
- **Agent context**: add the `purchases/` folder, the new fixtures and `make-purchases-fixtures.ts` to
  `CLAUDE.md`'s source layout and commands.

## Complexity Tracking

No new violations. Spec 1's time-boxed deviation continues: the page and dialogs still import Prisma
types (`Purchase`). The sales page shares the payment dialog and the insufficient-stock parser; this
spec changes neither one's behavior for sales (the parser only gains a path), and spec 5 makes the
same payment fix for sales (D7).
