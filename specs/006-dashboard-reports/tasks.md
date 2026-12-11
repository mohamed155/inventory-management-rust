# Tasks: Dashboard and reports (inventory alerts, payment reminders, financial summaries)

**Input**: Design documents from `/specs/006-dashboard-reports/`
**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
[quickstart.md](./quickstart.md)

**Tests**: required. Constitution Principle VI (test-first parity), SC-001 (the 20 reference tests
translated) and SC-002 (time zones and date forms) require the tests before the code. Run every test
task and see it fail before its implementation task. Reports page tests are the exception: that page
does not change, so its tests guard current behavior and may pass at once.

**Organization**: by user story, in the spec's order (US1–US4 are P1, US5 is P2). Rust tests are
split into two files, so that two backend lanes never edit the same file:

- `src-tauri/tests/dashboard_dates.rs` holds the local-date figures (US1, US5), implemented in
  `dashboard/dates.rs`;
- `src-tauri/tests/dashboard.rs` holds the shared pieces (Phase 2) and the SQL figures (US2, US3,
  US4), implemented in `dashboard/figures.rs`;
- `src-tauri/tests/dashboard_fixture.rs` holds the fixture smoke test, the golden replay of the SQL
  figures and the consistency checks (figures lane and Polish).

This splits plan.md's `tests/dashboard.rs` into two files; nothing else in the plan's structure
changes.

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

**Clock and zone in tests** (research R1, R7): Rust tests never read the clock and never set `TZ`.
They pass `today = 2026-12-10` (or a date the test names) and a converter: a fixed UTC+2 or UTC+3
offset, or the two-season converter (UTC+2 for January dates, UTC+3 for July dates) for the
daylight-saving case. **Date forms** (research R2): "all four forms" means the same instant stored as
`…+00:00`, `…Z`, `YYYY-MM-DD HH:MM:SS[.fff]` and integer milliseconds. **Tolerances**: unpaid means
remaining ≥ 0.005; a remaining whose absolute value is below 1e-6 is 0; sums of months are compared
with the cards within 1e-6 (research R5).

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: golden data from the current app, and project documentation.

- [X] T001 Write `scripts/make-dashboard-fixtures.ts` per research R7, following `scripts/make-sales-fixtures.ts`: create a fresh migrated database and seed baseline rows with fixed ids (two inventories, users, customers with and without phone, providers with and without phone, products with distinct stock totals, batches including one created without a purchase), then run the current app's own actions with `TZ=Africa/Cairo` (`createPurchase`, `createSale`, and the products and contacts actions) to create: records over several months; discounts; fully paid, partly paid and unpaid sales and purchases (no overpaid record); a batch grown through two purchases at different costs; a batch bought again after a sale; distinct earliest due dates per customer and per provider. Write `src-tauri/tests/fixtures/electron-dashboard.db` and `src-tauri/tests/fixtures/dashboard-golden.json` with the outputs of the clock-independent functions per inventory: total purchases, total sales, due from customers, due to providers, low-stock products at the default threshold 15, top-5 customers and providers (name, phone, amount, due date, order), and monthly sales and purchases. Do not write expiring, overdue or profit output (they use the clock or change under D9). Read the current app only; do not touch the fixtures of specs 1–5
- [X] T002 Run `bun run scripts/make-dashboard-fixtures.ts`, check that `git diff --stat src-tauri/tests/fixtures` shows only the two new files, and add a smoke test in new `src-tauri/tests/dashboard_fixture.rs` that the fixture opens, migrates as already current, and the golden JSON parses with the expected entry counts
- [X] T003 [P] Add the `dashboard/` folder, the new fixtures and `scripts/make-dashboard-fixtures.ts` (with its "run only on purpose" warning) to `CLAUDE.md`'s source layout and commands

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: error code, result types, the 12 commands, the date and money helpers, and test helpers.

**⚠️ CRITICAL**: no story work starts before this phase is done.

