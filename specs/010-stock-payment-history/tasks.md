---

description: "Task list for spec 010: stock movements and payment records"
---

# Tasks: Stock movements and payment records

**Input**: Design documents from `/specs/010-stock-payment-history/`

**Prerequisites**: plan.md, spec.md, research.md, data-model.md, contracts/ipc-commands.md, quickstart.md

**Tests**: required. The spec's success criteria SC-002 to SC-005 are tests, and Constitution VI is
test-first, so every story writes its tests first and sees them fail.

**Organization**: tasks are grouped by user story (spec.md). US1–US4 are P1; US5 is P2.

**Safety**: never open, copy or run anything against the repository's `dev.db` or real user
databases inside the repository. Real databases are used only through `IM_REAL_DB_DIR` outside the
repository (research R11). The repository is public.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1–US5 from spec.md

## Path Conventions

- Backend: `src-tauri/src/`, tests in `src-tauri/tests/`, migrations in `src-tauri/migrations/`.
- Frontend: `src/`, tests in `tests/unit/`.
- A new command needs entries in `collect_commands!` (`src-tauri/src/lib.rs`), `AppManifest`
  (`src-tauri/build.rs`) and `allow-<command>` in BOTH `src-tauri/capabilities/main.json` and
  `src-tauri/capabilities/mobile.json`. Regenerate bindings with
  `cargo test --manifest-path src-tauri/Cargo.toml --test bindings`.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: the migration skeleton and the test rule change that every later task builds on.

- [X] T001 Create `src-tauri/migrations/20261221000000_stock_payment_history/migration.sql` with the three tables and their indexes only (no backfill, no triggers yet): `StockMovement` per data-model.md `StockMovement.id`, `StockMovement.batchId`, `StockMovement.change`, `StockMovement.type`, `StockMovement.createdAt`, `StockMovement.userId`, `StockMovement.userName`, `StockMovement.note`, `StockMovement.saleId`, `StockMovement.purchaseId`, `StockMovement.reference`, `StockMovement.beforeUpgrade`; `Payment` per data-model.md `Payment.id`, `Payment.saleId`, `Payment.purchaseId`, `Payment.amountCents`, `Payment.kind`, `Payment.createdAt`, `Payment.userId`, `Payment.userName`; `DataIssue` per data-model.md `DataIssue.id`, `DataIssue.inventoryId`, `DataIssue.kind`, `DataIssue.batchId`, `DataIssue.saleId`, `DataIssue.purchaseId`, `DataIssue.detail`, `DataIssue.detectedAt`, `DataIssue.resolvedAt`, `DataIssue.resolvedBy`, including the partial unique index on open issues
- [X] T002 Add the new migration's SHA-256 line to `src-tauri/migrations/CHECKSUMS` (re-run after every later edit of the migration file)
- [X] T003 Update `src-tauri/tests/migrations.rs`: add the new name to `EXPECTED_NAMES`; change `migrations_have_no_transaction_control_or_trigger_statements` so copied Electron migrations keep both rules, while an explicit list of Tauri-only migrations may contain `CREATE TRIGGER … BEGIN … END;` and trigger bodies are skipped by the transaction-control check (research R8; the reason is recorded in plan.md Complexity Tracking)
- [X] T004 [P] Add `assert_ledger_consistent(connection)` to `src-tauri/tests/common/mod.rs`: checks the four invariants in data-model.md "Invariants" (quantity = sum of movements, `round(paidAmount*100)` = sum of cents, no batch below 0 without an open `negative_stock` issue, plus a helper to snapshot all `StockMovement` and `Payment` rows so a later call can assert none changed)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: database rules, the `ledger` module, error codes and the acting user. Every story needs them.

**⚠️ CRITICAL**: no user story work can begin until this phase is complete.

