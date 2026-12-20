# Tasks: Invoice printing (print and save sale and purchase invoices)

**Input**: Design documents from `/specs/008-invoice-printing/`
**Prerequisites**: [plan.md](./plan.md), [spec.md](./spec.md), [research.md](./research.md),
[data-model.md](./data-model.md), [contracts/print.md](./contracts/print.md),
[quickstart.md](./quickstart.md)

**Tests**: required by Constitution VI and SC-004. Every rule gets a failing test first: run each
test task and see it fail before its implementation task. Real printing (WebView2 dialog, paper,
PDF, page-margin boxes, rapid-click race) cannot run in jsdom. It is checked by hand on Windows in
the Polish phase, through quickstart.md.

**Organization**: by user story in the spec's order. US1–US3 are P1 and US4 is P2. A
foundational phase adds the backend `netTotal` field and the shared invoice view model and
component that every story uses.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1–US4 from spec.md

## Path Conventions

- **Frontend**: `src/`; frontend tests in `tests/unit/` (Vitest, jsdom).
- **Backend**: `src-tauri/src/`; tests in `src-tauri/tests/`.
- **Never** open, copy or run against the user's `./dev.db` or `app.db.adopted` in the repository
  root. Use the committed fixtures, or a scratch database.

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: the empty files and the translation keys that later tasks fill in.

- [X] T001 [P] Create `src/styles/print.css` holding only
  `@media screen { #invoice-print-root { display: none } }`, and import it once from
  `src/index.css` (contracts/print.md §2)
- [X] T002 [P] Add the keys `print.failed`, `invoice.loadFailed`, `Retry` (not present today),
  `print.pagePrefix`, `print.pageMiddle` and `print.pageSuffix` (contracts/print.md §6) to
  `src/i18n/locales/en.ts` and
  `src/i18n/locales/ar.ts`, with real Arabic text; confirm `tests/unit/lib/i18n-keys.test.ts`
  passes (FR-006)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: backend totals (FR-017), the shared view model and the shared rendering (FR-001).
Every story depends on this phase.

**⚠️ CRITICAL**: no user story work can start until this phase is complete.

- [X] T003 [P] Write a failing Rust test in `src-tauri/tests/purchases_list.rs`: for every
  purchase in `fixtures/electron-purchases.db`, the list row's `net_total` equals
  `totalCost − discount` of the same purchase in `fixtures/purchases-golden.json` (`listCases`),
  within 1e-9, and it is never
  null (data-model.md `PurchaseRow.netTotal`)
- [X] T004 Add `net_total: f64` to the purchase list row in `src-tauri/src/purchases/mod.rs`, and
  compute it in `src-tauri/src/purchases/list.rs` as `COALESCE(a.totalCost, 0) - p.discount`, next
  to the `remaining_cost` expression. Add no sort or filter column
  (data-model.md `PurchaseRow.netTotal`). T003 passes
- [X] T005 Regenerate `src/lib/bindings.ts` with
  `cargo test --manifest-path src-tauri/Cargo.toml --test bindings`, and add `netTotal: number`
  to `src/models/purchases-list-result.ts`. `hydratePurchase` in `src/services/purchases.ts`
  already copies every field, so check that it needs no change
- [X] T006 [P] Write failing tests in `tests/unit/lib/invoice.test.ts` for the basic mapping of
  `buildInvoice(record, items, settings, t)`. Cover these data-model.md fields:
  - `Invoice.kind`, `Invoice.title`, `Invoice.counterpartLabel`, `Invoice.counterpartName` and
    `Invoice.statusLabel`;
  - `Invoice.total` (sale `gross`, purchase `totalCost`);
  - `Invoice.totalAfterDiscount` (sale `totalCost`, purchase `netTotal`, never computed);
  - `Invoice.discount` and `Invoice.totalAfterDiscount` are `null` when the discount is 0;
  - `Invoice.paid` and `Invoice.remaining`;
  - every amount is formatted per data-model.md "Amount format" (`100` → `100.00 EGP`,
    `0.1 + 0.2` → `0.30 EGP`);
  - `InvoiceLine.name` is the item's product name;
  - an invoice with no items has no lines and still shows the backend totals.
