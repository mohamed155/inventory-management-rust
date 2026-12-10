# Data Model: Dashboard and reports

No schema change and no writes. This spec reads tables defined by specs 2–5. Field names are the
stored column names.

## Tables read

| Table | Columns used | Notes |
|-------|--------------|-------|
| `Product` | `id`, `name`, `inventoryId`, `unitPrice` | `unitPrice` is the fallback batch cost (spec Terms) |
| `ProductBatch` | `id`, `productId`, `expirationDate` (nullable), `quantity` | inventory via its product |
| `Purchase` | `id`, `inventoryId`, `providerId`, `paidAmount`, `discount`, `date`, `payDueDate` | |
| `PurchaseItem` | `purchaseId`, `batchId`, `quantity`, `unitPrice` | gives a batch its cost |
| `Sale` | `id`, `inventoryId`, `customerId`, `paidAmount`, `discount`, `date`, `payDueDate` | |
| `SaleItem` | `saleId`, `batchId`, `productId`, `quantity`, `unitPrice` | gross and quantity sold |
| `Customer` | `id`, `firstname`, `lastname`, `phone` (nullable) | top-5 name is `firstname || ' ' || lastname`, as today |
| `Provider` | `id`, `name`, `phone` (nullable) | |

Indexes used: `SaleItem(saleId)`, `SaleItem(batchId)`, `PurchaseItem(purchaseId)`,
`PurchaseItem(batchId)`, `Sale(inventoryId)`, `Purchase(inventoryId)`, `Product`'s inventory index.
All exist today.

## Derived values

All are computed in SQL by the dashboard module from the same expressions as specs 4 and 5 (FR-004).
`ε` = 0.005.

| Value | Definition |
|-------|------------|
| `instant_ms(date)` | the stored date as integer UTC milliseconds, for every stored form (research R2) |
| gross (sale or purchase) | `COALESCE(SUM(item.quantity * item.unitPrice), 0)` over its items |
| total | gross − `discount` |
| remaining | total − `paidAmount`; a value whose absolute size is below 1e-6 is 0 (D9 of spec 4, D11 of spec 5) |
| unpaid | remaining ≥ ε |
| batch cost (sale item `si` of sale `s`) | `SUM(pi.quantity * pi.unitPrice) / SUM(pi.quantity)` over the purchase items of `si.batchId` whose purchase has `instant_ms(date) <= instant_ms(s.date)`; when there are none or the quantities sum to 0, the product's `unitPrice` (research R4) |
| cost of goods sold (sale) | `SUM(si.quantity * batch cost)` over its items; 0 with no items |
| gross profit (sale) | total − cost of goods sold |
| local date / month | the stored instant converted to the operating system's zone (research R1) |
| today | the local calendar date when the request runs |

## Figures

| Figure | Rule | Empty |
|--------|------|-------|
| total sales | `SUM(Sale.paidAmount)` for the inventory (D1) | 0 |
| total purchases | `SUM(Purchase.paidAmount)` for the inventory | 0 |
| profit | `SUM(gross profit)` over the inventory's sales (D9) | 0 |
| due from customers | `SUM(remaining)` over the inventory's unpaid sales (D2) | 0 |
| due to providers | `SUM(remaining)` over the inventory's unpaid purchases (D2) | 0 |
| overdue | count and `SUM(remaining)` of unpaid sales whose local due date is before today (D7) | `{ count: 0, totalRemainingAmount: 0 }` |
| expiring | batches of the inventory with an expiration date, quantity > 0 (D3), local expiry date in `[today, today + days]`; ordered by expiry instant, product name, batch id | `[]` |
| expired | batches with quantity > 0 and local expiry date before today; `daysSinceExpiry` = today − local expiry date in calendar days; ordered by expiry instant (oldest first), product name, batch id (D10) | `[]` |
| stock alerts | every product of the inventory with `COALESCE(SUM(batch.quantity), 0) <= threshold`, batches of any expiry included (D4); ordered by total, name, id (D8) | `[]` |
| top customers | unpaid sales grouped by customer id: name, phone, `MIN(instant_ms(payDueDate))`, `SUM(remaining)`; ordered by that instant, name, customer id; at most 5. `overdue` = the local date of that instant is before today | `[]` |
| top providers | the same over unpaid purchases, grouped by provider id | `[]` |
| monthly | for each local month `YYYY-MM` with at least one sale or purchase, oldest first: `sales` = Σ paid amount of its sales, `purchases` = Σ paid amount of its purchases, `profit` = Σ gross profit of its sales (D6, D9) | `[]` |

## Validation

| Input | Rule | Error |
|-------|------|-------|
| `days` (expiring) | finite, whole, ≥ 0; no upper limit (a window past the last representable date has no upper end) | `INVALID_DASHBOARD_SETTING`, `detail: "days"` |
| `threshold` (stock alerts) | finite, whole, ≥ 0; no upper limit (compared as `REAL`) | `INVALID_DASHBOARD_SETTING`, `detail: "threshold"` |
| `inventoryId` | any string; an unknown inventory gives 0 and empty lists, as today | — |

## Consistency rules (tested)

- The sums of `sales`, `purchases` and `profit` over all months equal the total sales, total purchases
  and profit cards, within 1e-6.
- The overdue card and each top-5 `overdue` flag use the same local-date rule.
- For every top-5 customer, `amountDue` equals the sum of `remaining` of their unpaid sales returned by
  spec 5's customer history; the same for providers and spec 4.
- Due from customers equals the sum of `remaining` ≥ ε across the Sales list (spec 5); due to providers
  equals the same across the Purchases list (spec 4).
