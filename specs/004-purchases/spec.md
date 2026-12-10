# Feature Specification: Purchases (buying stock from providers)

**Feature Branch**: `004-purchases`
**Created**: 2026-12-09
**Status**: Draft
**Input**: User description: "Purchases: buying stock from providers. Fourth spec of the Electron →
Tauri rewrite; ports purchases (create, edit with items, payment update, browse, invoice, delete,
provider history) with parity, plus named fixes to filters, delete safety and error handling; no
schema changes."

## Context

This is the fourth spec of the rewrite of the current (Electron) app. It builds on spec 1
(`001-tauri-foundation`: shell, database adoption, typed bridge, users, inventories), spec 2
(`002-customers-providers`: providers, the phone-conflict and linked-records errors) and spec 3
(`003-products-batches`). It moves purchases, the riskiest module of the backend, to the new backend.
It drives the existing Purchases page, the purchase dialog, the payment-update dialog, the invoice
dialog and the purchase history in the provider details dialog. The current app is the reference for
every behavior, except where this spec names a fix. There are no schema or layout changes.

- A **purchase** belongs to one inventory, one provider and one user (who recorded it). It has a date,
  a payment due date, a paid amount and a discount (default 0).
- A purchase has **items**. Each item references a product and a batch, and has a whole-number
  quantity and a unit cost.
- Stock lives on batches. A batch is identified by its **batch key**: product + production date +
  expiration date (either date may be empty). Buying stock adds to the batch with the matching key, or
  creates that batch.

Money terms (FR-005 makes these the only definitions):

- **Total cost** = sum of (item unit cost × quantity).
- **Remaining** = total cost − discount − paid amount.
- **Status** = "Paid" when remaining ≤ 0 (within cent tolerance, FR-006), otherwise "Partial".

## Clarifications

### Session 2026-12-09

- Q: Does the discount count toward remaining and status everywhere? → A: Yes. Remaining = total cost −
  discount − paid amount on every screen, so a fully paid, discounted purchase shows "Paid" (D6).
- Q: Should a payment update add the entered amount to the paid amount or replace it? → A: Add it. The
  entered amount is this payment, capped at the current remaining, and the new paid amount = old paid
  amount + entered amount (D7).
- Q: How fast must the Purchases page show a page of rows, including after a sort or filter change? →
  A: Relative: no more than 10% slower than the current app on the same production-sized database copy
  and machine; for sorts and filters the current app does not apply, compared with its unfiltered page.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Record a purchase (Priority: P1)

The user fills in the purchase dialog: an existing provider or a new provider (name, phone, address),
date, payment due date, paid amount, discount, and one or more product lines. Each line is an
existing product or a new product (name, is-expirable), with quantity, unit cost and optional
production and expiration dates. The whole purchase is saved at once or not at all.

**Why this priority**: Purchases are how stock enters the system; every later sale depends on the
batch quantities they produce.

**Independent Test**: On a fixture database, record purchases with each combination of existing/new
provider and existing/new product, and compare the resulting providers, products, batches, purchases
and items with what the current app produces for the same input.

**Acceptance Scenarios**:

1. **Given** product P with an existing batch with no dates and 10 units, **When** a purchase adds 5
   units of P with no dates, **Then** that batch has 15 units and no new batch is created.
2. **Given** a purchase whose two lines are for the same product and the same dates, **Then** both add
   to the same batch and two purchase items are created.
3. **Given** a line for a new product with a blank name, **Then** the product is created as
   "Unnamed Product", expirable unless the line says otherwise.
4. **Given** a purchase whose second line references a product from another inventory, **Then** the
   save fails with the translated "product not found in this inventory" error, and no provider,
   product, batch or purchase change remains.
5. **Given** an existing provider from another inventory, **Then** the save fails with the translated
   "provider not found in this inventory" error and nothing is saved.
6. **Given** a new provider whose trimmed phone already belongs to a provider in this inventory,
   **Then** the save fails with the spec 2 phone-conflict error, nothing is saved, and the dialog
   stays open showing its phone field error.
7. **Given** a new provider with a blank phone, **Then** the provider is created with no phone, even
   if another provider without a phone exists.
