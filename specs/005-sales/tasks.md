# Tasks: Sales (selling stock to customers)

**Input**: Design documents from `/specs/005-sales/`
**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
[quickstart.md](./quickstart.md)

**Tests**: required. Constitution Principle VI (test-first parity) and SC-001/SC-002/SC-003 require the
current app's 19 sale tests to be translated, and rollback and concurrency tests written, before the
code. Every test task must be run and seen failing before its implementation task.

**Organization**: by user story, in the spec's order (US1–US5 are P1, US6–US7 are P2). Write-path
tests live in `src-tauri/tests/sales.rs` (US1, US2, US3, US6) and read-path tests in
`src-tauri/tests/sales_list.rs` (US4, US5, US7), so a write lane and a read lane never edit the same
test file. Frontend tasks are marked [P] where their files differ.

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

**Storage format** for every date the app writes: `time::now_db` and the spec 3 conversion of ISO
input (`YYYY-MM-DDTHH:MM:SS.mmm+00:00`). **Rollback technique**: a TEMP trigger on the test's own
connection that raises on a chosen table's insert, update or delete (spec 4's
`install_purchases_failure_trigger` in `src-tauri/tests/common/mod.rs`). **Clock**: frontend tests of
the expired-stock warning freeze the clock with `vi.setSystemTime` (research R7); fixture batches use
2099 for valid and 2020 for expired expiration dates (research R8).

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: golden data from the current app, and project documentation.

- [X] T001 Write `scripts/make-sales-fixtures.ts` per research R8, following `scripts/make-purchases-fixtures.ts`: create a fresh migrated database, seed baseline rows with fixed ids (inventories, users, customers, products, batches; batches with legacy `YYYY-MM-DD HH:MM:SS` dates and equal `createdAt` written with SQL), then run the current app's own `sales.action.ts` with `TZ=Africa/Cairo` to create the sales R8 lists (two inventories, two users with equal first names, customers with equal first names, Arabic names and `%`/`_`, ≥ 25 sales in A and 5 in B, sales with no items, discounts, fully paid, partly paid and overpaid, ties on total, remaining, date, items count, customer and user first name, sale dates at 00:00:00.000, 23:30, 23:59:59.999 local and 00:10 next day, lines spanning batches, two lines of one product, expired (2020) and valid (2099) batches, batches at 0). Write `src-tauri/tests/fixtures/electron-sales.db` and `src-tauri/tests/fixtures/sales-golden.json`: paged cases for every parity sort × direction × pages, the date, customer name and paid amount filters with bounds as sent, total and remaining sorts with ties (computed in the script the way the current app's in-memory sort does); `getAllSaleItems` per baseline sale; `getSalesByCustomerId` per customer; and an operation script (creates spanning batches, two lines of one product, inline customers, edits that raise, lower and swap products, deletes; no payment) with the full `ProductBatch` state and each touched sale's items as `(productId, batchId, quantity, unitPrice)` in order after each step. Read the current app only
- [X] T002 Run `bun run scripts/make-sales-fixtures.ts`, check that `git diff --stat src-tauri/tests/fixtures` shows only the two new files, and add a smoke test `src-tauri/tests/sales_fixture.rs` that the fixture opens, migrates as already current, and the golden JSON parses with the expected case counts
- [X] T003 [P] Add the `sales/` folder, the new fixtures and `scripts/make-sales-fixtures.ts` (with its "run only on purpose" warning) to `CLAUDE.md`'s source layout and commands

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: error codes, types, stub commands, the shared customer helper and test helpers.

**⚠️ CRITICAL**: no story work starts before this phase is done.

