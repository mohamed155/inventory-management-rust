# Research: Sales (005)

Every fact below was checked against the current app's own code on scratch copies of the purchases
fixture database (`electron-purchases.db` copied to the session scratchpad, plus a product `sp` with
six batches inserted with `sqlite3`: two with the same expiration date in ISO and legacy form, one
without dates, one with a production date, one empty). The probes ran `sales.action.ts` through its
Prisma libsql runtime with `TZ=Africa/Cairo` and the Prisma query log. Nothing was read from or run
against a user database. Probe scripts: `probe/sales-probe.ts` and `probe/sales-probe2.ts` in the
session scratchpad.

## R1. SQL the current app sends for the paged list

**Facts (query log; the page always sends a filter object whose unused keys are `undefined`)**

The statements have the same shapes as spec 4 research R1, with `Sale`/`SaleItem` in place of
`Purchase`/`PurchaseItem`:

- **No sort**: `Sale LEFT JOIN (SELECT saleId, COUNT(*) AS _aggr_count_items FROM SaleItem WHERE 1=1
  GROUP BY saleId)` … `WHERE Sale.inventoryId = ? ORDER BY Sale.id ASC LIMIT 10 OFFSET ?`; then
  `User WHERE id IN (…)`, `Customer WHERE id IN (…)`, an **unfiltered**
  `SELECT saleId, SUM(unitPrice * quantity) FROM SaleItem GROUP BY saleId`, and
  `SELECT COUNT(*) FROM (SELECT Sale.id FROM Sale WHERE … LIMIT -1 OFFSET 0)`.
- **Sort by customer name**: `LEFT JOIN Customer AS orderby_1 ON orderby_1.id = Sale.customerId`
  **before** the count join; `ORDER BY orderby_1.firstname <dir>`, no tie-break.
- **Sort by sold-by**: `LEFT JOIN User AS orderby_1 ON orderby_1.id = Sale.userId`;
  `ORDER BY orderby_1.firstname <dir>`, no tie-break.
- **Sort by items count**: a second grouped join
  `(SELECT saleId, COUNT(*) AS orderby_aggregator … GROUP BY saleId) AS orderby_1_SaleItem` before the
  count join; `ORDER BY COALESCE(orderby_1_SaleItem.orderby_aggregator, 0) <dir>`.
- **Sort by a sale column** (`date`, `payDueDate`, `paidAmount`, `discount`, `createdAt`):
  `ORDER BY Sale.<column> <dir>`, no tie-break.
- **Sort by status**: no `orderBy`, so the no-sort query.
- **Sort by total or remaining** (`totalCost`, `remainingCost`): no `ORDER BY`, `LIMIT` or `OFFSET`;
  JavaScript computes `totalCost = gross − discount` and `remainingCost = gross − discount − paid`,
  sorts stably by `(a − b) × dir` and slices the page.
- **Date filter**: `AND Sale.date >= ? AND Sale.date <= ?`, bounds as `…+00:00` text.
- **Customer name filter** (works): `LEFT JOIN Customer AS j0 ON j0.id = Sale.customerId` and
  `((j0.firstname LIKE ('%' || ? || '%') OR j0.lastname LIKE ('%' || ? || '%')) AND (j0.id IS NOT
  NULL))`, also inside the count subquery. Matches `fixture` against `Fixture` and `سع` against
  `سعيد`.
- **Paid amount filter**: `AND Sale.paidAmount = ?`, exact float equality; `"0"` filters today.
- **Items count filter**: `groupBy` throws (the page sends `{ equals: n }`, the action expects a
  number).
- **Total filter**: the raw `HAVING` query binds the JSON text `{"equals":5}`, then Prisma throws
  `Unknown argument totalCost` (the key stays in the `where`).
- **Remaining filter**: the raw query fails with `misuse of aggregate: SUM()`. **Status "Paid"** (the
  page sends `remainingCost: 0`): the raw query is skipped and Prisma throws `Unknown argument
  remainingCost`. **"Partial"**: no filter at all.
