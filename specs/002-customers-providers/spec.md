# Feature Specification: Customers and Providers

**Feature Branch**: `002-customers-providers`
**Created**: 2026-12-09
**Status**: Draft
**Input**: User description: "Customers and providers: contact management per inventory. Second spec of
the Electron → Tauri rewrite; ports customer and provider management with full behavioral parity, keeping
the existing pages and dialogs; no schema changes."

## Context

This is the second spec of the rewrite of the current (Electron) app. It builds on spec 1
(`001-tauri-foundation`: shell, database adoption, typed bridge, users, inventories). It moves customer
and provider management to the new backend with the same behavior as today, using the existing
Customers and Providers pages and their dialogs. These change only where the new bridge forces it,
plus one deliberate fix (D1). The current app is the reference for every behavior described here.

Customers and providers are almost the same domain. They differ only in their name fields: a customer
has a first name and a last name, a provider has a single name. Both have an optional phone and an
optional address, and each belongs to exactly one inventory.

## Clarifications

### Session 2026-12-09

- Q: While sales and purchases are not ported yet, what should the history section of the customer and
  provider details dialogs show? → A: The existing translated "This feature is not available yet"
  text, until the purchases and sales specs land.
- Q: How should the spec set the speed target for the Customers and Providers pages? → A: Relative:
  a page of results, including after a sort or filter, appears no more than 10% slower than in the
  current app on the same production-sized database copy.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Browse customers and providers in the active inventory (Priority: P1)

A signed-in user opens the Customers page (or the Providers page) and sees a paged table of the
active inventory's records only. They can sort by a column and filter by one or more columns.

**Why this priority**: Every other customer and provider action starts from this table. Showing
another inventory's records would break the multi-inventory separation users rely on.

**Independent Test**: With the golden fixture database, open both pages in each inventory and compare
rows, totals, sort orders and filter results with the current app for the same inputs.

**Acceptance Scenarios**:

1. **Given** 25 customers in inventory A and 5 in inventory B, **When** the user views page 3 in
   inventory A, **Then** 5 rows are shown and the total is 25.
2. **Given** customers in inventory A, **When** the user filters phone by "010" and address by
   "Cairo", **Then** only customers whose phone contains "010" **and** whose address contains
   "Cairo" are shown, and the total counts only those.
3. **Given** customers named "ahmed" and "Ahmed", **When** the user filters first name by "AHMED",
   **Then** both are shown (Latin letters match regardless of case).
4. **Given** a provider named "شركة النور", **When** the user filters name by "النور", **Then** that
   provider is shown.
5. **Given** any filter, **When** records in other inventories also match it, **Then** they never
   appear and are not counted.
6. **Given** the user sorts by a column ascending or descending, **Then** rows come in the same order
   as in the current app. With no sort chosen, rows come in the same order as in the current app.

---

### User Story 2 - Create and edit with phone uniqueness (Priority: P1)

The user creates or edits a customer or provider in the existing dialog. Phone numbers are unique
within an inventory, separately for customers and for providers.

**Why this priority**: Adding and correcting contacts is the main work on these pages, and a duplicate
phone would make it ambiguous which contact a sale or purchase belongs to.

**Independent Test**: Create and edit records with duplicate, blank and padded phones in two
inventories and check what is saved and which errors appear.

**Acceptance Scenarios**:

1. **Given** customer X in inventory A with phone "0100", **When** the user creates another customer
   in A with phone " 0100 ", **Then** the phone error appears under the phone field, the dialog stays
   open, and no customer is created.
2. **Given** customer X in inventory A with phone "0100", **When** the user creates a customer in
   inventory B with phone "0100", **Then** it is created.
3. **Given** customer X with phone "0100" in inventory A, **When** the user creates a provider in A
   with phone "0100", **Then** it is created (customers and providers do not clash).
4. **Given** the user saves two customers whose phones are blank or only spaces, **Then** both are
   saved with no phone.
5. **Given** customer X with phone "0100", **When** the user edits X and keeps "0100", **Then** the
   change is saved.
6. **Given** customers X ("0100") and Y ("0200") in the same inventory, **When** the user edits Y to
   "0100", **Then** the phone error appears and Y is unchanged.
7. **Given** two saves with the same new phone in the same inventory happen at the same moment,
   **Then** exactly one succeeds and the other shows the same phone error, never a raw database
   error.
8. **Given** a record that no longer exists, **When** the user saves an edit to it, **Then** a
   translated "not found" message is shown and nothing is created.
9. **Given** any address text, or none, **When** the user saves, **Then** the address is stored
   exactly as entered.

---

### User Story 3 - Pickers used by other screens (Priority: P1)

The purchase and sale screens fill their customer and provider pickers from a short list of all
records in the active inventory.

**Why this priority**: Purchases and sales (later specs) depend on these lists; they must keep the
same contents now so those screens need no change when they are ported.

