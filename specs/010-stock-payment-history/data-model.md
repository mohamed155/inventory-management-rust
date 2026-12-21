# Data model: Stock movements and payment records

Phase 1 for [plan.md](./plan.md). Decisions are explained in [research.md](./research.md). All new
tables are created by one migration, `20261221000000_stock_payment_history` (R8). Column names follow
the existing camelCase style; dates are stored in the existing `…+00:00` text format (`time::now_db`).

## New tables

### StockMovement

| Column | Type | Rules |
|---|---|---|
| `id` | TEXT PK | UUID v4 text (FR-002) |
| `batchId` | TEXT NOT NULL | → `ProductBatch(id)` ON DELETE CASCADE |
| `change` | INTEGER NOT NULL | `CHECK (change <> 0)` |
| `type` | TEXT NOT NULL | `CHECK (type IN ('starting_quantity','purchase_received','purchase_edited','purchase_deleted','sale','sale_edited','sale_deleted','stock_correction','opening_balance'))` (FR-010) |
| `createdAt` | TEXT NOT NULL | when it was recorded; for upgrade rows, the sale/purchase date or the batch's `createdAt` |
| `userId` | TEXT NULL | plain id, **no foreign key** (a cascade would be an UPDATE, which `stock_movement_no_update` forbids); NULL only for opening balances |
| `userName` | TEXT NULL | username copied at write time (R10) |
| `note` | TEXT NULL | stock corrections only; trimmed, at most 500 characters |
| `saleId` | TEXT NULL | plain id, no foreign key; kept after the sale is deleted. Readers resolve it with a LEFT JOIN and show a link only while the sale exists |
| `purchaseId` | TEXT NULL | plain id, no foreign key; same as `saleId` |
| `reference` | TEXT NULL | readable reference copied at write time (FR-015): `<date YYYY-MM-DD> · <customer or provider full name> · #<first 8 characters of the sale or purchase id>`. The app shows no reference today, so this format is new |
| `beforeUpgrade` | INTEGER NOT NULL DEFAULT 0 | 1 for rows created by the migration |

`CHECK (NOT (saleId IS NOT NULL AND purchaseId IS NOT NULL))`. Links point to the sale or purchase
header, not the line: line rows are deleted and re-inserted on every edit (R2), so a line link would
break.

Indexes: `(batchId, createdAt)`, `(saleId)`, `(purchaseId)`.

Triggers (created last in the migration):

- `stock_movement_apply` AFTER INSERT: `UPDATE ProductBatch SET quantity = quantity + NEW.change WHERE id = NEW.batchId`.
- `stock_movement_no_update` BEFORE UPDATE: `RAISE(ABORT, 'IMMUTABLE')`.
- `stock_movement_no_delete` BEFORE DELETE WHEN the batch still exists: `RAISE(ABORT, 'IMMUTABLE')` (R5).

### Payment

| Column | Type | Rules |
|---|---|---|
| `id` | TEXT PK | UUID v4 text |
| `saleId` | TEXT NULL | → `Sale(id)` ON DELETE CASCADE |
| `purchaseId` | TEXT NULL | → `Purchase(id)` ON DELETE CASCADE |
| `amountCents` | INTEGER NOT NULL | `CHECK (amountCents <> 0)`; `CHECK (kind <> 'payment' OR amountCents > 0)` |
| `kind` | TEXT NOT NULL | `CHECK (kind IN ('payment','correction','before_upgrade'))` |
| `createdAt` | TEXT NOT NULL | for `before_upgrade`, the sale or purchase date |
| `userId` | TEXT NULL | plain id, no foreign key (same reason as `StockMovement.userId`) |
| `userName` | TEXT NULL | username copied at write time |

`CHECK ((saleId IS NULL) <> (purchaseId IS NULL))`. Indexes: `(saleId)`, `(purchaseId)`.

Triggers:

- `payment_apply_sale` / `payment_apply_purchase` AFTER INSERT: recompute
  `paidAmount = (SELECT COALESCE(SUM(amountCents), 0) FROM Payment WHERE saleId = NEW.saleId) / 100.0 + (paidAmount - round(paidAmount * 100) / 100.0)`
  (never incremented, R6). The second term keeps the sub-cent remainder of a pre-upgrade paid amount
  such as 33.333 (it is 0 for every value recorded after the upgrade), so no existing paid amount ever
  changes (Constitution I, R7).
- `payment_no_update` BEFORE UPDATE: abort. `payment_no_delete` BEFORE DELETE while its sale or
  purchase still exists: abort.

### DataIssue ("needs attention" list)