- **Row shape**: `{ ...sale, user, customer, _count, soldBy: "first last", customerName, itemsCount,
  totalCost, remainingCost }`. `user` includes the password hash. No screen reads `user`, `customer`
  or `_count`.

**Decision**

- Parity sorts send the same statement shapes (joins in the same order, same aliases, no
  tie-break), as spec 4 did. The count join also carries `SUM(unitPrice * quantity) AS gross`, so no
  separate totals query is needed. Golden replay pins tie order.
- Items count stays the parity shape. Total and remaining sorts run in the database (FR-012, D5):
  `ORDER BY <computed> <dir>, s.rowid ASC LIMIT 10 OFFSET ?`. The `rowid ASC` tie-break reproduces the
  stable JavaScript sort over the unordered scan (`Sale_inventoryId_idx`); golden replay with ties
  checks both directions.
- The row drops `user`, `customer` and `_count` (stops sending a password hash) and adds `gross` and
  `status` (FR-005). `soldBy` becomes the string it already is (the model wrongly types it as `User`).
- Count as today; with a computed filter the subquery carries the grouped join, and with the name
  filter the customer join.

## R2. Filters (D1, D2) and money tolerance

| Filter | Condition |
|--------|-----------|
| date | `s.date >= ? AND s.date <= ?` (text) |
| customer name | `LEFT JOIN Customer AS j0 …` and `(j0.firstname LIKE ('%' \|\| ? \|\| '%') OR j0.lastname LIKE ('%' \|\| ? \|\| '%')) AND j0.id IS NOT NULL`, no `ESCAPE` (parity) |
| items count | `COALESCE(a.itemsCount, 0) = ?` |
| total | `ABS(<total> - ?) < 0.005` |
| paid amount | `ABS(s.paidAmount - ?) < 0.005` |
| remaining | `ABS(<remaining> - ?) < 0.005` |
| status paid | `<remaining> < 0.005` |
| status partial | `<remaining> >= 0.005` |

`<total>` is `COALESCE(a.gross, 0) - s.discount` and `<remaining>` is
`COALESCE(a.gross, 0) - s.discount - s.paidAmount`: the same float operations in the same order as
today's JavaScript, so sorted values are bit-identical.

- A value of 0 filters (D1). The total filter compares the value the column shows (after discount).
- The service sends a number filter only when the box holds a finite number (items count: a whole
  number); other non-empty text returns `{ data: [], total: 0 }` without a backend call (spec 4 R2).
- The page maps the status select's translated labels to `'paid' | 'partial' | undefined`.

## R3. Create and allocation

**Facts (query log)**

1. Existing customer: `Customer WHERE id = ? AND inventoryId = ?`; absent → `Error('Customer not
   found in selected inventory')`. New customer: phone normalized; if set,
   `Customer WHERE inventoryId = ? AND phone = ?`, a hit → phone-conflict error; insert with
   `mapPhoneConflict` around it.
2. `INSERT INTO Sale (… paidAmount, date, payDueDate, discount || 0, createdAt, updatedAt)`; missing
   user or inventory fails the connect.
3. For each line, in order: `Product WHERE id = ? AND inventoryId = ?`, absent → `Error('Product not
   found in selected inventory')`; then

   ```sql
   SELECT … FROM ProductBatch WHERE productId = ? AND quantity > 0
   ORDER BY CASE WHEN expirationDate IS NULL THEN 1 ELSE 0 END, expirationDate ASC,
            CASE WHEN productionDate IS NULL THEN 1 ELSE 0 END, productionDate ASC,
            createdAt ASC
   ```

   sum the quantities; if the sum is below the line quantity, throw
   `INSUFFICIENT_STOCK:<productId>:<sum>`; otherwise, per batch until the line is filled:
   `UPDATE ProductBatch SET quantity = quantity - ?` and `INSERT INTO SaleItem (… quantity, unitPrice,
   saleId, productId, batchId)`.
4. All inside one interactive transaction; a failure rolls back everything (probe: a new customer
   plus a second line of 999 units left no customer, sale, item or batch change; error
   `INSUFFICIENT_STOCK:sp:14`).