- [X] T007 Implement the `Invoice` and `InvoiceLine` types and `buildInvoice()` in
  `src/lib/invoice.ts`, with the "Amount format" helper. It fills these data-model.md fields:
  `Invoice.kind`, `Invoice.title`, `Invoice.counterpartLabel`, `Invoice.counterpartName`,
  `Invoice.statusLabel`, `Invoice.total`, `Invoice.discount`, `Invoice.totalAfterDiscount`,
  `Invoice.paid`, `Invoice.remaining` and `InvoiceLine.name`. Lines map one item to one line for
  now; grouping, dates and Created By come in US2. T006 passes
- [X] T008 Create `src/components/invoice/invoice-document.tsx`. It renders an `Invoice` in the
  order given in contracts/print.md §3, with no formatting logic and no buttons. Every string is
  rendered as React text
- [X] T009 Refactor `src/components/dialogs/invoice-dialog.tsx` to build the invoice with
  `buildInvoice()` and render `<InvoiceDocument>`. Remove its own `netTotal = totalCost − discount`
  calculation (FR-017). Update the existing checks in
  `tests/unit/components/invoice-dialog.test.tsx` to the new amount strings (for example
  `'100.00 EGP'`) instead of deleting them

**Checkpoint**: the dialog shows the same invoice as before through the shared model and
component, the gates pass, and purchases carry `netTotal`.

---

## Phase 3: User Story 1 - Print an invoice (Priority: P1) 🎯 MVP

**Goal**: Print opens the Windows print dialog with only the invoice. It is disabled while loading,
runs one print at a time, and never fails silently.

**Independent Test**: in an installed build, open a sale and a purchase invoice, click Print, and
see only the invoice in the preview. Cancel, and the same invoice is still open (quickstart.md §1
and §2).

### Tests for User Story 1 ⚠️ (write first, see them fail)

- [X] T010 [P] [US1] Write failing tests in `tests/unit/lib/print.test.ts` for `printInvoice()`
  (contracts/print.md §1; data-model.md "Print request state"):
  - it resolves `ok` after calling a stubbed `window.print` once;
  - a second call while printing resolves `busy` without calling `print`;
  - it resolves `failed` when `window.print` is missing or throws, and never throws itself;
  - the flag is cleared on `afterprint`, or 300 ms after `print()` returns, never synchronously
    (fake timers).
- [X] T011 [P] [US1] Write a failing test in `tests/unit/lib/error-reporting.test.ts`:
  `reportPrintFailure()` sends an event tagged `error_code: 'PRINT_START_FAILED'`, and after
  `beforeSend` the event has no message text (FR-007)
- [X] T012 [P] [US1] Write failing dialog tests in `tests/unit/components/invoice-dialog.test.tsx`
  (contracts/print.md §4):
  - Print is disabled while the items are pending;
  - on a load error, the translated `invoice.loadFailed` text and a Retry button appear, Retry
    refetches, and Print stays disabled;
  - five quick clicks call the stubbed `window.print` once;
  - a `failed` result shows the `print.failed` toast and calls `reportPrintFailure`;
  - the print root (`#invoice-print-root`, a child of `body`) contains the same text as the
    dialog;
  - the print root is removed when the dialog closes;
  - closing the dialog during the one-frame wait before printing means `window.print` is never
    called (spec Edge Cases);
  - printing calls no backend write command and never calls `window.open` (FR-004, FR-008).

### Implementation for User Story 1

- [X] T013 [US1] Implement `printInvoice()` in `src/lib/print.ts` per contracts/print.md §1 and
  research R8, and delete `src/util/print.ts` (its only user is the invoice dialog). T010 passes
- [X] T014 [US1] Add `reportPrintFailure()` to `src/lib/error-reporting.ts` per contracts/print.md
  §5. T011 passes