- [X] T004 Add `InvalidDashboardSetting` (`INVALID_DASHBOARD_SETTING`) to `ErrorCode` in `src-tauri/src/error.rs`; map it in `src/lib/backend-errors.ts` to the key `Expiry warning and low stock threshold must be whole numbers of 0 or more`; add that key to `tests/unit/lib/i18n-keys.test.ts` (see it fail), then to `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts` with plan.md's Arabic; add the code to `tests/unit/lib/backend-errors.test.ts`
- [X] T005 Create `src-tauri/src/dashboard/{mod.rs,sql.rs,figures.rs,dates.rs,commands.rs}` and `pub mod dashboard;` in `src-tauri/src/lib.rs`. In `mod.rs`: the result types of contracts/ipc-commands.md "Result types" (`OverduePayments`, `ExpiringBatch`, `ExpiredBatch`, `LowStockProduct`, `UpcomingPayment` with data-model.md `Customer.phone` / `Provider.phone` as `Option<String>`, `MonthlyPoint`), camelCase, `deny_unknown_fields`, 32-bit integer counts; and `LocalClock` holding `today: NaiveDate` and a UTC→local converter (research R1). In `figures.rs` and `dates.rs`: one `pub` core function per figure, taking a connection, the inventory id and (where needed) the `LocalClock`, returning `NOT_IMPLEMENTED`. The expiring and stock-alert core functions take the raw `days`/`threshold` as `f64` and call `validate_setting` first, so tests through the core functions also cover the validation. `instant_ms`, the money expressions, the local-date conversion, `is_overdue`, `validate_setting` and every core function are `pub`, reachable from `tests/` through `pub mod dashboard`. In `commands.rs`: the 12 commands of contracts/ipc-commands.md with their snake_case names, `days`/`threshold` as `f64`, each going through `Db::run`, building the clock from `chrono::Local` (`Local::now().date_naive()` and `Local`), then calling the core function; register all 12 in the three places; regenerate `src/lib/bindings.ts`. In `src/lib/backend.ts`, wire the 12 adapter methods to the generated commands, make `days` and `threshold` required, add `getExpiredProducts`, type `phone` as `string | null` and add `overdue: boolean` to the top-5 rows; update the adapter-name mapping and the out-of-scope list in `tests/unit/lib/backend.test.ts`. Temporary casts in `src/services/dashboard.ts` are allowed until each story's service task replaces them; typecheck passes at the Phase 2 checkpoint
- [X] T006 Add dashboard helpers to `src-tauri/tests/common/mod.rs`: open a fresh migrated temp database; copy `electron-dashboard.db` to a temp file and open it; load and deserialize `dashboard-golden.json`; `LocalClock` builders for a fixed UTC offset and for the two-season converter; seed helpers that insert an inventory, product (with data-model.md `Product.unitPrice`), batch (with data-model.md `ProductBatch.expirationDate`, absent allowed, in a chosen date form), customer and provider (phone absent allowed), purchase with items and sale with items (date and due date in a chosen date form, paid amount, discount)
- [X] T007 In new `src-tauri/tests/dashboard.rs`, write the red tests for the shared pieces: `instant_ms` gives the same integer for one instant in all four forms and equals `time::parse_db(..).timestamp_millis()` (research R2); the local date of an instant under UTC+2, UTC+3 and the two-season converter (22:30 UTC on 28 February is 1 March at UTC+2; 21:30 UTC on 30 June is 1 July under the two-season converter, 22:30 UTC on 31 December is 1 January); `is_overdue(due, today, zone)` is false for a due date of today (00:00 and 23:59 local), true for yesterday, for each date form (D7); `validate_setting` accepts 0, 1, 90 and 1e12, and rejects -1, 2.5, NaN, +∞ and -∞ with `INVALID_DASHBOARD_SETTING` and `detail` `"days"` or `"threshold"` as passed (data-model.md "Validation" `days`, `threshold`); the dashboard's remaining expression equals spec 5's `sales::list` remaining for every sale of `electron-sales.db` and spec 4's `purchases::list` remaining for every purchase of `electron-purchases.db`, including a float-noise record that must read 0 (FR-004)
- [X] T008 Implement so T007 passes: in `src-tauri/src/dashboard/sql.rs`, the `instant_ms` helper (research R2, formatted only with fixed column names) and the gross, total and remaining expressions copied from `purchases/list.rs` and `sales/list.rs` (no items → gross 0; remaining with absolute value below 1e-6 → 0; unpaid = remaining ≥ 0.005); in `src-tauri/src/dashboard/dates.rs`, the UTC→local date conversion through `LocalClock` and `is_overdue`; in `src-tauri/src/dashboard/commands.rs`, `validate_setting` per data-model.md "Validation" (finite, whole, ≥ 0, no upper limit), called first by the expiring and stock-alert core stubs