| Column | Type | Rules |
|---|---|---|
| `id` | TEXT PK | UUID v4 text |
| `inventoryId` | TEXT NOT NULL | → `Inventory(id)` ON DELETE CASCADE |
| `kind` | TEXT NOT NULL | `CHECK (kind IN ('negative_stock','paid_out_of_range','rounded','mismatch'))` |
| `batchId` / `saleId` / `purchaseId` | TEXT NULL | exactly one set; each → its table ON DELETE CASCADE |
| `detail` | TEXT NULL | e.g. the exact old paid amount for `rounded`, the two values for `mismatch` |
| `detectedAt` | TEXT NOT NULL | |
| `resolvedAt` | TEXT NULL | NULL while open |
| `resolvedBy` | TEXT NULL | → `User(id)` ON DELETE SET NULL |

Unique open issue per record and kind: partial unique index on
`(kind, COALESCE(batchId, saleId, purchaseId)) WHERE resolvedAt IS NULL`.

How each kind closes (always inside the transaction of the change that fixes it):

| Kind | Found by | Closes when |
|---|---|---|
| `negative_stock` | migration | a movement brings the batch to ≥ 0 (admin only while open) |
| `paid_out_of_range` | migration | 0 ≤ paid ≤ total after an admin's edit of the paid amount |
| `rounded` | migration (R7) | an admin acknowledges it (a notice: paid keeps a remainder below one cent that the payment history does not show) |
| `mismatch` | startup check (R9) | an admin acknowledges it; nothing is changed automatically |

## Changed tables

No column is added to or removed from existing tables, so no existing table is rebuilt.

- **ProductBatch**: `quantity` becomes a stored copy written only by `stock_movement_apply`. New
  triggers: `product_batch_not_negative_insert`, `product_batch_not_negative_update` (R3),
  `product_batch_in_use` BEFORE DELETE (R4).
- **Product**: `product_in_use` BEFORE DELETE when any `SaleItem` or `PurchaseItem` uses it (R4).
- **Sale.paidAmount**: becomes a stored copy written only by `payment_apply_sale`. The migration
  **does not change it**; it may keep a sub-cent remainder from before the upgrade (R7).
- **Purchase.paidAmount**: the same, written only by `payment_apply_purchase`.

## Invariants (checked by tests after every operation, and by the startup check)

1. For every batch: `quantity = COALESCE(SUM(StockMovement.change), 0)`.
2. For every sale and purchase: `round(paidAmount * 100) = COALESCE(SUM(Payment.amountCents), 0)`.
3. No batch is below 0 unless it has an open `negative_stock` issue, and such a batch never went
   lower than its value after the upgrade.
4. Movements and payments are never updated; they are deleted only with their parent.

## Upgrade backfill (inside the migration, before triggers are created)

1. For each `PurchaseItem`: one `purchase_received` movement `+quantity` on its batch, dated with the
   purchase date, user = purchase user, `purchaseId`, `reference`.
2. For each `SaleItem`: one `sale` movement `−quantity`, dated with the sale date, user = sale user.
3. Per batch, `opening = quantity − SUM(those changes)`; if non-zero, one `opening_balance` movement
   dated with the batch's `createdAt`, no user. Items with `quantity = 0` produce no movement.
4. Per sale and purchase whose paid amount rounds to a non-zero number of cents: one `before_upgrade`
   payment of `CAST(round(paidAmount * 100) AS INTEGER)` cents, dated with its date, user = its user.
   `paidAmount` itself is left exactly as it was. A negative paid amount (possible in old data) gets
   one too, because otherwise invariant 2 would fail (spec edge case).
5. `DataIssue` rows: `negative_stock` for `quantity < 0`; `paid_out_of_range` where paid > total + 0.005 or paid < 0;
   `rounded` for paid amounts with a sub-cent remainder (R7).
6. Create the triggers.

All movement `userName` values come from `User.username` at upgrade time.

## Names used in the spec

| Spec term | Data model |
|---|---|
| "needs attention" list, needs-attention item | `DataIssue` |
| negative quantity | `negative_stock` |
| more paid than the total (or paid below 0) | `paid_out_of_range` |
| amount with more than two decimals | `rounded` |
| stored value differs from the sum of its records | `mismatch` |
| payment "recorded before the upgrade" | `Payment.kind = 'before_upgrade'` |

## State of a sale or purchase (unchanged definitions, specs 4–5)

`total = gross − discount`, `remaining = total − paid`, status `Paid` when `remaining ≤ 0.005`, else
`Partial`. `paid` is the stored copy, which equals the sum of payments.