- [X] T015 [US1] Create `src/components/invoice/invoice-print-root.tsx`. It renders
  `<InvoiceDocument>` through a React portal into `<div id="invoice-print-root">` under
  `document.body`, with the invoice title as its first heading, and it is mounted only while the
  dialog is open (contracts/print.md §2)
- [X] T016 [US1] Extend `src/styles/print.css` with the `@media print` rules from contracts/print.md
  §2 and research R2 and R3:
  - hide every `body > *` except the print root;
  - set `html, body { height: auto !important; overflow: visible !important }`;
  - give the print root no height or overflow limits;
  - use fixed black text on white with grey borders, never theme variables.
- [X] T017 [US1] Wire `src/components/dialogs/invoice-dialog.tsx` per contracts/print.md §4:
  - Print is disabled while the items are pending, after an error, or while `printing` is set;
  - on a load error, show the translated message and a Retry button that calls `refetch`;
  - on click, set `printing`, wait one animation frame, check that the dialog is still open, then
    call `printInvoice()`;
  - show the `print.failed` toast and call `reportPrintFailure()` on `failed`;
  - mount `<InvoicePrintRoot>`.

  T012 passes

**Checkpoint**: User Story 1 works on its own. Printing shows only the invoice, and the gates
pass.

---

## Phase 4: User Story 2 - Correct invoice contents (Priority: P1)

**Goal**: the intentional fixes. Created By is the recording user; dates use the Settings format;
amounts have 2 decimals and the currency; sale lines are merged by product and price. All totals
come from the backend.

**Independent Test**: build invoices with a recorder different from the signed-in user, a custom
date format and currency, and a product sold from two batches, and compare every field
(spec US2 scenarios).

### Tests for User Story 2 ⚠️ (write first, see them fail)

- [X] T018 [P] [US2] Write failing tests in `tests/unit/lib/invoice.test.ts` (SC-004):
  - `Invoice.createdBy` is `soldBy` / `purchasedBy`;
  - `Invoice.date` and `Invoice.payDueDate` use `settings.dateFormat`, and the due date is empty
    when missing;
  - the currency follows `settings.currency` when it changes (the format itself is tested in
    T006);
  - `InvoiceLine.quantity` is summed for sale items with the same `productId` and `unitPrice`
    (6 units from two batches → one line), and a line keeps the place of its first item;
  - the same product at two prices gives two lines;
  - purchase items are never merged;
  - `InvoiceLine.unitPrice` and `InvoiceLine.lineTotal` treat a `null` unit price as 0.

  (data-model.md Invoice.createdBy, Invoice.date, Invoice.payDueDate, InvoiceLine.quantity,
  InvoiceLine.unitPrice, InvoiceLine.lineTotal, and the "Grouping rules")
- [X] T019 [P] [US2] Write a failing dialog test in `tests/unit/components/invoice-dialog.test.tsx`:
  with a sale whose `soldBy` is "Sara" and a signed-in user "Ahmed", Created By shows Sara in the
  dialog and in the print root (FR-013)

### Implementation for User Story 2

- [X] T020 [US2] Implement the grouping, date format and created-by rules in
  `src/lib/invoice.ts` (data-model.md Invoice.createdBy, Invoice.date, Invoice.payDueDate,
  InvoiceLine.key, InvoiceLine.quantity, InvoiceLine.unitPrice, InvoiceLine.lineTotal). T018
  passes
- [X] T021 [US2] In `src/components/dialogs/invoice-dialog.tsx`, read `dateFormat` and `currency`
  from the settings store, pass them to `buildInvoice()`, and remove the `useCurrentUserStore`
  read. T019 passes

**Checkpoint**: US1 and US2 both work. The dialog and the paper show corrected contents.

---

## Phase 5: User Story 3 - Arabic and English (Priority: P1)

**Goal**: the paper is RTL in Arabic and LTR in English, and mixed text stays readable.

**Independent Test**: print the same invoice in each language and check direction, labels and
mixed text (quickstart.md §2).

### Tests for User Story 3 ⚠️ (write first, see them fail)