- [X] T005 Write failing tests in `src-tauri/tests/ledger_triggers.rs`: inserting a movement adjusts `ProductBatch.quantity`; inserting a payment recomputes `paidAmount` from cents (never increments); updating or deleting a movement or payment while its parent exists aborts; a batch cannot be inserted below 0 or lowered below 0, but a batch already at −2 may rise; deleting a batch removes its movements; deleting a sale or purchase removes its payments and leaves its movements untouched (their `StockMovement.saleId`/`purchaseId` keep the old id, data-model.md); deleting a user who has movements or payments is not blocked by the new tables; **prove** whether a cascaded child's `BEFORE DELETE` trigger still sees the deleted parent (research R5 open point) and record the result in research.md R5
- [X] T006 Append the triggers to the end of the migration file (after any backfill that later tasks add above them) in `src-tauri/migrations/20261221000000_stock_payment_history/migration.sql`: `stock_movement_apply`, `stock_movement_no_update`, `stock_movement_no_delete`, `payment_apply_sale`, `payment_apply_purchase` (writing data-model.md `Sale.paidAmount` and `Purchase.paidAmount` as stored copies that keep any pre-upgrade sub-cent remainder), `payment_no_update`, `payment_no_delete`, `product_batch_not_negative_insert`, `product_batch_not_negative_update` (data-model.md `ProductBatch.quantity`, research R3), `product_batch_in_use`, `product_in_use` (research R4); if T005 shows cascades still see the parent, use the fallback in research R5 instead; refresh CHECKSUMS; make T005 pass
- [X] T007 [P] Add error codes `ProductInUse`, `PaidExceedsTotal`, `PaidBelowZero`, `InvalidPaymentAmount`, `IssueNotAcknowledgeable` to `src-tauri/src/error.rs` (classified as not reported in `is_reported`), and map SQLite trigger aborts: `NEGATIVE_STOCK` → `InsufficientStock`, `BATCH_IN_USE` → `BatchInUse`, `PRODUCT_IN_USE` → `ProductInUse`, `IMMUTABLE` → `Internal` (contracts/ipc-commands.md "New error codes")
- [X] T008 [P] Add the five codes' messages to `src/lib/backend-errors.ts` and translations to `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts`
- [X] T009 Create the `ledger` module skeleton in `src-tauri/src/ledger/mod.rs` (types `MovementType`, `PaymentKind`, `IssueKind`, `BatchMovement`, `PaymentRecord`, `DataIssue` with serde/specta derives matching contracts/ipc-commands.md) and `pub mod ledger` in `src-tauri/src/lib.rs`
- [X] T010 Implement the acting user in `src-tauri/src/ledger/mod.rs`: `acting_user(tx, user_id) -> Actor { id, user_name, is_admin }` returning `NOT_FOUND` for an unknown user, and `require_admin(actor)` returning `NOT_ADMIN` (research R10)
- [X] T011 Implement `record_movement(tx, actor, batch_id, change, type, note, link)` in `src-tauri/src/ledger/movements.rs`: skips `change == 0`, writes `StockMovement.userName` from the actor and `StockMovement.reference` from the sale or purchase (date, customer or provider name, short id) per data-model.md `StockMovement.reference`; trims `StockMovement.note` and limits it to 500 characters (data-model.md `StockMovement.note`); refuses with `InsufficientStock` before the trigger would
- [X] T012 Implement cents conversion in `src-tauri/src/ledger/payments.rs`: `to_cents(f64) -> Result<i64>` rejecting non-finite values and more than 2 decimals beyond 1e-9 (`InvalidPaymentAmount`), and `record_payment(tx, actor, target, cents, kind)` writing `Payment.amountCents`, `Payment.kind`, `Payment.userName` per data-model.md (research R6); unit tests in the same file
- [X] T013 Add a source test `src-tauri/tests/single_writer.rs` that fails if any file under `src-tauri/src/` other than the migration contains `UPDATE ProductBatch SET quantity`, `paidAmount = paidAmount`, or `INSERT INTO ProductBatch` with a non-zero quantity, or writes `StockMovement`/`Payment`/`DataIssue` outside `src-tauri/src/ledger/` (research R1)

**Checkpoint**: triggers and the ledger API exist; `single_writer.rs` is expected to fail until US1 and US2 are done.

---

## Phase 3: User Story 1 - Every stock change is recorded (Priority: P1) 🎯 MVP

