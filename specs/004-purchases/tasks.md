# Tasks: Purchases (buying stock from providers)

**Input**: Design documents from `/specs/004-purchases/`
**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
[quickstart.md](./quickstart.md)

**Tests**: required. Constitution Principle VI (test-first parity) and SC-001/SC-002 require the
current app's 24 purchase tests to be translated, and rollback tests written, before the code. Every
test task must be run and seen failing before its implementation task.

**Organization**: by user story, in the spec's order (US1–US5 are P1, US6–US7 are P2). Backend work of
all stories lives in `src-tauri/src/purchases/` and `src-tauri/tests/purchases.rs`, so backend tasks
run one story at a time; frontend tasks are marked [P] where their files differ.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1–US7 from spec.md

## Path Conventions

Backend in `src-tauri/` (sources `src-tauri/src/`, tests `src-tauri/tests/`), frontend in `src/`,
frontend tests in `tests/unit/`, scripts in `scripts/` (plan.md "Project Structure").

**Registering a command** means three entries: `collect_commands!` in `src-tauri/src/lib.rs`,
`AppManifest` in `src-tauri/build.rs` and `allow-<command>` in `src-tauri/capabilities/main.json`
(`tests/commands_acl.rs` checks this). Then regenerate `src/lib/bindings.ts` with
`cargo test --manifest-path src-tauri/Cargo.toml --test bindings`.

**Storage format** for every date the app writes: `time::now_db` (`YYYY-MM-DDTHH:MM:SS.mmm+00:00`,
spec 3 P3). **Rollback technique**: a TEMP trigger on the test's own connection that raises on a chosen
table's insert, update or delete (spec 3 P4, `install_products_failure_trigger` in
`src-tauri/tests/common/mod.rs`).

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: golden data from the current app, and project documentation.

- [X] T001 Write `scripts/make-purchases-fixtures.ts` per research R8, following `scripts/make-products-fixtures.ts`: create a fresh migrated database, run the current app's own `purchases.action.ts` (and `sales.action.ts` to sell part of some purchased stock) with `TZ=Africa/Cairo` and fixed ids to seed the data R8 lists (two inventories, two users with equal first names, equal/Arabic/`%`/`_` provider names, ≥ 25 purchases in A and 5 in B, purchases with no items, discounts, fully paid, partly paid and overpaid, ties on total cost, remaining, date, items count, provider name and first name, purchase dates at 00:00:00.000, 23:30, 23:59:59.999 local and 00:10 next day, batches with NULL dates and legacy `YYYY-MM-DD HH:MM:SS` dates written with SQL), then write `src-tauri/tests/fixtures/electron-purchases.db` and `src-tauri/tests/fixtures/purchases-golden.json`: paged cases for every parity sort × direction × pages, the date and paid amount filters with bounds as sent, total cost and remaining sorts with ties; `getAllPurchaseItems` per purchase; `getPurchasesByProviderId` per provider; and an operation script (creates, edits that raise, lower, move and remove lines, deletes of unsold purchases; no shared-batch delete, no payment) with the full `ProductBatch` and `PurchaseItem` state after each step. Read the current app only
- [X] T002 Run `bun run scripts/make-purchases-fixtures.ts`, check that `git diff --stat src-tauri/tests/fixtures` shows only the two new files, and add a smoke test `src-tauri/tests/purchases_fixture.rs` that the fixture opens, migrates as already current, and the golden JSON parses with the expected case counts
- [X] T003 [P] Add the `purchases/` folder, the new fixtures and `scripts/make-purchases-fixtures.ts` (with its "run only on purpose" warning) to `CLAUDE.md`'s source layout and commands

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: error codes, types, stub commands, the shared provider helper and test helpers.

**⚠️ CRITICAL**: no story work starts before this phase is done.

