# Data Model: Purchases (004)

No schema change. The tables below exist in `app.db` and are read and written in the formats the
current app uses (spec 1 R8, spec 3 P3).

## Tables

### Purchase

| Field | Type (stored) | Rules |
|-------|---------------|-------|
| `id` | TEXT PK | UUID v4 on create |
| `userId` | TEXT → User | the signed-in user sent with the form; FK failure → `NOT_FOUND` |
| `providerId` | TEXT → Provider | must belong to the purchase's inventory (`PROVIDER_NOT_IN_INVENTORY`) |
| `inventoryId` | TEXT → Inventory (cascade) | the active inventory |
| `paidAmount` | REAL | any float from the form; payment update adds to it (D7) |
| `discount` | REAL | default 0 when absent |
| `date`, `payDueDate` | TEXT `YYYY-MM-DDTHH:MM:SS.mmm+00:00` | written with `time::now_db` |
| `createdAt`, `updatedAt` | TEXT `…+00:00` | set on create; `updatedAt` on every update |

Indexes used: `Purchase_inventoryId_idx`, `Purchase_providerId_idx`, `Purchase_userId_idx`.

### PurchaseItem

| Field | Type | Rules |
|-------|------|-------|
| `id` | TEXT PK | UUID v4 |
| `purchaseId` | TEXT → Purchase (cascade) | |
| `productId` | TEXT → Product (cascade) | |
| `batchId` | TEXT → ProductBatch (cascade) | the batch matching the line's key |
| `quantity` | INTEGER | whole number (i32) |
| `unitPrice` | REAL | the line's unit cost |

Indexes used: `PurchaseItem_purchaseId_idx`, `PurchaseItem_batchId_idx`.

### ProductBatch, Product, Provider

As in specs 2 and 3. A purchase may insert a product (`name || 'Unnamed Product'`,
`isExpirable ?? true`), insert or change a batch's `quantity`, set a product's `unitPrice` (and
`isExpirable` if given), and insert a provider (spec 2 phone rules).

## Derived values (FR-005, computed once in SQL)

```text
itemsCount    = COUNT(PurchaseItem)                         (0 with no items)
totalCost     = SUM(unitPrice * quantity)                   (0 with no items)
remainingCost = totalCost - discount - paidAmount           (same float operations as today; 0 when |x| < 0.000001, D9)
status        = 'paid' if remainingCost < 0.005 else 'partial'
```

## Batch key

`(productId, productionDate, expirationDate)`, either date may be NULL.

- **Lookup** (create and edit): `productionDate {= ? | IS NULL} AND expirationDate {= ? | IS NULL}`,
  dates bound as storage text; the first match is used (`LIMIT 1`, no `ORDER BY`).
- **Grouping** (edit): keys compare instants (`time::parse_db` for stored values, RFC 3339 for input),
  as the current code compares `getTime()` (research R4).

## Rules by operation

| Operation | Transaction | Steps (in this order) | Errors |
|-----------|-------------|-----------------------|--------|
| Create | one `BEGIN IMMEDIATE` | provider check or insert → purchase insert → per line: product check or insert, batch add or insert, item insert, product price update | provider/product not in inventory, phone conflict, `NOT_FOUND` |
| Edit | one `BEGIN IMMEDIATE` | purchase check → provider → resolve lines → new keys (delta, floor check) → removed keys (floor check) → delete items → per line: item insert, product price update → header update | purchase/provider/product not in inventory, phone conflict, `INSUFFICIENT_STOCK` |
| Payment | one statement | `paidAmount = paidAmount + amount`, `payDueDate`, `updatedAt` | `NOT_FOUND` |
| Delete | one `BEGIN IMMEDIATE` | purchase exists → per batch: sum of item quantities vs batch quantity → subtract → delete purchase (items cascade) | `NOT_FOUND`, `PURCHASE_STOCK_SOLD` |

Floor (edit) = `max(0, oldKeyQuantity − batch.quantity)`: how much of this purchase's stock in that
batch has already been sold.

## Paged list query

```text
FROM Purchase p
  [LEFT JOIN Provider AS orderby_1 | User AS orderby_1 | (items count) AS orderby_1_PurchaseItem]  -- sort
  LEFT JOIN (SELECT purchaseId, COUNT(*) AS itemsCount, SUM(unitPrice*quantity) AS totalCost
             FROM PurchaseItem GROUP BY purchaseId) AS a ON p.id = a.purchaseId
  [LEFT JOIN Provider AS j1 ON j1.id = p.providerId]                                             -- name filter
WHERE p.inventoryId = ? [AND filters in R2 order]
ORDER BY <R1> LIMIT 10 OFFSET (page − 1) × 10
```

Then users and providers of the page by primary key, and the count (research R1).
