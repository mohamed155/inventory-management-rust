# Feature Specification: Products and Batches (the Inventory page)

**Feature Branch**: `003-products-batches`
**Created**: 2026-12-09
**Status**: Draft
**Input**: User description: "Products and batches: the inventory (stock) page. Third spec of the
Electron → Tauri rewrite; ports product and stock-batch management with behavioral parity, driving the
existing Inventory page, its product dialog and the product/batch pickers; no schema changes."

## Context

This is the third spec of the rewrite of the current (Electron) app. It builds on spec 1
(`001-tauri-foundation`: shell, database adoption, typed bridge, users, inventories) and spec 2
(`002-customers-providers`). It moves product and stock-batch management to the new backend with the
same behavior as today. It uses the existing Inventory page, its product dialog, and the product and
batch pickers that the purchase and sale dialogs use. These change only where the new bridge forces
it, plus the delete-error handling below. The current app is the reference for every behavior
described here.

- A **product** belongs to one inventory. It has a name, an optional description, a unit price
  (default 0) and an "is expirable" flag (default yes).
- A **batch** belongs to one product. It has a whole-number quantity and optional production and
  expiration dates.
- The Inventory page lists **batches**. Each row shows the batch with its product's fields, plus the
  product's **total quantity** across all of its batches.

## Clarifications

### Session 2026-12-09

- Q: When the user deletes a batch that purchase or sale lines still use, what should happen? → A: Block
  the delete with its own stable error code and a translated message (English and Arabic); change
  nothing (D5).
- Q: How fast must the Inventory page show a page of rows, including after a sort or filter change? →
  A: Relative: no more than 10% slower than the current app on the same production-sized database copy
  and machine.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Browse stock in the active inventory (Priority: P1)

A signed-in user opens the Inventory page and sees a paged table of the batches whose product belongs
to the active inventory. They can sort by a column and filter by one or more columns.

**Why this priority**: Every stock action starts from this table, and the expiry indicator on it is how
users spot stock that is about to expire.

**Independent Test**: With a golden fixture database, open the page in each inventory and compare rows,
total quantities, counts, sort orders and filter results with the current app for the same inputs,
including date filters near midnight.

**Acceptance Scenarios**:

1. **Given** 25 batches of products in inventory A and 5 in inventory B, **When** the user views page 3
   in inventory A, **Then** 5 rows are shown and the total is 25.
2. **Given** product P with batches of 5, 10 and 20 units, **When** any one of its batches is on the
   current page, **Then** that row's total quantity is 35, even if the other batches are on other
   pages or filtered out.
3. **Given** an expiration-date filter of 2026-12-09, **Then** a batch expiring at 23:30 local time
   that day is shown, and one expiring at 00:10 local time the next day is not.
4. **Given** a quantity filter of 10, **Then** only batches with exactly 10 units are shown.
5. **Given** products named "Milk" and "milk powder", **When** the user filters name by "MILK",
   **Then** batches of both are shown; an Arabic name filter matches Arabic product names.
6. **Given** the user sorts by name or description, **Then** rows come in the product's order, as
   today; sorting by quantity, production date, expiration date or created date orders by the batch.
   With no sort chosen, rows come in the same order as today.
7. **Given** a batch with an expiration date, **Then** the expiry indicator (days left or expired)
   shows the same value as in the current app.
8. **Given** any filter, **When** batches of products in other inventories also match, **Then** they
   never appear and are not counted.

---

### User Story 2 - Add stock: a new product or a new batch of an existing product (Priority: P1)

From the product dialog, the user either creates a new product with its first batch, or adds a batch
to an existing product picked from the list.

**Why this priority**: Recording incoming stock is the main work on this page.

**Independent Test**: Add a new product with a batch, add a batch to an existing product with and
without changing its "is expirable" flag, and force a failure on the second write; check what is
saved.

**Acceptance Scenarios**:

1. **Given** the user fills in a new product and its first batch, **When** they save, **Then** the
   product and the batch are both created; a missing unit price is saved as 0 and a missing "is
   expirable" flag as yes.
2. **Given** saving the batch fails after the product was written, **Then** neither the product nor the
   batch is saved.
3. **Given** an existing product of the active inventory, **When** the user adds a batch to it, **Then**
   the batch is created for that product, and if the dialog sends an "is expirable" value, the product's
   flag changes in the same all-or-nothing step.