- [X] T004 Add `ProviderNotInInventory`, `PurchaseNotInInventory`, `PurchaseStockSold` and `InsufficientStock` to `ErrorCode` in `src-tauri/src/error.rs`; add the four codes with their keys (research R6; `INSUFFICIENT_STOCK` uses the existing "Insufficient stock" key) to `src/lib/backend-errors.ts`, and the three new keys to `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts`
- [X] T005 Create `src-tauri/src/purchases/{mod.rs,list.rs,write.rs,commands.rs}` and `pub mod purchases;` in `src-tauri/src/lib.rs`: the types from contracts/ipc-commands.md "Shapes" (`Purchase`, `PurchaseStatus`, `PurchaseRow`, `DayRange` reused from `products`, `PurchaseListParams` with a closed sort enum and `SortDirection` from `contacts.rs`, `PurchaseLineInput`, `PurchaseInput`, `PurchasePaymentInput`, `PurchaseItemRow`, `ProviderPurchase`), every input with `deny_unknown_fields`; repo functions returning `NOT_IMPLEMENTED`; the 7 commands (`get_purchases_paginated`, `create_purchase`, `update_purchase_with_items`, `update_purchase`, `delete_purchase`, `get_purchase_items`, `get_provider_purchases`) going through `Db::run` (count through `ipc_count`), registered in all three places; regenerate `src/lib/bindings.ts`
- [X] T006 Extract from `src-tauri/src/providers/repo.rs` a `pub(crate)` helper that inserts a provider inside a caller's transaction with spec 2's rules (normalize phone, pre-check, insert, unique-index mapping to `PHONE_CONFLICT`), and make `providers::repo::create` use it; `cargo test --test providers` stays green (research R3)
- [X] T007 Add purchases helpers to `src-tauri/tests/common/mod.rs`: copy `electron-purchases.db` to a temp file and open it migrated, load and deserialize `purchases-golden.json`, a full-state snapshot of `Provider`, `Product`, `ProductBatch`, `Purchase` and `PurchaseItem` for rollback comparisons, and a generalized failure-trigger helper covering insert, update and delete on any table

**Checkpoint**: the 7 commands exist in the bindings and reject `NOT_IMPLEMENTED`; gates pass.

---

## Phase 3: User Story 1 - Record a purchase (Priority: P1) 🎯 MVP (with US4)

**Goal**: a purchase with existing or new provider and products is saved all or nothing; stock is
added to the matching batch.

**Independent Test**: quickstart §3 scenarios 4–5; rollback tests leave the database unchanged.

### Tests for User Story 1 ⚠️ (write first, see them fail)

- [X] T008 [US1] In new `src-tauri/tests/purchases.rs`, translate the 9 `createPurchase` tests from the current app's `purchases.test.ts`, then add: existing provider of another inventory → `PROVIDER_NOT_IN_INVENTORY`; second line with a product of another inventory → `PRODUCT_NOT_IN_INVENTORY` and the snapshot unchanged (spec US1 scenario 4); two lines with the same key add to one batch and make two items; blank product name → "Unnamed Product"; each line sets the product's unit price and `isExpirable` only if given (last line wins for one product); discount absent → 0; missing user → `NOT_FOUND`; written dates and timestamps byte-identical to the storage format (data-model.md `Purchase.date`, `Purchase.payDueDate`, `Purchase.createdAt`, `Purchase.updatedAt`); a batch stored by the current app is matched by its dates (FR-007); forced failure at each write step (provider insert, purchase insert, product insert, batch insert, batch update, item insert, product update) leaves the snapshot unchanged (SC-002); unknown input field → `INTERNAL`
- [X] T009 [P] [US1] In `tests/unit/services/purchases.test.ts`, test `createPurchase`: only `PurchaseInput`/`PurchaseLineInput` keys are sent, an empty `providerId` or product `id` is dropped, `Date` values become ISO strings, `undefined` dates are omitted, the result's dates are hydrated to `Date`

### Implementation for User Story 1