5. The order compares **stored text**: a legacy `2027-01-01 00:00:00` expiration sorts before the ISO
   `2027-01-01T00:00:00.000+00:00` (space < `T`), so the probe took the legacy batch first; a batch
   with a production date came before one without when expiration dates were equal. The product's
   `unitPrice` is never written.

**Decision**: the same steps in the same order inside one `BEGIN IMMEDIATE` transaction; the
allocation statement is copied verbatim (FR-007), so ordering stays byte-for-byte the same, legacy
dates included. Ties beyond `createdAt` follow the scan of `ProductBatch_productId_idx` (rowid
order), pinned by `EXPLAIN QUERY PLAN` and a fixture case. The second line of the same product reads
the batches again after the first line's updates (inside the transaction), as today. Each decrement
is `quantity = quantity - ?` with `WHERE id = ? AND quantity >= ?`; zero rows changed is an internal
error (cannot happen under `BEGIN IMMEDIATE`; it guards "never below 0"). The new customer reuses
spec 2's customer rules through a `pub(crate)` in-transaction helper extracted from
`customers/repo.rs`. FK failures on the sale insert map to `NOT_FOUND`. A line quantity of 0 creates
no item (parity; the form requires ≥ 1). The batch field the form may send is no longer accepted (D8).

## R4. Edit

**Facts**: `Sale WHERE id = ? AND inventoryId = ?`, absent → `Error('Sale not found in selected
inventory')`; the customer step as in create; `SaleItem WHERE saleId = ?` (no `ORDER BY`), then one
`quantity = quantity + ?` per item (not grouped); `DELETE FROM SaleItem WHERE saleId = ?`; each line
allocated as in create; `UPDATE Sale SET paidAmount, discount ?? 0, payDueDate, date, updatedAt,
customerId`. Probe: a sale holding 4+2+1+1 units edited to 9 took 4, 3, 1, 1 from the first four
batches in allocation order; an edit to 999 failed with `INSUFFICIENT_STOCK:sp:20` (all stock after
the return) and changed nothing.

**Decision**: the same algorithm in one `BEGIN IMMEDIATE` transaction, item by item in read order. The
error carries the product and the amount available to that line after the return and after earlier
lines.

## R5. Payment, delete, items, customer history

**Facts**

- `updateSale(id, data)`: `UPDATE Sale SET <whatever was sent>, updatedAt = ?`. The page sends
  `{ paidAmount: <entered>, payDueDate }`, closes the dialog first and has no `.catch`.
- The shared dialog (`update-payment-dialog.tsx`) validates `min(1)` and `max(current remaining)`
  and labels the field `New Paid Amount`; its form field is named `remainingCost`.
- `deleteSale(id)`: reads `SaleItem WHERE saleId = ?` **outside** a transaction, then a batch
  transaction of one `quantity + ?` per item and `DELETE FROM Sale` (items by cascade). A missing
  sale fails with an untranslated P2025. No inventory check; no `.catch` on the page.
- `getAllSaleItems(saleId)`: `SaleItem WHERE saleId = ?` (no `ORDER BY`), products and batches by
  `id IN (…)`; each row `{ ...product, ...batch, ...item }` plus nested `product` and `batch`.
- `getSalesByCustomerId`: `Sale WHERE customerId = ? AND inventoryId = ? ORDER BY date DESC` (no
  tie-break); items by `saleId IN (…)`; products by `id IN (…)`; `totalCost = gross − discount`,
  `remainingCost = totalCost − paid`.

**Decision**

- Payment (FR-014, D7): `UPDATE Sale SET paidAmount = paidAmount + ?, payDueDate = ?, updatedAt = ?
  WHERE id = ? RETURNING …`; no row → `NOT_FOUND`. Typed input `{ amount, payDueDate }`, as purchases.
- Dialog (both modules): `min(0.01)` with the existing "Paid can not be zero or less" message,
  `max(current remaining + 0.005)` with the existing "cannot exceed" message (cent tolerance, so a
  remaining shown as 0.50 accepts 0.50), field renamed `amount`, label key `Payment Amount`. The
  purchases page passes `data.amount`.