4. **Given** a product id that does not belong to the active inventory (or no longer exists), **When**
   the user adds a batch to it, **Then** a translated "product not found in this inventory" message is
   shown and nothing is saved.
5. **Given** the dialog supplies a batch id when adding a batch to an existing product, **Then** that id
   is used; otherwise a new id is generated, as today.

---

### User Story 3 - Edit a stock row (Priority: P1)

The user edits a row in the product dialog. The product's fields and the batch's quantity and dates
are saved together.

**Why this priority**: Correcting quantities, prices and dates is frequent daily work.

**Independent Test**: Edit rows with and without dates and with and without the "is expirable" value,
edit a row whose product or batch was deleted, and force a failure on the second write.

**Acceptance Scenarios**:

1. **Given** a row, **When** the user changes the name, description, unit price, quantity and dates and
   saves, **Then** the product and the batch both show the new values; a missing unit price is saved
   as 0.
2. **Given** the edit omits the production or expiration date, **Then** that date is cleared, as today.
3. **Given** the edit does not send an "is expirable" value, **Then** the product's flag is unchanged.
4. **Given** the batch or its product no longer exists, **When** the user saves, **Then** a translated
   "not found" message is shown and nothing changes.
5. **Given** saving the batch fails after the product was written, **Then** neither change is kept.
6. **Given** the user edits a batch's quantity directly, **Then** it is saved as entered, as today; it is
   not checked against purchase or sale history in this spec.

---

### User Story 4 - Pickers used by other screens (Priority: P1)

The product, purchase and sale dialogs fill their pickers from lists of the active inventory's products
and batches.

**Why this priority**: The product dialog needs the product list now, and purchases and sales (later
specs) need both lists unchanged so those screens need no change when they are ported.

**Independent Test**: Request both lists in each inventory of the fixture database and compare them with
the current app's output.

**Acceptance Scenarios**:

1. **Given** products in the active inventory, **When** the product list is requested, **Then** it holds
   every product of that inventory, including products with no batches, with only id, name and "is
   expirable".
2. **Given** batches in the active inventory, **When** the batch list is requested, **Then** it holds
   every batch of that inventory's products, each with its full product.

---

### User Story 5 - Delete a stock row (Priority: P2)

After the existing confirmation, the user deletes a batch.

**Why this priority**: Needed to clean up mistakes, but less frequent than adding and editing.

**Independent Test**: In the fixture database, delete a batch with no linked purchase or sale items and
one that has some, and check the table, the pickers, the linked records and the messages.

**Acceptance Scenarios**:

1. **Given** a batch with no linked purchase or sale items, **When** the user confirms the delete,
   **Then** the batch is removed and the table refreshes.
2. **Given** a batch used by at least one purchase item or sale item, **When** the user confirms the
   delete, **Then** a translated message says the batch is used by purchases or sales and cannot be
   deleted, and the batch, its product and every purchase and sale stay unchanged (D5).
3. **Given** a batch already deleted elsewhere, **When** the user confirms its delete, **Then** a
   translated "not found" message is shown and the table refreshes.
4. **Given** any delete error, **Then** the page shows it as a translated message, never an unhandled
   error (today the page has no error handling for this call).
5. **Given** the only batch of a product, **When** it is deleted, **Then** the product stays: it leaves
   the Inventory page (which lists batches) but still appears in the product picker, as today.
6. **Given** an inventory with products and batches, **When** the inventory is deleted (spec 1),
   **Then** its products and batches are removed with it.

---

### Edge Cases

- A page number past the last page returns no rows and the correct total.
- An empty filter value applies no filter on that column.
- Filter text containing `%`, `_` or quotes matches the same records as in the current app and can never
  change which inventory is searched.
- A quantity filter of 0 shows only batches with 0 units, as today (the filter box sends the text "0").
- A quantity filter that is not a whole number (for example `1.5` or `abc`) shows no rows. Today it
  fails with a raw database error (D1).
- Sorting by a column where some batches have no value (production or expiration date) or some
  products have no description places them as the current app does.
- Batches with equal sort values come in the same order as in the current app.
- Dates written by the current app and by the new app sort, filter and display the same way, including
  rows created by the current app before the switch.
- A date filter uses the user's local calendar day; a user in a time zone east or west of UTC gets the
  same rows as in the current app on the same machine.