8. **Given** a line with unit cost 12.5 for existing product P, **Then** P's unit price becomes 12.5;
   P's is-expirable changes only if the line provides it.

---

### User Story 2 - Edit a purchase with its items (Priority: P1)

The user edits an existing purchase (header and lines) in the purchase dialog. Stock is reconciled so
that batches reflect the edited purchase, and the edit is refused if it would take back stock that has
already been sold.

**Why this priority**: Correcting a mistyped purchase is routine, and a wrong reconciliation silently
corrupts stock for every later sale.

**Independent Test**: On a fixture database with partly sold purchases, apply edits that raise, lower,
move (change dates) and remove lines, and compare batch quantities, items and errors with the current
app.

**Acceptance Scenarios**:

1. **Given** a purchase of 10 units of P where 7 have since been sold (the batch holds 3), **When** the
   user edits the quantity to 2, **Then** the edit fails with the insufficient-stock error carrying
   product P and the floor 7 (the dialog shows "Cannot reduce below already sold quantity (Minimum:
   7)"), and nothing changes.
2. **Given** the same purchase, **When** the user edits the quantity to 7, **Then** the edit succeeds
   and the batch holds 0.
3. **Given** the same purchase, **When** the user edits the quantity to 8, **Then** the batch goes
   down by 2 and the edit succeeds.
4. **Given** a line whose dates change, **Then** its old batch goes down by the old quantity and the
   batch with the new key goes up by the new quantity (created if missing).
5. **Given** a line removed by the edit, **Then** its quantity is subtracted from its batch, subject to
   the same already-sold check.
6. **Given** an edit, **Then** the purchase's items are replaced by the new lines (not appended), each
   line updates its product's unit price (and is-expirable if provided), and paid amount, discount
   (default 0), date, payment due date and provider are updated.
7. **Given** a purchase from another inventory, **Then** the edit fails with the translated
   "purchase not found in this inventory" error.
8. **Given** an edit that adds a new product or a new provider, **Then** they are created inside the
   same all-or-nothing edit, with the same rules as in User Story 1.

---

### User Story 3 - Update payment only (Priority: P1)