- [X] T010 [US1] Implement `create` in `src-tauri/src/purchases/write.rs` per data-model.md "Rules by operation" and research R3, in one `BEGIN IMMEDIATE` transaction and in this order: provider check (data-model.md `Purchase.providerId`) or the T006 helper; purchase insert with a generated `Purchase.id`, `Purchase.userId` as sent (FK failure → `NOT_FOUND`), `Purchase.inventoryId` the active inventory, `Purchase.paidAmount`, `Purchase.discount` default, `Purchase.date`, `Purchase.payDueDate`, `Purchase.createdAt`, `Purchase.updatedAt`; per line: product check or insert, batch lookup by data-model.md "Batch key" (text), add or insert, item insert (data-model.md `PurchaseItem.id`, `PurchaseItem.purchaseId`, `PurchaseItem.productId`, `PurchaseItem.batchId`, `PurchaseItem.quantity`, `PurchaseItem.unitPrice`), product `unitPrice`/`isExpirable`/`updatedAt` update; returns the purchase
- [X] T011 [US1] Wire `createPurchase` in `src/lib/backend.ts` to `create_purchase` and implement input building and hydration in `src/services/purchases.ts` so T009 passes; update `tests/unit/lib/backend.test.ts` for the wiring. The page's existing create error handling (phone and stock errors, toast) stays as is

**Checkpoint**: recording a purchase works and fails cleanly.

---

## Phase 4: User Story 2 - Edit a purchase with its items (Priority: P1)

**Goal**: an edit reconciles stock by batch key, refuses to take back sold stock with today's error
number, and saves all or nothing.

**Independent Test**: quickstart §3 scenario 6; golden operation script; rollback tests.

### Tests for User Story 2 ⚠️

- [X] T012 [US2] In `src-tauri/tests/purchases.rs`, translate the 9 `updatePurchaseWithItems` tests from `purchases.test.ts`, then add: purchase of another inventory or missing → `PURCHASE_NOT_IN_INVENTORY`; the spec US2 scenarios (10 bought, 7 sold: edit to 2 → `INSUFFICIENT_STOCK` with `detail` `"<productId>:7"` and the snapshot unchanged; edit to 7 → batch 0; edit to 8 → batch down 2); removed line subtracts and is checked; line whose dates change moves stock; new product and new provider inside an edit (phone conflict → `PHONE_CONFLICT`, snapshot unchanged); a missing new-key batch with a negative change is created with 0; a removed line whose batch no longer exists is skipped; a legacy `YYYY-MM-DD HH:MM:SS` batch gets a second batch on edit (research R4 quirk, spec Edge Cases); a concurrent sale (FR-003): a second connection takes `BEGIN IMMEDIATE`, lowers the batch and commits after about 100 ms while the edit waits, and the edit's floor check uses the lowered quantity; header fields and discount default updated, `Purchase.updatedAt` in the storage format; forced failure at each write step leaves the snapshot unchanged (SC-002); replay of the golden operation script's edit steps (batch and item states)
- [X] T013 [P] [US2] Frontend tests (red): in `tests/unit/util/stock-error.test.ts` (new), `parseInsufficientStockError` returns `{ productId, available }` from a `BackendError` with code `INSUFFICIENT_STOCK` and `detail` `"p1:7"`, and still from the old message form; in `tests/unit/lib/backend.test.ts`, a rejected command's `detail` is kept on the `BackendError`; in `tests/unit/services/purchases.test.ts`, `updatePurchaseWithItems` input building (as T009)

### Implementation for User Story 2

- [X] T014 [US2] Implement `update_with_items` in `src-tauri/src/purchases/write.rs` per research R4 and data-model.md "Rules by operation" and "Batch key" in one `BEGIN IMMEDIATE` transaction: purchase check (data-model.md `Purchase.inventoryId`), provider step, old keys grouped by instant keeping the first item's `PurchaseItem.batchId`, new lines resolved and grouped in first-seen order, new-key deltas with the floor check, removed keys, delete items, per line item insert and product update, header update (`Purchase.paidAmount`, `Purchase.discount` default, `Purchase.date`, `Purchase.payDueDate`, `Purchase.providerId`, `Purchase.updatedAt`); `INSUFFICIENT_STOCK` built with `AppError::with_detail` and `"<productId>:<floor>"`
- [X] T015 [US2] Make T013 pass: optional `detail` on `BackendError` in `src/lib/backend-errors.ts`, kept by `toBackendError` in `src/lib/backend.ts`; the `BackendError` path in `src/util/stock-error.ts`; wire `updatePurchaseWithItems` to `update_purchase_with_items` and its input building in `src/services/purchases.ts`

**Checkpoint**: editing reconciles stock and fails cleanly with the dialog's existing stock error.

---