- A product with no batches never appears on the Inventory page but appears in the product picker.
- Very long names or descriptions are saved and returned unchanged; there is no new length limit.
- Unit prices with decimals (for example 12.5) are saved and shown with the same value as today.
- Switching the active inventory while the page is open shows the new inventory's batches.

## Requirements *(mandatory)*

### Functional Requirements

**Listing**

- **FR-001**: The paged list MUST return at most 10 batches per page for the active inventory, plus the
  total number of matching batches.
- **FR-002**: Each row MUST combine the product's fields (name, description, unit price, "is expirable")
  with the batch's fields (id, quantity, production date, expiration date, created date). The row's id
  is the batch id, and the product id is included.
- **FR-003**: Each row MUST show the product's total quantity: the sum of quantity over all of that
  product's batches, not limited by the current page or filters.
- **FR-004**: Filters MUST be combined with AND: name and description are "contains" matches on the
  product, giving the same results as the current app (case-insensitive for Latin letters, working for
  Arabic text); quantity is an exact match; production date and expiration date each match batches
  whose date falls within the chosen calendar day in the user's local time zone, from the start to the
  end of that day inclusive.
- **FR-005**: Sorting MUST be available on name and description (by the product) and on quantity,
  production date, expiration date and created date (by the batch), ascending or descending, with the
  same resulting order as the current app. Unit price and total quantity are not sortable. With no sort
  chosen, the order MUST also match the current app.
- **FR-006**: The list request MUST be a fixed, closed shape: optional name and description text,
  optional exact quantity, an optional local day for each date, an optional sort column chosen from the
  allowed columns, a direction, and a page number. The backend MUST reject any other column or field,
  and MUST NOT accept arbitrary query objects or sort text from the screen.
- **FR-007**: Batches of products in another inventory MUST never be returned or counted, whatever the
  filters and sort.

**Add and edit**

- **FR-008**: Creating a new product with its first batch MUST save both or neither. A missing unit
  price is saved as 0 and a missing "is expirable" flag as yes.
- **FR-009**: Adding a batch to an existing product MUST first check that the product belongs to the
  active inventory; otherwise it MUST fail with a translated "product not found in this inventory"
  error and save nothing. If an "is expirable" value is sent, the product's flag MUST change in the same
  all-or-nothing step as creating the batch.
- **FR-010**: When adding a batch to an existing product, a batch id supplied by the dialog MUST be
  used; otherwise a new id is generated, as today.
- **FR-011**: Editing a row MUST update the product's name, description, unit price (missing → 0) and,
  only when sent, its "is expirable" flag, together with the batch's quantity and dates, all or nothing.
  Production or expiration dates missing from the edit MUST be cleared.
- **FR-012**: Editing a row whose batch or product no longer exists MUST fail with the translated "not
  found" error and change nothing.
- **FR-013**: Names and descriptions MUST be saved as entered; the description MAY be empty.

**Pickers and delete**

- **FR-014**: The product picker list MUST return every product of the active inventory with only id,
  name and "is expirable".
- **FR-015**: The batch picker list MUST return every batch of the active inventory's products, each
  with its full product.
- **FR-016**: Deleting a batch with no linked purchase or sale items MUST remove it and leave its
  product in place.
- **FR-017**: Deleting a batch that is used by any purchase item or sale item MUST fail with its own
  stable error code and a translated message (English and Arabic), and MUST change nothing: no batch,
  purchase item or sale item is removed. The page MUST show that message (D5).
- **FR-018**: Deleting a batch that does not exist MUST fail with the translated "not found" error. The
  page MUST show every delete error as a translated message.
- **FR-019**: Deleting an inventory MUST continue to remove its products and batches, as defined in
  spec 1.

**Bridge and contract**

- **FR-020**: The bridge methods the screens use MUST keep their current names and arguments: the paged
  batch list, the batch picker list, the product picker list, create, update and delete of a stock row.
- **FR-021**: The product-level methods that no screen calls (paged product list, product lookup,
  product create, product update, product delete, batch lookup) are not ported; calling one MUST return
  spec 1's "not implemented" typed error.
- **FR-022**: Every operation MUST return either a result or a typed error with a stable code, as in
  spec 1. No user action on this page may produce a raw database message or an unhandled error.