**Checkpoint**: the 12 commands exist in the bindings and reject `NOT_IMPLEMENTED` (an invalid
`days`/`threshold` already returns `INVALID_DASHBOARD_SETTING`); gates pass.

---

## Phase 3: User Story 1 - Products about to expire (Priority: P1) 🎯 MVP (with US2)

**Goal**: the Dashboard lists batches expiring within the window, with stock, by local day, and a
separate "Expired" group for expired batches that still have stock.

**Independent Test**: quickstart §3 scenarios 1, 2 and 7; `dashboard_dates.rs` in two time zones.

### Tests for User Story 1 ⚠️ (write first, see them fail)

- [X] T009 [US1] In new `src-tauri/tests/dashboard_dates.rs`, translate the 2 `getExpiringProducts` tests of the current app's `tests/unit/prisma-actions/dashboard.test.ts` with dates relative to `today` (research R8), then add for `get_expiring_products`' core function: spec US1 AC1–AC6 with a 90-day window (yesterday not listed, today listed, day 90 listed, day 91 not, soonest first); quantity 0 in the window not listed (D3); no expiration date never listed (data-model.md `ProductBatch.expirationDate`); window 0 lists only today; a window too large for calendar arithmetic (1e12) has no upper end; ties ordered by product name then batch id; a batch expiring today stored in each of the four forms under UTC+2 and UTC+3 is listed and is not expired, and one expiring yesterday is not listed (SC-002, D5); inventory separation; `expirationDate` returned in the bridge form; `days` of -1, 2.5 and NaN → `INVALID_DASHBOARD_SETTING` with `detail` `"days"` (data-model.md "Validation" `days`, FR-001). For the expired group (FR-013, D10): AC7 (expired with stock listed, longest-expired first, then name, then batch id; quantity 0 not listed; empty when none; expiring today is not expired); `daysSinceExpiry` = today − local expiry date in calendar days (1 for yesterday), across the two-season converter
- [X] T010 [P] [US1] Frontend tests (red): in `tests/unit/services/dashboard.test.ts`, `getExpiringProducts(days)` passes `days` unchanged and hydrates `expirationDate` to `Date`; new `getExpiredProducts()` does the same and hydrates its rows; a rejected `INVALID_DASHBOARD_SETTING` reaches the caller as a `BackendError` with the translated message. In `tests/unit/pages/dashboard.test.tsx`: the "Expired products" group appears above the expiring list with name, `Expired: <date>` and the badge `1 day ago` / `3 days ago` built from `day`/`days` and `ago`; it is hidden when the list is empty; a failed expiring request shows the translated "whole numbers" message in place of the expiring list's empty state

### Implementation for User Story 1

- [X] T011 [US1] Implement the expiring and expired core functions in `src-tauri/src/dashboard/dates.rs` per data-model.md "Figures" (`expiring`, `expired`) and research R1/R3: one SQL read of the inventory's batches with an expiration date and quantity > 0 with the product name, after `validate_setting`, then filter, order and compute `daysSinceExpiry` in Rust on local dates (`checked_add_days` overflow → no upper end); data-model.md `ProductBatch.expirationDate` read through `time::parse_db`; quantities that do not fit 32 bits → `INTERNAL`, so T009 passes
- [X] T012 [US1] In `src/services/dashboard.ts`, hydrate `expirationDate` for both lists, add `getExpiredProducts()` with its query key, and remove the temporary casts for them; in `src/pages/dashboard.tsx`, add the Expired group per plan.md (same layout as the expiring entries, logical properties, shown only when non-empty) and show the error message in place of the expiring list when its request fails; in `src/lib/query-client.ts`, make `INVALID_DASHBOARD_SETTING` neither retry nor show the global "Database error" toast, since the page shows the message itself (red test first in `tests/unit/lib/query-client.test.tsx`); add `Expired products`, `Expired` and `ago` to `tests/unit/lib/i18n-keys.test.ts`, `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts` with plan.md's Arabic, so T010 passes