- [X] T004 Add `CustomerNotInInventory` and `SaleNotInInventory` to `ErrorCode` in `src-tauri/src/error.rs`; add the two codes with their keys (research R6) to `src/lib/backend-errors.ts`, and the four new keys (`Customer not found in this inventory`, `Sale not found in this inventory`, `Payment Amount`, `Expired units to be sold`) with research R6/R7 translations to `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts`
- [X] T005 Create `src-tauri/src/sales/{mod.rs,list.rs,write.rs,commands.rs}` and `pub mod sales;` in `src-tauri/src/lib.rs`: the types from contracts/ipc-commands.md "Shapes" (`Sale`, `SaleStatus`, `SaleRow`, `DayRange` reused from `products`, `SaleListParams` with a closed sort enum and `SortDirection` from `contacts.rs`, `SaleLineInput` without `batchId`, `SaleInput`, `SalePaymentInput`, `SaleItemRow`, `CustomerSale`), every input with `deny_unknown_fields`; repo functions returning `NOT_IMPLEMENTED`; the 7 commands (`get_sales_paginated`, `create_sale`, `update_sale_with_items`, `update_sale`, `delete_sale`, `get_sale_items`, `get_customer_sales`) going through `Db::run` (count through `ipc_count`), registered in all three places; regenerate `src/lib/bindings.ts`; wire the 7 adapter methods in `src/lib/backend.ts` to the generated commands with typed inputs (keep `getAllSales`/`getSaleById` on `rejectNotImplemented`) and update the adapter-name mapping and out-of-scope list in `tests/unit/lib/backend.test.ts`. Temporary casts in `src/services/sales.ts` are allowed until each story's service task replaces them; typecheck passes at the Phase 2 checkpoint
- [X] T006 Extract from `src-tauri/src/customers/repo.rs` a `pub(crate)` helper that inserts a customer inside a caller's transaction with spec 2's rules (normalize phone, pre-check, insert, unique-index mapping to `PHONE_CONFLICT`), the way spec 4 did for providers, and make `customers::repo::create` use it; `cargo test --test customers` stays green (research R3)
- [X] T007 Add sales helpers to `src-tauri/tests/common/mod.rs`: copy `electron-sales.db` to a temp file and open it migrated, load and deserialize `sales-golden.json`, a full-state snapshot of `Customer`, `ProductBatch`, `Sale` and `SaleItem` for rollback comparisons; reuse the generalized failure-trigger helper

**Checkpoint**: the 7 commands exist in the bindings and reject `NOT_IMPLEMENTED`; gates pass.

---

## Phase 3: User Story 1 - Record a sale (Priority: P1) 🎯 MVP (with US4)

**Goal**: a sale with an existing or new customer is saved all or nothing; each line's stock is
allocated across batches in today's order; the dialog warns about expired units.

**Independent Test**: quickstart §3 scenarios 4–7; rollback tests leave the database unchanged.

### Tests for User Story 1 ⚠️ (write first, see them fail)

- [X] T008 [US1] In new `src-tauri/tests/sales.rs`, translate the 8 `createSale` tests from the current app's `sales.test.ts`, then add: spec US1 scenario 1 (A 3/2027-01-01, B 10/2027-06-01, C 5/no date; sell 6 → A 0, B 7, C 5, items 3 from A and 3 from B at the line price); scenario 2 (8 available, sell 9 → `INSUFFICIENT_STOCK` with `detail` `"<productId>:8"`, snapshot unchanged); scenario 3 (two lines 4 then 5 of one product with 8 → `detail` `"<productId>:4"`, snapshot unchanged); allocation ties (equal expiration → production date first, none last; equal both → older `createdAt`; equal `createdAt` → fixture order pinned); a legacy `YYYY-MM-DD HH:MM:SS` expiration sorts before the ISO text of the same day (research R3); batches at 0 never get an item; expired batches are used first (D9 changes only the screen); customer of another inventory → `CUSTOMER_NOT_IN_INVENTORY`; product of another inventory on the second line → `PRODUCT_NOT_IN_INVENTORY` and snapshot unchanged; new customer with a clashing phone → `PHONE_CONFLICT`, blank phone never clashes; no `Product` row changes; discount absent → 0; missing user → `NOT_FOUND`; written dates and timestamps in the storage format (data-model.md `Sale.date`, `Sale.payDueDate`, `Sale.createdAt`, `Sale.updatedAt`); a `batchId` on a line → `INTERNAL`; forced failure at each write step (customer insert, sale insert, batch update, item insert) leaves the snapshot unchanged (SC-002); replay of the golden operation script's create steps; `EXPLAIN QUERY PLAN` pin of the allocation query (`ProductBatch_productId_idx`)
- [X] T009 [US1] In `src-tauri/tests/sales.rs`, the concurrency test per research R11, reusing spec 4's harness pattern: two connections sell the same last units through `sales::write::create`; exactly one succeeds, the other gets `INSUFFICIENT_STOCK`, every batch ≥ 0; run with each connection starting first (SC-003, FR-003)
- [X] T010 [P] [US1] Frontend tests (red): in `tests/unit/services/sales.test.ts`, `createSale` sends only `SaleInput`/`SaleLineInput` keys (no `batchId`), drops an empty `customerId`, turns `Date` values into ISO strings and hydrates the result; in new `tests/unit/util/expired-stock.test.ts`, the research R7 helper with a frozen clock: no expired batches → 0; one line within the expired stock; a line crossing it; two lines of one product share the expired count in order; a batch expiring today is not expired; a batch without a date never expires; batches at 0 are ignored; held units of the edited sale in expired batches are added; in new `tests/unit/components/sale-dialog.test.tsx`, a line that would sell expired units shows "Expired units to be sold: n" and saving is still allowed