- [X] T022 [P] [US3] Write failing tests in `tests/unit/lib/invoice.test.ts` and
  `tests/unit/components/invoice-dialog.test.tsx`:
  - `Invoice.dir` is `rtl` for `ar` and `ltr` for `en` (data-model.md Invoice.dir);
  - the print root has matching `dir` and `lang` attributes;
  - labels are Arabic in `ar`;
  - every user value (counterpart name, created by, product names) is inside a `<bdi>` element;
  - a name containing `<b>x</b>` is shown as literal text (FR-002).

### Implementation for User Story 3

- [X] T023 [US3] Set `Invoice.dir` in `src/lib/invoice.ts`. Apply `dir`/`lang` on the print root
  in `src/components/invoice/invoice-print-root.tsx`. Wrap user values in `<bdi>` in
  `src/components/invoice/invoice-document.tsx`, using logical alignment (`text-align: start`,
  `ms-`/`me-`; no physical left/right). T022 passes

**Checkpoint**: US1–US3 work. Both languages print correctly in development.

---

## Phase 6: User Story 4 - Clean pages (Priority: P2)

**Goal**: A4 portrait, wrapping names, a repeated header, no split rows, totals together,
"Page N of M", and a running line after the first page.

**Independent Test**: print invoices with 1, 20 and 100 items to PDF and check the pages
(quickstart.md §4).

### Tests for User Story 4 ⚠️ (write first, see them fail)

- [X] T024 [P] [US4] Write failing tests in `tests/unit/lib/invoice.test.ts`:
  - `cssString()` escapes `\`, `"` and line breaks (as `\a `) and wraps the value in quotes, and
    `</style>` survives as literal text;
  - `Invoice.runningHeader` is title · name · date, with each user value wrapped in U+2068 and
    U+2069 (data-model.md Invoice.runningHeader; research R4).
- [X] T025 [P] [US4] Write a failing test in `tests/unit/components/invoice-dialog.test.tsx`: the
  print root's `<style>` element's `textContent` holds:
  - the translated page string with `counter(page)` and `counter(pages)`;
  - the escaped running line under `@top-center`;
  - `@page :first { @top-center { content: none } }`;
  - and no `innerHTML` is used anywhere for it.

### Implementation for User Story 4

- [X] T026 [US4] Implement `cssString()` and `Invoice.runningHeader` in `src/lib/invoice.ts`.
  T024 passes
- [X] T027 [US4] Write the page-margin `<style>` from contracts/print.md §2 in
  `src/components/invoice/invoice-print-root.tsx`, through `textContent` only. T025 passes
- [X] T028 [US4] Add the page rules to `src/styles/print.css` per research R4:
  - `@page { size: A4 portrait }` with margins;
  - `thead { display: table-header-group }`;
  - `tr` and the totals block use `break-inside: avoid`;
  - `table-layout: fixed` with set column widths;
  - `overflow-wrap: anywhere` on user text.

**Checkpoint**: all stories work in development. Page features are confirmed on Windows in
Polish.

---

## Phase 7: Polish & Cross-Cutting Concerns

- [X] T029 Run every required gate from `CLAUDE.md`. All pass, and `bindings.ts` has no diff after
  regeneration. The commit (and any PR) that adds `PurchaseRow.netTotal` states in its
  description that it changes the IPC contract (constitution, Development Workflow)
- [X] T030 [P] Update `CLAUDE.md`:
  - under Source layout, add `src/lib/print.ts` (the single print entry point, which the mobile
    spec replaces), `src/lib/invoice.ts`, `src/components/invoice/` and `src/styles/print.css`;
  - note that `PurchaseRow.netTotal` comes from the backend.
- [ ] T031 [P] Run quickstart.md §1 (development smoke test) and record the results in
  `specs/008-invoice-printing/validation.md`
- [ ] T032 Manual on Windows 10 and Windows 11 (maintainer): quickstart.md §2–§5 (SC-001,
  SC-002, SC-003, SC-006, no printer). Record real results only in
  `specs/008-invoice-printing/validation.md`
