# Research: Purchases (004)

Every fact below was checked against the current app's own code on scratch copies of the products
fixture database (`electron-products.db` copied to the session scratchpad), through its
`purchases.action.ts` and its Prisma libsql runtime with `TZ=Africa/Cairo` and the Prisma query log.
Nothing here was read from or run against a user database. Probe scripts:
`purchases-probe.ts` and `purchases-probe2.ts` in the session scratchpad.

## R1. SQL the current app sends for the paged list

**Facts (query log; the page always sends a filter object whose unused keys are `undefined`)**

- **No sort**:

  ```sql
  SELECT p.*, COALESCE(a._aggr_count_items, 0) AS _aggr_count_items
  FROM Purchase p
  LEFT JOIN (SELECT purchaseId, COUNT(*) AS _aggr_count_items FROM PurchaseItem WHERE 1=1
             GROUP BY purchaseId) AS a ON (p.id = a.purchaseId)
  WHERE p.inventoryId = ?
  ORDER BY p.id ASC LIMIT 10 OFFSET ?
  ```

  then `User WHERE id IN (…)`, `Provider WHERE id IN (…)`, an **unfiltered**
  `SELECT purchaseId, SUM(unitPrice * quantity) FROM PurchaseItem GROUP BY purchaseId`, and
  `SELECT COUNT(*) FROM (SELECT p.id FROM Purchase p WHERE … LIMIT -1 OFFSET 0)`.
- **Sort by provider name**: adds `LEFT JOIN Provider AS orderby_1 ON orderby_1.id = p.providerId`
  **before** the count join; `ORDER BY orderby_1.name <dir>`, no tie-break.
- **Sort by recorded-by**: `LEFT JOIN User AS orderby_1 ON orderby_1.id = p.userId`;
  `ORDER BY orderby_1.firstname <dir>`, no tie-break.
- **Sort by items count**: adds a second grouped join
  `LEFT JOIN (SELECT purchaseId, COUNT(*) AS orderby_aggregator … GROUP BY purchaseId) AS orderby_1_PurchaseItem`
  before the count join; `ORDER BY COALESCE(orderby_1_PurchaseItem.orderby_aggregator, 0) <dir>`.
- **Sort by a purchase column** (`date`, `payDueDate`, `paidAmount`, `discount`, `createdAt`):
  `ORDER BY p.<column> <dir>`, no tie-break.
- **Sort by status**: no `orderBy` is built, so it is the no-sort query (`ORDER BY p.id ASC`).
- **Sort by total cost or remaining**: the query runs **without** `ORDER BY`, `LIMIT` or `OFFSET`
  (every purchase of the inventory that matches), then JavaScript sorts by the computed value with a
  stable sort (`(a − b) × dir`) and slices the page. Ties keep the order of the unordered scan, for
  both directions.
- **Date filter**: `AND p.date >= ? AND p.date <= ?`, bounds bound as `…+00:00` text (spec 3 P3).
- **Paid amount filter**: `AND p.paidAmount = ?`, exact float equality. The page sends it for any
  non-empty text, so `"0"` filters to 0 today.
- **Provider name filter**: Prisma throws `Unknown argument providerName` (the page puts it at the top
  level of the `where`). The page shows a raw error.
- **Items count filter**: `groupBy` throws `Argument _ref is missing` (the page sends `{ equals: n }`
  where the action expects a number).
- **Total cost filter**: Prisma throws `Unknown argument totalCost`.
- **Remaining filter** (and status "Paid", which the page turns into `remainingCost: 0`): the raw
  query fails with `misuse of aggregate: SUM()`; a value of 0 is skipped by `if (!remainingCost)`, so
  "Paid" today applies no filter at all. "Partial" applies no filter.
- **Row shape**: `{ ...purchase, user, provider, _count, purchasedBy: "first last", providerName,
  itemsCount, totalCost, remainingCost }`. `user` includes the password hash. No screen reads `user`,
  `provider` or `_count` (grep of `purchases.tsx`, `invoice-dialog.tsx`, `update-payment-dialog.tsx`).

**Decision**