**Goal**: every stock change writes movements in the same transaction; net change on edits; corrections with a note.

**Independent Test**: run every stock operation on a migrated test database and call `assert_ledger_consistent` after each one; story 1 AC1 gives +10, −4, +1, −2 and quantity 5.

### Tests for User Story 1 ⚠️ write first, see them fail

- [X] T014 [P] [US1] Write `src-tauri/tests/stock_movements.rs`: spec story 1 AC1–AC6; a sale line spread across batches then edited (one net movement per batch); a purchase edit lowering a received quantity below remaining stock is refused; a purchase line adding to an existing shared batch; dates-only batch edits write nothing; `assert_ledger_consistent` after every step (SC-002)
- [X] T015 [P] [US1] Extend the existing golden replays to also call `assert_ledger_consistent` without changing any expected value: `src-tauri/tests/sales_fixture.rs`, `src-tauri/tests/purchases_fixture.rs`, `src-tauri/tests/products_fixture.rs` (allocation order must stay identical, research R2)
- [X] T016 [P] [US1] Write rollback tests in `src-tauri/tests/interruption.rs`: a `TEMP` trigger raising on the N-th `StockMovement` insert during create, edit and delete of sales and purchases and during a batch correction leaves every table unchanged (SC-005, research R12 part 1)

### Implementation for User Story 1

- [X] T017 [US1] Change `create`/`update_in_transaction` in `src-tauri/src/products/repo.rs`: insert the batch with quantity 0 then a `starting_quantity` movement; a quantity change in an edit writes one `stock_correction` with the note; add `userId` and `note` to `ProductBatchInput` in `src-tauri/src/products/mod.rs` and pass them from `src-tauri/src/products/commands.rs`
- [X] T018 [US1] Rework allocation in `src-tauri/src/sales/write.rs` per research R2: a `temp._sale_edit_held` table of this sale's old per-batch totals; allocation reads `quantity + held` with the unchanged ORDER BY; create and edit share the path; after allocating, one `sale`/`sale_edited` movement per batch whose total changed; delete writes `sale_deleted` movements; remove every direct `ProductBatch.quantity` write
- [X] T019 [US1] Change `src-tauri/src/purchases/write.rs`: receive writes `purchase_received` (new batches inserted at 0 first), edit writes one `purchase_edited` per non-zero delta, delete writes `purchase_deleted`; keep the `PURCHASE_STOCK_SOLD` rule; remove every direct quantity write
- [X] T020 [US1] Add a `userId: String` argument to `delete_sale`, `delete_purchase` and `delete_product_batch` in `src-tauri/src/sales/commands.rs`, `src-tauri/src/purchases/commands.rs`, `src-tauri/src/products/commands.rs`, and resolve the actor in each write path (sales and purchases already carry `userId` in their inputs)
- [X] T021 [US1] Make flagged batches admin-only in `src-tauri/src/products/repo.rs`: an edit of a batch with an open `negative_stock` issue calls `require_admin`, and the issue is closed in the same transaction when the result is ≥ 0 (data-model.md `DataIssue.resolvedAt`, `DataIssue.resolvedBy`)
- [X] T022 [US1] Frontend: send `userId` from `useCurrentUserStore` for batch create, edit and delete and for sale and purchase delete in `src/services/products.ts`, `src/services/sales.ts`, `src/services/purchases.ts` and `src/lib/backend.ts`; add an optional note field to the batch edit form in `src/components/dialogs/inventory-dialog.tsx` (shown only when the quantity changed, en/ar keys in `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts`)
- [X] T023 [P] [US1] Update `tests/unit/services/products.test.ts`, `tests/unit/services/sales.test.ts`, `tests/unit/services/purchases.test.ts` for the `userId` arguments and the note
- [X] T024 [US1] Regenerate `src/lib/bindings.ts`; run the Rust and frontend gates

**Checkpoint**: US1 works alone: quantities are always the sum of movements.

---

## Phase 4: User Story 2 - Payments are recorded, not overwritten (Priority: P1)

**Goal**: first payment on create, a `payment` per Update Payment, a `correction` for edit-form changes, refusal when paid would exceed the total.

