# Feature Specification: Stock movements and payment records

**Feature Branch**: `010-stock-payment-history`

**Created**: 2026-12-21

**Status**: Draft

**Input**: User description: "Stock movements and payment records: keep the full history of stock and
payments on one device. Tenth spec, and the first of the five sync specs in the constitution (v2.0.0).
No networking. Every stock change becomes a permanent stock movement, every payment a permanent payment
record, and the current quantity and paid amount are always the sum of those records. Includes an
upgrade of existing data, two fixes, and batch and payment history screens."

## Context

This is the first of the five sync specs in the constitution (Development Workflow: "stock movements
and payment records on one device"). It adds no networking, no devices and no change log. It changes
how one device stores stock and money, so that specs 11–14 can sync them safely.

How the app works today (spec 3 for batches, spec 4 for purchases, spec 5 for sales):

- A batch's quantity is one number that is overwritten. Purchases add to it, sales take from it, a
  batch edit sets a new value, and editing a sale puts all its stock back and takes it again.
- A sale's or purchase's paid amount is one number. Since specs 4 and 5 (D7), **Update Payment** adds
  the entered amount to it instead of replacing it, but no record of each payment is kept. The sale and
  purchase edit forms still overwrite the paid amount directly.
- Nothing records who changed stock or money, when, or why.
- Deleting a batch that appears on a sale or purchase is already refused (`BatchInUse`). There is no
  working product delete: the frontend's `deleteProduct` is not implemented in the backend. However,
  the database still cascades: deleting a product or batch row removes its sale and purchase lines,
  which silently changes old invoices.

After this spec:

- Every stock change is a permanent **stock movement**.
- Every payment is a permanent **payment record**.
- A batch's quantity is always the sum of its movements, and a sale's or purchase's paid amount is
  always the sum of its payments.
- What the user sees stays the same, except for the fixes and the new history screens below.

Money terms are unchanged from specs 4 and 5: **total** = gross − discount, **remaining** = total − paid,
**status** = "Paid" when remaining ≤ 0 (within the cent tolerance of spec 4), otherwise "Partial".

## Clarifications

### Session 2026-12-21

- Q: When the upgrade finds a batch with a negative quantity, what should happen to it? → A: Keep the
  negative value and flag it with a warning; no sale can take stock from it until an admin corrects it
  to 0 or more; the "never below 0" rule applies to every change made after the upgrade.
- Q: Who may record stock corrections and fix flagged records? → A: Anyone who can edit a batch today
  can record a stock correction; only admins see the "needs attention" list and fix flagged records.
- Q: What should the upgrade do with existing amounts that have more than two decimal places? → A: Round
  each stored amount to the cent; if that changes any displayed total, paid, remaining or status, list
  the sale or purchase in "needs attention" instead of rounding silently. The backup keeps the exact
  old values. *(Revised after analysis: rounding the stored paid amount would change a payment total,
  which Constitution I forbids. The stored paid amount is kept exactly; only its first payment record
  is rounded to the cent, and the record is listed as a notice. See FR-045.)*
- Q: When a sale or purchase is deleted, is it removed or kept as hidden history? → A: Removed as
  today, with its payments. Its stock movements stay, typed "sale deleted" / "purchase deleted", each
  with a readable reference (date, customer or provider, and the short reference the app shows today).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Every stock change is recorded (Priority: P1)

Whenever stock changes, the app saves a stock movement in the same transaction as the change. This
covers: receiving, editing and deleting a purchase; recording, editing and deleting a sale (the stock
returns); creating a batch with a starting quantity; and changing a batch's quantity by hand, which is
saved as a **stock correction** with an optional note.

Each movement records the batch, the signed quantity change, its type, the date and time, the user,
an optional note, and the sale or purchase that caused it. (It links to the sale or purchase, not to a
line, because the app re-creates a sale's or purchase's lines on every edit.) Movements are never edited or deleted.
A mistake is fixed by adding another movement.

Editing a sale or purchase saves only the net change per batch. It does not save a full reversal
followed by a new deduction. A batch whose net change is 0 gets no movement.

**Why this priority**: it is the foundation of every later sync spec, and the constitution
(Principle V) requires permanent movements and a quantity that is never negative.

**Independent Test**: perform each stock operation on a test database and check after each one that
every batch's quantity equals the sum of its movements and that no batch is below 0.

**Acceptance Scenarios**:

1. **Given** a new batch created with 10 units, **When** 4 are sold, the sale is edited to 3, and the
   user then corrects the count to 5, **Then** the batch history shows +10 (starting quantity), −4
   (sale), +1 (sale edit) and −2 (correction), the quantity is 5, and each entry shows who made it and
   when.
2. **Given** a batch of 2, **When** a sale or sale edit would take 3 from it, **Then** the whole change
   is rejected with the same translated "not enough stock" error as today, and no movement or other
   change is saved.
3. **Given** a sale of 4 units from batch A, **When** it is deleted, **Then** batch A gets a +4
   movement of type "sale deleted", and its history still shows the original −4.
4. **Given** a purchase whose received stock has already been partly sold, **When** the user deletes
   it, **Then** the deletion is refused as today and nothing changes.
5. **Given** a batch of 7, **When** the user edits the batch and sets the quantity to 7 (unchanged)
   but changes its dates, **Then** no movement is saved.
6. **Given** the batch edit form, **When** the user changes the quantity, **Then** they can enter an
   optional note, and the change is saved as a correction carrying that note.

---

### User Story 2 - Payments are recorded, not overwritten (Priority: P1)

The amount paid when a sale or purchase is created is saved as its first payment. **Update Payment**
saves a new payment of the amount entered. If the user changes the paid amount in the sale or purchase
edit form, the difference is saved as a **correction payment**, which may be negative. The paid amount
is always the sum of the payments, and remaining and status come from it.

Payments are never edited or deleted. A mistake is fixed with a correction payment.

**Why this priority**: money history is what the shop owner checks first, and the edit form today
overwrites the paid amount with no trace.

**Independent Test**: create a sale, record payments and edits, and check after each step that paid
equals the sum of payments and that remaining and status match.

**Acceptance Scenarios**:

1. **Given** a sale of 1000 with 600 paid, **When** the user records a payment of 400, **Then** paid
   is 1000, remaining is 0, status is "Paid", and the payment history shows 600 and 400.
2. **Given** the same sale with 600 paid, **When** the user records 0.50, **Then** paid is 600.50.
3. **Given** a sale with 300 remaining, **When** the user enters 0 or 300.01 in Update Payment,
   **Then** the payment is rejected with the translated message used today.
4. **Given** a sale with 600 paid, **When** the user changes the paid amount to 550 in the edit form,
   **Then** a correction payment of −50 is saved and paid is 550.
5. **Given** a sale of 1000 with 900 paid, **When** an edit would lower the total to 800 while leaving
   900 paid, **Then** the edit is rejected with a translated message that asks the user to lower the
   paid amount first, and nothing changes.
6. **Given** a purchase, **When** the same steps are done, **Then** the results are the same as for a
   sale.

---

### User Story 3 - Past sales and purchases never change silently (Priority: P1)

A batch or product that appears on any sale or purchase line cannot be deleted, by the app or by the
database. The user sees a translated message explaining why. A batch or product with no lines can still
be deleted. Deleting a sale or purchase adds reversing stock movements, so its stock history stays
visible. Deleting a whole inventory still removes all of its data, as today.

**Why this priority**: an invoice that changes after it was printed breaks trust in every figure.

**Independent Test**: try to delete a batch and a product used on a sale; check that both are refused
and that the sale's invoice is unchanged.

**Acceptance Scenarios**:

1. **Given** a batch used on a sale, **When** the user deletes it, **Then** it is refused with a
   translated message and the sale's invoice is unchanged.
2. **Given** a product with a batch used on a purchase, **When** any path tries to delete the product,
   **Then** it is refused and nothing changes.
3. **Given** a batch with no sale or purchase lines, **When** the user deletes it, **Then** it is
   deleted as today.
4. **Given** an inventory with sales, purchases, movements and payments, **When** an admin deletes the
   inventory, **Then** all of its data, including its movements and payments, is removed as today.

---

### User Story 4 - Upgrade existing data safely (Priority: P1)

On the first start after the update, the app makes an automatic backup and then converts existing data
in one step:

- Each batch gets movements from its existing purchase and sale lines. One **opening balance** movement
  makes up any difference, so the quantity stays exactly the same.
- Each sale and purchase with a paid amount above 0 gets one payment, marked as recorded before the
  upgrade, dated with the sale or purchase date, and credited to the user who recorded the sale or
  purchase.
- After the upgrade, every batch quantity, paid amount, remaining amount, status, and every dashboard
  and report figure is identical to before.

If existing data breaks a rule, such as a negative batch quantity or more paid than the total, the
value is kept as it is. The app lists the affected records for admins, and those records show a warning
until an admin fixes each one with a correction. Corrections are recorded like any other.

If the upgrade fails, the database is left exactly as it was and the user sees a translated message.

**Why this priority**: Principle I. Users must keep all their figures through the change.

**Independent Test**: run the upgrade on copies of real databases and compare every quantity, paid
amount, remaining amount and report figure before and after.

**Acceptance Scenarios**:

1. **Given** a batch of 12 whose lines show +10 purchased and −3 sold, **When** the upgrade runs,
   **Then** the batch gets +10, −3 and an opening balance of +5, and its quantity is still 12.
2. **Given** a sale with 250 paid, **When** the upgrade runs, **Then** it has one payment of 250 marked
   "before upgrade" and dated with the sale date.
3. **Given** a batch with quantity −2, **When** the upgrade runs, **Then** its quantity stays −2, it
   appears in the "needs attention" list, it shows a warning, and no sale can take stock from it.
4. **Given** that flagged batch, **When** an admin corrects its count to 0 or more, **Then** a
   correction movement is saved, the warning disappears and the batch leaves the list.
5. **Given** a sale where paid exceeds the total, **When** the upgrade runs, **Then** it is listed and
   shows a warning, and it leaves the list once a correction payment brings paid to at most the total.
6. **Given** a failure part-way through the upgrade (including the app being closed), **When** the app
   starts again, **Then** the database is exactly as before the upgrade and the upgrade can be retried.

---

### User Story 5 - See the history (Priority: P2)

From a product or batch, the user opens the **batch history**: a list of its movements with date, type,
change, resulting quantity, user, note, and a link to the sale or purchase when it still exists. From a
sale or purchase, the user opens the **payment history**: a list of its payments with date, amount, user,
and whether it is a correction or was recorded before the upgrade.

Both lists work in English and Arabic (right to left), and on the narrow screens from spec 9.

**Why this priority**: the history is how admins check what happened, but the recording itself
(stories 1–4) delivers value even before the screens exist.

**Independent Test**: open each list after the scenario in story 1 and check its rows in both
languages and on a narrow screen.

**Acceptance Scenarios**:

1. **Given** the batch from story 1, **When** the user opens its history, **Then** it shows four rows,
   newest first, with resulting quantities 10, 6, 7, 5 (oldest to newest).
2. **Given** a movement caused by a sale that was later deleted, **When** the user views it, **Then**
   it shows "sale deleted" and no broken link.
3. **Given** the Arabic interface on a phone, **When** the user opens either list, **Then** it is
   right to left, readable without horizontal scrolling, and every text is translated.

---

### Edge Cases

- A sale line spread across several batches is edited: each batch gets only its own net change, and
  the allocation rules of spec 5 are unchanged.
- A sale or purchase edit changes only the date, customer or discount: no stock movement is saved; a
  payment correction is saved only if the paid amount changed.
- A purchase edit lowers a received quantity below what is still in the batch's stock: rejected as
  today.
- A stock correction to the current value saves nothing; a correction that would go below 0 is
  rejected.
- Two changes to the same batch at nearly the same time on one device: the second is checked against
  the result of the first, and neither can make the batch negative.
- Existing paid amounts with more than two decimal places (for example 33.333): the paid amount is
  kept exactly; its first payment record is 33.33, and the sale or purchase is listed in "needs
  attention" as a notice (FR-045).
- An existing negative paid amount: it is kept, gets one payment record of the same (negative) amount
  so the sum still matches, and is listed in "needs attention" as paid out of range.
- A batch or sale/purchase flagged by the upgrade: sales cannot take stock from a negative batch, and
  Update Payment is blocked on an overpaid sale or purchase; other work in the app continues.
- A flagged batch with an open negative-stock issue can be deleted only by an admin, even when no sale or purchase uses it.
- The user who recorded a movement or payment is later deleted or renamed: the history still shows
  the user as they were known (the deletion rules of spec 1 still apply).
- The startup consistency check finds a mismatch between a stored value and the sum of its records:
  the record is added to the "needs attention" list and reported; the app still opens and nothing is
  changed automatically.

## Requirements *(mandatory)*

### Functional Requirements

**Recording**

- **FR-001**: A business change, its stock movements and its payment records MUST be saved in one
  transaction, or not at all.
- **FR-002**: Movements and payments MUST have globally unique identifiers (never sequential numbers)
  and MUST record the user and the date and time. Spec 11 will add the device.
- **FR-003**: Money MUST be stored in a form where adding any number of payments never creates
  rounding errors (for example, whole numbers of the smallest currency unit). The plan picks the
  format. The upgrade MUST convert existing values without changing any displayed amount.
- **FR-004**: A stored current quantity or paid amount MAY be kept for speed. If it is, a check MUST
  prove it equals the sum of its records, and that check MUST run in the automated tests and at every
  startup.
- **FR-005**: Lists, the dashboard and reports MUST load no slower than before with a production-sized
  database, allowing a 10% measurement margin (SC-006).
- **FR-006**: Stock and payment rules MUST live in the backend only. The frontend MUST NOT calculate
  quantities or paid amounts itself.
- **FR-007**: Every new text MUST exist in English and Arabic. Numbers MUST be entered with
  ArithmeticInput.

**Stock movements**

- **FR-010**: Each movement MUST have one of these types: starting quantity, purchase received,
  purchase edited, purchase deleted, sale, sale edited, sale deleted, stock correction, opening balance.
- **FR-011**: Movements MUST NOT be edited or deleted, except when their batch (allowed only for a batch
  no sale or purchase uses) or their whole inventory is deleted.
- **FR-012**: A batch quantity MUST never go below 0 as a result of any change. The database MUST
  enforce this as well as the code. A change that would make any batch negative MUST be rejected as a
  whole with the same translated error as today. A batch that was already negative before the upgrade
  keeps its value and is flagged (FR-044). It accepts no change that lowers it, so sales cannot take
stock from it, until an admin's correction brings it to 0 or more.
- **FR-013**: Editing a sale or purchase MUST save only one movement per batch whose quantity changes,
  equal to the net change.
- **FR-014**: Changing a batch's quantity by hand MUST save a stock correction with an optional note.
  Any user who can edit a batch today may do this. Fixing a flagged record (FR-044) is admin-only, and
  the backend MUST refuse it for non-admins.
- **FR-015**: A movement MUST keep its type and a readable reference to its sale or purchase even
  after that sale or purchase is deleted. The reference is the date, the customer or provider name, and
  `#` followed by the first 8 characters of its id (the app shows no reference today, so this format is
  new). Deleted sales and purchases are not kept; only this reference remains.

**Payments**

- **FR-020**: Creating a sale or purchase with a paid amount above 0 MUST save that amount as its first
  payment.
- **FR-021**: Update Payment MUST save a new payment of the entered amount. The amount MUST be above 0
  and at most the remaining amount; amounts below 1 are allowed (at least 0.01, as today).
- **FR-022**: Changing the paid amount in a sale or purchase edit form MUST save the difference as a
  correction payment, which may be negative.
- **FR-023**: An edit that would make the paid amount exceed the new total, or go below 0, MUST be
  rejected with a translated message.
- **FR-024**: Payments MUST NOT be edited or deleted, except when their whole inventory is deleted. When
  a sale or purchase is deleted, its payments are removed with it, as today.

**Deletion**

- **FR-030**: A batch or product that appears on any sale or purchase line MUST NOT be deletable, and
  the database MUST refuse such a deletion even if the code tries. The user MUST see a translated
  explanation.
- **FR-031**: Deleting a sale or purchase MUST add reversing stock movements for each affected batch.
- **FR-032**: Deleting a purchase whose stock has already been sold MUST stay blocked, as today.
- **FR-033**: Deleting an inventory MUST still remove all of its data, including movements and payments.

**Upgrade**

- **FR-040**: The upgrade MUST run once, after an automatic backup, as one atomic step. On failure the
  database MUST be unchanged and the user MUST see a translated message.
- **FR-041**: The upgrade MUST create movements from existing purchase and sale lines, plus one opening
  balance per batch where needed, so every quantity is unchanged.
- **FR-042**: The upgrade MUST create one "before upgrade" payment per sale and purchase with a paid
  amount above 0, dated with its sale or purchase date.
- **FR-043**: After the upgrade, every batch quantity, paid amount, remaining amount, status and every
  dashboard and report figure MUST be identical to before.
- **FR-044**: Records that break a rule MUST be kept as they are, listed in a "needs attention" list
  visible to admins, and shown with a warning until an admin fixes them with a correction. Sales MUST
  NOT take stock from a negative batch.
- **FR-045**: The upgrade MUST NOT change any stored paid amount. When a paid amount has more than two
  decimal places, its first payment record holds the amount rounded to the cent, the stored paid amount
  keeps its exact value (including later payments), and the sale or purchase is listed in "needs
  attention" as a notice that its payment history differs from it by less than one cent. Prices and
  discounts are not converted. FR-043 applies to every record.

**History**

- **FR-050**: Users MUST be able to open a batch history from a product or batch, showing date, type,
  change, resulting quantity, user, note and a link to the sale or purchase when it exists.
- **FR-051**: Users MUST be able to open a payment history from a sale or purchase, showing date,
  amount, user, and whether it is a correction or a "before upgrade" payment.
- **FR-052**: Both lists MUST work in English and Arabic and on narrow screens.

### Key Entities

- **Stock movement**: one permanent change to one batch. Has a unique ID, batch, signed whole-number
  quantity change, type, date and time, user, optional note, and an optional link to the sale or
  purchase that caused it (with a readable reference that survives deletion).
- **Payment record**: one permanent payment on one sale or purchase. Has a unique ID, the sale or
  purchase, a signed amount, date and time, user, and a kind (payment, correction, before upgrade).
- **Batch** (existing): its quantity is the sum of its movements.
- **Sale / Purchase** (existing): their paid amount is the sum of their payments.
- **Needs-attention item**: a record the upgrade or the startup check found breaking a rule, with the
  reason; it closes when a correction fixes it.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: On copies of at least two real databases, the upgrade leaves every quantity, paid amount,
  remaining amount, status and report figure unchanged (0 differences).
- **SC-002**: Automated tests cover every operation that changes stock or money, and after each one
  prove that quantity equals the sum of movements, paid equals the sum of payments, and no batch is
  below 0.
- **SC-003**: A test confirms that 600 paid plus a payment of 400 gives 1000 paid, 0 remaining and
  "Paid" status.
- **SC-004**: A test confirms that deleting a batch or product used on a sale is refused, and that old
  invoices are unchanged.
- **SC-005**: Tests interrupt a sale and the upgrade part-way and confirm the data is either fully
  saved or unchanged.
- **SC-006**: With a production-sized database, the sales, purchases and products lists, the dashboard
  and the reports load no more than 10% slower than before (measured before and after on the same
  machine; the margin absorbs measurement noise).
- **SC-007**: Every new screen and message is available in English and Arabic, and both history lists
  are usable on a phone-width screen without horizontal scrolling.

## Assumptions

- Cutover (spec 7) has happened, so a schema change is allowed through this spec (Principle I). The new
  migration is a new hand-written, forward-only file; the existing migration files stay byte-identical.
- Changing how money is stored (FR-003) changes the representation Principle IV says to keep. The plan
  MUST record this in its Constitution Check and keep the IPC values the frontend sees unchanged.
- The currency has two decimal places (smallest unit 0.01), matching the 0.01 minimum payment of specs
  4 and 5.
- Movements created by the upgrade are credited to the user who recorded the sale or purchase; opening
  balances are credited to no user and marked "before upgrade", dated with the batch's creation date.
- The history lists are read-only and show newest first; they need no filtering or export in this spec.
- Out of scope: sync, devices, change logs and conflicts (specs 11–14; this spec creates no shortages);
  refunds, payment methods, receipts and cash registers; moving stock between batches or inventories;
  changing how sales choose batches.