**Independent Test**: Request both lists in each inventory of the fixture database and compare them
with the current app's output.

**Acceptance Scenarios**:

1. **Given** customers in the active inventory, **When** the customer list is requested, **Then** it
   holds every customer of that inventory and only their id, first name and last name.
2. **Given** providers in the active inventory, **When** the provider list is requested, **Then** it
   holds every provider of that inventory and only their id and name.

---

### User Story 4 - View details (Priority: P2)

The user opens the existing details dialog for a customer or provider to see their contact
information.

**Why this priority**: Useful for looking up a contact, but the table already shows the same fields.
The history part of the dialog depends on later specs.

**Independent Test**: Open the details dialog for records with and without phone and address, in
English and Arabic.

**Acceptance Scenarios**:

1. **Given** a customer, **When** the user opens their details, **Then** the dialog opens and shows
   their name, phone and address.
2. **Given** sales and purchases are not ported yet, **When** the details dialog opens, **Then** the
   history section shows the translated "This feature is not available yet" text instead of "No
   sales history" (or "No purchase history"), with no error notice, blank screen or unhandled error.

---

### User Story 5 - Delete (Priority: P2)

After the existing confirmation, the user deletes a customer or provider.

**Why this priority**: Needed to clean up mistakes, but less frequent than browsing and editing.

**Independent Test**: In the fixture database, delete a record with no linked sales or purchases and
one that has some, and check the table and the messages.

**Acceptance Scenarios**:

1. **Given** a customer with no sales (or a provider with no purchases), **When** the user confirms
   the delete, **Then** the record is removed and the table refreshes.
2. **Given** a customer with at least one sale (or a provider with at least one purchase), **When**
   the user confirms the delete, **Then** a translated message says the record has linked sales (or
   purchases) and cannot be deleted, and the record is unchanged (D1).
3. **Given** a record already deleted elsewhere, **When** the user confirms its delete, **Then** a
   translated "not found" message is shown and the table refreshes.
4. **Given** an inventory with customers and providers, **When** the inventory is deleted (spec 1),
   **Then** its customers and providers are removed with it.

---

### Edge Cases

- A page number past the last page returns no rows and the correct total.
- An empty filter value applies no filter on that column. A value of only spaces is still a filter
  (records containing those spaces), as today.
- Filter text containing `%`, `_` or quotes matches the same records as in the current app and can
  never change which inventory is searched.
- Sorting by a column where some records have no value (phone, address) places them as the current
  app does.
- A phone that differs from an existing one only by surrounding spaces is a clash; one that differs
  by inner spaces or other characters is not.
- Saving into an inventory that no longer exists fails with a translated message and saves nothing.
- Switching the active inventory while a page is open shows the new inventory's records.
- Very long names or addresses (for example 10,000 characters) are saved and returned unchanged, as
  today; there is no new length limit.

## Requirements *(mandatory)*

### Functional Requirements

**Listing**

- **FR-001**: The paged list MUST return at most 10 records per page for the active inventory, plus
  the total number of matching records.
- **FR-002**: Filters MUST be per-column "contains" matches, combined with AND. Customers can be
  filtered by first name, last name, phone and address; providers by name, phone and address.
  Matching MUST give the same results as the current app, including case-insensitive matching for
  Latin letters, and MUST work for Arabic text.
- **FR-003**: Sorting MUST be available on the same columns as today (customers: first name, last
  name, phone, address; providers: name, phone, address), ascending or descending, with the same
  resulting order as the current app. With no sort chosen, the order MUST also match the current app.
- **FR-004**: The list request MUST be a fixed, closed shape: a set of optional per-column filters, an
  optional sort column chosen from the allowed columns, a direction, and a page number. The backend
  MUST reject any other column or field, and MUST NOT accept arbitrary query objects from the screen.
- **FR-005**: Records from another inventory MUST never be returned or counted, whatever the filters
  and sort.

**Create and edit**

- **FR-006**: The phone MUST be trimmed before saving. An empty or whitespace-only phone MUST be saved
  as no phone, so any number of records can have no phone.
- **FR-007**: A real phone MUST be unique among customers in the same inventory, and separately among
  providers in the same inventory. The same phone MAY exist in another inventory, and a customer and a
  provider MAY share a phone.
- **FR-008**: A phone clash MUST fail with the phone-conflict error that the screens already recognize,
  so the dialog shows its existing phone error, stays open and saves nothing. When editing, the
  record's own current phone MUST NOT count as a clash.
- **FR-009**: The phone check and the write MUST be safe against two saves at the same moment: at most
  one can save a given phone, and the other MUST get the same phone-conflict error, never a raw
  database error.