## Phase 5: User Story 3 - Update payment only (Priority: P1)

**Goal**: a payment update adds the entered amount and sets the due date, nothing else; failures show a
translated message and keep the dialog open.

**Independent Test**: quickstart §3 scenario 7.

### Tests for User Story 3 ⚠️

- [X] T016 [US3] In `src-tauri/tests/purchases.rs`, translate "updates paidAmount on an existing purchase" to the add semantics (D7, noted in the traceability block), then add: 100 with 50 paid + 50 → 100 and status paid, + 20 → 70 (spec US3 scenarios 2–3); only `Purchase.paidAmount`, `Purchase.payDueDate` and `Purchase.updatedAt` change (items, batches, other fields unchanged); missing purchase → `NOT_FOUND`; extra input field → `INTERNAL`
- [X] T017 [P] [US3] Frontend tests (red): in `tests/unit/services/purchases.test.ts`, `updatePurchase(id, { amount, payDueDate })` sends exactly that with an ISO date; in new `tests/unit/pages/purchases.test.tsx`, a successful payment closes the dialog and refetches, a rejected one shows the translated message as a toast, keeps the dialog open and raises no unhandled rejection

### Implementation for User Story 3

- [X] T018 [US3] Implement `update_payment` in `src-tauri/src/purchases/write.rs` per research R5 as one statement adding to data-model.md `Purchase.paidAmount` and setting `Purchase.payDueDate` and `Purchase.updatedAt`, with `RETURNING`; no row → `NOT_FOUND`
- [X] T019 [US3] Wire `updatePurchase` to `update_purchase` in `src/lib/backend.ts` and `src/services/purchases.ts`; change `handleUpdatePayment` in `src/pages/purchases.tsx` to send `{ amount, payDueDate }`, close the dialog and refetch only on success, and toast the error and keep the dialog open on failure, so T017 passes

**Checkpoint**: payments add up and never fail silently.

---

## Phase 6: User Story 4 - Browse purchases (Priority: P1) 🎯 MVP (with US1)

**Goal**: the Purchases page lists, sorts and filters the active inventory's purchases, with parity
order for today's sorts, database sorts for total cost and remaining, and working filters.

**Independent Test**: golden replay of every list case; quickstart §3 scenarios 1–3.

### Tests for User Story 4 ⚠️

- [X] T020 [US4] In `src-tauri/tests/purchases.rs`, translate "returns page 1 of 10 with correct total", then add: replay of every paged case in `purchases-golden.json` (ids in order, computed values, total); total cost and remaining sorts across page boundaries with ties, both directions (page 2 continues page 1); each filter (date near midnight, provider name case and Arabic and `%`, items count, total cost, paid amount, remaining, status paid and partial), each also with 0 where it applies, and two combined; cent tolerance (`0.1 + 0.2` matches `0.3`); a discounted fully paid purchase is `paid`; inventory separation for rows and count; row has `purchasedBy`, `providerName`, `itemsCount`, `totalCost`, `remainingCost`, `status` and no `user`, `provider` or `_count`; dates in `toISOString` form; page 0 → `INTERNAL`; unknown params field → `INTERNAL`; `EXPLAIN QUERY PLAN` pin of the total cost sort query (observed plan: one statement over `Purchase_inventoryId_idx` with the grouped join, no per-row reads outside SQL; FR-013)
- [X] T021 [P] [US4] Frontend tests (red): in `tests/unit/services/purchases.test.ts`, the page's filter values map to `PurchaseListParams` (allowed sorts only, `status` sort dropped, `"0"` kept, non-numeric or fractional items count and non-numeric money → `{ data: [], total: 0 }` with no backend call, date range → `{ from, to }`, empty values dropped) and rows are hydrated; rewrite the `getAllPurchases` and `getPurchaseById` delegation tests to expect `NOT_IMPLEMENTED` (research R9); in `tests/unit/pages/purchases.test.tsx`, the status badge shows "Paid"/"Partial" from the returned `status` (a discounted fully paid row shows "Paid") and the status select sends `'paid'`/`'partial'`

### Implementation for User Story 4

