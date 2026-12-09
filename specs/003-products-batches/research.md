# Research: Products and Batches (003)

Every fact below was checked against the current app's own code on a scratch copy of a fixture
database (`scripts`-style probe through the current app's `product.action.ts` and its Prisma libsql
runtime, `TZ=Africa/Cairo`). Nothing here was read from or run against a user database.

## P1. SQL the current app sends

**Facts (Prisma query log)**

- **Paged list**, no sort:

  ```sql
  SELECT b.id, b.productId, b.productionDate, b.expirationDate, b.quantity, b.createdAt
  FROM ProductBatch b
  LEFT JOIN Product AS j0 ON j0.id = b.productId
  WHERE (j0.inventoryId = ? AND (j0.id IS NOT NULL))
  ORDER BY b.id ASC LIMIT 10 OFFSET ?
  ```

- Sort by `name` or `description` adds `LEFT JOIN Product AS orderby_1 ON orderby_1.id = b.productId`
  **before** `j0` and uses `ORDER BY orderby_1.<column> <dir>`, with no tie-break.
- Sort by `quantity`, `productionDate`, `expirationDate` (or `createdAt`) uses
  `ORDER BY b.<column> <dir>`, with no tie-break.
- A name and/or description filter adds one more join, `LEFT JOIN Product AS j1 ON j1.id = b.productId`,
  after the others, and the condition
  `AND (j1.name LIKE ('%' || ? || '%') [AND j1.description LIKE ('%' || ? || '%')] AND (j1.id IS NOT NULL))`.
- Quantity filter: `AND b.quantity = ?` (integer parameter).
- Date filter: `AND b.<date> >= ? AND b.<date> <= ?`. The two parameters are the bounds the page
  computed (`startOfDay`/`endOfDay` in local time), bound as text in the storage format (P3), for
  example `2026-12-08T22:00:00.000+00:00` and `2026-12-09T21:59:59.999+00:00` for 2026-12-09 in Cairo.
  The query log prints them with `Z`, but that is before the adapter's conversion: a batch stored at
  exactly local midnight (`…22:00:00.000+00:00`) **is** matched, which only holds if the bound is
  `+00:00` text (`+` sorts before `Z`). Verified with batches at 00:00:00.000 and 23:59:59.999 local.