**Independent Test**: create a sale of 1000 with 600 paid, record 400 → 1000 Paid; record 0.50 instead → 600.50; edit paid to 550 → correction −50; `assert_ledger_consistent` after each step.

### Tests for User Story 2 ⚠️ write first, see them fail

- [X] T025 [P] [US2] Write `src-tauri/tests/payments.rs`: spec story 2 AC1–AC6 for sales and purchases (SC-003), `INVALID_PAYMENT_AMOUNT` for 0, negative, above remaining, 3 decimals and NaN; `PAID_EXCEEDS_TOTAL` and `PAID_BELOW_ZERO` on edits; 1000 payments of 0.01 sum to exactly 10.00; admin-only edits of a sale with an open `paid_out_of_range` or `rounded` issue
- [X] T026 [P] [US2] Extend `src-tauri/tests/interruption.rs` with rollback on the N-th `Payment` insert for create, edit and Update Payment

### Implementation for User Story 2

- [X] T027 [US2] In `src-tauri/src/sales/write.rs`: create inserts the sale with `paidAmount` 0 then `record_payment(payment)` when paid > 0; edit computes the difference in cents and writes one `correction`, rejecting `PaidBelowZero`/`PaidExceedsTotal` against the new total (spec 4/5 money terms, 0.005 tolerance); call `require_admin` when the sale has an open `paid_out_of_range` or `rounded` issue; never write data-model.md `Sale.paidAmount` directly (only through payments); `update_payment` validates `0.01 ≤ amount ≤ remaining` in Rust and writes a `payment`; add `userId` to `SalePaymentInput` in `src-tauri/src/sales/mod.rs`; close an open `paid_out_of_range` issue when 0 ≤ paid ≤ total (data-model.md `DataIssue.kind`)
- [X] T028 [US2] The same in `src-tauri/src/purchases/write.rs` and `PurchasePaymentInput` in `src-tauri/src/purchases/mod.rs`, including the `require_admin` check for flagged purchases and never writing data-model.md `Purchase.paidAmount` directly
- [X] T029 [US2] Frontend: send `userId` in `src/components/dialogs/update-payment-dialog.tsx` through `src/services/sales.ts` and `src/services/purchases.ts`; show the new error codes as today's translated messages, keeping the dialog open on failure; show `PAID_EXCEEDS_TOTAL` in `src/components/dialogs/sale-dialog.tsx` and `src/components/dialogs/purchase-dialog.tsx`
- [X] T030 [P] [US2] Update `tests/unit/components/update-payment-dialog.test.tsx` and `tests/unit/components/sale-dialog.test.tsx` for `userId` and the new errors
- [X] T031 [US2] Update `src-tauri/src/smoke.rs` so the mobile smoke records a payment and an edit correction and checks the paid amount
- [X] T032 [US2] Regenerate bindings; run the gates; `src-tauri/tests/single_writer.rs` now passes

**Checkpoint**: US1 and US2 together: stock and money are both append-only.

---

## Phase 5: User Story 3 - Past sales and purchases never change silently (Priority: P1)

**Goal**: used batches and products cannot be deleted by code or database; deletes leave reversing movements; inventory delete still removes everything.

**Independent Test**: delete a batch and a product used on a sale: both refused, invoice unchanged.

### Tests for User Story 3 ⚠️ write first, see them fail

- [X] T033 [P] [US3] Write `src-tauri/tests/deletion_rules.rs`: spec story 3 AC1–AC4 (SC-004); a raw `DELETE FROM Product`/`DELETE FROM ProductBatch` on a used row is refused by the database with the mapped codes; the sale's `get_sale_items` and invoice values are byte-identical before and after; an unused batch with a starting quantity deletes with its movements; deleting an inventory removes its movements, payments and data issues and leaves other inventories untouched (research R4)

### Implementation for User Story 3