- [X] T022 [US4] Implement `list_paginated` in `src-tauri/src/purchases/list.rs` per research R1–R2 and data-model.md "Derived values" and "Paged list query": parity joins and aliases in today's order with no tie-break for the parity sorts (none and status → `id ASC`), `ORDER BY <computed> <dir>, p.rowid ASC` for total cost and remaining, the grouped join carrying `COUNT` and `SUM`, filters in R2's order with the 0.005 tolerance, date bounds re-formatted to the storage format and bound as text, users and providers of the page by primary key, and the count query
- [X] T023 [US4] Wire `getAllPurchasesPaginated` to `get_purchases_paginated` in `src/lib/backend.ts`; implement the params mapping and hydration in `src/services/purchases.ts`; in `src/pages/purchases.tsx`, make the filter `useMemo` produce plain values with `status` as `'paid' | 'partial'` and the badge read `status`; in `src/models/purchases-list-result.ts`, type `purchasedBy` as `string` and add `status`, so T021 passes

**Checkpoint**: the Purchases page browses real data; US1 + US4 make the MVP.

---

## Phase 7: User Story 5 - Invoice and edit loading (Priority: P1)

**Goal**: a purchase's items come back merged with product and batch fields, in today's order.

**Independent Test**: golden replay of every purchase's items; quickstart §3 scenario 8.

### Tests for User Story 5 ⚠️

- [X] T024 [US5] In `src-tauri/tests/purchases.rs`, translate "returns joined product and batch data for each item", then add: replay of every purchase's items in `purchases-golden.json` (ids in order; `id`, `quantity`, `unitPrice` are the item's, `createdAt` the batch's, `updatedAt` the product's); no nested `product` or `batch`; an unknown purchase → empty list; `EXPLAIN QUERY PLAN` pin of the items query (observed plan, `PurchaseItem_purchaseId_idx`)
- [X] T025 [P] [US5] Frontend tests (red): in `tests/unit/services/purchases.test.ts`, `getAllPurchaseItems` hydrates `productionDate`, `expirationDate`, `createdAt`, `updatedAt` (`null` stays `null`); in `tests/unit/components/details-dialogs.test.tsx` or a new invoice test, the invoice for a purchase shows the row's total, discount, paid and remaining, and its badge follows the row's `status` (a row with `remainingCost` 0.001 and `status` `'paid'` shows "Paid"); a sale invoice keeps today's badge (SC-004, FR-005)

### Implementation for User Story 5

- [X] T026 [US5] Implement `list_items` in `src-tauri/src/purchases/list.rs` per research R5 (same statement shapes, no `ORDER BY` on items, merge product → batch → item)
- [X] T027 [US5] Wire `getAllPurchaseItems` to `get_purchase_items` in `src/lib/backend.ts` and its hydration in `src/services/purchases.ts`; in `src/components/dialogs/invoice-dialog.tsx`, make the purchase badge read the row's `status` (add `status` to the purchase variant of `InvoiceData`; sales keep `remainingCost > 0`) so T025 passes

**Checkpoint**: invoice and edit dialogs load items.

---

## Phase 8: User Story 6 - Delete a purchase (Priority: P2)

**Goal**: deleting takes purchased stock back out, refuses when part of it was sold (summing items on a
shared batch), and shows translated errors.

**Independent Test**: quickstart §3 scenario 9; rollback tests.

### Tests for User Story 6 ⚠️

- [X] T028 [US6] In `src-tauri/tests/purchases.rs`, translate the 3 `deletePurchase` tests from `purchases.test.ts`, then add: two items of 5 on one batch holding 8 → `PURCHASE_STOCK_SOLD` and the snapshot unchanged (D3); missing purchase → `NOT_FOUND`; items removed with the purchase; forced failure at the batch update and at the purchase delete leaves the snapshot unchanged (SC-002); replay of the golden operation script's delete steps
- [X] T029 [P] [US6] In `tests/unit/pages/purchases.test.tsx` (red), a rejected delete after confirmation shows the translated message as a toast, refetches and raises no unhandled rejection

### Implementation for User Story 6