### Implementation for User Story 1

- [X] T011 [US1] Implement `create` in `src-tauri/src/sales/write.rs` per data-model.md "Allocation" and "Rules by operation" and research R3, in one `BEGIN IMMEDIATE` transaction and in this order: customer check (data-model.md `Sale.customerId`) or the T006 helper; sale insert with a generated `Sale.id`, `Sale.userId` as sent (FK failure → `NOT_FOUND`), `Sale.inventoryId` the active inventory, `Sale.paidAmount`, `Sale.discount` default, `Sale.date`, `Sale.payDueDate`, `Sale.createdAt`, `Sale.updatedAt`; per line: product check, the allocation statement copied verbatim, the available check (`INSUFFICIENT_STOCK` via `AppError::with_detail` and `"<productId>:<available>"`), per batch a guarded decrement (`AND quantity >= ?`, zero rows → `INTERNAL`) and an item insert (data-model.md `SaleItem.id`, `SaleItem.saleId`, `SaleItem.productId`, `SaleItem.batchId`, `SaleItem.quantity`, `SaleItem.unitPrice`); put allocation in a function T014 reuses; returns the sale
- [X] T012 [US1] Implement input building and hydration in `src/services/sales.ts` and remove `batchId` from `SaleFormData` lines in `src/models/sales-form.ts`; add `src/util/expired-stock.ts` (research R7) and show its per-line count in `src/components/dialogs/sale-dialog.tsx` under each line with `t('Expired units to be sold')`, without blocking submit, so T010 passes. The page's existing create error handling (phone and stock errors, toast) stays as is

**Checkpoint**: recording a sale works, allocates as today and fails cleanly.

---

## Phase 4: User Story 2 - Edit a sale with its items (Priority: P1)

**Goal**: an edit gives back every old item's units, re-allocates the new lines and saves all or
nothing.

**Independent Test**: quickstart §3 scenario 8; golden operation script; rollback tests.

### Tests for User Story 2 ⚠️

- [X] T013 [US2] In `src-tauri/tests/sales.rs`, translate the 7 `updateSaleWithItems` tests from `sales.test.ts`, then add: sale of another inventory or missing → `SALE_NOT_IN_INVENTORY`; spec US2 scenarios (5 sold, 2 more in stock: edit to 7 succeeds; edit to 8 → `detail` `"<productId>:7"`, snapshot unchanged); stock may come back from different batches than before (research R4 probe case); customer change to a new customer with a clashing phone → `PHONE_CONFLICT`, snapshot unchanged; header fields, discount default and `Sale.updatedAt` updated; forced failure at each write step (batch return, item delete, batch decrement, item insert, sale update) leaves the snapshot unchanged (SC-002); replay of the golden operation script's edit steps
- [X] T014 [P] [US2] Frontend tests (red): in `tests/unit/services/sales.test.ts`, `updateSaleWithItems` input building (as T010); in `tests/unit/util/sale-edit-data.test.ts`, `toSaleEditData` keeps grouping a split line by `productId|unitPrice` and returns `held` rows `{ productId, expirationDate, quantity }` from the item rows; in `tests/unit/components/sale-dialog.test.tsx`, the edit dialog's warning counts held expired units