From the payment-update dialog (and the purchase dialog's "payment only" mode) the user changes only
the paid amount and the payment due date.

**Why this priority**: Recording payments to providers is the most frequent change to a purchase, and
the money owed to providers is read from it.

**Independent Test**: Update the payment of a purchase and check that only the paid amount and payment
due date changed; force a failure and check that a translated message appears and the dialog stays
open.

**Acceptance Scenarios**:

1. **Given** a purchase, **When** the user submits a payment update, **Then** only its paid amount and
   payment due date change; nothing else about the purchase, its items or stock can change through
   this action.
2. **Given** a purchase of 100 with 50 paid and no discount, **When** the user enters 50, **Then** the
   paid amount becomes 100, remaining 0 and status "Paid". Today the entered value replaces the paid
   amount, so the paid amount would stay 50 (D7).
3. **Given** a purchase of 100 with 50 paid and no discount, **When** the user enters 20, **Then** the
   paid amount becomes 70 and remaining 30.
4. **Given** the update fails, **Then** a translated error message is shown and the dialog stays open.
   Today the call has no error handling.

---

### User Story 4 - Browse purchases (Priority: P1)

The Purchases page shows a paged table (10 per page, with total count) of the active inventory's
purchases, with sorting and filters.

**Why this priority**: Every purchase action starts from this table, and it is how users see what is
still owed to providers.

**Independent Test**: With a fixture database, compare rows, totals, counts and sort orders with the
current app for every column; for the filters the current app does not apply, compare with the
definitions in this story.

**Acceptance Scenarios**:

1. **Given** 25 purchases in inventory A and 5 in B, **When** the user views page 3 in A, **Then** 5
   rows are shown and the total is 25.
2. **Given** a purchase, **Then** its row shows date, provider name, recorded-by (user's first and last
   name), items count, total cost, paid amount, discount, remaining, status, and the purchase's own
   fields.
3. **Given** a sort by total cost or remaining, **Then** rows are ordered across all pages, not only
   within the shown page, and page 2 continues exactly where page 1 ended.
4. **Given** a sort by provider name, recorded-by (user's first name, as today), items count, date,
   paid amount or another purchase column, **Then** rows come in that order. Sorting by status is not
   offered as a sort (as today). With no sort chosen, rows come in the same order as today.
5. **Given** a date filter of 2026-12-09, **Then** a purchase dated 23:30 local time that day is
   shown, and one at 00:10 local time the next day is not.
6. **Given** a provider name filter "ACME", **Then** purchases from "Acme Ltd" are shown; an Arabic
   filter matches Arabic provider names.
7. **Given** a filter on items count, total cost, paid amount or remaining, **Then** only purchases
   equal to the value are shown, money compared to the cent; a value of 0 filters (for example
   remaining = 0).
8. **Given** a status filter Paid or Partial, **Then** only purchases with that status (Context
   definition) are shown; "All" shows every purchase.
9. **Given** several filters, **Then** they combine with AND, and purchases of other inventories never
   appear and are not counted.

---

### User Story 5 - Invoice and edit loading (Priority: P1)

The invoice dialog and the edit dialog's loading list a purchase's items, each with its product and
batch details.

**Why this priority**: Editing (User Story 2) and printing an invoice both depend on it.

**Independent Test**: For fixture purchases, compare the item list with the current app field by field.

**Acceptance Scenarios**:

1. **Given** a purchase with items, **Then** each item is returned merged with its product and batch
   fields: product fields first, then batch fields, then item fields, later ones taking precedence
   (so `id`, `quantity` and `unitPrice` are the item's), as today.
2. **Given** a purchase, **Then** the invoice shows the same total cost, discount, paid amount and
   remaining as the table row.

---

### User Story 6 - Delete a purchase (Priority: P2)

After the existing confirmation dialog, the user deletes a purchase; its purchased stock is taken back
out of the batches.

**Why this priority**: Less frequent than editing, but a wrong delete corrupts stock.

**Independent Test**: Delete unsold, partly sold and batch-sharing purchases on a fixture database and
compare batches and records with the expected results; force failures and check nothing changes.

**Acceptance Scenarios**:

1. **Given** a purchase whose stock is unsold, **When** it is deleted, **Then** each item's quantity
   is subtracted from its batch, and the purchase and its items are gone.
2. **Given** a purchase where part of the purchased stock has been sold, **Then** the delete fails with
   the translated "cannot delete: some purchased stock has already been sold" error and nothing
   changes.
3. **Given** a purchase with two items of 5 units on the same batch, which now holds 8, **Then** the
   delete fails (10 > 8), and nothing changes. Today each item is checked alone and this delete
   passes, leaving −2.
4. **Given** the delete fails for any reason, **Then** a translated message is shown. Today the delete
   call has no error handling.

---

### User Story 7 - Provider purchase history (Priority: P2)

The provider details dialog lists that provider's purchases in the active inventory.

**Why this priority**: Spec 2 left this section empty; it completes the provider view.

**Independent Test**: Open the details of fixture providers and compare the history with the expected
list.

**Acceptance Scenarios**:

1. **Given** a provider with purchases in inventories A and B, **When** the user views them in A,
   **Then** only A's purchases are listed, newest date first, each with date, payment due date, total
   cost, paid amount, remaining, status and its items (product name and quantity).
2. **Given** a purchase, **Then** its remaining and status here are the same as in the table row.

---

### Edge Cases

- A purchase with no items: total cost 0, items count 0; remaining = −discount − paid amount.
- An edit where a new key's batch does not exist and the change is negative or zero: the batch is
  created with the positive part only (0), as today.
- An edit where a removed line's batch no longer exists: that line is skipped, as today.
- An edit of a line whose batch has a date stored in the old `YYYY-MM-DD HH:MM:SS` form: the edit
  treats the line as unchanged but does not find that batch by its dates, so it creates a second
  batch with the positive change (or 0). This known bug is reproduced for parity (Principle II): no
  stock is lost, and fixing it would change batch rows that both apps must agree on. A later spec may
  fix it.
- Two batches of one product with the same key (possible in old data): purchases and edits use the
  first match, as today.
- Batch dates written by the current app and by the new app must match each other's keys (FR-007).
- Money values such as 0.1 + 0.2: filters and status use cent tolerance, never exact equality.
- A provider name filter containing `%` or `_`: matched the same way as other "contains" filters in
  specs 2–3.
- A concurrent sale while a purchase edit or delete runs: the check and the write see the same
  stock (FR-003).
- The user who recorded the purchase is the signed-in user sent with the form, as today.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The bridge methods used by the screens MUST keep their current names and arguments:
  `getAllPurchasesPaginated(inventoryId, params)`, `createPurchase(inventoryId, body)`,
  `updatePurchaseWithItems(inventoryId, id, body)`, `updatePurchase(id, …)`, `deletePurchase(id)`,
  `getAllPurchaseItems(purchaseId)` and `getPurchasesByProviderId(inventoryId, providerId)`. The
  `updatePurchase` input MUST be narrowed to a typed shape holding only paid amount and payment due
  date.
- **FR-002**: The paged query MUST take a closed, typed filter and sort, as in specs 2–3. The services
  layer MUST replace the database-query-shaped object the page builds today. Day boundaries MUST use
  the user's local time zone.
- **FR-003**: Create, edit and delete MUST each be one all-or-nothing database transaction that
  includes every read their checks depend on. A concurrent sale MUST NOT be able to make a check pass
  while the write fails, or the other way round.
- **FR-004**: Errors MUST use stable typed codes with English and Arabic messages. The existing screen
  checks MUST keep working: the insufficient-stock parser MUST still get the product id and the
  number shown to the user, and the phone-conflict check MUST still recognize phone conflicts. New
  codes: provider not found in this inventory, purchase not found in this inventory, purchase stock
  already sold, and insufficient stock (today a message pattern; it becomes a code that carries the
  product id and the number). Reused: product not found in this inventory (spec 3) and phone conflict
  (spec 2).
- **FR-005**: Total cost, remaining and status MUST be computed in one place on the backend, with the
  Context definitions, and returned to the screens. The page's status badge, the invoice's status
  badge (for purchases) and the provider history MUST use the returned values instead of computing
  their own. The discount always counts, so a
  fully paid, discounted purchase shows "Paid" (today the status badge and the provider history leave
  it out).
- **FR-006**: Money MUST keep the current floating-point storage. Filters and the Paid status MUST
  compare with a tolerance of 0.005 (cent precision). Quantities are whole numbers.
- **FR-007**: Dates MUST cross the bridge as ISO-8601 strings and come back to the screens as dates.
  Batch matching on production and expiration dates MUST compare values in the existing storage
  format, so batches written by either app match each other.
- **FR-008**: All new messages MUST have English and Arabic translations. The page and dialogs MUST
  work unchanged in right-to-left layout. Numeric fields keep using the existing arithmetic input.
- **FR-009**: Creating a purchase MUST follow User Story 1: provider check or creation (spec 2 phone
  rules), product check or creation ("Unnamed Product" for a blank name, expirable by default), batch
  increase or creation by key, one item per line, and each line setting its product's unit price and,
  if given, is-expirable.
- **FR-010**: Editing MUST reconcile stock by batch key, summing quantities of lines that share a key,
  before and after the edit: each new key changes by (new total − old total); each removed key loses
  its old total. If any change would make a batch negative, the edit MUST fail with the
  insufficient-stock error carrying the product and the **floor** (the quantity already sold from
  that purchase, which the dialog shows as "Minimum"), as today, and nothing changes.
- **FR-011**: Deleting MUST sum the quantities of the purchase's items per batch, check each batch
  inside the transaction, subtract, and remove the purchase and its items, or fail with the
  "purchase stock already sold" error and change nothing.
- **FR-012**: The payment update, edit and delete actions MUST show a translated message on failure;
  the payment dialog MUST stay open on failure. No action on these screens may produce a raw database
  error or an unhandled rejection.
- **FR-013**: Total cost and remaining sorting and all filters MUST run in the database with correct
  paging and counts, without loading every purchase into memory.
- **FR-014**: `getAllPurchases` and `getPurchaseById` are not used by any screen and MUST keep
  returning the spec 1 "not implemented" error.
- **FR-015**: A payment update MUST add the entered amount to the current paid amount and set the
  payment due date (D7). The dialog keeps its existing limits (at least 1, at most the current
  remaining) and its existing wording ("New Paid Amount"). Known limitation, reproduced: a remaining
  under 1 (for example 0.50 after a discount) cannot be paid from the dialog. The dialog is shared
  with sales, so its limits and wording change only together with the sales payment fix in spec 5.

### Deliberate Differences From the Current App

- **D1 Filters work**: provider name, items count, total cost, remaining and status filters are
  applied as User Story 4 defines; today they are passed in a form the database rejects or ignores,
  and a value of 0 is ignored.
- **D2 Status filter Partial**: shows only Partial purchases; today it shows all.
- **D3 Delete safety**: the stock check runs inside the transaction and sums items that share a batch.
- **D4 Error handling**: payment update and delete show translated errors (FR-012).
- **D5 Computed sorts in the database**: same order as today's in-memory sort, but scales and pages
  correctly.
- **D6 One money definition**: the discount counts in remaining and status on every screen (FR-005);
  today the status badge and the provider history leave it out, and the invoice badge has no cent
  tolerance.
- **D7 Payments add up**: a payment update adds the entered amount to the paid amount (FR-015); today
  it replaces it, so a partly paid purchase can never reach "Paid" from the payment dialog. Spec 5
  (D7, FR-014) made the same fix for sales and changed the shared dialog for both: it accepts from 0.01
  up to the current remaining (was at least 1) and reads "Payment Amount" (was "New Paid Amount").
  This replaces the limit and wording in FR-015.
- **D8 Fresh purchase form** (added 2026-12-10): after a purchase is saved, the next "Add Purchase"
  opens an empty form; today it keeps the saved values, so the same purchase can be recorded twice and
  add stock that does not exist. A cancelled or failed save keeps the typed values, as today.
- **D9 Float noise** (added 2026-12-10): a remaining amount that is only floating-point noise (under
  0.000001) is returned as 0, so a purchase of 3 × 0.7 paid with 2.1 does not show -4.4e-16.

### Key Entities *(include if feature involves data)*

- **Purchase**: inventory, provider, recorded-by user, date, payment due date, paid amount, discount.
  Derived: items count, total cost, remaining, status.
- **Purchase item**: purchase, product, batch, quantity (whole number), unit cost.
- **Batch** (spec 3): product, optional production and expiration dates, quantity. Identified for
  purchases by its batch key.
- **Product** (spec 3) and **Provider** (spec 2): may be created by a purchase.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Each of the 24 tests of the current app's purchases test suite has an equivalent test in
  the new app that passes against a real migrated database. New tests cover every filter including
  value 0 and status Paid/Partial, total cost and remaining sorting across page boundaries, and edit
  and delete when stock has been partly sold.
- **SC-002**: An injected failure at each write step of create, edit and delete leaves batches,
  products, providers, purchases and items exactly as before (checked for 100% of write steps).
- **SC-003**: On a copy of a real production database, every batch quantity is unchanged after the
  data is opened in the new app. A set of create/edit/delete operations run in both apps on
  identical copies gives identical batch quantities.
- **SC-004**: Remaining and status are identical in the purchases table, the invoice, the provider
  details dialog and the payment dialog for 100% of purchases in the fixture database.
- **SC-005**: No action on these screens produces a raw database error or an unhandled rejection, and
  the page and dialogs behave identically in English (left-to-right) and Arabic (right-to-left).
- **SC-006**: On the same production-sized database copy and machine, the Purchases page shows a page
  of rows no more than 10% slower than the current app, for the first page, a page change, and each
  sort and filter. For the total cost and remaining sorts and the filters the current app does not
  apply (D1, D2), the comparison is with the current app's unfiltered first page.

## Assumptions

- The recorded-by user is the signed-in user the form sends, as today; the backend does not re-check it.
- `deletePurchase(id)` keeps its single argument; like today it does not check the inventory.
- Deleting a purchase removes its items through the existing cascade rule.
- "Contains" for provider name follows the same matching rules specs 2–3 use for name filters.
- The insufficient-stock number is the floor (already-sold amount), as the current app's test
  "reports the reduction floor, not remaining stock" pins and the dialog's "Minimum" label shows. The
  input described this number as "available"; the spec follows the current behavior.
- Sales (spec 5) and the dashboard's provider totals (spec 6) are out of scope; changing how
  purchases set a product's unit price, and any schema or layout change, are out of scope.