- Order of conditions: inventory, then `quantity`, `productionDate`, `expirationDate`, then the
  product filter (the order of keys in the page's filter object). Joins come in the order
  `orderby_1`, `j0`, `j1`. Both verified with one combined query (sort by name; quantity, expiration
  day, name and description filters together).
- The page's products are then fetched with `WHERE id IN (…)` and merged; totals come from
  `SELECT SUM(quantity), productId FROM ProductBatch WHERE productId IN (…) GROUP BY productId`, over
  **all** batches of those products (not filtered).
- Count: `SELECT COUNT(*) FROM (SELECT b.id FROM … same joins and WHERE … LIMIT -1 OFFSET 0)`.
  The count query has no `orderby_1` join.
- **Product picker**: `SELECT … FROM Product WHERE inventoryId = ? LIMIT -1 OFFSET 0`, no ORDER BY;
  the action keeps `id`, `name`, `isExpirable`.
- **Batch picker**: `SELECT b.* FROM ProductBatch b LEFT JOIN Product AS j0 … WHERE (j0.inventoryId = ?
  AND (j0.id IS NOT NULL)) LIMIT -1 OFFSET 0`, no ORDER BY, then each product by `id IN (…)`.
- **Row shape** returned to the page: `{ ...product, ...batch, productId, totalQuantity, product }`.
  So `id` and `createdAt` are the batch's; `updatedAt` and `inventoryId` are the product's; the nested
  `product` object is also present. The page does not read `product` (only `productId`).

**Decision**: the Rust repo sends the same statement shapes, joins and aliases included, with bound
parameters only. Spliced text is limited to a fixed column/alias name and direction from a closed enum.
The product rows and totals are read with the same two follow-up queries (they do not affect order).

**Rationale**: with no tie-break, the order of rows with equal sort values depends on the query plan.
Keeping the same joins and conditions keeps the plan, as spec 2's C1 did. Golden replay (P8) pins it.

**Alternatives rejected**: one `INNER JOIN` with a correlated `SUM` subquery (simpler, but a different
plan can reorder ties; SC-002 compares real data with many equal names); adding `, b.id` as a tie-break
(changes today's order).

## P2. Engine and plans

- SQLite 3.54.1 (bundled, as in spec 2). Neither app runs `ANALYZE`.
- `LIKE` is ASCII case-insensitive; `%` and `_` in the filter are wildcards (no `ESCAPE`), as in
  spec 2 C1. Arabic matches byte-wise.
- `ORDER BY` on a nullable column puts NULLs first ascending and last descending (SQLite default;
  Prisma adds no `NULLS FIRST/LAST`).

**Decision**: golden replay (P8) covers ties, NULLs and wildcards; tests also pin the pickers' plans
with `EXPLAIN QUERY PLAN` (observed plans, recorded when the tests are written, as spec 2 did after
its C2 correction).

## P3. Dates: storage, filters, bridge

**Facts**

- The libsql adapter writes every `DateTime` as `toISOString().replace("Z", "+00:00")` (spec 1 R8),
  e.g. `2026-12-09T21:30:00.000+00:00`. Batch `productionDate`, `expirationDate`, `createdAt` and
  product `createdAt`, `updatedAt` were all stored this way in the probe.
- Filters and sorts compare **text**: the stored value against the bounds in the same format.
- Older databases can hold batch dates as `YYYY-MM-DD HH:MM:SS` text (spec 1's
  `electron-pre-multi-inventory.db` and `electron-broken-multi-inventory.db` fixtures have
  `2027-12-08 10:20:34`). Text comparison treats them differently near the bounds (a space sorts
  before `T`): for example, in Cairo, `2027-12-07 23:00:00` (local 01:00 on the 8th) is **not** matched
  by a filter for the 8th today. The current app writes only the `+00:00` form now; no fixture has
  integer-millisecond batch dates.
- The page computes the bounds in the user's local time (`date-fns` `startOfDay`/`endOfDay` on the
  picked day) and sends `Date` objects. `endOfDay` is `23:59:59.999` local.

**Decision**

- Comparison stays plain text, so legacy-format rows keep today's results, quirk included (parity;
  fixing it would be a deliberate difference, which the spec does not ask for). The fixture includes
  legacy-format batch dates so golden replay pins this.
- Writes use spec 1's `time::now_db` format (`YYYY-MM-DDTHH:MM:SS.mmm+00:00`) for batch dates and
  timestamps. Incoming batch dates arrive as ISO strings from the bridge, are parsed as RFC 3339 and
  written in that format.