### Implementation for User Story 2

- [X] T015 [US2] Implement `update_with_items` in `src-tauri/src/sales/write.rs` per research R4 and data-model.md "Rules by operation" in one `BEGIN IMMEDIATE` transaction: sale check (data-model.md `Sale.inventoryId`), customer step, one return per old item in read order, delete items, per line product check and the T011 allocation, header update (`Sale.paidAmount`, `Sale.discount` default, `Sale.date`, `Sale.payDueDate`, `Sale.customerId`, `Sale.updatedAt`)
- [X] T016 [US2] Wire `updateSaleWithItems` input building in `src/services/sales.ts`; add `held` to `SaleEditData` in `src/models/sales-form.ts` and to `toSaleEditData` in `src/util/sale-edit-data.ts`; pass held units to the helper in `src/components/dialogs/sale-dialog.tsx`, so T014 passes

**Checkpoint**: editing re-allocates stock and fails cleanly with the dialog's existing stock error.

---

## Phase 5: User Story 3 - Update payment only (Priority: P1)

**Goal**: a payment update adds the entered amount; the shared dialog accepts 0.01 up to the
remaining and reads "Payment Amount" on both pages; failures keep the dialog open.

**Independent Test**: quickstart §3 scenario 9.

### Tests for User Story 3 ⚠️

- [X] T017 [US3] In `src-tauri/tests/sales.rs`, translate "updates paidAmount on an existing sale" to the add semantics (D7, noted in the traceability block), then add: total 100 with 50 paid + 50 → 100 and status paid, + 20 → 70, remaining 0.50 + 0.50 → paid (spec US3 scenarios 2–4); only `Sale.paidAmount`, `Sale.payDueDate` and `Sale.updatedAt` change (items, batches, other fields unchanged); missing sale → `NOT_FOUND`; extra input field → `INTERNAL`
- [X] T018 [P] [US3] Frontend tests (red): in `tests/unit/services/sales.test.ts`, `updateSale(id, { amount, payDueDate })` sends exactly that with an ISO date; in new `tests/unit/components/update-payment-dialog.test.tsx`, for both `type="sale"` and `type="purchase"`: label "Payment Amount", 0.01 accepted, 0 rejected with "Paid can not be zero or less", remaining + 0.01 rejected, a stored remaining of 0.4999999 accepts 0.50 (contract "Screen-side limits"), submit passes `{ amount, payDueDate }`; in new `tests/unit/pages/sales.test.tsx`, a successful payment closes the dialog and refetches, a rejected one shows the translated message as a toast, keeps the dialog open and raises no unhandled rejection; in `tests/unit/pages/purchases.test.tsx`, the purchases page still sends `{ amount, payDueDate }` from the renamed field

### Implementation for User Story 3

- [X] T019 [US3] Implement `update_payment` in `src-tauri/src/sales/write.rs` per research R5 as one statement adding to data-model.md `Sale.paidAmount` and setting `Sale.payDueDate` and `Sale.updatedAt`, with `RETURNING`; no row → `NOT_FOUND`
- [X] T020 [US3] In `src/components/dialogs/update-payment-dialog.tsx`, rename the form field to `amount`, validate `min(0.01)` and `max(remaining + 0.005)` with the existing messages and label it `t('Payment Amount')` (research R5); update the call sites in `src/pages/purchases.tsx` and `src/pages/sales.tsx` to read `data.amount`; in `src/services/sales.ts`, `updateSale(id, { amount, payDueDate })`; change `handleUpdatePayment` in `src/pages/sales.tsx` to close the dialog and refetch only on success and to toast the error and keep the dialog open on failure, so T018 passes

