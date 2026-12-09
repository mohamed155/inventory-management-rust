# Tasks: Products and Batches (the Inventory page)

**Input**: Design documents from `/specs/003-products-batches/`
**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
[quickstart.md](./quickstart.md)

**Tests**: required. Constitution Principle VI (test-first parity) and SC-001 require the current app's
in-scope product tests to be translated before the code. Every test task must be run and seen failing
before its implementation task.

**Organization**: by user story, in the spec's priority order. All backend work is in one domain
(`products/`), so backend tasks of different stories touch the same files and run one story at a
time; frontend tasks are marked [P] where their files differ.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1–US5 from spec.md

## Path Conventions

Backend in `src-tauri/` (sources `src-tauri/src/`, tests `src-tauri/tests/`), frontend in `src/`,
frontend tests in `tests/unit/`, scripts in `scripts/` (plan.md "Project Structure").

**Registering a command** means three entries: `collect_commands!` in `src-tauri/src/lib.rs`,
`AppManifest` in `src-tauri/build.rs` and `allow-<command>` in `src-tauri/capabilities/main.json`
(`tests/commands_acl.rs` checks this). Then regenerate `src/lib/bindings.ts` with
`cargo test --manifest-path src-tauri/Cargo.toml --test bindings`.

**Storage format** for every date the app writes: data-model.md "Storage format" (research P3).

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: golden data from the current app, and project documentation.

- [X] T001 Write `scripts/make-products-fixtures.ts` per research P8, following `scripts/make-contacts-fixtures.ts`: create a fresh migrated database, run the current app's own `product.action.ts` (and Prisma for purchase/sale items) with `TZ=Africa/Cairo` and fixed ids to seed the data P8 lists (equal names, NULL and Arabic descriptions, `%`/`_` names, decimal prices, both `isExpirable` values, a product with no batches, NULL dates, batches at exactly 00:00:00.000, 23:30, 23:59:59.999 local and 00:10 next day, legacy `YYYY-MM-DD HH:MM:SS` batch dates written with SQL, linked purchase and sale items, two inventories), then write `src-tauri/tests/fixtures/electron-products.db` and `src-tauri/tests/fixtures/products-golden.json` (paged cases for every sort × direction × pages, each filter alone and combined with the date bounds as sent, expected ids, `totalQuantity` per row and total; picker ids in order; stored text of every date column). Read the current app only
- [X] T002 Run `bun run scripts/make-products-fixtures.ts`, check that `git diff --stat src-tauri/tests/fixtures` shows only the two new files, and add a smoke test `src-tauri/tests/products_fixture.rs` that the fixture opens, migrates as already current, and the golden JSON parses with the expected case counts
- [X] T003 [P] Add the `products/` folder, the new fixtures and `scripts/make-products-fixtures.ts` (with its "run only on purpose" warning) to `CLAUDE.md`'s source layout and commands

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: error codes, types, stub commands and test helpers that every story needs.

**⚠️ CRITICAL**: no story work starts before this phase is done.

- [X] T004 Add `ProductNotInInventory` (`PRODUCT_NOT_IN_INVENTORY`) and `BatchInUse` (`BATCH_IN_USE`) to `ErrorCode` in `src-tauri/src/error.rs`, the two codes with their en/ar keys (research P6) to `src/lib/backend-errors.ts`, and the keys to `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts`
- [X] T005 Create `src-tauri/src/products/{mod.rs,repo.rs,commands.rs}` and `pub mod products;` in `src-tauri/src/lib.rs`: the types from contracts/ipc-commands.md "Shapes" (`Product`, `ProductBatch`, `StockRow`, `ProductPick`, `BatchWithProduct`, `DayRange`, `ProductBatchListParams` with a closed sort enum and `SortDirection` from `contacts.rs`, `ProductBatchInput`), all params/input types with `deny_unknown_fields`; repo functions returning `NOT_IMPLEMENTED`; the 6 commands (`get_product_batches_paginated`, `get_product_batches`, `get_products`, `create_product_batch`, `update_product_batch`, `delete_product_batch`) going through `Db::run` (count through `ipc_count`), registered in all three places; regenerate `src/lib/bindings.ts`
- [X] T006 Add products golden helpers to `src-tauri/tests/common/mod.rs`: copy `electron-products.db` to a temp file, open it migrated, load and deserialize `products-golden.json`, and a helper that installs a TEMP trigger on the test's own connection to force a failure on a chosen table's insert or update (research P4)

