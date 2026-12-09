# Contract: Product and Batch Commands (003)

This contract adds 6 commands to spec 1's
[contract](../../001-tauri-foundation/contracts/ipc-commands.md) and follows its conventions:

- Adapter methods keep the old `window.electronAPI` names and signatures (FR-020).
- Each resolves `IpcResponse<T>` with `T` as listed below.
- A failure rejects with `BackendError { code, message }`.
- Dates cross as ISO-8601 strings (`toISOString` form); the services turn them into `Date`.

Each command is registered in three places (`collect_commands!`, `AppManifest` in `build.rs`,
`allow-<command>` in `capabilities/main.json`); `tests/commands_acl.rs` checks that.

## Shapes

```ts
type Product = {
  id: string; name: string; description: string | null; unitPrice: number;
  isExpirable: boolean; inventoryId: string; createdAt: string; updatedAt: string;
};
type ProductBatch = {
  id: string; productId: string; productionDate: string | null; expirationDate: string | null;
  quantity: number; createdAt: string;
};

type StockRow = {                       // one row of the Inventory page (data-model "Stock row")
  id: string; productId: string;        // id = batch id
  name: string; description: string | null; unitPrice: number; isExpirable: boolean;
  inventoryId: string; updatedAt: string;
  quantity: number; productionDate: string | null; expirationDate: string | null; createdAt: string;
  totalQuantity: number;
};

type ProductPick = { id: string; name: string; isExpirable: boolean };
type BatchWithProduct = ProductBatch & { product: Product };

type DayRange = { from: string; to: string };   // ISO instants: local startOfDay / endOfDay

type ProductBatchListParams = {         // closed: unknown fields are rejected
  page: number;                          // ≥ 1
  sort?: 'name' | 'description' | 'quantity' | 'productionDate' | 'expirationDate' | 'createdAt' | null;
  direction?: 'asc' | 'desc' | null;     // ignored without sort
  filter: {
    name?: string | null; description?: string | null;   // "contains"
    quantity?: number | null;                             // exact
    productionDate?: DayRange | null; expirationDate?: DayRange | null;
  };
};

type ProductBatchInput = {              // closed; create and update
  id?: string | null;                   // used only when productId is set (create)
  productId?: string | null;            // create: existing product; update: required
  name?: string | null; description?: string | null; unitPrice?: number | null;
  isExpirable?: boolean | null;         // null/absent = leave unchanged (default true on new product)
  quantity: number;                     // integer
  productionDate?: string | null; expirationDate?: string | null;
};

type Page<T> = { data: T[]; total: number };
```

## Commands

| Adapter method (unchanged signature) | Command | Ok result | Error codes |
|--------------------------------------|---------|-----------|-------------|
| `getAllProductBatchesPaginated(inventoryId, params)` | `get_product_batches_paginated(inventory_id, params: ProductBatchListParams)` | `Page<StockRow>` | `INTERNAL` (page < 1, bad date), `DATABASE` |
| `getAllProductBatches(inventoryId)` | `get_product_batches(inventory_id)` | `BatchWithProduct[]` | `DATABASE` |
| `getAllProducts(inventoryId)` | `get_products(inventory_id)` | `ProductPick[]` | `DATABASE` |
| `createProductBatch(inventoryId, productBatch)` | `create_product_batch(inventory_id, input: ProductBatchInput)` | `ProductBatch` | `PRODUCT_NOT_IN_INVENTORY`, `NOT_FOUND` (inventory), `INTERNAL` (no name for a new product, bad date), `DATABASE` |
| `updateProductBatch(id, productBatch)` | `update_product_batch(id, input: ProductBatchInput)` | `ProductBatch` | `NOT_FOUND` (batch or product), `INTERNAL` (no productId), `DATABASE` |
| `deleteProductBatch(id)` | `delete_product_batch(id)` | `ProductBatch` (the deleted row) | `BATCH_IN_USE`, `NOT_FOUND`, `DATABASE` |

`DB_BUSY` can come from any command, as in spec 1. `getAllProductsPaginated`, `getProductById`,
`createProduct`, `updateProduct`, `deleteProduct` and `getProductBatchById` stay
`rejectNotImplemented` (FR-021).

## Services mapping (`src/services/products.ts`)

The page keeps calling `getAllProductBatchesPaginated(DataParams)` with its current filter object.
The service builds the closed params:

- `sort` = `orderProperty` when allowed; otherwise none. `direction` = `orderDirection`.
- `filter.name` / `filter.description` = `filter.product.<col>.contains` when present and not empty.
- `filter.quantity` = `filter.quantity.equals` when it is a whole number. Any other non-empty value
  (`1.5`, `NaN`) makes the service return `{ data: [], total: 0 }` without calling the backend
  (research P7a, spec D1).
- `filter.productionDate` / `filter.expirationDate` = `{ from: gte.toISOString(), to: lte.toISOString() }`
  (the page already computes `gte`/`lte` with `startOfDay`/`endOfDay` in local time).

`createProductBatch`/`updateProductBatch` pick only the `ProductBatchInput` keys, drop an empty
`productId` or `id`, and send dates as ISO strings. Rust re-writes each `DayRange` bound and each input
date as storage-format text (`…+00:00`), never as `Z` text, so a batch at exactly local midnight still
matches (research P3). Results are hydrated: `productionDate`, `expirationDate`, `createdAt`, `updatedAt` (and
the nested `product` dates in the batch picker) become `Date`; `null` stays `null`.

## New error codes

| Code | en | ar | Shown by |
|------|----|----|----------|
| `PRODUCT_NOT_IN_INVENTORY` | Product not found in this inventory | المنتج غير موجود في هذا المخزن | Inventory page toast after save |
| `BATCH_IN_USE` | Cannot delete a batch used by purchases or sales | لا يمكن حذف دفعة مستخدمة في مشتريات أو مبيعات | Inventory page toast after delete (D5) |

`NOT_FOUND` reuses "Record not found" (spec 1).