**Checkpoint**: payments add up on both pages and never fail silently.

---

## Phase 6: User Story 4 - Browse sales (Priority: P1) 🎯 MVP (with US1)

**Goal**: the Sales page lists, sorts and filters the active inventory's sales, with parity order for
today's sorts, database sorts for total and remaining, and working filters.

**Independent Test**: golden replay of every list case; quickstart §3 scenarios 1–3.

### Tests for User Story 4 ⚠️

- [X] T021 [US4] In new `src-tauri/tests/sales_list.rs`, translate "paginates correctly with page size 10", then add: replay of every paged case in `sales-golden.json` (ids in order, computed values, total); items count, total and remaining sorts across page boundaries with ties, both directions (page 2 continues page 1); each filter (date near midnight, customer name in first or last name with Latin case, Arabic and `%`, items count, total after discount, paid amount, remaining, status paid and partial), each also with 0 where it applies, and two combined; cent tolerance (`0.1 + 0.2` matches `0.3`); a discounted fully paid sale is `paid`; inventory separation for rows and count; row has `soldBy`, `customerName`, `itemsCount`, `gross`, `totalCost`, `remainingCost`, `status` and no `user`, `customer` or `_count`; dates in `toISOString` form; page 0 → `INTERNAL`; unknown params field → `INTERNAL`; `EXPLAIN QUERY PLAN` pin of the total sort query (one statement over `Sale_inventoryId_idx` with the grouped join; FR-012)
- [X] T022 [P] [US4] Frontend tests (red): in `tests/unit/services/sales.test.ts`, the page's filter values map to `SaleListParams` (allowed sorts only, `status` sort dropped, `"0"` kept, non-numeric or fractional items count and non-numeric money → `{ data: [], total: 0 }` with no backend call, date range → `{ from, to }`, empty values dropped) and rows are hydrated; rewrite the `getAllSales` and `getSaleById` delegation tests to expect `NOT_IMPLEMENTED` (research R9); in `tests/unit/pages/sales.test.tsx`, the status badge shows "Paid"/"Partial" from the returned `status` (a row with `remainingCost` 0.001 and `status` `'paid'` shows "Paid") and the status select sends `'paid'`/`'partial'`; a create that rejects with `INSUFFICIENT_STOCK` detail `"p1:4"` passes `{ productId: 'p1', available: 4 }` to the sale dialog, and a `PHONE_CONFLICT` sets its phone error and keeps it open (FR-004)

### Implementation for User Story 4

- [X] T023 [US4] Implement `list_paginated` in `src-tauri/src/sales/list.rs` per research R1–R2 and data-model.md "Derived values" and "Paged list query": parity joins and aliases in today's order with no tie-break for the parity sorts (none and status → `id ASC`), `ORDER BY <computed> <dir>, s.rowid ASC` for total and remaining, the grouped join carrying `COUNT` and `SUM … AS gross`, the customer-name join and condition as today, filters in R2's order with the 0.005 tolerance, date bounds re-formatted to the storage format and bound as text, users and customers of the page by primary key, and the count query
- [X] T024 [US4] Implement the params mapping and hydration in `src/services/sales.ts`; in `src/pages/sales.tsx`, make the filter `useMemo` produce plain values with `status` as `'paid' | 'partial'` and the badge read `status`; in `src/models/sales-list-result.ts`, type `soldBy` as `string` and add `gross` and `status`, so T022 passes

**Checkpoint**: the Sales page browses real data; US1 + US4 make the MVP.

---

## Phase 7: User Story 5 - Invoice and edit loading (Priority: P1)

**Goal**: a sale's items come back merged with product and batch fields, in today's order.

**Independent Test**: golden replay of every sale's items; quickstart §3 scenario 10.

### Tests for User Story 5 ⚠️