- [ ] T033 Manual (maintainer): quickstart.md §6 comparison of 10 sales and 10 purchases with the
  Electron app on a database copy (SC-005), recorded in `specs/008-invoice-printing/validation.md`
- [X] T034 Add a release prerequisite to `specs/007-release-cutover/quickstart.md`: before the
  bridge release is published, spec 008's `validation.md` must record T032 and T033 as passed
  (spec 008 Context)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: no dependencies.
- **Foundational (Phase 2)**: after Setup. It blocks all stories.
  - T003 → T004 → T005.
  - T006 → T007 → T008 → T009.
- **US1 (Phase 3)**: after Foundational.
- **US2 (Phase 4)**: after Foundational. It shares `invoice-dialog.tsx` and its test file with
  US1, so run it after US1, or coordinate those two files.
- **US3 (Phase 5)**: needs T015 (print root) from US1.
- **US4 (Phase 6)**: needs T015 and T016 from US1.
- **Polish (Phase 7)**: after all stories. T032 and T033 are manual and need Windows.

### Within Each User Story

- Tests first: see them fail, then implement.
- `src/lib/*` before components, and components before dialog wiring.

### Parallel Opportunities

- T001 ∥ T002.
- T003 (Rust) ∥ T006 (TypeScript).
- In US1: T010 ∥ T011 ∥ T012 (different files), then T013 ∥ T014.
- In US4: T024 ∥ T025.
- In Polish: T030 ∥ T031 ∥ T034.

---

## Parallel Example: User Story 1

```text
Task: "T010 printInvoice tests in tests/unit/lib/print.test.ts"
Task: "T011 reportPrintFailure test in tests/unit/lib/error-reporting.test.ts"
Task: "T012 dialog print tests in tests/unit/components/invoice-dialog.test.tsx"
# then
Task: "T013 printInvoice in src/lib/print.ts"
Task: "T014 reportPrintFailure in src/lib/error-reporting.ts"
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Phases 1–2: setup, `netTotal`, shared model and component.
2. Phase 3: reliable printing of only the invoice.
3. **Stop and validate**: print from an installed Windows build (quickstart.md §2, steps 1 and 4).

### Incremental Delivery

US1 → US2 (correct contents) → US3 (Arabic/English) → US4 (page polish). Each one ends with the
gates passing. The whole spec MUST be done before the spec 007 bridge release reaches users.

---

## Notes

- `[P]` tasks touch different files and depend on no unfinished task.
- Commit after each task or logical group, with explicit paths only, and never push.
- Never write invented manual results into `validation.md`.

---

## Phase 8: Convergence

- [X] T035 Fix the print reset in `src/styles/print.css`: while the dialog is open, Radix's scroll lock
  (`react-remove-scroll`) sets `body[data-scroll-locked] { overflow: hidden !important; position:
  relative !important; margin-right: … !important }`, which is more specific than the current
  `html, body { overflow: visible !important }`, so the reset loses and a long invoice can print as one
  clipped page. Under `@media print` also target `body[data-scroll-locked]` with
  `overflow: visible !important; position: static !important; margin: 0 !important; padding: 0 !important`,
  per research R2 and FR-019, SC-002 (partial)
- [X] T036 [P] Let the products table break across pages: `Table` in `src/components/ui/table.tsx` wraps
  every `<table>` in `div[data-slot="table-container"]` with `overflow-x-auto`, which the print rules do
  not neutralise. In `src/styles/print.css`, under `@media print`, set
  `#invoice-print-root [data-slot="table-container"] { overflow: visible !important }`, per research R4,
  FR-019 (partial)
- [X] T037 [P] Add a guard test in `tests/unit/lib/print-css.test.ts` that reads `src/styles/print.css`
  and fails unless the print block contains the `body[data-scroll-locked]` reset (T035), the table
  container reset (T036), `thead { display: table-header-group }`, and `break-inside: avoid` for rows and
  totals, because jsdom cannot render print layout, per Constitution VI and SC-002 (missing)