**Checkpoint**: expiring and expired stock show on the Dashboard by local day.

---

## Phase 4: User Story 2 - Stock alerts (Priority: P1) 🎯 MVP (with US1)

**Goal**: every product at or below the threshold is listed, products without batches included,
lowest total first, ties by name.

**Independent Test**: quickstart §3 scenario 3; golden replay of stock alerts.

### Tests for User Story 2 ⚠️

- [X] T013 [US2] In `src-tauri/tests/dashboard.rs`, translate the 2 `getLowStockProducts` tests of `dashboard.test.ts`, then add for the core function: spec US2 AC1 (15 listed, 16 not, lowest first); a product with no batches listed with total 0 (D4); expired units counted in the total (AC3); equal totals ordered by name, then id (D8); threshold 0 lists only totals of 0; threshold 1e12 lists every product; inventory separation; a total that does not fit 32 bits → `INTERNAL`; `threshold` of -1, 2.5 and NaN → `INVALID_DASHBOARD_SETTING` with `detail` `"threshold"` (data-model.md "Validation" `threshold`, FR-001). In `src-tauri/tests/dashboard_fixture.rs`, replay the golden stock alerts per inventory (names, totals, order)
- [X] T014 [P] [US2] Frontend tests (red) in `tests/unit/pages/dashboard.test.tsx`: a row with total 0 shows "Out of stock" and others "Low stock"; a failed low-stock request shows the translated "whole numbers" message in place of the stock alerts' empty state; in `tests/unit/services/dashboard.test.ts`, `getLowStockProducts(threshold)` passes `threshold` unchanged

### Implementation for User Story 2

- [X] T015 [US2] Implement the stock-alerts core function in `src-tauri/src/dashboard/figures.rs` per data-model.md "Figures" (`stock alerts`) and research R3: products `LEFT JOIN` batches, `COALESCE(SUM(quantity), 0) <= ?` with the validated threshold bound as `REAL`, ordered by total, name, id, so T013 passes
- [X] T016 [US2] In `src/services/dashboard.ts`, remove the temporary cast for the stock alerts; in `src/pages/dashboard.tsx`, show the error message in place of the stock alerts when their request fails, so T014 passes

**Checkpoint**: both inventory alert lists work; US1 + US2 make the MVP.

---

## Phase 5: User Story 3 - Customers about to pay and providers about to be paid (Priority: P1)

**Goal**: up to 5 customers and 5 providers with unpaid records, earliest due date first, with the
amount due and an `overdue` flag from the backend.

**Independent Test**: quickstart §3 scenario 4; golden replay of both lists.

### Tests for User Story 3 ⚠️

- [X] T017 [US3] In `src-tauri/tests/dashboard.rs`, translate the 5 top-5 tests of `dashboard.test.ts` (3 customer, 2 provider; R8 notes the added name tie-break), then add for both core functions: spec US3 AC1 (6 customers → the 5 earliest); AC2 (remaining 30 due on the 5th, 20 due on the 2nd and a paid one due on the 1st → due date the 2nd, amount 50); AC3 (all paid or overpaid → absent; remaining 0.004 and float noise count as paid); AC4 and D7 (`overdue` false for due today, true for yesterday, under UTC+2 and UTC+3); AC5 (equal due instants ordered by name, then id); the earliest due date is found correctly when the records store it in different date forms (D5); phone absent → `null` (data-model.md `Customer.phone`, `Provider.phone`); name is `firstname || ' ' || lastname`; inventory separation; AC6 for providers and purchases. In `src-tauri/tests/dashboard_fixture.rs`, replay the golden top-5 lists (names, phones, amounts, due instants, order; `overdue` not compared)
- [X] T018 [P] [US3] Frontend tests (red): in `tests/unit/services/dashboard.test.ts`, both top-5 methods hydrate `payDueDate` to `Date` and keep `phone: null` and `overdue`; in `tests/unit/pages/dashboard.test.tsx`, with the clock frozen at a time where `new Date(payDueDate) < new Date()` would disagree, "(Overdue)" follows the returned `overdue` flag only, and a `null` phone shows nothing