- [X] T025 [US5] In `src-tauri/tests/sales_list.rs`, translate "returns joined product and batch data for each item", then add: replay of every baseline sale's items in `sales-golden.json` (ids in order; `id`, `quantity`, `unitPrice` are the item's, `createdAt` the batch's, `updatedAt` the product's); no nested `product` or `batch`; an unknown sale → empty list; `EXPLAIN QUERY PLAN` pin of the items query (`SaleItem_saleId_idx`)
- [X] T026 [P] [US5] Frontend tests (red): in `tests/unit/services/sales.test.ts`, `getAllSaleItems` hydrates `productionDate`, `expirationDate`, `createdAt`, `updatedAt` (`null` stays `null`); in `tests/unit/components/invoice-dialog.test.tsx`, the invoice for a sale shows the row's total, discount, paid and remaining, and its badge follows the row's `status` (a row with `remainingCost` 0.001 and `status` `'paid'` shows "Paid") (SC-005, FR-005)

### Implementation for User Story 5

- [X] T027 [US5] Implement `list_items` in `src-tauri/src/sales/list.rs` per research R5 (same statement shapes, no `ORDER BY` on items, merge product → batch → item)
- [X] T028 [US5] Implement `getAllSaleItems` hydration in `src/services/sales.ts`; in `src/components/dialogs/invoice-dialog.tsx`, make the sale badge read the row's `status` (add `status` to the sale variant of the invoice data), so T026 passes

**Checkpoint**: invoice and edit dialogs load items.

---

## Phase 8: User Story 6 - Delete a sale (Priority: P2)

**Goal**: deleting gives every unit back to its batch inside one transaction and shows translated
errors.

**Independent Test**: quickstart §3 scenario 10; rollback tests.

### Tests for User Story 6 ⚠️

- [X] T029 [US6] In `src-tauri/tests/sales.rs`, translate "removes the sale record", then add: spec US6 scenario 1 (items 3 and 2 from A and 4 from B → A +5, B +4, sale and items gone); missing sale → `NOT_FOUND`; forced failure at the batch update and at the sale delete leaves the snapshot unchanged (SC-002); replay of the golden operation script's delete steps
- [X] T030 [P] [US6] In `tests/unit/pages/sales.test.tsx` (red), a rejected delete after confirmation shows the translated message as a toast, refetches and raises no unhandled rejection

### Implementation for User Story 6

- [X] T031 [US6] Implement `delete` in `src-tauri/src/sales/write.rs` per research R5 and data-model.md "Rules by operation" in one `BEGIN IMMEDIATE` transaction: existence check, per-batch sum of data-model.md `SaleItem.quantity` read inside the transaction, add back, `DELETE … RETURNING` (items by cascade)
- [X] T032 [US6] Add `.catch` → `toast.error(error.message)` and refetch to the delete call in `src/pages/sales.tsx` so T030 passes

**Checkpoint**: deleting is atomic and never fails silently.

---

## Phase 9: User Story 7 - Customer sales history (Priority: P2)

**Goal**: the customer details dialog lists the customer's sales in the active inventory, newest
first, with the same total, remaining and status as the table.

**Independent Test**: golden replay per customer; quickstart §3 scenario 10.

### Tests for User Story 7 ⚠️

- [X] T033 [US7] In `src-tauri/tests/sales_list.rs`: replay of every customer's history in `sales-golden.json` (ids in order, items in order, total, paid, remaining); only the active inventory's sales; `status` set with cent tolerance; `EXPLAIN QUERY PLAN` pin of the history query (`Sale_customerId_idx` or the observed plan)
- [X] T034 [P] [US7] Frontend tests (red): in `tests/unit/components/details-dialogs.test.tsx`, the customer history renders its rows and the badge follows the returned `status` (a row with `remainingCost` 0.001 and `status` `'paid'` is "Paid"); in `tests/unit/services/sales.test.ts`, `getSalesByCustomerId` hydrates `date` and `payDueDate`

### Implementation for User Story 7

