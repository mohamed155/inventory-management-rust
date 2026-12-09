# Tasks: Customers and Providers

**Input**: Design documents from `/specs/002-customers-providers/`
**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
[quickstart.md](./quickstart.md)

**Tests**: required. Constitution Principle VI (test-first parity) and SC-001 require the current app's
customer and provider tests to be translated before the code. Every test task must be run and seen
failing before its implementation task.

**Organization**: by user story, in the spec's priority order. Customers and providers are done
together inside each story; their files are separate, so those pairs are marked [P].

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

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: golden data from the current app, and project documentation.

- [X] T001 Write `scripts/make-contacts-fixtures.ts` per research C6: run with Bun against the current app's own `customer.actions.ts`, `provider.actions.ts`, purchase and sale actions (the same loading pattern as `scripts/make-fixtures.ts`), and build a migrated database with inventory A (≥ 25 customers, ≥ 25 providers) and inventory B (5 of each). Include ties on every sortable column (more than one page of them), NULL and blank phones and addresses, `ahmed`/`Ahmed`, Arabic names and addresses, `%` and `_` in values, insertion order unlike phone order, customers with sales and providers with purchases. Write `src-tauri/tests/fixtures/electron-contacts.db` and `src-tauri/tests/fixtures/contacts-golden.json`. The golden file holds the current app's results (row ids in order, totals) for every page × sort column × direction (including no sort) × filter combination listed in the script, both picker lists per inventory, and lookups of an existing and a missing id. The script must never write any other fixture or anything in the current app's repository
- [X] T002 Run `bun run scripts/make-contacts-fixtures.ts`, then check that `git diff --stat src-tauri/tests/fixtures/` shows only the two new files (spec 1's `electron-*.db` and `credentials.json` unchanged), and commit them
- [X] T003 [P] Add the customers and providers folders, `contacts.rs`, the new fixtures and `scripts/make-contacts-fixtures.ts` (with its "run only on purpose" warning) to the source layout and commands in `CLAUDE.md`

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: error codes and the shared contact rules every story uses.

**⚠️ CRITICAL**: no user story work can begin until this phase is complete.

- [X] T004 Add `PhoneConflict`, `CustomerHasSales` and `ProviderHasPurchases` to `ErrorCode` in `src-tauri/src/error.rs` (no change to the global `From<rusqlite::Error>` mapping, research C3), regenerate `src/lib/bindings.ts`, add the three codes to `errorKeys` in `src/lib/backend-errors.ts` (`PHONE_CONFLICT` → existing "This phone number is already registered"; the other two → the new keys), and add "Cannot delete a customer who has sales" / "لا يمكن حذف عميل لديه مبيعات" and "Cannot delete a provider who has purchases" / "لا يمكن حذف مورد لديه مشتريات" to `src/i18n/locales/en.ts` and `ar.ts` (contracts "New error codes")
- [X] T005 Write `src-tauri/tests/contacts_rules.rs` (red) for the shared helpers: phone normalization per data-model.md `Customer.phone` / `Provider.phone` (`" 0100 "` → `"0100"`, `""` and `"   "` → none); page/offset (`page` 1 → 0, 3 → 20, 0 → `INTERNAL`, overflow → `INTERNAL`); the filter builder puts `inventoryId = ?` first, adds one `LIKE ('%' || ? || '%')` clause per present filter joined with `AND`, adds no `ESCAPE` clause, and passes every value as a bound parameter, never in the SQL text (check clause structure and the parameter list, not the exact SQL string; exact results are pinned by the golden replay in T009/T010, research C1); and the constraint classifier (`SQLITE_CONSTRAINT_UNIQUE` 2067 → unique, `SQLITE_CONSTRAINT_FOREIGNKEY` 787 → foreign key, primary-key and others → neither)
- [X] T006 Implement `src-tauri/src/contacts.rs` (and `pub mod contacts;` in `src-tauri/src/lib.rs`) so T005 passes: `normalize_phone`, `page_offset`, a filter builder over a fixed list of `(column, value)` pairs from the closed params, `SortDirection`, and the constraint classifier (research C1, C3, C5)
- [X] T007 Add golden helpers to `src-tauri/tests/common/mod.rs`: copy `electron-contacts.db` to a temp file and open it as `Db`, and load `contacts-golden.json` into typed cases (inventory, params, expected ids and total)
- [X] T008 Create the empty modules `src-tauri/src/customers/{mod.rs,repo.rs,commands.rs}` and `src-tauri/src/providers/{mod.rs,repo.rs,commands.rs}`, declared in `src-tauri/src/lib.rs`, with the `Customer`, `Provider`, `CustomerInput`, `ProviderInput`, `CustomerListParams`, `ProviderListParams`, `CustomerSort`, `ProviderSort`, `CustomerFilter`, `ProviderFilter` and `Page<T>` types from contracts/ipc-commands.md ("Shapes"). The params and filters use `#[serde(deny_unknown_fields)]`, and the sort enums serialize to `firstname`, `lastname`, `phone`, `address`, `name` (research C5)

**Checkpoint**: codes, helpers and types exist; stories can start.

---

## Phase 3: User Story 1 - Browse customers and providers in the active inventory (Priority: P1) 🎯 MVP

**Goal**: the Customers and Providers pages show the active inventory's records, 10 per page, with the
same totals, sorting and filtering as the current app.

**Independent Test**: with `electron-contacts.db`, the golden replay passes for both domains, and the
pages show the same rows as the current app for quickstart scenarios 1–3.

### Tests for User Story 1 ⚠️ (write first, see them fail)

- [X] T009 [P] [US1] In `src-tauri/tests/customers.rs`, translate the `getAllCustomersPaginated` tests from the current app's `tests/unit/prisma-actions/customers.test.ts` ("page 1 of 10 with total of 15", "page 2 with 5 remaining", "sorts by firstname ascending"). Add: scope (inventory B's rows never returned or counted, with any filter), `deny_unknown_fields` rejects an extra field, and a golden replay asserting ids, order and total for every customer case in `contacts-golden.json`
- [X] T010 [P] [US1] In `src-tauri/tests/providers.rs`, the same for providers from `providers.test.ts` ("page 1 of 10 with total of 15", "sorts by name ascending"), plus scope, unknown-field rejection and the provider golden replay
- [X] T011 [P] [US1] In `tests/unit/services/customers.test.ts` and `tests/unit/services/providers.test.ts`, test that the paged-list services turn the page's `DataParams` into the closed params (allowed `orderProperty` → `sort`, other values → none; `orderDirection` → `direction`; `{ col: { contains } }` → `filter.col`, empty strings dropped, spaces kept) and hydrate `createdAt`/`updatedAt` on every item of `data` (contracts "Services mapping")