- **FR-010**: Editing a record that does not exist MUST fail with the translated "not found" error.
- **FR-011**: Names and the address MUST be saved as entered (no trimming beyond today's), and the
  address MAY be empty.

**Lookups, details and delete**

- **FR-012**: The picker lists MUST return every record of the active inventory with only: customers
  id, first name, last name; providers id, name.
- **FR-013**: Looking up a single customer or provider by id MUST return the full record, or "no
  record" when it does not exist, as today.
- **FR-014**: The details dialogs MUST open and show the contact information while sales and purchases
  are not ported. Their history section MUST show the existing translated "This feature is not
  available yet" text, not "No sales history" or "No purchase history", and no error notice. The
  purchases and sales specs restore the history.
- **FR-015**: Deleting a customer with no sales, or a provider with no purchases, MUST remove it.
- **FR-016**: Deleting a customer linked to any sale, or a provider linked to any purchase, MUST fail
  with its own stable error code and a translated message (English and Arabic), and MUST change
  nothing. The page MUST show that message (D1).
- **FR-017**: Deleting a record that does not exist MUST fail with the translated "not found" error.
- **FR-018**: Deleting an inventory MUST continue to remove its customers and providers, as defined in
  spec 1.

**Bridge and contract**

- **FR-019**: The bridge methods MUST keep their current names and arguments: the paged list, the
  picker list, lookup by id, create, update and delete, for customers and for providers.
- **FR-020**: Every operation MUST return either a result or a typed error with a stable code, as in
  spec 1. No user action on these pages may produce a raw database message or an unhandled error.
- **FR-021**: Dates on returned records (created, updated) MUST reach the screens as the same date
  values they receive today.
- **FR-022**: Every new user-facing string MUST have English and Arabic translations, and both pages
  and dialogs MUST work unchanged right-to-left.
- **FR-023**: The data structure MUST NOT change; customers and providers keep their existing fields
  and their existing per-inventory phone uniqueness rule.

### Deliberate Differences From the Current App

| ID | Current app | New app | Why |
|----|-------------|---------|-----|
| D1 | Deleting a customer with sales (or a provider with purchases) fails silently: nothing happens and no message appears. | A translated message explains the record has linked sales (or purchases) and cannot be deleted; the record is unchanged. | Users had no way to know why the delete did nothing. |
| D2 | Editing or deleting a missing record fails with an untranslated internal message, or not at all. | A translated "not found" message. | Follows spec 1's typed errors (FR-020). |
| D3 | The screen sends a free-form database query object for filtering and sorting. | A closed list of allowed filters and sort columns. | The backend must not run arbitrary queries from the screen (FR-004). |
| D4 | The details dialogs show the customer's sales or the provider's purchases. | Until the purchases and sales specs land, the history section shows "This feature is not available yet" (FR-014). | Scope of this spec, like spec 1's D11; never shipped to users (constitution cutover gate). |

### Key Entities *(include if feature involves data)*

- **Customer**: a person the user sells to, inside one inventory. First name, last name, optional
  phone (unique per inventory among customers), optional address, created and updated times. Can be
  linked to sales, which block its deletion.
- **Provider**: a supplier the user buys from, inside one inventory. Name, optional phone (unique per
  inventory among providers), optional address, created and updated times. Can be linked to
  purchases, which block its deletion.
- **Inventory** (spec 1): owns its customers and providers; deleting it removes them.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Every existing behavior test for customers and providers in the current app has an
  equivalent test in the new app that passes against a real migrated database, and the existing
  screen-side service tests for customers and providers pass against the new bridge.
- **SC-002**: On a copy of a real production database, both pages show the same records, totals, sort
  orders and filter results as the current app for the same inputs (checked for at least every
  sortable column in both directions and every filterable column).
- **SC-003**: No user action on the Customers and Providers pages or their dialogs produces a raw
  database message, a blank screen or an unhandled error.
- **SC-004**: Both pages and their dialogs look and behave the same in English (left-to-right) and
  Arabic (right-to-left) as in the current app, checked side by side.
- **SC-005**: A page of results, including after changing the sort or a filter, appears no more than
  10% slower than in the current app, measured on the same production-sized database copy used in
  SC-002 and the same machine.

## Assumptions

- Any signed-in user may manage customers and providers, as today; there are no role checks (spec 1,
  research R16).
- "Same as today" for matching and ordering means the exact results the current app gives on its
  database, including how case, missing values and records with equal sort values are ordered. These
  are pinned with golden fixtures produced by the current app's own code, as in spec 1.
- The pages build filters and sorting through the services layer; only the services layer and the
  bridge change shape, not the pages' visible behavior, apart from D1.
- The details dialogs' history section is the one screen change besides D1: it shows the "not
  available yet" text while history is unported (FR-014). It reuses an existing translation, and the
  history query fails silently under spec 1's handling of unported page data.
- Purchase and sale history in the details dialogs (specs 4–5) and the dashboard widgets "due from
  customers", "due to providers" and "top upcoming paying" (spec 6) are out of scope.
- No change to fields, validation rules or layout beyond the D1 message.