- [X] T030 [US6] Implement `delete` in `src-tauri/src/purchases/write.rs` per research R5 and data-model.md "Rules by operation" in one `BEGIN IMMEDIATE` transaction: existence check, per-batch sum of data-model.md `PurchaseItem.quantity` against the batch quantity, subtract, `DELETE … RETURNING` (items by cascade)
- [X] T031 [US6] Wire `deletePurchase` to `delete_purchase` in `src/lib/backend.ts` and `src/services/purchases.ts`; add `.catch` → `toast.error(error.message)` and refetch to the delete call in `src/pages/purchases.tsx` so T029 passes

**Checkpoint**: deleting is safe and never fails silently.

---

## Phase 9: User Story 7 - Provider purchase history (Priority: P2)

**Goal**: the provider details dialog lists the provider's purchases in the active inventory, newest
first, with the same remaining and status as the table.

**Independent Test**: golden replay per provider; quickstart §3 scenario 8.

### Tests for User Story 7 ⚠️

- [X] T032 [US7] In `src-tauri/tests/purchases.rs`: replay of every provider's history in `purchases-golden.json` (ids in order, items in order, total, paid); only the active inventory's purchases; `remainingCost` includes the discount and `status` is set (D6); `EXPLAIN QUERY PLAN` pin of the history query (observed plan)
- [X] T033 [P] [US7] Frontend tests (red): in `tests/unit/components/details-dialogs.test.tsx`, the provider history renders its rows and the paid badge follows the returned `status` (a discounted fully paid purchase is "Paid"); in `tests/unit/services/purchases.test.ts`, `getPurchasesByProviderId` hydrates `date` and `payDueDate`

### Implementation for User Story 7

- [X] T034 [US7] Implement `list_by_provider` in `src-tauri/src/purchases/list.rs` per research R5 (same statement shapes and `date DESC` order; totals, remaining and status from the same computation as the list)
- [X] T035 [US7] Wire `getPurchasesByProviderId` to `get_provider_purchases` in `src/lib/backend.ts` and `src/services/purchases.ts`; make the badge in `src/components/dialogs/provider-details-dialog.tsx` read `status` so T033 passes

**Checkpoint**: every purchase screen is on the new backend; only `getAllPurchases` and
`getPurchaseById` still reject `NOT_IMPLEMENTED`.

---

## Phase 10: Polish & Cross-Cutting Concerns

- [X] T036 Check SC-001 traceability: list every test in the current app's `tests/unit/prisma-actions/purchases.test.ts` against its Rust equivalent in a comment block at the top of `src-tauri/tests/purchases.rs`; all 24 must map, with the payment test marked as translated to D7 (research R9)
- [X] T037 Add a Rust test in `src-tauri/tests/purchases.rs` that, for every purchase in the fixture, the list row, the provider history entry and the sum of its items give the same total cost, remaining and status (SC-004)
- [X] T038 Check `tests/unit/lib/backend.test.ts` covers that `getAllPurchases` and `getPurchaseById` still reject `NOT_IMPLEMENTED` (FR-014)
- [X] T039 Run all required gates from `CLAUDE.md` (fmt, clippy and tests with and without `--all-features`, `git diff --exit-code src/lib/bindings.ts`, lint, `db:types` + typecheck, `bun run test`), and update `specs/004-purchases/research.md` R7 if any frontend edit differs from it
- [ ] T040 Manually check quickstart.md §3 scenarios 1–10 with `bun run tauri dev` on a copy of `electron-purchases.db`, in English and Arabic (scenarios 1–2 side by side with the current app), and record the results in `specs/004-purchases/validation.md`
- [ ] T041 Run the real-data and speed check in quickstart.md §4 (SC-003, SC-006) with a `verify-db` build on copies of a production-sized database, and record the results in `specs/004-purchases/validation.md`

---

## Dependencies & Execution Order

### Phase dependencies

- **Setup (T001–T003)**: none. T002 depends on T001.
- **Foundational (T004–T007)**: after T002 (T007 needs the fixture); blocks every story. T004 before
  T005 (codes used by the types and bindings). T006 before T010 and T014.