### Implementation for User Story 3

- [X] T019 [US3] Implement both top-5 core functions in `src-tauri/src/dashboard/figures.rs` per data-model.md "Figures" (`top customers`, `top providers`) and research R3: unpaid records grouped by customer or provider id with `MIN(instant_ms(payDueDate))` and `SUM(remaining)`, ordered by that instant, name, id, `LIMIT 5`; `payDueDate` returned in the bridge form; `overdue` from `dates::is_overdue`, so T017 passes
- [X] T020 [US3] In `src/services/dashboard.ts`, hydrate `payDueDate` for both lists and remove their temporary casts; in `src/pages/dashboard.tsx`, replace the page's `new Date(payDueDate) < new Date()` with the row's `overdue` (FR-004), so T018 passes

**Checkpoint**: every Dashboard figure comes from the new backend.

---

## Phase 6: User Story 4 - Reports summary cards (Priority: P1)

**Goal**: six cards with cash totals, gross profit from batch cost as of the sale, due amounts that
ignore overpayments, and overdue sales by local day.

**Independent Test**: quickstart §3 scenario 5; golden replay of the cash and due cards.

### Tests for User Story 4 ⚠️

- [X] T021 [US4] In `src-tauri/tests/dashboard.rs`, translate the remaining 11 tests of `dashboard.test.ts` (total sales 2, total purchases 2, total profit 1, due from customers 2, due to providers 2, overdue 2): total sales changed to the sum of paid amounts (comment `D1`), profit changed to gross profit with the expected value worked out from batch cost (comment `D9`), overdue dates relative to `today`. Then add: spec US4 AC1–AC6; AC3's example (3 units at 10, discount 2, batch bought at 6 → profit 10, paid or not, whatever else was bought); AC7 (4 at 5 then 6 at 10, both before the sale → cost 8); AC8 (batch with no purchase → data-model.md `Product.unitPrice`, including a hand-typed price); AC9 (4 at 5 in March, sale in April, 6 at 10 in May → cost 5); a purchase at the same instant as the sale in a different date form counts; editing a purchase's date to after the sale changes that sale's cost to the fallback; purchase items whose quantities sum to 0 → fallback; a sale with no items → profit −discount; a sale below cost → negative profit; costs of 0 → cost 0; overpaid records do not lower due figures (D2); remaining 0.004 and float noise are not due and not overdue; overdue under UTC+2 and UTC+3 and for each date form (due today not counted, due yesterday with remaining 10 counted once with 10); empty inventory → every card 0 and overdue `{ count: 0, totalRemainingAmount: 0 }` (FR-005); `EXPLAIN QUERY PLAN` pins of the cost subquery (`PurchaseItem(batchId)`), the gross subqueries (`SaleItem(saleId)`, `PurchaseItem(purchaseId)`) and the inventory filters (`Sale(inventoryId)`, `Purchase(inventoryId)`) (research R9). In `src-tauri/tests/dashboard_fixture.rs`, replay the golden cards: total purchases and both due figures equal; total sales − Σ discount equals the golden total sales (D1)
- [X] T022 [P] [US4] In new `tests/unit/pages/reports.test.tsx`, with the dashboard service mocked: the six cards render the returned values in the chosen currency, including overdue count and amount, and zeros for an empty inventory (guards the unchanged page; may pass at once)

### Implementation for User Story 4

- [X] T023 [US4] Add to `src-tauri/src/dashboard/sql.rs` the batch-cost subquery of research R4 (with `NULLIF` and the data-model.md `Product.unitPrice` fallback), the cost of goods sold and the per-sale gross profit expressions; implement in `src-tauri/src/dashboard/figures.rs` the total sales (`SUM(paidAmount)`, D1), total purchases, profit (D9), due from customers, due to providers (unpaid only, D2) and overdue (unpaid sales read with their due date, `dates::is_overdue`, count and sum in Rust) core functions per data-model.md "Figures", each returning 0 when there are no rows, so T021 passes