- Delete (FR-010, D3): one `BEGIN IMMEDIATE`: `NOT_FOUND` if missing; `SELECT batchId, SUM(quantity)
  FROM SaleItem WHERE saleId = ? GROUP BY batchId`; add per batch; `DELETE FROM Sale … RETURNING`.
  Grouping gives the same end state as one update per item.
- Items and history: the same statement shapes and order as today; derived values from the one SQL
  computation (FR-005); `status` added; nested objects dropped.

## R6. Error codes and messages

| Code | When | en | ar |
|------|------|----|----|
| `CUSTOMER_NOT_IN_INVENTORY` | existing customer absent or in another inventory | Customer not found in this inventory | العميل غير موجود في هذا المخزن |
| `SALE_NOT_IN_INVENTORY` | edit of an absent sale or one of another inventory | Sale not found in this inventory | عملية البيع غير موجودة في هذا المخزن |
| `PRODUCT_NOT_IN_INVENTORY` | spec 3 code, reused | (existing) | (existing) |
| `PHONE_CONFLICT` | spec 2 code, reused | (existing) | (existing) |
| `INSUFFICIENT_STOCK` | spec 4 code, reused; `detail = "<productId>:<available>"` | (existing) | (existing) |
| `NOT_FOUND` | missing user or inventory on create; missing sale on payment or delete | (existing) | (existing) |

`parseInsufficientStockError` already reads the `BackendError` detail (spec 4); the sale dialog shows
the number as "Available Stock", as today. `isPhoneConflictError` already recognizes the code.

## R7. Page, dialogs and services

- `services/sales.ts`: closed list params from the page's filter values (R2); closed `SaleInput`
  from `SaleFormData` (unknown keys dropped, empty `customerId` means "new", dates to ISO); hydration
  of `date`, `payDueDate`, `createdAt`, `updatedAt`, `productionDate`, `expirationDate`;
  `updateSale(id, { amount, payDueDate })`.
- `pages/sales.tsx`: plain filter values instead of a Prisma `where`; status badge from `status`;
  delete `.catch` → translated toast, then refetch; payment closes the dialog only on success.