- **FR-023**: Dates on returned rows (production, expiration, created) MUST reach the screens as the
  same date values they receive today, so the expiry indicator and date columns work unchanged. Dates
  MUST be stored in the same format as the existing rows, so dates from the current app and the new
  app sort, filter and display alike.
- **FR-024**: Unit price MUST keep its current decimal number representation end to end; quantity is a
  whole number; total quantities are computed from the stored batches.
- **FR-025**: Every new user-facing string MUST have English and Arabic translations; the page and the
  dialog MUST work unchanged right-to-left, and numeric fields keep their existing input behavior.
- **FR-026**: The data structure MUST NOT change; products and batches keep their existing fields and
  relations.

### Deliberate Differences From the Current App

| ID | Current app | New app | Why |
|----|-------------|---------|-----|
| D1 | The page sends free-form database query objects for filtering and sorting; a quantity filter that is not a whole number fails with a raw database error. | A closed list of allowed filters and sort columns; the local-day bounds stay computed from the user's time zone; a quantity filter that is not a whole number shows no rows. | The backend must not run arbitrary queries from the screen (FR-006), and no action may show a raw database error (FR-022). |
| D2 | Editing or deleting a missing batch, or adding a batch to a product of another inventory, fails with an untranslated internal message. | Translated "not found" / "product not found in this inventory" messages. | Follows spec 1's typed errors (FR-022). |
| D3 | A failed delete is not handled by the page. | The page shows a translated message. | Same fix as spec 2's delete handling (FR-018). |
| D4 | The product-level methods no screen calls exist on the bridge. | They return "not implemented". | Out of scope until a screen needs them (FR-021). |
| D5 | Deleting a batch silently deletes every purchase item and sale item that used it, so those purchases' and sales' totals stop matching their lines. | The delete is refused with a translated "used by purchases or sales" message; nothing changes. | Silent loss of purchase and sale lines; same rule as spec 2's D1 (FR-017). |

### Key Entities *(include if feature involves data)*

- **Product**: an item kept in stock, inside one inventory. Name, optional description, unit price
  (decimal, default 0), "is expirable" flag (default yes), created and updated times. Has zero or more
  batches; referenced by purchase and sale items.
- **Batch**: a quantity of one product received together. Whole-number quantity, optional production
  and expiration dates, created time. Referenced by purchase and sale items, which block its deletion.
- **Stock row**: what the Inventory page shows: one batch with its product's fields and the product's
  total quantity.
- **Inventory** (spec 1): owns its products; deleting it removes them and their batches.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Every existing behavior test for products and batches in the current app that covers
  in-scope behavior has an equivalent test in the new app that passes against a real migrated database.
  The existing screen-side product service tests pass against the new bridge, except the five that
  check the product-level methods (FR-021): those are rewritten to expect the "not implemented" error.
- **SC-002**: On a copy of a real production database, the Inventory page shows the same rows, total
  quantities, counts, sort orders and filter results as the current app for the same inputs (checked
  for every sortable column in both directions, every filterable column, and date filters for days
  with batches near midnight).
- **SC-003**: Every add and edit is all-or-nothing: a forced failure on the second write leaves no
  partial product or batch behind, in 100% of the tested cases.
- **SC-004**: No action on the Inventory page or its dialog produces a raw database message, a blank
  screen or an unhandled error.
- **SC-005**: The page and its dialog look and behave the same in English (left-to-right) and Arabic
  (right-to-left) as in the current app, checked side by side.
- **SC-006**: A page of rows, including after changing the sort or a filter, appears no more than 10%
  slower than in the current app, measured on the same production-sized database copy used in SC-002
  and the same machine.

## Assumptions

- Any signed-in user may manage products and batches, as today; there are no role checks.
- "Same as today" for matching and ordering means the exact results the current app gives on its
  database, including case, missing values and ties; these are pinned with golden fixtures produced by
  the current app's own code, as in specs 1 and 2.
- The local-day bounds for date filters are computed on the user's machine from its time zone, as
  today; the backend receives the resulting start and end instants.
- When creating a new product with its first batch, the current app always generates the batch id; a
  supplied batch id is used only when adding a batch to an existing product. Parity keeps this.
- Editing uses the product id carried by the row, as today.
- Stock changes from purchases and sales (specs 4–5) and the dashboard's low-stock and expiry widgets
  (spec 6) are out of scope.
- No change to fields, validation rules or layout beyond the delete-error handling and the D5 message.