**Checkpoint**: the Reports cards come from the new backend.

---

## Phase 7: User Story 5 - Monthly trends and comparison charts (Priority: P2)

**Goal**: one point per local month with sales or purchases, oldest first, with cash in, cash out and
gross profit.

**Independent Test**: quickstart §3 scenario 6; `dashboard_dates.rs` in two time zones and across a
daylight-saving change.

### Tests for User Story 5 ⚠️

- [X] T024 [US5] In `src-tauri/tests/dashboard_dates.rs`, add for the monthly core function: spec US5 AC1 (each month with a record listed once, oldest first, as `YYYY-MM`); AC2 (a sale at 00:30 local on 1 March under UTC+2, stored as 22:30 UTC on 28 February, counts in March, D6); the daylight-saving case in one request with the two-season converter (00:30 local on 1 January and on 1 July land in January and July, SC-002); the same sale stored in each of the four forms lands in the same month; AC3 (a month with sales and no purchases has purchases 0 and profit equal to its sales' gross profit); a month with only purchases has sales 0 and profit 0; a sale counts its cash and its profit in the month of its date; empty inventory → `[]`. Replay the golden monthly sales and purchases with a UTC converter, the sales compared with each month's discounts added back (D1); profit not compared (D9)
- [X] T025 [P] [US5] In `tests/unit/pages/reports.test.tsx`, the line and bar charts receive one point per returned month in order with the month label in its current form (guards the unchanged page; may pass at once)

### Implementation for User Story 5

- [X] T026 [US5] Implement the monthly core function in `src-tauri/src/dashboard/dates.rs` per data-model.md "Figures" (`monthly`) and research R3: one row per sale (date, paid amount, gross profit from T023's expressions) and one per purchase (date, paid amount), then group by local year and month in Rust and sort, so T024 passes. Needs T023

**Checkpoint**: both pages run on the new backend; no dashboard command rejects `NOT_IMPLEMENTED`.

---

## Phase 8: Polish & Cross-Cutting Concerns

- [X] T027 Check SC-001 traceability: list every test of the current app's `tests/unit/prisma-actions/dashboard.test.ts` against its Rust equivalent (in `tests/dashboard.rs` or `tests/dashboard_dates.rs`) in a comment block at the top of `src-tauri/tests/dashboard.rs`; all 20 must map, with the D1 and D9 changes marked (research R8)
- [X] T028 In `src-tauri/tests/dashboard_fixture.rs`, add the consistency checks of data-model.md "Consistency rules" on the fixture: for every top-5 customer, `amountDue` equals the sum of remaining of their unpaid sales from spec 5's customer history, and for every top-5 provider the same against spec 4's provider history (SC-003); due from customers equals the sum of remaining ≥ 0.005 over spec 5's sales list, and due to providers the same over spec 4's purchases list; the sums of `sales`, `purchases` and `profit` over all months equal the three cards within 1e-6 (US5 AC1, FR-010)
- [X] T029 Check that `tests/unit/lib/backend.test.ts` leaves no dashboard method on `rejectNotImplemented`, and that the 4 new keys exist in both `en.ts` and `ar.ts` (`tests/unit/lib/i18n-keys.test.ts`)
- [X] T030 Run all required gates from `CLAUDE.md` (fmt, clippy and tests with and without `--all-features`, `git diff --exit-code src/lib/bindings.ts`, lint, `db:types` + typecheck, `bun run test`), check that no temporary casts remain in `src/services/dashboard.ts`, and update `specs/006-dashboard-reports/research.md` if any decision changed during implementation
- [ ] T031 Manually check quickstart.md §3 scenarios 1–9 with `bun run tauri dev` on a scratch copy of `electron-dashboard.db`, in English and Arabic (scenario 6 on Windows in `Africa/Cairo`), and record the results in `specs/006-dashboard-reports/validation.md`
- [ ] T032 Run the real-data and speed check in quickstart.md §4 (SC-004, SC-005) with a `verify-db` build on copies of a production-sized database, including the hand-computed gross profit of at least 20 sales, and record the results in `specs/006-dashboard-reports/validation.md`

---

## Dependencies & Execution Order

### Phase dependencies

- **Setup (T001–T003)**: none. T002 depends on T001.
- **Foundational (T004–T008)**: after T002 (T006 needs the fixture); blocks every story. T004 before
  T005 (the code is used by the commands and bindings). T005 and T006 before T007; T007 before T008.
- **Dates lane, US1 → US5**: share `tests/dashboard_dates.rs` and `dashboard/dates.rs`. T026 also
  needs T023 (the gross-profit expressions in `sql.rs`); T024 may be written before T023.
- **Figures lane, US2 → US3 → US4**: share `tests/dashboard.rs`, `tests/dashboard_fixture.rs` and
  `dashboard/figures.rs`. It may run alongside the dates lane.
- **Frontend lane**: T010, T012, T014, T016, T018, T020, T022, T025 share
  `src/services/dashboard.ts`, `src/pages/dashboard.tsx` and their tests, so they run one at a time
  in that order, alongside the backend lanes. T022 and T025 share `tests/unit/pages/reports.test.tsx`.
- **Polish (T027–T032)**: after all stories. T028 needs T019, T023 and T026. T031 and T032 are manual;
  T032 is required before the cutover gate.

### Within each story

Tests first, and seen failing → core function → service and page.

### Parallel opportunities

- T003 with T001/T002.
- In each story, the frontend test task ([P]) with the backend test task: T009/T010, T013/T014,
  T017/T018, T021/T022, T024/T025.
- Three lanes after Phase 2, since the commands, bindings and adapter exist:
  - dates lane: T009, T011, T024, T026;
  - figures lane: T013, T015, T017, T019, T021, T023;
  - frontend lane: T010, T012, T014, T016, T018, T020, T022, T025.

## Parallel Example: User Story 1 and User Story 2

```text
Task: "T009 expiring and expired tests in src-tauri/tests/dashboard_dates.rs"
Task: "T013 stock-alert tests in src-tauri/tests/dashboard.rs and golden replay in dashboard_fixture.rs"
Task: "T010 service and Dashboard page tests in tests/unit/services/dashboard.test.ts, tests/unit/pages/dashboard.test.tsx"
# then
Task: "T011 expiring and expired in src-tauri/src/dashboard/dates.rs"
Task: "T015 stock alerts in src-tauri/src/dashboard/figures.rs"
Task: "T012 service, Expired group and locales"
```

## Implementation Strategy

### MVP first (US1 + US2)

1. Setup, then Foundational.
2. US1 (expiring and expired) and US2 (stock alerts): the inventory alerts, the main reason to open
   the Dashboard.
3. Stop and validate: quickstart §3 scenarios 1–3 and 7.

### Incremental delivery

US3 (payment reminders; completes the Dashboard) → US4 (Reports cards, the riskiest money logic) →
US5 (charts, reusing US4's profit expressions). Each adds a working, tested slice; the
`NOT_IMPLEMENTED` stubs disappear story by story.

## Notes

- Commit after each task with Conventional Commits (`test:` for red tests, `feat:`, `chore:`, `docs:`).
- Never modify the current app's repository. The fixture script only reads it.
- Do not regenerate the fixtures of specs 1–5.
- Never run anything against `dev.db`, `app.db.adopted` or a real user database; use copies.
- No new crates or npm packages (plan.md "Technical Context").

## Phase 9: Convergence

- [ ] T033 Give every Dashboard list entry a unique React key in `src/pages/dashboard.tsx` (Expired, expiring, stock alerts, top customers, top providers), writing a failing test in `tests/unit/pages/dashboard.test.tsx` first: render two batches of one product with the same expiration date, refetch with one of them gone and then with none, and expect exactly the returned rows. Today the keys are name plus date (or name), so a removed row can stay on screen after a refetch, including after switching inventory. The current app uses the same keys for its four lists, so note the fix as a deliberate difference per US1/AC1, US1/AC7 and Edge Cases "The active inventory changes" (partial)