**Checkpoint**: the 6 commands exist in the bindings and reject `NOT_IMPLEMENTED`; gates pass.

---

## Phase 3: User Story 1 - Browse stock in the active inventory (Priority: P1) 🎯 MVP

**Goal**: the Inventory page lists, sorts and filters the active inventory's batches exactly as today,
with total quantities and working expiry indicators.

**Independent Test**: golden replay passes for every case; quickstart §3 scenarios 1–4.

### Tests for User Story 1 ⚠️ (write first, see them fail)

- [X] T007 [US1] In new `src-tauri/tests/products.rs`, translate the `getAllProductBatchesPaginated` tests from the current app's `products.test.ts` ("returns page 1 of 10 with correct total", "returns page 2 with remaining records"), then add: replay of every paged case in `products-golden.json` (ids in order, `totalQuantity` per row, total); inventory separation; `totalQuantity` unaffected by filters and paging (spec US1 scenario 2); near-midnight day filters including the exact-midnight and legacy-format rows; page past the end; page 0 → `INTERNAL`; unknown params field rejected; every returned date in `toISOString` form
- [X] T008 [P] [US1] Update `tests/unit/services/products.test.ts` for `getAllProductBatchesPaginated`: the page's `DataParams` maps to the closed params per contracts "Services mapping" (allowed sorts only, `contains` → text, `quantity.equals` → integer, `0` kept, `1.5` or `NaN` → `{ data: [], total: 0 }` with no backend call (research P7a), `gte`/`lte` → `{ from, to }` ISO strings, empty values dropped, unknown keys dropped), and the result's `productionDate`, `expirationDate`, `createdAt`, `updatedAt` become `Date` (`null` stays `null`). Rewrite the existing delegation tests for `getAllProductsPaginated`, `getProductById`, `createProduct`, `updateProduct` and `deleteProduct` to expect `NOT_IMPLEMENTED` (research P9, SC-001)

### Implementation for User Story 1

- [X] T009 [US1] Implement `list_paginated` in `src-tauri/src/products/repo.rs` with the statement shapes of research P1 and data-model.md "List query": joins `orderby_1`/`j0`/`j1` only when needed and in that order, conditions in the stated order, sort from the closed enum (`Product.name`, `Product.description` via `orderby_1`; `ProductBatch.quantity`, `ProductBatch.productionDate`, `ProductBatch.expirationDate`, `ProductBatch.createdAt` on the batch; none → `id ASC`), no tie-break, date bounds re-formatted to the storage format and bound as text, then the product follow-up query and the grouped `SUM` for `totalQuantity` (data-model.md "Stock row"), and the count query; dates converted with `time::parse_db`/`time::to_bridge`
- [X] T010 [US1] Wire `getAllProductBatchesPaginated` in `src/lib/backend.ts` to `get_product_batches_paginated` and implement the mapping and hydration in `src/services/products.ts` so T008 passes; update `tests/unit/lib/backend.test.ts` for the wiring

**Checkpoint**: US1 tests and golden replay pass; the page browses real data.

---

## Phase 4: User Story 2 - Add stock (Priority: P1)

**Goal**: a new product with its first batch, or a new batch of an existing product, saved all or
nothing, with translated errors.

**Independent Test**: quickstart §3 scenarios 5–6; forced-failure tests leave nothing behind.

### Tests for User Story 2 ⚠️