- `customer-details-dialog.tsx` and `invoice-dialog.tsx` (sale branch): badges from `status`.
- `update-payment-dialog.tsx`: R5 limits and label for both modules.
- **Expired-stock warning** (FR-016): a pure helper `src/util/expired-stock.ts` (unit-tested with
  plain inputs and a fixed "today"), used by `sale-dialog.tsx` with the batches it already loads.
  Expired batches (expiration date before local `startOfDay(today)`) always sort before every other
  batch with stock (their expiration date is earlier, and batches without a date sort last), so the
  order details do not matter: for each product, `expired = Σ quantity of its expired batches with
  stock` (+ the units the edited sale holds in expired batches); walking the form's lines in order,
  line *i* sells `clamp(expired − sold before i, 0, quantity_i)` expired units. A positive number
  shows `t('Expired units to be sold'): n` under the line; saving is not blocked.
  Assumption: "expired sorts first" holds for every pair of ISO dates, and for legacy local-time dates
  in time zones at or ahead of UTC (the app's users are in Egypt). In a zone behind UTC, on the
  boundary day only, a legacy non-expired date can sort before an expired ISO one; the warning may
  then over-count by those units. The warning is informational and allocation (backend) is
  unaffected, so this is accepted.
  Tests freeze the clock (`vi.setSystemTime`), since "expired" depends on today's date.
- `toSaleEditData` keeps its grouping and also returns `held: { productId, expirationDate, quantity
  }[]` from the item rows (which carry the batch's `expirationDate`), so the edit dialog can add back
  held expired units.
- `models/sales-form.ts`: `batchId` removed from lines; `SaleEditData.held` added.
- `models/sales-list-result.ts`: `soldBy: string`, `gross`, `status`.
- New locale keys: the two error messages, `Payment Amount` ("المبلغ المدفوع"), `Expired units to be
  sold` ("وحدات منتهية الصلاحية سيتم بيعها"). `New Paid Amount` stays in the locale files (unused).
- `getAllSales`, `getSaleById` stay `rejectNotImplemented` (FR-013).

## R8. Fixtures and golden output

`scripts/make-sales-fixtures.ts` (same pattern as spec 4 R8) runs the current app's own actions
(`sales.action.ts`, plus `purchases.action.ts` or Prisma inserts for stock) on a fresh migrated
database with fixed `TZ`, fixed baseline ids, and writes:

- `src-tauri/tests/fixtures/electron-sales.db`: two inventories; two users with equal first names;
  customers with equal first names, Arabic names and `%`/`_` in names; at least 25 sales in A and 5
  in B; sales with no items, with discounts, fully paid, partly paid, overpaid; equal totals,
  remaining values, dates and items counts (ties); dates at 00:00:00.000, 23:30, 23:59:59.999 local
  and 00:10 next day; batches without dates, with equal expiration dates and equal `createdAt`, with
  legacy `YYYY-MM-DD HH:MM:SS` dates written with `sqlite3`, expired batches, and batches at 0.
  Batches meant to stay valid use far-future expiration dates (2099) and expired ones far-past dates
  (2020), so tests and quickstart scenarios do not change meaning as time passes. Spec scenario
  US1/1's dates (2027) are used only where expiry does not matter (allocation).
- `src-tauri/tests/fixtures/sales-golden.json`:
  - the paged list for every parity sort × direction × pages, the date, customer name and paid amount
    filters, and the total and remaining sorts with ties (ids, computed values, total);
  - `getAllSaleItems` for every baseline sale; `getSalesByCustomerId` for each customer;
  - an operation script (creates spanning batches, two lines of one product, inline customers, edits
    that raise, lower and swap products, deletes) with the full `ProductBatch` state and the sale's
    items as `(productId, batchId, quantity, unitPrice)` in order after each step (ids of rows the
    script creates are random, so they are compared by position) (SC-004).
  Payment (D7) is left out of the script and covered by hand-written tests.

It never touches the fixtures of specs 1–4 and is run only on purpose.

## R9. Translated tests (SC-001)

`tests/unit/prisma-actions/sales.test.ts` has 19 tests: create (8, including inline customer, phone
conflict, blank phone and discount), `updateSale` (1), `updateSaleWithItems` (7), delete (1), items
(1) and the paged list (1). All 19 become Rust tests with a traceability block at the top of
`tests/sales.rs`; `updates paidAmount on an existing sale` is translated to the add semantics (D7).
The current app's `tests/unit/services/sales.test.ts` (8 delegation tests) is updated to the new
params, inputs and hydration; `getAllSales`/`getSaleById` expect `NOT_IMPLEMENTED`.

## R10. Speed (SC-007)

Each page is one select of at most 10 rows over `Sale_inventoryId_idx` with one grouped join on
`SaleItem`, two primary-key lookups (users, customers) and one count. The current app runs the same
plus an unfiltered totals query and, for total and remaining sorts, loads every sale. Allocation
reads one product's batches through `ProductBatch_productId_idx`. The real-data check (quickstart §4)
measures it.

## R11. Concurrency (SC-003, FR-003)

The app's connection uses SQLite's default rollback journal with `busy_timeout` 5 s and
`foreign_keys` on (`db.rs`); there is no WAL. The test reuses spec 4's harness
(`update_waits_for_concurrent_sale_and_checks_the_committed_batch_quantity` in `tests/purchases.rs`):
a second connection on the same file, opened with the same busy timeout, on its own thread, with a
channel handshake. Two sales of the same last units run through `sales::write::create` on two
connections; `BEGIN IMMEDIATE` makes the second writer wait until the first commits, then it reads the
reduced stock and fails with `INSUFFICIENT_STOCK`. The test asserts exactly one success, one
`INSUFFICIENT_STOCK`, and every batch ≥ 0, in both start orders.