- **US1 → US2 → US3 → US4 → US5 → US6 → US7**: each after Foundational. Backend tasks share
  `src-tauri/tests/purchases.rs`, `write.rs` and `list.rs`, so they run one story at a time in that
  order. Frontend tasks share `src/services/purchases.ts`, `tests/unit/services/purchases.test.ts`
  and `tests/unit/pages/purchases.test.tsx`, so they also run one at a time, but alongside the
  backend tasks. T014 (edit) reuses T010's provider and line-resolution steps, so US2 follows US1.
  The one allowed change to this order: US5 (T024–T027) may run right after US1, before US2, so the
  edit dialog can load items during manual checks.
- **Polish (T036–T041)**: after all stories. T040 and T041 are manual; T041 is required before the
  cutover gate.

### Within each story

Tests first, and seen failing → repo → adapter, service, page and dialog.

### Parallel opportunities

- T003 with T001/T002; T006 with T005 once T004 is done.
- In each story, the frontend test task ([P]) with the backend test task: T008/T009, T012/T013,
  T016/T017, T020/T021, T024/T025, T028/T029, T032/T033.
- A backend lane (T008, T010, T012, T014, T016, T018, T020, T022, T024, T026, T028, T030, T032,
  T034) and a frontend lane (T009, T011, T013, T015, T017, T019, T021, T023, T025, T027, T029, T031,
  T033, T035) can run as two concurrent lanes after Phase 2, since the stubs and bindings exist.

## Parallel Example: User Story 4

```text
Task: "T020 list tests + golden replay in src-tauri/tests/purchases.rs"
Task: "T021 service mapping and page badge tests in tests/unit/services/purchases.test.ts, tests/unit/pages/purchases.test.tsx"
# then
Task: "T022 paged-list SQL in src-tauri/src/purchases/list.rs"
Task: "T023 adapter, service mapping and page filter/badge in src/lib/backend.ts, src/services/purchases.ts, src/pages/purchases.tsx"
```

## Implementation Strategy

### MVP first (US1 + US4)

1. Setup, then Foundational.
2. US1 (record) and US4 (browse): purchases can be recorded and seen, matching the golden output.
3. Stop and validate: quickstart §3 scenarios 1–5.

### Incremental delivery

US2 (edit, the riskiest stock logic) → US3 (payment fix) → US5 (items, which edit loading and the
invoice need) → US6 (safe delete) → US7 (provider history). Each adds a working, tested slice; the
`NOT_IMPLEMENTED` stubs disappear story by story. US5 is small and may be done before US2 (see Phase
dependencies) so the edit dialog can load in manual checks.

## Notes

- Commit after each task with Conventional Commits (`test:` for red tests, `feat:`, `chore:`, `docs:`).
- Never modify the current app's repository. The fixture script only reads it.
- Do not regenerate the fixtures of specs 1–3.
- Never run anything against `dev.db`, `app.db.adopted` or a real user database; use copies.

## Phase 11: Convergence

- [X] T042 Add the missing "Failed to delete purchase" message key to `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts` (the fallback toast in `src/pages/purchases.tsx` `performDeletePurchase` has no translation; the sibling keys "Failed to update purchase" and "Failed to load purchase" exist) and extend the locale parity or purchases page test so the key is checked in both languages per FR-008, FR-012 (partial)

## Phase 12: Convergence

- [X] T043 Record the read-path test file `src-tauri/tests/purchases_list.rs` (list, items, provider history, SC-004 consistency; split from `purchases.rs` so two lanes did not edit one file) in the `src-tauri/tests/` tree of `specs/004-purchases/plan.md` Project Structure and in the quickstart.md §1 test commands (`cargo test --test purchases_list`), so the documented touch-points match the code per plan: Project Structure (partial)

## Phase 13: Fixes requested after convergence

- [X] T044 Open an empty purchase form after a successful save in `src/pages/purchases.tsx`, keeping a cancelled or failed draft; red test first in `tests/unit/pages/purchases-add-form.test.tsx` per D8
- [X] T045 Report float noise as zero remaining in `src-tauri/src/purchases/list.rs`; red test first in `src-tauri/tests/purchases_list.rs` per D9
- [X] T046 Record that the status filter never applied until the shared `src/components/table-column-filter.tsx` was fixed under spec 005 T044 (commit a55e39e; test `tests/unit/components/table-column-filter.test.tsx`) per D2