- [X] T011 [US2] In `src-tauri/tests/products.rs`, translate the 8 `createProductBatch` tests from `products.test.ts`, then add: missing unit price → 0 and missing `isExpirable` → true on a new product (data-model.md `Product.unitPrice`, `Product.isExpirable`); supplied `id` used for an existing product and ignored for a new one (data-model.md `ProductBatch.id`); product of another inventory and missing product → `PRODUCT_NOT_IN_INVENTORY` with nothing saved; missing inventory → `NOT_FOUND`; new product without name → `INTERNAL`; forced failure on the batch insert (TEMP trigger) leaves no product and no batch (SC-003); `isExpirable` update and batch insert are atomic; written dates and timestamps match the storage format byte for byte (data-model.md `ProductBatch.productionDate`, `ProductBatch.expirationDate`, `ProductBatch.createdAt`, `Product.createdAt`, `Product.updatedAt`); decimal price and long name round-trip unchanged (data-model.md `Product.name`, `Product.description`)
- [X] T012 [P] [US2] In `tests/unit/services/products.test.ts`, test `createProductBatch`: only `ProductBatchInput` keys are sent, an empty `productId` or `id` is dropped, `Date` values become ISO strings, `undefined` dates are omitted

### Implementation for User Story 2

- [X] T013 [US2] Implement `create` in `src-tauri/src/products/repo.rs` per data-model.md "Rules" 1 and 2 in one `BEGIN IMMEDIATE` transaction. Existing product: check data-model.md `Product.id` and `Product.inventoryId` against the active inventory; optional data-model.md `Product.isExpirable` and `Product.updatedAt` update. New product: insert with a generated data-model.md `Product.id`, `Product.name` and `Product.description` as entered, `Product.unitPrice` and `Product.isExpirable` defaults, `Product.inventoryId` from the active inventory, `Product.createdAt` and `Product.updatedAt` now; FK failure on this insert → `NOT_FOUND`. Batch insert: data-model.md `ProductBatch.id` (supplied only for an existing product, else generated), `ProductBatch.productId`, `ProductBatch.quantity`, `ProductBatch.productionDate` and `ProductBatch.expirationDate` as sent, `ProductBatch.createdAt` now. Every date in the storage format; returns the batch
- [X] T014 [US2] Wire `createProductBatch` in `src/lib/backend.ts` and the input picking in `src/services/products.ts` so T012 passes
- [X] T015 [P] [US2] Write `tests/unit/pages/inventory.test.tsx` (red) for the save path: a rejected create shows the error's translated message as a toast and the page does not raise an unhandled rejection; then add `.catch` → `toast.error(error.message)` to the create call in `src/pages/inventory.tsx` (research P7)

**Checkpoint**: adding stock works and fails cleanly.

---

## Phase 5: User Story 3 - Edit a stock row (Priority: P1)

**Goal**: product and batch changes saved together; missing records give "not found"; nothing partial.

**Independent Test**: quickstart §3 scenario 7; forced-failure tests.

### Tests for User Story 3 ⚠️

- [X] T016 [US3] In `src-tauri/tests/products.rs`, translate the 4 `updateProductBatch` tests from `products.test.ts`, then add: missing unit price → 0 (data-model.md `Product.unitPrice`); `isExpirable` unchanged when not sent (data-model.md `Product.isExpirable`); missing dates cleared (data-model.md `ProductBatch.productionDate`, `ProductBatch.expirationDate`); `ProductBatch.quantity` saved as sent with no history check; missing batch → `NOT_FOUND` and the product unchanged; missing product → `NOT_FOUND` and the batch unchanged; no `productId` → `INTERNAL`; forced failure on the batch update (TEMP trigger) keeps the product unchanged (SC-003); `Product.updatedAt` written in the storage format
- [X] T017 [P] [US3] In `tests/unit/services/products.test.ts`, test `updateProductBatch` input picking and date conversion (as T012)

### Implementation for User Story 3

- [X] T018 [US3] Implement `update` in `src-tauri/src/products/repo.rs` per data-model.md "Rules" 3 in one transaction: update the product found by the input's data-model.md `ProductBatch.productId` (`Product.name`, `Product.description`, `Product.unitPrice` default, `Product.isExpirable` only if sent, `Product.updatedAt` now), then the batch (data-model.md `ProductBatch.quantity`, `ProductBatch.productionDate` and `ProductBatch.expirationDate` cleared when missing); 0 rows on either → `NOT_FOUND` with rollback; returns the batch
- [X] T019 [US3] Wire `updateProductBatch` in `src/lib/backend.ts` and `src/services/products.ts` so T017 passes; extend `tests/unit/pages/inventory.test.tsx` (red first) for a rejected update and add the `.catch` → toast to the update call in `src/pages/inventory.tsx`