- [X] T035 [US7] Implement `list_by_customer` in `src-tauri/src/sales/list.rs` per research R5 (same statement shapes and `date DESC` order; derived values from the same computation as the list)
- [X] T036 [US7] Implement `getSalesByCustomerId` hydration in `src/services/sales.ts`; make the badge in `src/components/dialogs/customer-details-dialog.tsx` read `status` so T034 passes

**Checkpoint**: every sales screen is on the new backend; only `getAllSales` and `getSaleById` still
reject `NOT_IMPLEMENTED`.

---

## Phase 10: Polish & Cross-Cutting Concerns

- [X] T037 Check SC-001 traceability: list every test in the current app's `tests/unit/prisma-actions/sales.test.ts` against its Rust equivalent (in `tests/sales.rs` or `tests/sales_list.rs`) in a comment block at the top of `src-tauri/tests/sales.rs`; all 19 must map, with the payment test marked as translated to D7 (research R9)
- [X] T038 Add a Rust test in `src-tauri/tests/sales_list.rs` that, for every sale in the fixture, the list row, the customer history entry and the sum of its items give the same total, remaining and status (SC-005)
- [X] T039 Check `tests/unit/lib/backend.test.ts` covers that `getAllSales` and `getSaleById` still reject `NOT_IMPLEMENTED` (FR-013), and that every new locale key exists in both `en.ts` and `ar.ts` (`tests/unit/lib/i18n-keys.test.ts`)
- [X] T040 Run all required gates from `CLAUDE.md` (fmt, clippy and tests with and without `--all-features`, `git diff --exit-code src/lib/bindings.ts`, lint, `db:types` + typecheck, `bun run test`), check that no temporary casts remain in `src/services/sales.ts`, and update `specs/005-sales/research.md` R7 if any frontend edit differs from it
- [ ] T041 Manually check quickstart.md §3 scenarios 1–11 with `bun run tauri dev` on a copy of `electron-sales.db`, in English and Arabic (scenarios 1–2 side by side with the current app), and record the results in `specs/005-sales/validation.md`
- [ ] T042 Run the real-data and speed check in quickstart.md §4 (SC-004, SC-007) with a `verify-db` build on copies of a production-sized database, and record the results in `specs/005-sales/validation.md`

---

## Dependencies & Execution Order

### Phase dependencies

- **Setup (T001–T003)**: none. T002 depends on T001.
- **Foundational (T004–T007)**: after T002 (T007 needs the fixture); blocks every story. T004 before
  T005 (codes used by the types and bindings). T006 before T011 and T015.
- **Write path US1 → US2 → US3 → US6**: share `src-tauri/tests/sales.rs` and `write.rs`, so they run
  one story at a time in that order. T015 reuses T011's allocation, so US2 follows US1.
- **Read path US4 → US5 → US7**: share `src-tauri/tests/sales_list.rs` and `list.rs`; they run in
  that order and may run alongside the write path.
- **Frontend**: tasks share `src/services/sales.ts`, `tests/unit/services/sales.test.ts` and
  `tests/unit/pages/sales.test.tsx`, so they run one at a time, alongside the backend lanes. T016
  follows T012 (`sale-dialog.tsx`, `sales-form.ts`); T020 touches `src/pages/purchases.tsx` and
  `tests/unit/pages/purchases.test.tsx` from spec 4.
- **Polish (T037–T042)**: after all stories. T041 and T042 are manual; T042 is required before the
  cutover gate.

### Within each story

Tests first, and seen failing → repo → service, page and dialog.

### Parallel opportunities

- T003 with T001/T002; T006 with T005 once T004 is done.
- In each story, the frontend test task ([P]) with the backend test task: T008/T010, T013/T014,
  T017/T018, T021/T022, T025/T026, T029/T030, T033/T034.
- Three lanes after Phase 2, since the stubs, bindings and adapter exist:
  - write lane: T008, T009, T011, T013, T015, T017, T019, T029, T031;
  - read lane: T021, T023, T025, T027, T033, T035;
  - frontend lane: T010, T012, T014, T016, T018, T020, T022, T024, T026, T028, T030, T032, T034,
    T036.