- The closed list params carry each date filter as `{ from, to }` ISO instants, computed by the
  service with the same `startOfDay`/`endOfDay` calls the page uses today (FR-002: local time on the
  user's machine). Rust re-formats them to the storage format and binds them as text, so comparison
  is the same text comparison as today.
- Results are sent as `toISOString`-style strings (`time::to_bridge`) and the service hydrates
  `productionDate`, `expirationDate`, `createdAt`, `updatedAt` to `Date` (FR-023), so the expiry
  indicator sees real dates.

**Alternatives rejected**: sending a calendar day plus a time-zone name and computing the bounds in
Rust (needs a tz database crate and could differ from `date-fns` near DST changes); comparing with
`julianday()` (changes results for legacy-format values).

## P4. Writes, transactions and missing records

**Facts**

- New product: product insert, then batch insert, in one transaction. The product gets
  `unitPrice ?? 0`, `isExpirable ?? true`; the batch id is always generated (a supplied `id` is
  ignored). The inventory is connected, so a missing inventory fails (P2025 → today an untranslated
  error).
- Existing product: `findFirst({ id, inventoryId })` first; if absent → `Error('Product not found in
  selected inventory')` before any write. Then, in one transaction, the optional `isExpirable` update
  and the batch insert with the supplied `id` if any. Name, description and unit price in the payload
  are ignored on this path.
- Edit: product update (`name`, `description`, `unitPrice ?? 0`, `isExpirable` only if sent,
  `updatedAt`) then batch update (`quantity`, `productionDate ?? null`, `expirationDate ?? null`), one
  transaction. A missing product or batch gives P2025 and rolls back (verified: the product name
  stayed unchanged when the batch was missing).
- Edit passes `description: undefined` straight to Prisma, which leaves the stored description
  unchanged; an explicit `null` clears it. The Rust input cannot tell an omitted field from `null`
  without a custom serde type, so an edit that omits `description` clears it. **Accepted difference**:
  the dialog always sends a string for `description` (its form schema requires one), so no screen path
  differs. `name` omitted keeps the stored name (`COALESCE`), as Prisma does.
- Edit does not check that the batch belongs to the sent product, nor the inventory (C8-style parity
  from spec 2).
- Delete: `DELETE … RETURNING`; P2025 when missing. `PurchaseItem.batchId` and `SaleItem.batchId`
  are `ON DELETE CASCADE`, so the database will not stop a delete of a batch in use (D5).

**Decision**

- Every write runs in one `BEGIN IMMEDIATE` transaction on spec 1's single connection.
- Missing product or batch on edit → `NOT_FOUND`, nothing kept. Missing inventory on new product →
  `NOT_FOUND` (FK failure mapped per operation, as in spec 2 C3).
- Existing product not in the inventory (or missing) → new code `PRODUCT_NOT_IN_INVENTORY`.
- Delete: inside the transaction, `NOT_FOUND` if the batch is missing; `BATCH_IN_USE` if
  `EXISTS (PurchaseItem WHERE batchId = ?) OR EXISTS (SaleItem WHERE batchId = ?)`; otherwise
  `DELETE … RETURNING`. Because the FK cascades, the explicit check is the only guard; it is safe
  because the check and the delete share one immediate transaction on the app's only connection.
- SC-003 test technique: a TEMP trigger on the test's own connection that raises on the batch insert
  (or update) proves the product write is rolled back, as spec 2 C3/C4 did. No test-only code in the
  app.

## P5. Closed input shape

**Facts**: the dialog sends `Partial<Product & ProductBatch>`:

- new product: `name`, `description`, `unitPrice`, `quantity`, `isExpirable`, optional dates;
- existing product: `productId`, `unitPrice`, `quantity`, `isExpirable`, optional dates;
- edit: the new-product fields plus `productId` and `id`.

Unchecked "Expirable" sends the dates as `undefined`. `quantity` comes from `ArithmeticInput` (a
JavaScript number; the form requires ≥ 1). Prisma rejects a non-integer `quantity` for an `Int`
column.

The current code decides "existing product" by JavaScript truthiness (`if (productBatch.productId)`),
so an empty `productId` means a new product; the dialog's default for "add" is `''` (form validation
stops it, but the service must not depend on that).

**Decision**: the service drops an empty `productId` and an empty `id` before sending. One closed
`ProductBatchInput` with `deny_unknown_fields`: `id?`, `productId?`, `name?`,
`description?`, `unitPrice?` (f64), `isExpirable?`, `quantity` (i32), `productionDate?`,
`expirationDate?` (ISO strings). The service strips the extra keys the dialog may carry (`product`,
`totalQuantity`, `inventoryId`, `createdAt`, `updatedAt`) and turns `Date` into ISO strings.
A new product without `name` → `INTERNAL` (the form requires it; no user path). A non-integer
`quantity` is rejected at deserialization, which the adapter reports as `INTERNAL`, matching today's
untranslated failure with a typed error.

## P6. Error codes and messages

| Code | en | ar |
|------|----|----|
| `PRODUCT_NOT_IN_INVENTORY` | Product not found in this inventory | المنتج غير موجود في هذا المخزن |
| `BATCH_IN_USE` | Cannot delete a batch used by purchases or sales | لا يمكن حذف دفعة مستخدمة في مشتريات أو مبيعات |

`NOT_FOUND` reuses "Record not found". Both codes are added to `ErrorCode` and `backend-errors.ts`.

## P7. Page and services changes

- `src/pages/inventory.tsx`: create, update and delete calls have no `.catch` today (unhandled
  rejection, SC-004). Add `.catch` → `toast.error(error.message)` for all three, then refetch, as
  spec 2 did for delete (D3 in the spec covers delete; create/update get the same handling under
  FR-022). No layout change.