**Checkpoint**: editing works and fails cleanly.

---

## Phase 6: User Story 4 - Pickers used by other screens (Priority: P1)

**Goal**: the product and batch pickers return the same contents and order as today.

**Independent Test**: golden picker replay; the product, purchase and sale dialogs fill their pickers.

### Tests for User Story 4 ⚠️

- [X] T020 [US4] In `src-tauri/tests/products.rs`, translate "includes isExpirable in the returned fields" from `products.test.ts`, then add: golden order for both pickers per inventory; a product with no batches is in the product picker; each batch picker row carries its full product with dates in `toISOString` form; `EXPLAIN QUERY PLAN` assertions pinning each picker query's observed plan (research P2)
- [X] T021 [P] [US4] In `tests/unit/services/products.test.ts`, test that `getAllProducts` and `getAllProductBatches` call the adapter with the active inventory and that the batch picker's batch and nested product dates are hydrated

### Implementation for User Story 4

- [X] T022 [US4] Implement `list_products` (`SELECT … FROM Product WHERE inventoryId = ? LIMIT -1 OFFSET 0`, keeping `id`, `name`, `isExpirable`) and `list_batches` (the batch picker statement of research P1 plus the product follow-up) in `src-tauri/src/products/repo.rs`
- [X] T023 [US4] Wire `getAllProducts` and `getAllProductBatches` in `src/lib/backend.ts` and their hydration in `src/services/products.ts` so T021 passes

**Checkpoint**: all P1 stories work.

---

## Phase 7: User Story 5 - Delete a stock row (Priority: P2)

**Goal**: unused batches are deleted; batches used by purchases or sales are refused with a translated
message (D5); every delete error is shown.

**Independent Test**: quickstart §3 scenario 8.

### Tests for User Story 5 ⚠️

- [X] T024 [US5] In `src-tauri/tests/products.rs`, translate "removes the batch record" from `products.test.ts`, then add: returns the deleted row; missing → `NOT_FOUND`; a batch with a purchase item and one with a sale item → `BATCH_IN_USE` with the batch and every item unchanged; deleting a product's last batch keeps the product and it stays in the product picker; deleting an inventory still cascades to its products and batches (FR-019)
- [X] T025 [P] [US5] Extend `tests/unit/pages/inventory.test.tsx` (red): a rejected delete shows the translated message as a toast and refetches, with no unhandled rejection

### Implementation for User Story 5

- [X] T026 [US5] Implement `delete` in `src-tauri/src/products/repo.rs` per data-model.md "Rules" 4 in one transaction: missing → `NOT_FOUND`; `EXISTS` on `PurchaseItem.batchId` or `SaleItem.batchId` → `BATCH_IN_USE`; otherwise `DELETE … RETURNING`
- [X] T027 [US5] Wire `deleteProductBatch` in `src/lib/backend.ts` and `src/services/products.ts`, and add `.catch` → `toast.error(error.message)` plus refetch to the delete call in `src/pages/inventory.tsx` so T025 passes

**Checkpoint**: all five stories work; no product-batch method used by a screen rejects
`NOT_IMPLEMENTED`; the six product-level methods still do (FR-021).

---

## Phase 8: Polish & Cross-Cutting Concerns

