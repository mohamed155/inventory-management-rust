# Feature Specification: Sales (selling stock to customers)

**Feature Branch**: `005-sales`
**Created**: 2026-12-10
**Status**: Draft
**Input**: User description: "Sales: selling stock to customers. Fifth spec of the Electron → Tauri
rewrite; ports sales (create with automatic batch allocation, edit with items, payment update, browse,
invoice, delete, customer history) with parity, plus named fixes to filters, delete, error handling
and money definitions; no schema changes."

## Context

This is the fifth spec of the rewrite of the current (Electron) app. It builds on spec 1
(`001-tauri-foundation`: shell, database adoption, typed bridge, users, inventories), spec 2
(`002-customers-providers`: customers, the phone-conflict and linked-records errors), spec 3
(`003-products-batches`) and spec 4 (`004-purchases`: typed filters, money tolerance, transaction
rules, the narrowed payment update). It moves sales to the new backend and drives the existing Sales
page, the sale dialog, the payment-update dialog, the invoice dialog and the sales history in the
customer details dialog. The current app is the reference for every behavior, except where this spec
names a fix. There are no schema or layout changes.

- A **sale** belongs to one inventory, one customer and one user (who recorded it). It has a date, a
  payment due date, a paid amount and a discount (default 0).
- A sale has **items**. Each item references a product and the batch its stock was taken from, and has
  a whole-number quantity and a selling unit price.
- The user chooses products, quantities and prices, never batches. The backend **allocates** each
  line's quantity across the product's batches. A line that spans several batches becomes several
  items (one per batch) with the same unit price.

Money terms (FR-005 makes these the only definitions):

- **Gross** = sum of (item unit price × quantity).
- **Total** = gross − discount. This is the "Total" column, as today.
- **Remaining** = total − paid amount.
- **Status** = "Paid" when remaining ≤ 0 (within cent tolerance, FR-006), otherwise "Partial".

Remaining and status give the same numbers as spec 4's definitions (spec 4: remaining = total cost −
discount − paid amount). Spec 4 has no separate name for the amount after discount, so this spec calls
it "total", which is what the sales screens already show. One exception: sales return a remaining that is
only floating-point noise as 0 (D11); purchases return it as computed.

## Clarifications

### Session 2026-12-10

- Q: Should expired stock still be sellable? → A: Yes, with a warning. Allocation and the dialog's
  available stock keep including expired batches (as today); the sale dialog shows a translated,
  non-blocking warning on each line that would take stock from an expired batch (FR-016, D9).
- Q: How should the payment update work, and should the shared payment dialog's limits change? → A:
  The entered amount is added to the paid amount, as for purchases. For both sales and purchases the
  dialog accepts any amount above 0 (at least 0.01) up to the current remaining, and its field is
  labelled "Payment Amount" (FR-014, D7).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Record a sale (Priority: P1)

The user fills in the sale dialog: an existing customer or a new customer (first name, last name,
phone, address), date, payment due date, paid amount, discount, and one or more lines (existing
product, quantity, unit price). The dialog only offers products that have stock, as today. The whole
sale is saved at once or not at all.

**Why this priority**: Sales are how stock leaves the system and how money owed by customers arises;
every stock count and the dashboard depend on them.

**Independent Test**: On a fixture database, record sales with an existing and a new customer, with
lines that fit in one batch, span several batches, and repeat a product; check batch quantities, sale
items and customers. Force a failure at each step and check that nothing changed.

**Acceptance Scenarios**:

1. **Given** product P with batch A (3 units, expires 2027-01-01), batch B (10 units, expires
   2027-06-01) and batch C (5 units, no expiration date), **When** the user sells 6 units of P,
   **Then** A goes to 0, B goes to 7, C is unchanged, and the sale has two items (3 from A, 3 from B)
   at the line's unit price.
2. **Given** P has 8 units in total, **When** the user sells 9, **Then** the sale fails with the
   insufficient-stock error carrying P and the available amount 8, the dialog shows its existing stock
   message, and nothing changes.
3. **Given** two lines for P (4 units, then 5 units) and P has 8 units, **When** the user saves,
   **Then** the first line is allocated first and the second line sees the 4 units left, so the sale
   fails with available 4 and nothing changes.
4. **Given** a selected customer that does not belong to the active inventory, **When** the user
   saves, **Then** a translated "customer not found in this inventory" message is shown and nothing
   changes.