- [X] T034 [US3] Map the `PRODUCT_IN_USE`/`BATCH_IN_USE` trigger errors in `src-tauri/src/products/repo.rs` (`delete`) and keep its existing code check; leave `deleteProduct` not implemented in `src/lib/backend.ts`
- [X] T035 [US3] Confirm `src-tauri/src/inventories/repo.rs` `delete` still succeeds with the new triggers (sales and purchases first); if T005 showed cascades need explicit deletes, delete `DataIssue`, `Payment` and `StockMovement` rows explicitly in that order inside the transaction
- [X] T036 [US3] Add the `PRODUCT_IN_USE` message to the delete error handling in `src/pages/inventory.tsx`

**Checkpoint**: invoices can no longer change after the fact.

---

## Phase 6: User Story 4 - Upgrade existing data safely (Priority: P1)

**Goal**: the migration fills movements, payments and issues so every figure is identical; invalid data is listed, never changed.

**Independent Test**: run the migration on the committed fixture databases; every quantity, paid, remaining, status, dashboard and report figure is unchanged, with no exceptions.

### Tests for User Story 4 ⚠️ write first, see them fail

- [X] T037 [P] [US4] Write `src-tauri/tests/upgrade.rs`: for each committed `src-tauri/tests/fixtures/electron-*.db`, copy it, migrate it up to the migration before this one, snapshot every batch quantity, paid, remaining, status, dashboard and report figure with the existing Rust functions, apply this migration, snapshot again and compare with **no exceptions**; then `assert_ledger_consistent`; plus synthetic cases for spec story 4 AC1–AC5 (opening balance +5; payment marked before upgrade with the sale date; −2 batch kept and listed and not sellable; out-of-range and negative paid listed; 33.333 paid kept exactly, payment of 3333 cents, listed as `rounded`, and still 33.333 + 10.00 = 43.333 after a later payment, research R7)
- [X] T038 [P] [US4] Write `src-tauri/tests/upgrade_real.rs`, `#[ignore]`, driven by `IM_REAL_DB_DIR`, reusing the comparison from T037 and printing differences, issues and timings (research R11, quickstart §4); share the snapshot code through `src-tauri/tests/common/mod.rs`
- [X] T039 [P] [US4] Extend `src-tauri/tests/interruption.rs` with the killed-process tests: the test binary re-runs itself as a child that blocks inside a sale transaction and, separately, inside this migration; the parent kills it and asserts the database is fully saved or unchanged (SC-005, research R12 part 2); confirm `src-tauri/tests/migrations.rs` fault injection on the last migration leaves the file byte-identical

### Implementation for User Story 4

- [X] T040 [US4] Write the backfill in `src-tauri/migrations/20261221000000_stock_payment_history/migration.sql`, between the tables and the triggers, following data-model.md "Upgrade backfill" steps 1–5: movements from `PurchaseItem` and `SaleItem` (`StockMovement.beforeUpgrade` = 1, `StockMovement.userName` from `User.username`), opening balances, `before_upgrade` payments in cents (data-model.md `Payment.amountCents`) leaving data-model.md `Sale.paidAmount` and `Purchase.paidAmount` unchanged, and `DataIssue` rows for `negative_stock`, `paid_out_of_range` and `rounded` (data-model.md `DataIssue.kind`, `DataIssue.detail` holding the exact old paid amount); UUIDs from `randomblob(16)` formatted as v4; refresh CHECKSUMS
- [X] T041 [US4] Implement the startup check in `src-tauri/src/ledger/check.rs` (research R9): two grouped queries, idempotent `mismatch` issues, nothing changed; call it from `src-tauri/src/startup/mod.rs` after the window is shown, logging its duration; test it in `src-tauri/tests/upgrade.rs` by corrupting a stored copy directly
- [X] T042 [US4] Implement `list_data_issues` and `acknowledge_data_issue` in `src-tauri/src/ledger/issues.rs` and `src-tauri/src/ledger/commands.rs` (admin only; `ISSUE_NOT_ACKNOWLEDGEABLE` for `negative_stock` and `paid_out_of_range`; label built from product and batch dates or the sale/purchase reference); register both commands in `src-tauri/src/lib.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/main.json`, `src-tauri/capabilities/mobile.json`; tests in `src-tauri/tests/upgrade.rs`
- [X] T043 [US4] Add `hasIssue` to the paged rows in `src-tauri/src/products/repo.rs`, `src-tauri/src/sales/list.rs`, `src-tauri/src/purchases/list.rs` with one `EXISTS` on `DataIssue` using its index; pin the plan with `EXPLAIN QUERY PLAN` in `src-tauri/tests/sales_list.rs` and `src-tauri/tests/purchases_list.rs`; keep every other field identical
- [X] T044 [US4] Frontend: `src/services/ledger.ts` (issues list and acknowledge, date hydration) wired in `src/lib/backend.ts`; a "Needs attention" section for admins in `src/components/settings/needs-attention.tsx` added to `src/pages/settings.tsx` (list with kind, label, detail, detected date; acknowledge button for `rounded` and `mismatch`; link to the record); a warning badge for `hasIssue` rows in `src/pages/inventory.tsx`, `src/pages/sales.tsx`, `src/pages/purchases.tsx`; en/ar keys; logical properties only
- [X] T045 [P] [US4] Write `tests/unit/components/needs-attention.test.tsx` (hidden for workers, acknowledge visibility per kind, Arabic RTL) and `tests/unit/services/ledger.test.ts`
- [X] T046 [US4] Regenerate bindings; run the gates