### Implementation for User Story 1

- [X] T012 [P] [US1] Implement the paged list and total in `src-tauri/src/customers/repo.rs` with the SQL shape of research C1: `WHERE inventoryId = ?` first per data-model.md `Customer.inventoryId`, filters on `Customer.firstname`, `Customer.lastname`, `Customer.phone`, `Customer.address`, `ORDER BY` the sort column or `id ASC` with no tie-break, `LIMIT 10 OFFSET`, and the count over the same filter. Read `Customer.createdAt` / `Customer.updatedAt` with spec 1's `time.rs` (R8)
- [X] T013 [P] [US1] Implement the same in `src-tauri/src/providers/repo.rs` for data-model.md `Provider.inventoryId`, `Provider.name`, `Provider.phone`, `Provider.address`, `Provider.createdAt`, `Provider.updatedAt`
- [X] T014 [US1] Add and register `get_customers_paginated` and `get_providers_paginated` in `src-tauri/src/customers/commands.rs` and `src-tauri/src/providers/commands.rs` (total through `ipc_count` inside `Db::run`), and regenerate `src/lib/bindings.ts`; T009 and T010 pass
- [X] T015 [US1] Wire `getAllCustomersPaginated` and `getAllProvidersPaginated` in `src/lib/backend.ts` to the new commands, implement the params mapping and hydration in `src/services/customers.ts` and `src/services/providers.ts`, and update `tests/unit/lib/backend.test.ts` where it lists methods that reject `NOT_IMPLEMENTED`; T011 passes

**Checkpoint**: both pages list, sort and filter real data.

---

## Phase 4: User Story 2 - Create and edit with phone uniqueness (Priority: P1)