## Parallel Example: User Story 4

```text
Task: "T021 list tests + golden replay in src-tauri/tests/sales_list.rs"
Task: "T022 service mapping and page badge tests in tests/unit/services/sales.test.ts, tests/unit/pages/sales.test.tsx"
# then
Task: "T023 paged-list SQL in src-tauri/src/sales/list.rs"
Task: "T024 service mapping and page filter/badge in src/services/sales.ts, src/pages/sales.tsx"
```

## Implementation Strategy

### MVP first (US1 + US4)

1. Setup, then Foundational.
2. US1 (record) and US4 (browse): sales can be recorded and seen, matching the golden output.
3. Stop and validate: quickstart §3 scenarios 1–7.

### Incremental delivery

US2 (edit, the riskiest stock logic) → US3 (payment fix on both pages) → US5 (items, which edit
loading and the invoice need) → US6 (atomic delete) → US7 (customer history). Each adds a working,
tested slice; the `NOT_IMPLEMENTED` stubs disappear story by story. US5 is on the read lane and may
finish before US2 so the edit dialog can load in manual checks.

## Notes

- Commit after each task with Conventional Commits (`test:` for red tests, `feat:`, `chore:`, `docs:`).
- Never modify the current app's repository. The fixture script only reads it.
- Do not regenerate the fixtures of specs 1–4.
- Never run anything against `dev.db`, `app.db.adopted` or a real user database; use copies.

## Phase 11: Convergence

- [X] T043 Make the expired-stock warning in `src/components/dialogs/sale-dialog.tsx` follow the form's current lines. Today `expiredUnits` is memoized on the `form.watch('products')` array, which is edited in place, so it is not recomputed: raising a line's quantity leaves the old count, and a new sale shows no warning after a product is chosen. First add red tests in `tests/unit/components/sale-dialog.test.tsx` (clock frozen, a product with 2 expired and 3 valid units): in edit mode, changing the quantity from 1 to 5 changes the warning from 1 to 2; in a new sale, choosing the product shows a warning of 1 per FR-016 and US1/AC9 (partial)
- [X] T044 Make the status select filter work in `src/components/table-column-filter.tsx`: its `'select'` case has no `value` or `onValueChange`, so choosing Paid, Partial or All never sets the column filter and every sale stays listed. First add a red test that renders the real `TableColumnFilter` (the page test mocks it) and checks that choosing each option sets the column's filter value. The component is shared, so this also makes the purchases status filter work; keep `tests/unit/pages/purchases.test.tsx` green per US4/AC3, US4/AC5 and D2 (partial)
- [X] T045 Add the missing key `New paid amount cannot exceed remaining cost` to `src/i18n/locales/en.ts` and `ar.ts` (the payment dialog shows it, and Arabic users currently see the English key); first add it to `tests/unit/lib/i18n-keys.test.ts` and see it fail per US3/AC4 and FR-014 (partial)
- [X] T046 In `src-tauri/tests/sales.rs`, extend the edit rollback test with a forced failure at the `Customer` insert of an edit that creates a new customer, and one at a later step of the same edit, checking that nothing changed (no new customer) per SC-002 (partial)
- [X] T047 In `src/components/dialogs/invoice-dialog.tsx`, show the sale row's returned `gross` as the sale invoice's "Total Amount" instead of re-deriving it as `totalCost + discount`, with a red test in `tests/unit/components/invoice-dialog.test.tsx` first (purchases unchanged) per FR-005 (partial)

## Phase 12: Fixes requested after convergence

- [X] T048 Open an empty sale form after a successful save in `src/pages/sales.tsx`, keeping a cancelled or failed draft; red test first in `tests/unit/pages/sales-add-form.test.tsx` per D10
- [X] T049 Accept payment in full when the float total is just under it (`src/components/dialogs/sale-dialog.tsx`) and report float noise as zero remaining (`src-tauri/src/sales/list.rs`); red tests first in `tests/unit/components/sale-dialog.test.tsx` and `src-tauri/tests/sales_list.rs` per D11