**Checkpoint**: an existing user's database upgrades with every figure unchanged.

---

## Phase 7: User Story 5 - See the history (Priority: P2)

**Goal**: batch history and payment history, in English and Arabic, on narrow screens.

**Independent Test**: after story 1's scenario, the batch history shows four rows with resulting quantities 10, 6, 7, 5; a deleted sale shows "sale deleted" and no broken link.

### Tests for User Story 5 ⚠️ write first, see them fail

- [X] T047 [P] [US5] Add history tests to `src-tauri/tests/stock_movements.rs` and `src-tauri/tests/payments.rs`: order (newest first), `resultingQuantity` from the running sum (research R13), `reference` kept after delete, `beforeUpgrade` flags, payment kinds; `EXPLAIN QUERY PLAN` uses `StockMovement(batchId, createdAt)` and the payment indexes
- [X] T048 [P] [US5] Write `tests/unit/components/batch-history-dialog.test.tsx` and `tests/unit/components/payment-history-dialog.test.tsx`: rows, type labels in en and ar, link only when `saleId`/`purchaseId` is set, no horizontal scroll class on narrow widths

### Implementation for User Story 5

- [X] T049 [US5] Implement `get_batch_history` in `src-tauri/src/ledger/movements.rs` and `get_sale_payments`/`get_purchase_payments` in `src-tauri/src/ledger/payments.rs`, exposed in `src-tauri/src/ledger/commands.rs` per contracts/ipc-commands.md; register the three commands in `src-tauri/src/lib.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/main.json`, `src-tauri/capabilities/mobile.json`
- [X] T050 [US5] Add the history calls to `src/services/ledger.ts` and `src/lib/backend.ts` with date hydration
- [X] T051 [P] [US5] Create `src/components/dialogs/batch-history-dialog.tsx` (date, type, change with sign, resulting quantity, user, note, link or reference; narrow-screen card layout from spec 9)
- [X] T052 [P] [US5] Create `src/components/dialogs/payment-history-dialog.tsx` (date, amount, user, correction / before-upgrade label)
- [X] T053 [US5] Add "History" actions to batch rows in `src/pages/inventory.tsx` and "Payments" actions to rows in `src/pages/sales.tsx` and `src/pages/purchases.tsx`, including the mobile row menus; en/ar keys in `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts`
- [X] T054 [US5] Regenerate bindings; run the gates

**Checkpoint**: all stories work.

---

## Phase 8: Polish & Cross-Cutting Concerns