**Goal**: the existing dialogs create and edit records with the current phone rules, a field-level
phone error on a clash, and translated "not found" errors.

**Independent Test**: quickstart scenarios 4 and 5 in both domains; the Rust phone tests pass.

### Tests for User Story 2 ⚠️

- [X] T016 [P] [US2] In `src-tauri/tests/customers.rs`, translate the "phone uniqueness" tests from `customers.test.ts` (blank phone stored as NULL and many allowed; create with a used phone rejected; update to another's phone rejected; update keeping its own phone allowed) and the "CRUD round-trip" create/update part. Add: a padded phone clashes; the same phone in inventory B and as a provider is allowed; update of a missing id → `NOT_FOUND`; create into a missing inventory → `NOT_FOUND`; names and address stored exactly as sent (`" A "`, `"  "`); `createdAt`/`updatedAt` written in R8 format and `updatedAt` refreshed by update; a 10,000-character name and address are stored and returned unchanged (no length limit, spec Edge Cases); with a `TEMP` trigger on the test's connection that inserts a clashing row `BEFORE INSERT` (and `BEFORE UPDATE`) on `Customer`, create and update → `PHONE_CONFLICT` and nothing saved (the failed statement rolls back the trigger's row too) (the unique index is the final guard, research C3)
- [X] T017 [P] [US2] In `src-tauri/tests/providers.rs`, the same for providers from `providers.test.ts`, including the long-value case and the `TEMP` trigger on `Provider`
- [X] T018 [P] [US2] Rewrite `tests/unit/util/phone.test.ts` for the code-based check: `isPhoneConflictError` is true for `BackendError('PHONE_CONFLICT')` and false for other codes and plain errors. Remove the `mapPhoneConflict`/P2002 tests (their behavior moves to Rust, research C7). Add create/update cases to the service tests in `tests/unit/services/customers.test.ts` and `providers.test.ts` (adapter called with the inventory id and input; dates hydrated)

### Implementation for User Story 2

- [X] T019 [P] [US2] Implement create and update in `src-tauri/src/customers/repo.rs` per data-model.md "Rules": a new UUID for `Customer.id`; `Customer.firstname`, `Customer.lastname` and `Customer.address` stored as sent; `Customer.phone` normalized with `contacts::normalize_phone` and checked for a clash (excluding the record's own id on update) in one `BEGIN IMMEDIATE` transaction; `Customer.inventoryId` set on create and never changed; `Customer.createdAt` and `Customer.updatedAt` set per R8. Map a unique violation to `PHONE_CONFLICT`, a foreign-key failure on create to `NOT_FOUND`, and a missing record on update to `NOT_FOUND` (research C3, C4)
- [X] T020 [P] [US2] Implement the same in `src-tauri/src/providers/repo.rs` for data-model.md `Provider.id`, `Provider.name`, `Provider.phone`, `Provider.address`, `Provider.inventoryId`, `Provider.createdAt`, `Provider.updatedAt`
- [X] T021 [US2] Add and register `create_customer`, `update_customer`, `create_provider` and `update_provider`, and regenerate `src/lib/bindings.ts`; T016 and T017 pass
- [X] T022 [US2] Make `isPhoneConflictError` in `src/util/phone.ts` check `error instanceof BackendError && error.code === 'PHONE_CONFLICT'` and remove the Prisma-only helpers. Wire `createCustomer`, `updateCustomer`, `createProvider` and `updateProvider` in `src/lib/backend.ts`, with hydration in the services; T018 passes and the pages' phone-error handling is unchanged

**Checkpoint**: both dialogs save, with the phone error under the field on a clash.

---

## Phase 5: User Story 3 - Pickers used by other screens (Priority: P1)

**Goal**: the picker lists and the lookup by id return the same records and fields as today.

**Independent Test**: the picker and lookup golden cases pass; quickstart scenario 6.

### Tests for User Story 3 ⚠️

- [X] T023 [P] [US3] In `src-tauri/tests/customers.rs`, translate "returns only id, firstname, lastname fields" from `customers.test.ts`. Add the golden picker order per inventory (insertion order, unlike phone order), an `EXPLAIN QUERY PLAN` assertion that the picker query uses `Customer_inventoryId_idx` (research C2), lookup of an existing id (full record) and of a missing id (`None`)
- [X] T024 [P] [US3] In `src-tauri/tests/providers.rs`, the same for providers ("returns only id and name fields"); the plan assertion pins `Provider_inventoryId_phone_key`, the plan the current app's golden order comes from (research C2)

### Implementation for User Story 3

- [X] T025 [P] [US3] Implement the picker list (`SELECT id, firstname, lastname … WHERE inventoryId = ?` with no `ORDER BY`, data-model.md "Picker lists") and lookup by id in `src-tauri/src/customers/repo.rs`
- [X] T026 [P] [US3] Implement the same in `src-tauri/src/providers/repo.rs` (`id`, `name`)
- [X] T027 [US3] Add and register `get_customers`, `get_customer_by_id`, `get_providers` and `get_provider_by_id`, regenerate `src/lib/bindings.ts`, and wire `getAllCustomers`, `getCustomerById`, `getAllProviders` and `getProviderById` in `src/lib/backend.ts` and the services (hydration on lookups), with service tests in `tests/unit/services/customers.test.ts` and `providers.test.ts`; T023 and T024 pass

**Checkpoint**: the sale and purchase dialogs' pickers list the active inventory's contacts.

---

## Phase 6: User Story 4 - View details (Priority: P2)

**Goal**: the details dialogs open with contact info and a "not available yet" history section (D4).

**Independent Test**: quickstart scenario 7; the dialog tests pass.

### Tests for User Story 4 ⚠️

- [X] T028 [US4] Write `tests/unit/components/details-dialogs.test.tsx` (red): render `src/components/dialogs/customer-details-dialog.tsx` and `provider-details-dialog.tsx` with the history methods rejecting `NOT_IMPLEMENTED` through the app's real query client (`src/lib/query-client.ts`). Assert the contact fields, the text "This feature is not available yet" in the history section, no "No sales history" / "No purchase history", and no toast. Repeat in Arabic

### Implementation for User Story 4

- [X] T029 [US4] In both details dialogs, when the history query fails with a `BackendError` whose code is `NOT_IMPLEMENTED`, show `t('This feature is not available yet')` in place of the empty-history text (FR-014, D4); T028 passes

**Checkpoint**: both details dialogs open safely.

---

## Phase 7: User Story 5 - Delete (Priority: P2)

**Goal**: delete works without links, and a linked or missing record shows a translated message (D1, D2).

**Independent Test**: quickstart scenario 8; the Rust delete tests and page tests pass.

### Tests for User Story 5 ⚠️

- [X] T030 [P] [US5] In `src-tauri/tests/customers.rs`, translate the "CRUD round-trip" delete part of `customers.test.ts`. Add: a customer with a sale → `CUSTOMER_HAS_SALES` and the row and its sales unchanged; with a `TEMP` trigger `BEFORE DELETE ON Customer` that inserts a `Sale` for that customer after the app's check, the delete → `CUSTOMER_HAS_SALES` and the customer is still present (the foreign key is the final guard, research C4); a missing id → `NOT_FOUND`; delete returns the deleted row; deleting an inventory still removes its customers (FR-018)
- [X] T031 [P] [US5] In `src-tauri/tests/providers.rs`, the same for providers (`PROVIDER_HAS_PURCHASES`, with the `TEMP` trigger inserting a `Purchase`)
- [X] T032 [P] [US5] Write `tests/unit/pages/customers.test.tsx` and `tests/unit/pages/providers.test.tsx` (red): after the confirmation, a delete rejecting `CUSTOMER_HAS_SALES` (`PROVIDER_HAS_PURCHASES`) or `NOT_FOUND` shows its translated message as a toast and refetches; a successful delete refetches with no toast

### Implementation for User Story 5

- [X] T033 [P] [US5] Implement delete in `src-tauri/src/customers/repo.rs` per data-model.md "Rules": in one `BEGIN IMMEDIATE`, select the row (missing → `NOT_FOUND`), check `EXISTS (SELECT 1 FROM Sale WHERE customerId = ?)` → `CUSTOMER_HAS_SALES`, then `DELETE … RETURNING`, mapping a foreign-key failure to `CUSTOMER_HAS_SALES`
- [X] T034 [P] [US5] Implement the same in `src-tauri/src/providers/repo.rs` with `Purchase.providerId` → `PROVIDER_HAS_PURCHASES`
- [X] T035 [US5] Add and register `delete_customer` and `delete_provider`, regenerate `src/lib/bindings.ts`, and wire `deleteCustomer` and `deleteProvider` in `src/lib/backend.ts`; T030 and T031 pass
- [X] T036 [US5] Add a `.catch` to the delete handler in `src/pages/customers.tsx` and `src/pages/providers.tsx` that shows the error's message with `toast.error` and still refetches (D1, D2); T032 passes

**Checkpoint**: all five stories work; no customer or provider method rejects `NOT_IMPLEMENTED`.

---

## Phase 8: Polish & Cross-Cutting Concerns

- [X] T037 Check SC-001 traceability: list every test in the current app's `tests/unit/prisma-actions/customers.test.ts` and `providers.test.ts` against its Rust equivalent in a comment block at the top of `src-tauri/tests/customers.rs` and `providers.rs`. Every one must map
- [X] T038 Run all required gates from `CLAUDE.md` (fmt, clippy and tests with and without `--all-features`, `git diff --exit-code src/lib/bindings.ts`, lint, `db:types` + typecheck, `bun run test`), and update `specs/002-customers-providers/research.md` C7 if any frontend edit differs from its table
- [ ] T039 Manually check quickstart.md §3 scenarios 1–9 with `bun run tauri dev` on a copy of `electron-contacts.db`, in English and Arabic (scenario 9 side by side with the current app), and record the results in `specs/002-customers-providers/validation.md`
- [ ] T040 Run the real-data check in quickstart.md §4 (SC-002, SC-005) with a `verify-db` build on a copy of a production-sized database: compare rows and totals for every sortable column in both directions and each filter with the current app, time the first page and a filtered page in both apps, and record the results in `specs/002-customers-providers/validation.md`

---

## Dependencies & Execution Order

### Phase dependencies

- **Setup (T001–T003)**: none. T002 depends on T001.
- **Foundational (T004–T008)**: after Setup's T002 (T007 needs the fixtures); blocks every story.
- **US1 (Phase 3)**: after Foundational. It is the MVP.
- **US2, US3, US4, US5**: each after Foundational. They touch the same `tests/customers.rs`,
  `tests/providers.rs`, `repo.rs` and `commands.rs` files, so run them one story at a time in the order
  listed: US1 → US2 → US3 → US4 → US5. US4 touches only frontend files and can run alongside any
  backend story.
- **Polish (T037–T040)**: after all stories. T039 and T040 are manual; T040 is required before the
  cutover gate.

### Within each story

Tests first, and seen failing → repo → commands, registration and bindings → adapter, services and
screens.

### Parallel opportunities

- T003 with T001/T002.
- Each customer/provider pair: T009/T010/T011, T012/T013, T016/T017/T018, T019/T020, T023/T024,
  T025/T026, T030/T031/T032, T033/T034.
- US4 (T028–T029) alongside any backend phase.

## Parallel Example: User Story 1

```text
Task: "T009 customers paged-list tests + golden replay in src-tauri/tests/customers.rs"
Task: "T010 providers paged-list tests + golden replay in src-tauri/tests/providers.rs"
Task: "T011 service params-mapping tests in tests/unit/services/{customers,providers}.test.ts"
# then
Task: "T012 customers list SQL in src-tauri/src/customers/repo.rs"
Task: "T013 providers list SQL in src-tauri/src/providers/repo.rs"
```

## Implementation Strategy

### MVP first (User Story 1)

1. Setup, then Foundational.
2. US1: the pages list, sort and filter real data, matching the golden output.
3. Stop and validate: quickstart scenarios 1–3.

### Incremental delivery

US2 (create and edit) → US3 (pickers, which unblock the later sales and purchases specs) → US4
(details) → US5 (delete with the D1 fix). Each adds a working, tested slice. The remaining
`NOT_IMPLEMENTED` stubs for customers and providers disappear story by story.

## Notes

- Commit after each task with Conventional Commits (`test:` for red tests, `feat:`, `chore:`, `docs:`).
- Never modify the current app's repository. The fixture script only reads it.
- Do not regenerate spec 1's fixtures (`scripts/make-fixtures.ts`).