- Parity sorts (no sort, provider name, recorded-by, items count, purchase columns, status fallback)
  send the same statement shapes: same joins in the same order, same aliases, no tie-break, so tie
  order stays the same (as spec 3 P1). The count join also carries `SUM(unitPrice * quantity)` so the
  page needs no separate totals query; adding a column to the grouped subquery does not change the
  join order. Golden replay (R8) pins tie order; if it shows a difference, the totals move back to a
  separate query.
- Total cost and remaining sorts run in the database (FR-013, D5):
  `ORDER BY <computed> <dir>, p.rowid ASC LIMIT 10 OFFSET ?`. The `rowid ASC` tie-break reproduces
  the stable JavaScript sort over the unordered scan, which walks `Purchase_inventoryId_idx`
  (inventory, rowid). Golden replay with ties checks it, both directions.
- The row sent to the screens drops `user`, `provider` and `_count` (no reader; stops sending a
  password hash to the page) and adds `status` (FR-005).
- Count: `SELECT COUNT(*) FROM (SELECT p.id FROM Purchase p … LIMIT -1 OFFSET 0)` as today; when a
  computed filter is set, the subquery also carries the grouped join and the provider join it needs.

**Alternatives rejected**: a correlated subquery per row for totals (different plan, can reorder ties);
`, p.id` as a tie-break on parity sorts (changes today's order).

## R2. Filters (D1, D2) and money tolerance

**Decision**: every filter is applied in SQL, after the inventory condition, in the page's key order:

| Filter | Condition |
|--------|-----------|
| date | `p.date >= ? AND p.date <= ?` (text, spec 3 P3) |
| provider name | `LEFT JOIN Provider AS j1 ON j1.id = p.providerId` and `j1.name LIKE ('%' \|\| ? \|\| '%')`, no `ESCAPE` (specs 2–3) |
| items count | `COALESCE(a.itemsCount, 0) = ?` (integer) |
| total cost | `ABS(COALESCE(a.totalCost, 0) - ?) < 0.005` |
| paid amount | `ABS(p.paidAmount - ?) < 0.005` |
| remaining | `ABS(<remaining> - ?) < 0.005` |
| status paid | `<remaining> < 0.005` |
| status partial | `<remaining> >= 0.005` |

`<remaining>` is `COALESCE(a.totalCost, 0) - p.discount - p.paidAmount`, the same float operations in
the same order as today's JavaScript, so sorted values are bit-identical.

- A value of 0 filters (D1). The paid amount filter moves from exact equality to the tolerance
  (FR-006); fixture values are never within 0.005 of each other, so golden results for it are
  unchanged.
- The service sends a number filter only when the box holds a finite number (items count: a whole
  number). Any other non-empty text returns `{ data: [], total: 0 }` without calling the backend, as
  spec 3 P7a did.
- Status: the page's select gives translated labels (`t('all')`, `t('Paid')`, `t('Partial')`). The
  page maps them to `'paid' | 'partial' | undefined` before calling the service, so the backend never
  sees translated text.

## R3. Create

**Facts (query log)**

1. Existing provider: `Provider WHERE id = ? AND inventoryId = ?`; absent → `Error('Provider not
   found in selected inventory')`. New provider: phone normalized (trim, blank → NULL); if set,
   `Provider WHERE inventoryId = ? AND phone = ?`; a hit → phone-conflict error; then insert, with
   `mapPhoneConflict` around it for the unique index.
2. `INSERT INTO Purchase (… paidAmount, discount ?? 0, date, payDueDate, createdAt, updatedAt)`. A
   missing user or inventory fails the connect (untranslated today).
3. For each line, in order: new product → insert (`name || 'Unnamed Product'`, `isExpirable ?? true`,
   `unitPrice` column default); existing → `Product WHERE id = ? AND inventoryId = ?`, absent →
   `Error('Product not found in selected inventory')`.
4. Batch lookup: `ProductBatch WHERE productId = ? AND productionDate {= ? | IS NULL} AND
   expirationDate {= ? | IS NULL} LIMIT 1`, dates bound as `…+00:00` text (the probe matched a batch
   stored as `2026-06-09T21:00:00.000+00:00`). Found → `quantity = quantity + ?`; else insert with
   the line quantity.
5. `INSERT INTO PurchaseItem (quantity, unitPrice, purchaseId, productId, batchId)`.
6. `UPDATE Product SET unitPrice = ?, [isExpirable = ?,] updatedAt = ?`.
7. All inside one interactive transaction; any throw rolls back everything (probe: a second line with
   an unknown product left no provider, purchase, batch or item change).

**Decision**: the same steps in the same order inside one `BEGIN IMMEDIATE` transaction. The new
provider reuses spec 2's provider rules through a `pub(crate)` in-transaction helper extracted from
`providers/repo.rs` (normalize, pre-check, insert, unique-index mapping). A new product is inserted
with its final `unitPrice` and `isExpirable` and step 6 still runs (same end state, one code path).
FK failures on the purchase insert (missing user or inventory) map to `NOT_FOUND`. Quantity is an
`i32` and is not range-checked (parity; the form requires ≥ 1).

## R4. Edit (reconciliation)

**Facts**: the current code (read in full, probed for the lower-quantity path):

- `Purchase WHERE id = ? AND inventoryId = ?`; absent → `Error('Purchase not found in selected
  inventory')`. Then the provider step as in create.
- Old items with their batches are grouped by key
  `productId|productionDate.getTime()|expirationDate.getTime()`; each key keeps the **first** item's
  `batchId` and the summed quantity.
- New lines: new products are created; existing products are checked against the inventory. Lines are
  grouped by the same key (sum of quantities), keeping first-seen order.
- For each new key, in first-seen order: `delta = new − old`; batch lookup by text (as in create);
  missing → insert with `max(delta, 0)`; found and `delta ≠ 0` → if `quantity + delta < 0` throw
  `INSUFFICIENT_STOCK:<productId>:<max(0, old − batch.quantity)>`, else `quantity + delta`.
- For each old key not in the new keys, in first-seen order: the batch by the kept `batchId`; missing
  → skip; if `quantity − old < 0` throw the same error with `max(0, old − batch.quantity)`; else
  subtract.
- `DELETE FROM PurchaseItem WHERE purchaseId = ?`, then for each **line** (not key) insert the item
  and update its product's `unitPrice` (and `isExpirable` if given).
- Finally `UPDATE Purchase SET paidAmount, discount ?? 0, payDueDate, date, updatedAt, providerId`.
- The number in the error is the **floor**: the quantity already sold out of this purchase's stock,
  which the dialog shows as "Minimum" (test "reports the reduction floor, not remaining stock").
- Keys compare **instants** (`getTime()`), while the batch lookup compares **stored text**. A batch
  whose date is stored in the legacy `YYYY-MM-DD HH:MM:SS` form therefore matches its old key but is
  not found by the lookup, so an edit creates a second batch with the positive change (or 0).

**Decision**: the same algorithm in Rust inside one `BEGIN IMMEDIATE` transaction: keys are
`(productId, Option<instant>, Option<instant>)` parsed with `time::parse_db` (stored values) and RFC
3339 (input), grouped in insertion order with a `Vec` (no new crate); the batch lookup binds storage
text. The legacy-format quirk is kept for parity and pinned by a fixture case (Principle II; no stock
is lost, the same as today). The error carries `productId` and the floor (R6).

## R5. Payment update, delete, items, provider history

**Facts**

- `updatePurchase(id, data)`: `UPDATE Purchase SET <whatever was sent>, updatedAt = ? WHERE id = ?`.
  The page sends `{ paidAmount: <entered>, payDueDate }`, so the entered value **replaces** the paid
  amount. The page closes the dialog before the call and has no `.catch`.
- `deletePurchase(id)`: reads items and their batch quantities **outside** any transaction, throws
  `Error('Cannot delete purchase because some purchased stock has already been sold')` if any single
  item's quantity exceeds its batch's, then runs a batch transaction: one `quantity − ?` per item and
  `DELETE FROM Purchase` (items go by `ON DELETE CASCADE`). A missing purchase passes the check
  (no items) and fails the delete with an untranslated P2025. No inventory check. The page has no
  `.catch`.
- `getAllPurchaseItems(purchaseId)`: `PurchaseItem WHERE purchaseId = ?` (no `ORDER BY`), then
  products and batches by `id IN (…)`; each row is `{ ...product, ...batch, ...item }` and also
  carries the nested `product` and `batch` objects. Readers use `id`, `name`, `quantity`,
  `unitPrice`, `productId`, `isExpirable`, `productionDate`, `expirationDate`.
- `getPurchasesByProviderId`: `Purchase WHERE providerId = ? AND inventoryId = ? ORDER BY date DESC`
  (no tie-break), items by `purchaseId IN (…)`, products by `id IN (…)`; totals by JavaScript
  `reduce`; `remainingCost = total − paid` (no discount).

**Decision**

- Payment (FR-015, D7): one statement, atomic without a read-modify-write:
  `UPDATE Purchase SET paidAmount = paidAmount + ?, payDueDate = ?, updatedAt = ? WHERE id = ?
  RETURNING …`; no row → `NOT_FOUND`. The typed input is `{ amount, payDueDate }`; the page sends the
  entered amount as `amount`. No inventory check (parity: `updatePurchase(id, …)` has no inventory).
- Delete (FR-011, D3): one `BEGIN IMMEDIATE` transaction: `NOT_FOUND` if the purchase is missing;
  `SELECT i.batchId, SUM(i.quantity), b.quantity FROM PurchaseItem i JOIN ProductBatch b … WHERE
  i.purchaseId = ? GROUP BY i.batchId`; any batch with `b.quantity < sum` → `PURCHASE_STOCK_SOLD`;
  otherwise subtract per batch and `DELETE FROM Purchase … RETURNING`. Items go by the existing
  cascade (spec 1 turns `foreign_keys` on). Returns the deleted purchase (the page ignores the value;
  today it returns the batch-transaction array).
- Items: the same statement shapes (no `ORDER BY` on the items; the plan uses
  `PurchaseItem_purchaseId_idx`, so rows come in insertion order, pinned by golden replay and
  `EXPLAIN QUERY PLAN`). The merged row drops the nested `product` and `batch` objects (no reader).
- Provider history: the same statement shapes and order; totals come from the one SQL computation
  (FR-005), so remaining includes the discount (D6) and a `status` is added. JavaScript `reduce` and
  SQL `SUM` can differ in the last bit for long decimal sums; every comparison uses the 0.005
  tolerance, so no visible value changes.

## R6. Error codes and messages

| Code | When | en | ar |
|------|------|----|----|
| `PROVIDER_NOT_IN_INVENTORY` | existing provider absent or in another inventory | Provider not found in this inventory | المورد غير موجود في هذا المخزن |
| `PRODUCT_NOT_IN_INVENTORY` | spec 3 code, reused | (existing) | (existing) |
| `PURCHASE_NOT_IN_INVENTORY` | edit of an absent purchase or one of another inventory | Purchase not found in this inventory | عملية الشراء غير موجودة في هذا المخزن |
| `PURCHASE_STOCK_SOLD` | delete would make a batch negative | Cannot delete: some purchased stock has already been sold | لا يمكن الحذف: تم بيع جزء من الكمية المشتراة |
| `INSUFFICIENT_STOCK` | edit would make a batch negative | Insufficient stock (existing key) | المخزون غير كافٍ (existing key) |

- `INSUFFICIENT_STOCK` carries `detail = "<productId>:<floor>"` (the floor is an integer). Today the
  frontend parses `INSUFFICIENT_STOCK:<productId>:<n>` from the error message. `BackendError` gains an
  optional `detail`, `toBackendError` keeps it, and `parseInsufficientStockError` also accepts a
  `BackendError` with code `INSUFFICIENT_STOCK` and parses its detail, so the purchases page (and the
  sales page in spec 5) keeps working unchanged. The message-pattern path stays for safety.
- `PHONE_CONFLICT` is spec 2's code; `isPhoneConflictError` already recognizes it.
- `NOT_FOUND` ("Record not found"): missing user or inventory on create, missing purchase on payment
  or delete.

## R7. Page and services changes

- `services/purchases.ts`: closed list params built from the page's filter values (R2), dates as ISO
  (`startOfDay`/`endOfDay` already computed by the page), closed `PurchaseInput` built from
  `PurchaseFormData` (drops unknown keys, empty `providerId` and empty product `id` mean "new", dates
  to ISO), hydration of `date`, `payDueDate`, `createdAt`, `updatedAt`, `productionDate`,
  `expirationDate` to `Date`. `updatePurchase(id, { amount, payDueDate })`.
- `pages/purchases.tsx`:
  - the filter `useMemo` produces plain values (`date` range, `providerName`, `itemsCount`,
    `totalCost`, `paidAmount`, `remainingCost` as text, `status` as `'paid' | 'partial'`), not a
    Prisma `where`;
  - the status badge reads the returned `status`;
  - delete: `.catch` → translated toast, then refetch;
  - payment: the dialog closes only on success; on failure a translated toast shows and the dialog
    stays open;
  - no layout change.
- `components/dialogs/provider-details-dialog.tsx`: the paid badge reads the returned `status`
  (today `remainingCost <= 0`).
- `components/dialogs/invoice-dialog.tsx`: for a purchase, the badge reads the row's `status` (today
  `remainingCost > 0`, with no cent tolerance); sales keep today's check until spec 5.