- [ ] T055 [P] Measure SC-006 with `upgrade_real.rs` on a production-sized copy (quickstart §4): list, dashboard and report timings before and after, startup check under 200 ms; record results in `specs/010-stock-payment-history/research.md` (manual, maintainer)
- [X] T056 [P] Update `CLAUDE.md`: add `src-tauri/src/ledger/` to Source layout, the rule that only `ledger` writes movements, payments and issues, and the `IM_REAL_DB_DIR` test command
- [X] T057 [P] Add the `ui-i18n-logical` checks for the three new components in `tests/unit/components/ui-i18n-logical.test.tsx`
- [ ] T058 Run quickstart.md §3 manual checks on Windows and one phone (manual, maintainer)
- [X] T059 Run every gate from `CLAUDE.md`, including `--all-features` and `git diff --exit-code src/lib/bindings.ts`
- [ ] T060 Run `src-tauri/tests/upgrade_real.rs` on at least two real databases from `IM_REAL_DB_DIR` and record "0 differences", the issues found and the timings in `specs/010-stock-payment-history/research.md` (SC-001; manual, maintainer)
- [X] T061 Write the PR description stating that it changes the IPC contract and adds a migration, with the constitution deviations from `specs/010-stock-payment-history/plan.md` Complexity Tracking (Constitution Development Workflow)

---

## Dependencies & Execution Order

### Phase Dependencies

- Setup (Phase 1) → Foundational (Phase 2) → user stories.
- US1 (Phase 3) and US2 (Phase 4) both edit `sales/write.rs` and `purchases/write.rs`: run US1 first, then US2.
- US3 (Phase 5) needs the triggers from T006 only; it can run alongside US1/US2 except T035, which waits for T005's finding.
- US4 (Phase 6) needs US1 and US2 (the backfill must match what the code writes) and adds `hasIssue` to list files after US1/US2 changed them.
- US5 (Phase 7) needs US1 and US2 (it reads their rows); its UI can start once the contract types exist (T009).
- Polish after all stories.

### Within Each Story

- Tests first and failing, then implementation, then bindings and gates.
- The migration file is edited by T001, T006 and T040: always keep triggers last and refresh CHECKSUMS (T002).

### Parallel Opportunities

- T004 with T001–T003; T007 and T008 together.
- In each story, the test tasks marked [P] run together.
- US3's T033 can be written while US1 is implemented.
- T051 and T052 in parallel; T055–T057 and T060 in parallel.

## Parallel Example: User Story 1

```text
T014 stock_movements.rs   |  T015 golden replay checks  |  T016 rollback tests
then T017 → T018 → T019 → T020 → T021 (same transaction code paths, sequential)
T022 frontend  |  T023 frontend tests
```

## Implementation Strategy

### MVP (User Story 1)

Phases 1–3: every stock change is recorded and the quantity is the sum of its movements. Do not ship
alone: the migration has no backfill until US4, so an MVP build is for tests only.

### Incremental Delivery

1. US1 + US2: stock and money are append-only (tests only).
2. US3: deletes are safe.
3. US4: the upgrade fills history for existing users. **First shippable point.**
4. US5: history screens.

Spec 10 ships no networking; specs 11–14 build on these tables.

## Phase 9: Convergence

- [X] T062 Add page-level tests in `tests/unit/pages/` that open the batch history from `src/pages/inventory.tsx` and the payment history from `src/pages/sales.tsx` and `src/pages/purchases.tsx`, show the "Needs attention" badge for rows with `hasIssue`, and show the settings section only for admins in `src/pages/settings.tsx`, in English and Arabic per FR-050, FR-051, FR-052, SC-007 (partial)
- [X] T063 Add a test in `tests/unit/components/purchase-dialog.test.tsx` that a `PAID_EXCEEDS_TOTAL` or `PAID_BELOW_ZERO` error shows its translated message and keeps the dialog open, matching what T030 covers for the sale dialog, per FR-023 (partial)
- [X] T064 Extend `src-tauri/tests/smoke.rs` so its step assertions include the new `verify_payments` step that `src-tauri/src/smoke.rs` records, per T031 (partial)
- [X] T065 Decide and record whether deleting an unused batch that has an open `negative_stock` issue needs an admin: either call `require_admin` for it in `src-tauri/src/products/repo.rs` `delete_batch` with a test, or note in `specs/010-stock-payment-history/spec.md` Edge Cases that it does not, per FR-044 (partial)
