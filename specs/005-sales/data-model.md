# Data Model: Sales (005)

No schema change. The tables below exist in `app.db` and are read and written in the formats the
current app uses (spec 1 R8, spec 3 P3).

## Tables

### Sale

| Field | Type (stored) | Rules |
|-------|---------------|-------|
| `id` | TEXT PK | UUID v4 on create |
| `userId` | TEXT → User (restrict) | the signed-in user sent with the form; FK failure → `NOT_FOUND` |
| `customerId` | TEXT → Customer (restrict) | must belong to the sale's inventory (`CUSTOMER_NOT_IN_INVENTORY`) |
| `inventoryId` | TEXT → Inventory (cascade) | the active inventory |
| `paidAmount` | REAL | any float from the form; payment update adds to it (D7) |
| `discount` | REAL | 0 when absent or blank |
| `date`, `payDueDate` | TEXT `YYYY-MM-DDTHH:MM:SS.mmm+00:00` | from the form, ISO → storage format |
| `createdAt`, `updatedAt` | TEXT `…+00:00` | set on create; `updatedAt` on every update |

Indexes used: `Sale_inventoryId_idx`, `Sale_customerId_idx`, `Sale_userId_idx`.

### SaleItem

| Field | Type | Rules |
|-------|------|-------|
| `id` | TEXT PK | UUID v4 |
| `saleId` | TEXT → Sale (cascade) | |
| `productId` | TEXT → Product (cascade) | |
| `batchId` | TEXT → ProductBatch (cascade; spec 3 refuses deleting a batch with items) | the batch the units came from |
| `quantity` | INTEGER | whole number (i32), > 0 for every created item |
| `unitPrice` | REAL | the line's selling price |

Indexes used: `SaleItem_saleId_idx`, `SaleItem_batchId_idx`, `SaleItem_productId_idx`.

### ProductBatch, Product, Customer

As in specs 2 and 3. A sale decreases batch quantities (never below 0), an edit or delete gives them
back, and a sale may insert a customer (spec 2 phone rules). A sale never writes `Product`.

## Derived values (FR-005, computed once in SQL)

```text
itemsCount    = COUNT(SaleItem)                       (0 with no items)
gross         = SUM(unitPrice * quantity)             (0 with no items)
totalCost     = gross - discount                      ("Total" column)
remainingCost = gross - discount - paidAmount         (same float operations as today; 0 when |x| < 0.000001, D11)
status        = 'paid' if remainingCost < 0.005 else 'partial'
```

## Allocation (FR-007)

For one line `(productId, quantity, unitPrice)`, inside the transaction:

```sql
SELECT id, quantity FROM ProductBatch WHERE productId = ? AND quantity > 0
ORDER BY CASE WHEN expirationDate IS NULL THEN 1 ELSE 0 END, expirationDate ASC,
         CASE WHEN productionDate IS NULL THEN 1 ELSE 0 END, productionDate ASC,
         createdAt ASC
```

- available = Σ quantity; available < quantity → `INSUFFICIENT_STOCK` with detail
  `"<productId>:<available>"`.
- Otherwise take `min(batch.quantity, left)` from each batch in order: one decrement
  (`… WHERE id = ? AND quantity >= ?`) and one `SaleItem` per batch used.
- Dates compare as stored text, exactly as the current app (legacy `YYYY-MM-DD HH:MM:SS` sorts before
  ISO text of the same day). Expired batches are included (D9 only adds a warning on screen).

## Rules by operation

| Operation | Transaction | Steps (in this order) | Errors |
|-----------|-------------|-----------------------|--------|
| Create | one `BEGIN IMMEDIATE` | customer check or insert → sale insert → per line: product check, allocation | customer/product not in inventory, phone conflict, `INSUFFICIENT_STOCK`, `NOT_FOUND` |
| Edit | one `BEGIN IMMEDIATE` | sale check → customer → per old item: batch `+ quantity` → delete items → per line: product check, allocation → header update | sale/customer/product not in inventory, phone conflict, `INSUFFICIENT_STOCK` |
| Payment | one statement | `paidAmount = paidAmount + amount`, `payDueDate`, `updatedAt` | `NOT_FOUND` |
| Delete | one `BEGIN IMMEDIATE` | sale exists → per batch: `+ Σ item quantity` → delete sale (items cascade) | `NOT_FOUND` |

## Paged list query

```text
FROM Sale s
  [LEFT JOIN Customer AS orderby_1 | User AS orderby_1 | (items count) AS orderby_1_SaleItem]  -- sort
  LEFT JOIN (SELECT saleId, COUNT(*) AS itemsCount, SUM(unitPrice*quantity) AS gross
             FROM SaleItem GROUP BY saleId) AS a ON s.id = a.saleId
  [LEFT JOIN Customer AS j0 ON j0.id = s.customerId]                                          -- name filter
WHERE s.inventoryId = ? [AND filters in research R2 order]
ORDER BY <research R1> LIMIT 10 OFFSET (page − 1) × 10
```

Then users and customers of the page by primary key, and the count (research R1).

## Screen-side values

- Expired-stock warning (FR-016): per line, `clamp(expiredForProduct − soldBeforeThisLine, 0,
  lineQuantity)`, where `expiredForProduct` counts batches with stock whose expiration date is before
  the local start of today, plus units the edited sale holds in such batches (research R7). This
  relies on expired batches sorting first, which holds except for legacy local-time dates in time
  zones behind UTC on the boundary day (accepted; the warning is informational).
- Payment dialog limit: ≤ remaining + 0.005 (cent tolerance, contract).
- Edit loading: items grouped by `productId|unitPrice` with summed quantities (unchanged), plus
  `held` rows for the warning.