- [X] T028 Check SC-001 traceability: list every test in the current app's `tests/unit/prisma-actions/products.test.ts` against its Rust equivalent in a comment block at the top of `src-tauri/tests/products.rs`; the 16 in-scope tests must map and the 2 `getProductBatch` tests are marked out of scope (research P9)
- [X] T029 Check `tests/unit/lib/backend.test.ts` covers that `getAllProductsPaginated`, `getProductById`, `createProduct`, `updateProduct`, `deleteProduct` and `getProductBatchById` still reject `NOT_IMPLEMENTED` (FR-021)
- [X] T030 Run all required gates from `CLAUDE.md` (fmt, clippy and tests with and without `--all-features`, `git diff --exit-code src/lib/bindings.ts`, lint, `db:types` + typecheck, `bun run test`), and update `specs/003-products-batches/research.md` P7 if any frontend edit differs from it
- [ ] T031 Manually check quickstart.md §3 scenarios 1–9 with `bun run tauri dev` on a copy of `electron-products.db`, in English and Arabic (scenario 9 side by side with the current app), and record the results in `specs/003-products-batches/validation.md`
- [ ] T032 Run the real-data check in quickstart.md §4 (SC-002, SC-006) with a `verify-db` build on a copy of a production-sized database, and record the results in `specs/003-products-batches/validation.md`

---

## Dependencies & Execution Order

### Phase dependencies

- **Setup (T001–T003)**: none. T002 depends on T001.
- **Foundational (T004–T006)**: after T002 (T006 needs the fixture); blocks every story. T004 before
  T005 (the error codes are used by the types and bindings).
- **US1 (Phase 3)**: after Foundational. It is the MVP.
- **US2 → US3 → US4 → US5**: each after Foundational. Their backend tasks share
  `src-tauri/tests/products.rs` and `src-tauri/src/products/repo.rs`, so run them one story at a time
  in that order. Their frontend tasks share `src/services/products.ts`,
  `tests/unit/services/products.test.ts` and `tests/unit/pages/inventory.test.tsx`, so frontend tasks
  also run one at a time, but alongside the backend tasks of the same or another story.
- **Polish (T028–T032)**: after all stories. T031 and T032 are manual; T032 is required before the
  cutover gate.

### Within each story

Tests first, and seen failing → repo → adapter, service and page.

### Parallel opportunities

- T003 with T001/T002.
- In each story, the frontend test task ([P]) with the backend test task: T007/T008, T011/T012,
  T016/T017, T020/T021, T024/T025.
- T015 (page save path) alongside T013.
- A backend lane (T007, T009, T011, T013, T016, T018, T020, T022, T024, T026) and a frontend lane
  (T008, T010, T012, T014, T015, T017, T019, T021, T023, T025, T027) can run as two concurrent lanes
  after Phase 2, since the stubs and bindings already exist.

## Parallel Example: User Story 1

```text
Task: "T007 paged-list tests + golden replay in src-tauri/tests/products.rs"
Task: "T008 service params-mapping and hydration tests in tests/unit/services/products.test.ts"
# then
Task: "T009 paged-list SQL in src-tauri/src/products/repo.rs"
Task: "T010 adapter + service mapping in src/lib/backend.ts, src/services/products.ts"
```

## Implementation Strategy

### MVP first (User Story 1)

1. Setup, then Foundational.
2. US1: the Inventory page lists, sorts and filters real data, matching the golden output.
3. Stop and validate: quickstart §3 scenarios 1–4.

### Incremental delivery

US2 (add stock) → US3 (edit) → US4 (pickers, which the purchase and sale specs need) → US5 (delete with
the D5 rule). Each adds a working, tested slice; the `NOT_IMPLEMENTED` stubs for the six screen
methods disappear story by story.

## Notes

- Commit after each task with Conventional Commits (`test:` for red tests, `feat:`, `chore:`, `docs:`).
- Never modify the current app's repository. The fixture script only reads it.
- Do not regenerate spec 1's or spec 2's fixtures.
- Never run anything against `dev.db`, `app.db.adopted` or a real user database; use copies.

---

## Phase 9: Convergence

- [X] T033 Align `update` in `src-tauri/src/products/repo.rs` with the current app's treatment of an omitted description, or record the difference: today `updateProductBatch` passes `description: undefined` straight to Prisma, which leaves the stored description unchanged, while the Rust update always writes `description = ?2` and so clears it to NULL when the input omits it. The dialog always sends a description, so no screen path differs; either make an omitted description keep the stored value (with a red test in `src-tauri/tests/products.rs` first) or add the accepted difference to research P4 per FR-011 and Constitution II (partial) Resolved by recording the accepted difference in research P4 (the dialog always sends a description).
