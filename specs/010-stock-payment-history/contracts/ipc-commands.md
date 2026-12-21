# IPC contract: Stock movements and payment records

Phase 1 for [plan.md](./plan.md). Types are generated into `src/lib/bindings.ts` by `tauri-specta`
(Principle IV). Money crosses the boundary as `number` amounts, as today; cents exist only in Rust and
SQLite (R6). Dates cross as ISO-8601 strings and are hydrated in `src/services/*`. Every input struct
keeps `deny_unknown_fields`. Every new command needs `collect_commands!`, `AppManifest` in `build.rs`,
and `allow-<command>` in both `capabilities/main.json` and `capabilities/mobile.json`.

## Changed commands

All of these gain a required `userId: string` (R10). An unknown user returns `NOT_FOUND`. Behavior
changes are listed per command; everything else is as in specs 3–5.

| Command | Input change | Behavior change |
|---|---|---|
| `create_product_batch` (product and batch with a starting quantity) | `ProductBatchInput.userId` | batch inserted with 0, then a `starting_quantity` movement |
| `update_product_batch` | `ProductBatchInput.userId`, `ProductBatchInput.note?: string \| null` | a quantity change saves one `stock_correction` with the note; dates-only edits save none. Admin-only while the batch has an open issue |
| `delete_product_batch` | `userId` argument | unchanged rule; the database also refuses (`BATCH_IN_USE`) |
| `create_purchase`, `update_purchase_with_items` | already have `userId` | movements per batch (net on edit); the paid amount becomes the first payment (create) or a `correction` for the difference (edit) |
| `update_purchase` (Update Payment) | `PurchasePaymentInput.userId` | saves a `payment`; amount checked in Rust: `0.01 ≤ amount ≤ remaining`, at most 2 decimals |
| `delete_purchase` | `userId` argument | adds `purchase_deleted` movements; still refused with `PURCHASE_STOCK_SOLD` when stock was sold |
| `create_sale`, `update_sale_with_items` | already have `userId` | as for purchases; allocation unchanged (R2) |
| `update_sale` (Update Payment) | `SalePaymentInput.userId` | as for purchases |
| `delete_sale` | `userId` argument | adds `sale_deleted` movements |

Edits to a sale or purchase with an open `paid_out_of_range` or `rounded` issue are admin-only.

## New commands

### `get_batch_history(batchId: string) -> BatchMovement[]`

Newest first.

```ts
type BatchMovement = {
  id: string;
  createdAt: string;            // ISO-8601
  type: MovementType;           // 'starting_quantity' | 'purchase_received' | … | 'opening_balance'
  change: number;               // signed whole number
  resultingQuantity: number;    // running total after this movement
  userName: string | null;
  note: string | null;
  saleId: string | null;        // set only while the sale still exists (LEFT JOIN); null after deletion
  purchaseId: string | null;    // same for purchases
  reference: string | null;     // "<YYYY-MM-DD> · <name> · #<8 chars>", shown when the link is gone
  beforeUpgrade: boolean;
};
```

### `get_sale_payments(saleId: string) -> PaymentRecord[]` and `get_purchase_payments(purchaseId: string) -> PaymentRecord[]`

Newest first.

```ts
type PaymentRecord = {
  id: string;
  createdAt: string;
  amount: number;               // amountCents / 100, may be negative for corrections
  kind: 'payment' | 'correction' | 'before_upgrade';
  userName: string | null;
};
```

### `list_data_issues(inventoryId: string, userId: string) -> DataIssue[]`

Admin only (`NOT_ADMIN`). Open issues first, then the 50 most recently resolved.

```ts
type DataIssue = {
  id: string;
  kind: 'negative_stock' | 'paid_out_of_range' | 'rounded' | 'mismatch';
  batchId: string | null;
  saleId: string | null;
  purchaseId: string | null;
  label: string;                // product + batch dates, or sale/purchase reference
  detail: string | null;
  detectedAt: string;
  resolvedAt: string | null;
};
```

### `acknowledge_data_issue(id: string, userId: string) -> DataIssue`

Admin only. Allowed for `rounded` and `mismatch`; other kinds return `ISSUE_NOT_ACKNOWLEDGEABLE`
(they close only through a correction).

### List rows

The existing paged rows for products (batches), sales and purchases gain `hasIssue: boolean`, used for
the warning badge. No other list field changes.

## New error codes

All are expected outcomes (`is_reported() == false`) and get `en` and `ar` messages.

| Code | When |
|---|---|
| `PRODUCT_IN_USE` | a product used on a sale or purchase would be deleted |
| `PAID_EXCEEDS_TOTAL` | an edit leaves paid above the new total (FR-023) |
| `PAID_BELOW_ZERO` | an edit sets paid below 0 |
| `INVALID_PAYMENT_AMOUNT` | a payment ≤ 0, above remaining, not finite, or with more than 2 decimals |
| `ISSUE_NOT_ACKNOWLEDGEABLE` | acknowledging a kind that must be fixed by a correction |

Reused: `INSUFFICIENT_STOCK` (also mapped from the `NEGATIVE_STOCK` trigger), `BATCH_IN_USE`,
`NOT_ADMIN`, `NOT_FOUND`, `PURCHASE_STOCK_SOLD`. The upgrade's failure keeps the existing startup
code `DB_MIGRATION_FAILED` and its translated dialog.