- The page's filter `useMemo` still builds the Prisma-like object; `services/products.ts` maps it to
  the closed params (name/description `contains`, `quantity.equals`, date `gte`/`lte` → `{from, to}`
  ISO strings) and drops anything else, as spec 2's services did (D1).
- The page's query key (`['products', …]`) has no inventory id, but spec 1's
  `use-invalidate-on-inventory-switch` invalidates every query on a switch, so the edge case "switch
  inventory while open" already holds.
- Pickers keep their callers (`inventory-dialog`, `purchase-dialog`, `sale-dialog`) unchanged.
- The six product-level methods (FR-021) stay `rejectNotImplemented` in `backend.ts`.
- The page and the product dialog never read the nested `product` of a stock row (grep: no
  `.product` access in `inventory.tsx` or `inventory-dialog.tsx`), so the paged list does not send it.
  The sort enum keeps `createdAt` for FR-005 even though the page has no such column; golden output
  covers it.

## P7a. Quantity filter input

**Facts**: the quantity filter box (`DebouncedInput`, no `type`) emits text. The page builds
`quantity ? { equals: Number(quantity) } : undefined`, so `"0"` filters to 0 (non-empty text is truthy)
and an empty box applies no filter. `"1.5"` or `"abc"` give `1.5` or `NaN`; Prisma rejects both for the
`Int` column, so today the page shows a raw "Database error".

**Decision**: the service sends `quantity` only when `Number(value)` is a whole number. For any other
non-empty value, the service returns `{ data: [], total: 0 }` without calling the backend (no batch can
have a fractional or non-numeric quantity). This is part of D1. The closed params keep `quantity` as an
integer.

## P8. Fixtures and golden output

**Decision**: `scripts/make-products-fixtures.ts` (same pattern as spec 2's C6) runs the current
app's own actions against a fresh migrated database with a fixed `TZ` and fixed ids, and writes:

- `src-tauri/tests/fixtures/electron-products.db`: two inventories; products with equal names, NULL
  and Arabic descriptions, `%`/`_` in names, decimal prices, both `isExpirable` values, a product with
  no batches; batches with NULL dates, equal quantities, dates at exactly 00:00:00.000, 23:30 and
  23:59:59.999 local and 00:10 next day, and a few legacy `YYYY-MM-DD HH:MM:SS` batch dates written with
  `sqlite3` (as spec 1's older fixtures hold); purchase and sale items linked to some batches.
- `src-tauri/tests/fixtures/products-golden.json`: for each inventory, the paged list for every sort
  column × direction × several pages, each filter alone and combined (including near-midnight days
  with the bounds as sent), with expected row ids, `totalQuantity` per row and total; both pickers'
  ids in order; and the stored text of every date column, so the Rust writer can be compared with
  Prisma's.

It never touches spec 1's or spec 2's fixtures, and is run only on purpose.

## P9. Translated tests (SC-001)

`products.test.ts` has 18 tests. In scope (16): all `createProductBatch` (8), `updateProductBatch`
(4), `deleteProductBatch` (1), `getAllProductBatchesPaginated` (2) and `getAllProducts` (1). Out of
scope (2): `getProductBatch` (batch lookup is not ported, FR-021). The 16 become Rust tests;
a traceability block at the top of `tests/products.rs` maps each one.

The current app's `tests/unit/services/products.test.ts` has 11 delegation tests, one per service function.
Five of them (`getAllProductsPaginated`, `getProductById`, `createProduct`, `updateProduct`,
`deleteProduct`) call methods that are not ported (FR-021); those five tests are rewritten to expect
`NOT_IMPLEMENTED`.
The other six are updated to the new params, inputs and hydration (SC-001).

## P10. Speed (SC-006)

Each page is: one indexed select of at most 10 rows (`Product_inventoryId_idx`,
`ProductBatch_productId_idx`), one product select by primary key, one grouped sum over
`ProductBatch_productId_idx`, and one count. The current app pays the same queries plus Prisma's
engine overhead, so no extra work is planned; the real-data check (quickstart §4) measures it.