- `components/dialogs/update-payment-dialog.tsx`: unchanged by this spec. Spec 005 (FR-014) later
  changed it for sales and purchases: minimum 0.01 (was 1) and "Payment Amount" (was "New Paid
  Amount"); spec FR-015 states the current rule. The page sends the entered value as `amount`.
- `models/purchases-list-result.ts`: `purchasedBy` typed as `string` (it is a string today) and
  `status` added.
- `getAllPurchases`, `getPurchaseById` stay `rejectNotImplemented` (FR-014).

## R8. Fixtures and golden output

**Decision**: `scripts/make-purchases-fixtures.ts` (same pattern as spec 3 P8) runs the current app's
own actions (`purchases.action.ts`, `sales.action.ts` for sold stock) on a fresh migrated database
with fixed `TZ` and fixed ids, and writes:

- `src-tauri/tests/fixtures/electron-purchases.db`: two inventories; two users (equal first names);
  providers with equal names, Arabic names and `%`/`_` in names; at least 25 purchases in inventory A
  and 5 in B; purchases with no items, with discounts, fully paid, partly paid, overpaid; equal total
  costs, remaining values, dates and items counts (ties); dates at 00:00:00.000, 23:30 and
  23:59:59.999 local and 00:10 next day; batches with NULL dates and with legacy
  `YYYY-MM-DD HH:MM:SS` dates written with `sqlite3`; some purchased stock partly sold through the
  current app's `createSale`.
- `src-tauri/tests/fixtures/purchases-golden.json`:
  - the paged list for every parity sort × direction × pages, the date and paid amount filters, and
    the total cost and remaining sorts with ties (expected row ids, computed values, total);
  - `getAllPurchaseItems` for every purchase (ids in order, merged fields);
  - `getPurchasesByProviderId` for each provider (ids in order, items in order, total, paid);
  - an operation script (creates, edits that raise, lower, move and remove lines, and deletes of
    unsold purchases) with the full `ProductBatch` and `PurchaseItem` state after each step (SC-003).
    Cases the spec changes on purpose (D3 shared-batch delete, D7 payment) are left out of the script
    and covered by hand-written Rust tests.

It never touches the fixtures of specs 1–3 and is run only on purpose.

## R9. Translated tests (SC-001)

`tests/unit/prisma-actions/purchases.test.ts` has 24 tests: create (9, including the inline
provider and phone cases), `updatePurchase` (1), `updatePurchaseWithItems` (9), delete (3), items (1)
and the paged list (1). All 24 are in scope and become Rust tests, with a traceability block at the top of
`tests/purchases.rs`. `updates paidAmount on an existing purchase` is translated to the add semantics
(D7) and the traceability block says so.

The current app's `tests/unit/services/purchases.test.ts` (8 delegation tests) is updated: the seven
ported methods to the new params, inputs and hydration; `getAllPurchases`/`getPurchaseById` to expect
`NOT_IMPLEMENTED`.

## R10. Speed (SC-006)

Each page is one select of at most 10 rows over `Purchase_inventoryId_idx` with one grouped join on
`PurchaseItem` (Prisma already runs that same grouped join), two lookups by primary key (users,
providers) and one count. The current app runs the same plus an unfiltered totals query and, for the
total cost and remaining sorts, loads every purchase of the inventory. No extra work is planned; the
real-data check (quickstart §4) measures it.