5. **Given** a new customer whose phone already belongs to a customer of this inventory, **When** the
   user saves, **Then** the dialog shows its existing phone field error, stays open, and nothing
   changes. A blank phone never clashes (spec 2 rules).
6. **Given** a line whose product does not belong to the active inventory, **When** the user saves,
   **Then** a translated "product not found in this inventory" message is shown and nothing changes.
7. **Given** any successful sale, **Then** no product's stored unit price changes.
8. **Given** batches with equal expiration dates, **Then** the earlier production date is used first
   (no production date last), and with equal production dates the older batch is used first.
9. **Given** P has an expired batch (expiration date before today in the user's local time zone) with
   2 units and a valid batch with 10, **When** the user enters a line of 5 units of P, **Then** the
   line shows a translated warning that 2 expired units will be sold; the user can still save, and
   the sale takes the 2 expired units first, as today.

---

### User Story 2 - Edit a sale with its items (Priority: P1)

The user edits an existing sale (header and lines). The whole edit is saved at once or not at all.

**Why this priority**: Correcting a sale must leave stock exactly right; an error here silently
corrupts batch quantities.

**Independent Test**: Edit fixture sales to raise, lower, split and swap lines; check batch quantities
and items; force a failure at each step and check that nothing changed.

**Acceptance Scenarios**:

1. **Given** a sale of 5 units of P and 2 more units of P in stock, **When** the user edits the
   quantity to 7, **Then** the edit succeeds (5 returned + 2 = 7 available).
2. **Given** the same sale, **When** the user edits the quantity to 8, **Then** the edit fails with the
   insufficient-stock error carrying P and available 7, and nothing changes.
3. **Given** any edit, **Then** every existing item's quantity is first returned to the batch it came
   from, the old items are removed, and the new lines are allocated from scratch with User Story 1's
   rules, so stock may come from different batches than before (as today).
4. **Given** a sale that does not belong to the active inventory, **When** the user saves an edit,
   **Then** a translated "sale not found in this inventory" message is shown and nothing changes.
5. **Given** an edit, **Then** the paid amount, discount (0 when blank), date, payment due date and
   customer are updated, with the same customer rules as creating.
6. **Given** a sale whose line was split across batches, **When** the edit dialog loads, **Then** the
   items are grouped by product and unit price with their quantities added, so the line shows once
   (as today).

---

### User Story 3 - Update payment only (Priority: P1)

From the payment-update dialog (and the sale dialog's "payment only" mode) the user changes only the
paid amount and the payment due date.

**Why this priority**: Recording customer payments is the most frequent change to a sale, and the
money owed by customers is read from it.

**Independent Test**: Update the payment of a sale and check that only the paid amount and payment due
date changed; force a failure and check that a translated message appears and the dialog stays open.

**Acceptance Scenarios**:

1. **Given** a sale, **When** the user submits a payment update, **Then** only its paid amount and
   payment due date change; nothing else about the sale, its items or stock can change through this
   action.
2. **Given** a sale with total 100 and 50 paid, **When** the user enters 50, **Then** the paid amount
   becomes 100, remaining 0 and status "Paid". Today the entered value replaces the paid amount, so it
   would stay 50 (D7).
3. **Given** a sale with total 100 and 50 paid, **When** the user enters 20, **Then** the paid amount
   becomes 70 and remaining 30.
4. **Given** a sale with remaining 0.50, **When** the user enters 0.50, **Then** it is accepted and the
   sale becomes "Paid". The dialog rejects 0 or less and anything above the current remaining, with
   translated messages; the same limits apply in the purchases dialog.
5. **Given** the update fails, **Then** a translated error message is shown and the dialog stays open.
   Today the call has no error handling.

---

### User Story 4 - Browse sales (Priority: P1)

The Sales page shows a paged table (10 per page, with the total count) of the active inventory's
sales. Each row has date, customer name (first + last), sold-by (user's first + last name), items
count, total, paid amount, discount, remaining, status and the sale's own fields.

**Why this priority**: It is the main view of sales and the way the user finds a sale to view, pay,
edit or delete.

**Independent Test**: On a fixture database, page, sort and filter the list and compare with expected
rows and counts, including every filter at value 0 and sorts on total and remaining across page
boundaries.

**Acceptance Scenarios**:

1. **Given** more than 10 sales, **When** the user changes page, **Then** each page has at most 10 rows
   and the count is the number of matching sales.
2. **Given** a sort on date, paid amount, discount, payment due date or another sale column, **Then**
   rows are in that order. Customer name sorts by the customer's first name and sold-by by the user's
   first name (as today). Items count, total and remaining sort correctly across pages. Sorting by
   status is not offered (as today). With no sort chosen, the order is the same as today.
3. **Given** filters, **Then** they combine with AND, within the active inventory:
   - date: the chosen calendar day in the user's local time zone, both ends included;
   - customer name: contains the text in first name or last name, case-insensitive for Latin letters,
     and works for Arabic text (works today; kept);
   - items count, total, paid amount, remaining: equal to the entered value, money to cent precision;
     the total filter compares **total** (after discount), the value the column shows;
   - status: All / Paid / Partial, using the definitions above.
4. **Given** a filter value of 0 (for example remaining 0), **Then** it is applied. Today 0 is ignored.
5. **Given** status "Partial", **Then** only Partial sales are listed. Today all sales are listed.

---

### User Story 5 - Invoice and edit loading (Priority: P1)

The invoice dialog and the edit dialog's loading read a sale's items, each merged with its product and
batch fields (product, then batch, then item, later fields winning, as today).

**Why this priority**: The invoice is what the user hands to the customer, and editing depends on
loading the right lines.

**Independent Test**: For fixture sales, compare the returned items with the current app's output.

**Acceptance Scenarios**:

1. **Given** a sale, **When** the invoice opens, **Then** it lists every item with the same fields and
   values as today, and its total, paid amount, remaining and status equal the table row's.
2. **Given** an item, **Then** fields present on the product, the batch and the item take the item's
   value (for example its id and quantity), then the batch's, then the product's.

---

### User Story 6 - Delete a sale (Priority: P2)

After the existing confirmation dialog, the user deletes a sale. Each item's quantity goes back to its
batch, and the sale and its items are removed, all at once or not at all.

**Why this priority**: Less frequent than recording or editing, but it must never lose or invent
stock.

**Independent Test**: Delete fixture sales, including ones with several items in one batch; check batch
quantities; force a failure and check that nothing changed and a translated message appears.

**Acceptance Scenarios**:

1. **Given** a sale with items 3 from batch A and 2 from batch A and 4 from batch B, **When** the user
   deletes it, **Then** A gains 5, B gains 4, and the sale and its items are gone.
2. **Given** the delete fails, **Then** a translated message is shown and nothing changes. Today the
   call has no error handling.
3. **Given** a delete, **Then** the items are read inside the same all-or-nothing change as the stock
   return. Today they are read before it starts.

---

### User Story 7 - Customer sales history (Priority: P2)

The customer details dialog lists that customer's sales in the active inventory, newest date first.
Each has id, date, payment due date, total, paid amount, remaining, status and its items (product name
and quantity). Spec 2 left this section without data.

**Why this priority**: It completes the customer details dialog, but no stock or money changes depend
on it.

**Independent Test**: For fixture customers, compare the history with the current app's output and with
the table rows of the same sales.

**Acceptance Scenarios**:

1. **Given** a customer with sales in two inventories, **When** the dialog opens in one, **Then** only
   that inventory's sales are listed, newest date first.
2. **Given** a listed sale, **Then** its total, paid amount, remaining and status equal the sales table
   row's.

---

### Edge Cases

- A sale with no items: gross and total 0 − discount, items count 0, remaining = −discount − paid
  amount.
- Expired batches: allocation and the dialog's available stock include them, soonest-expiring first,
  as today; the dialog warns per line (FR-016). A batch expiring today is not expired. A batch with no
  expiration date never expires.
- In the edit dialog, the warning counts the stock the sale itself holds as available again, the same
  way the dialog already does for its available-stock check.
- Batches with quantity 0 are never used and never get an item.
- Batch dates written by the current app and by the new app, including the old `YYYY-MM-DD HH:MM:SS`
  form, MUST be ordered for allocation exactly as the current app orders the same stored values
  (FR-007).
- Two concurrent sales for the same last units: exactly one succeeds; no batch goes below 0 (FR-003).
- An edit that changes the customer to a new customer with a clashing phone: phone-conflict error,
  nothing changes.
- An edit where the old items' batches still exist (batches with sale items cannot be deleted, spec 3):
  stock always goes back to the batch the item came from.
- Money values such as 0.1 + 0.2: filters and status use cent tolerance, never exact equality.
- A customer name filter containing `%` or `_`: matched the same way as other "contains" filters in
  specs 2–4.
- The user who recorded the sale is the signed-in user sent with the form, as today.
- The insufficient-stock amount is what was available to that line: after the sale's own items were
  returned (edit) and after earlier lines of the same request took their share.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The bridge methods used by the screens MUST keep their current names and arguments:
  `getAllSalesPaginated(inventoryId, params)`, `createSale(inventoryId, body)`,
  `updateSaleWithItems(inventoryId, id, body)`, `updateSale(id, …)`, `deleteSale(id)`,
  `getAllSaleItems(saleId)` and `getSalesByCustomerId(inventoryId, customerId)`. The `updateSale`
  input MUST be narrowed to a typed shape holding only the payment and the payment due date, as for
  purchases. The unused batch field on sale lines MUST be removed from the input, because allocation is
  always automatic.
- **FR-002**: The paged query MUST take a closed, typed filter and sort, as in specs 2–4. The services
  layer MUST replace the database-query-shaped object the page builds today. Day boundaries MUST use
  the user's local time zone.
- **FR-003**: Create, edit and delete MUST each be one all-or-nothing database transaction that
  includes every stock read that allocation and its checks depend on. Two sales saved at the same
  moment MUST NOT together take more stock than exists, and no batch quantity may ever go below 0.
- **FR-004**: Errors MUST use stable typed codes with English and Arabic messages, reusing spec 2–4
  codes where they apply: insufficient stock (carrying the product id and the available amount),
  product not found in this inventory, phone conflict. New codes: customer not found in this
  inventory, sale not found in this inventory. The existing screen checks for insufficient stock and
  phone conflict MUST keep working.
- **FR-005**: Gross, total, remaining and status MUST be computed in one place on the backend, with the
  Context definitions, and returned to the screens. The page's status badge, the invoice and the
  customer history MUST use the returned values instead of computing their own.
- **FR-006**: Money MUST keep the current floating-point storage. Filters and the Paid status MUST
  compare with a tolerance of 0.005 (cent precision), as in spec 4. Quantities are whole numbers.
- **FR-007**: Allocation MUST take stock from the product's batches with quantity above 0 in this
  order: earliest expiration date first (none last), then earliest production date (none last), then
  oldest created. The order MUST use the dates as stored, so batches written by either app are ordered
  together as the current app orders them. Dates cross the bridge as ISO-8601 strings and come back to
  the screens as dates.
- **FR-008**: Creating a sale MUST follow User Story 1: customer check or creation (spec 2 phone
  rules), product check, the stock check per line against the stock left by earlier lines, allocation,
  one item per batch used at the line's unit price, and no change to any product's unit price.
- **FR-009**: Editing MUST follow User Story 2: sale check, customer check or creation, return of every
  old item's quantity to its batch, removal of the old items, allocation of the new lines as in
  creating, and the header update.
- **FR-010**: Deleting MUST read the sale's items inside the transaction, return each item's quantity
  to its batch, and remove the sale and its items.
- **FR-011**: The payment update, edit and delete actions MUST show a translated message on failure;
  the payment dialog MUST stay open on failure. No action on these screens may produce a raw database
  error or an unhandled rejection.
- **FR-012**: Items count, total and remaining sorting and all filters MUST run in the database with
  correct paging and counts, without loading every sale into memory.
- **FR-013**: `getAllSales` and `getSaleById` are not used by any screen and MUST keep returning the
  spec 1 "not implemented" error.
- **FR-014**: A payment update MUST add the entered amount to the current paid amount and set the
  payment due date, as for purchases (spec 4 D7). The shared payment dialog, for sales and purchases,
  MUST accept any amount of at least 0.01 and at most the current remaining (rejecting the rest with
  translated messages) and MUST label the field "Payment Amount" in English and Arabic. This replaces
  spec 4 FR-015's minimum of 1 and "New Paid Amount" wording.
- **FR-015**: All new messages MUST have English and Arabic translations. The page and dialogs MUST
  work unchanged in right-to-left layout. Numeric fields keep using the existing arithmetic input.
- **FR-016**: The sale dialog MUST show a translated, non-blocking warning on each line whose quantity,
  allocated in FR-007 order against the stock the dialog shows, would take units from an expired batch
  (expiration date before today in the user's local time zone), stating how many expired units would
  be sold. Saving stays allowed, and allocation is unchanged.

### Deliberate Differences From the Current App

- **D1 Filters work**: items count, total, remaining and status filters are applied as User Story 4
  defines; today they are passed in a form the database rejects or ignores, and a value of 0 is
  ignored. The total filter compares total (after discount), the value the column shows.
- **D2 Status filter Partial**: shows only Partial sales; today it shows all.
- **D3 Delete in one transaction**: the items are read inside the transaction (FR-010).
- **D4 Error handling**: payment update and delete show translated errors (FR-011).
- **D5 Computed sorts in the database**: same order as today's in-memory sort, but scales and pages
  correctly.
- **D6 One money definition**: the page badge, the invoice and the customer history use the backend's
  status with cent tolerance; today each computes `remaining > 0` itself, without tolerance.
- **D7 Payments add up**: a sales payment update adds the entered amount (FR-014); today it replaces the
  paid amount, so a partly paid sale can never reach "Paid" from the payment dialog. The shared dialog
  now accepts amounts from 0.01 (was 1) and reads "Payment Amount" (was "New Paid Amount") for both
  sales and purchases, so a remaining under 1 can be paid.
- **D8 Narrower contract**: `updateSale` accepts only the payment fields, and sale lines no longer carry
  a batch.
- **D9 Expired stock warning**: the sale dialog warns when a line would sell expired units (FR-016);
  today it sells them silently. What is sold and from which batch does not change.
- **D10 Fresh sale form** (added 2026-12-10): after a sale is saved, the next "Add Sale" opens an empty
  form; today it keeps the saved values, so the same sale can be recorded twice. A cancelled or failed
  save keeps the typed values, as today.
- **D11 Paying in full** (added 2026-12-10): the sale dialog accepts a paid amount up to half a cent over
  the total, and a remaining amount that is only floating-point noise (under 0.000001) is returned as 0.
  Today a total such as 3 × 0.7, stored just under 2.1, refuses a payment of 2.1.

### Key Entities *(include if feature involves data)*

- **Sale**: inventory, customer, recorded-by user, date, payment due date, paid amount, discount.
  Derived: items count, gross, total, remaining, status.
- **Sale item**: sale, product, batch, quantity (whole number), unit price.
- **Batch** (spec 3): product, optional production and expiration dates, quantity, creation time. Its
  quantity goes down when sold and back up when a sale is edited or deleted.
- **Customer** (spec 2): may be created by a sale. **Product** (spec 3): never changed by a sale.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Each of the 19 tests of the current app's sales test suite has an equivalent test in the
  new app that passes against a real migrated database. New tests cover allocation order including
  batches without dates and ties; lines spanning batches; two lines for the same product; edit with
  stock returned and re-allocated; every filter including value 0 and status Paid/Partial; items count,
  total and remaining sorting across page boundaries.
- **SC-002**: An injected failure at each write step of create, edit and delete leaves batches,
  customers, sales and items exactly as before (checked for 100% of write steps).
- **SC-003**: Two sales started together for the same last units: exactly one succeeds and no batch
  ends below 0, in every run of the test.
- **SC-004**: On identical copies of a real production database, the same set of create/edit/delete
  operations in the current app and the new app gives identical batch quantities and sale items,
  apart from the named differences.
- **SC-005**: Total, remaining and status are identical in the sales table, the invoice, the customer
  details dialog and the payment dialog for 100% of sales in the fixture database.
- **SC-006**: No action on these screens produces a raw database error or an unhandled rejection, and
  the page and dialogs behave identically in English (left-to-right) and Arabic (right-to-left).
- **SC-007**: On the same production-sized database copy and machine, the Sales page shows a page of
  rows no more than 10% slower than the current app, for the first page, a page change, and each sort
  and filter. For the sorts and filters the current app does not apply (D1, D2, D5), the comparison is
  with the current app's unfiltered first page (same target as spec 4).

## Assumptions

- The recorded-by user is the signed-in user the form sends, as today; the backend does not re-check it.
- `deleteSale(id)` keeps its single argument; like today it does not check the inventory.
- Deleting a sale removes its items through the existing cascade rule.
- "Contains" for customer name follows the same matching rules specs 2–4 use for name filters.
- The purchases "Total cost" column shows the amount before discount and the sales "Total" column the
  amount after discount, both as today; remaining and status agree across both modules (apart from the floating-point noise of D11).
- The dialog's product list and available counts come from spec 3's product and batch data, unchanged;
  the expired-stock warning (FR-016) is computed in the dialog from the same batch data and adds a
  message under the line, not a layout change.
- Changing the payment dialog's minimum and label (FR-014) also changes the purchases screen; spec 4's
  tests for that dialog are updated with it.
- Dashboard widgets (spec 6), letting the user pick a batch, and any schema or layout change are out of
  scope.
