# Contract: Purchase Commands (004)

This contract adds 7 commands to spec 1's
[contract](../../001-tauri-foundation/contracts/ipc-commands.md) and follows its conventions:

- Adapter methods keep the old `window.electronAPI` names and arguments (FR-001).
- Each resolves `IpcResponse<T>` with `T` as listed below.
- A failure rejects with `BackendError { code, message, detail? }` (`detail` is new, R6).
- Dates cross as ISO-8601 strings (`toISOString` form); the services turn them into `Date`.
- Every input type is closed: unknown fields are rejected (`deny_unknown_fields`).

Each command is registered in three places (`collect_commands!`, `AppManifest` in `build.rs`,
`allow-<command>` in `capabilities/main.json`); `tests/commands_acl.rs` checks that.

## Shapes

```ts
type Purchase = {
  id: string; userId: string; providerId: string; inventoryId: string;
  paidAmount: number; discount: number;
  date: string; payDueDate: string; createdAt: string; updatedAt: string;
};

type PurchaseStatus = 'paid' | 'partial';

type PurchaseRow = Purchase & {          // one row of the Purchases page
  purchasedBy: string;                   // "firstname lastname"
  providerName: string;                  // '' if the provider row is missing
  itemsCount: number;
  totalCost: number;                     // Σ unitPrice × quantity, 0 with no items
  remainingCost: number;                 // totalCost − discount − paidAmount
  status: PurchaseStatus;                // paid when remainingCost < 0.005
};

type DayRange = { from: string; to: string };   // ISO instants: local startOfDay / endOfDay (spec 3)

type PurchaseListParams = {
  page: number;                          // ≥ 1
  sort?: 'date' | 'payDueDate' | 'paidAmount' | 'discount' | 'createdAt'
       | 'providerName' | 'purchasedBy' | 'itemsCount' | 'totalCost' | 'remainingCost' | null;
  direction?: 'asc' | 'desc' | null;     // ignored without sort
  filter: {
    date?: DayRange | null;
    providerName?: string | null;        // "contains"
    itemsCount?: number | null;          // integer, exact
    totalCost?: number | null;           // ±0.005
    paidAmount?: number | null;          // ±0.005
    remainingCost?: number | null;       // ±0.005
    status?: PurchaseStatus | null;
  };
};

type PurchaseLineInput = {
  id?: string | null;                    // existing product id; absent/empty = new product
  name?: string | null;                  // new product; blank → "Unnamed Product"
  isExpirable?: boolean | null;          // new product default true; existing: change only if set
  quantity: number;                      // integer
  unitPrice: number;
  productionDate?: string | null;        // ISO
  expirationDate?: string | null;        // ISO
};

type PurchaseInput = {                   // create and edit
  userId: string;
  paidAmount: number;
  discount?: number | null;              // default 0
  date: string; payDueDate: string;      // ISO
  providerId?: string | null;            // existing provider; absent/empty = new provider
  providerName?: string | null;
  providerPhone?: string | null;         // trimmed; blank = no phone (spec 2)
  providerAddress?: string | null;
  products: PurchaseLineInput[];
};

type PurchasePaymentInput = {            // updatePurchase
  amount: number;                        // added to paidAmount (D7)
  payDueDate: string;                    // ISO
};

type PurchaseItemRow = {                 // { ...product, ...batch, ...item }, nested objects dropped
  id: string;                            // item id
  purchaseId: string; productId: string; batchId: string;
  quantity: number; unitPrice: number;   // item's
  name: string; description: string | null; isExpirable: boolean; inventoryId: string;
  updatedAt: string;                     // product's
  productionDate: string | null; expirationDate: string | null;
  createdAt: string;                     // batch's
};

type ProviderPurchase = {
  id: string; date: string; payDueDate: string;
  totalCost: number; paidAmount: number; remainingCost: number; status: PurchaseStatus;
  items: { name: string; quantity: number }[];
};

type Page<T> = { data: T[]; total: number };
```

## Commands

| Adapter method | Command | Input | Result |
|----------------|---------|-------|--------|
| `getAllPurchasesPaginated(inventoryId, params)` | `get_purchases_paginated` | `inventoryId`, `PurchaseListParams` | `Page<PurchaseRow>` |
| `createPurchase(inventoryId, body)` | `create_purchase` | `inventoryId`, `PurchaseInput` | `Purchase` |
| `updatePurchaseWithItems(inventoryId, id, body)` | `update_purchase_with_items` | `inventoryId`, `id`, `PurchaseInput` | `Purchase` |
| `updatePurchase(id, payment)` | `update_purchase` | `id`, `PurchasePaymentInput` | `Purchase` |
| `deletePurchase(id)` | `delete_purchase` | `id` | `Purchase` (the deleted row) |
| `getAllPurchaseItems(purchaseId)` | `get_purchase_items` | `purchaseId` | `PurchaseItemRow[]` |
| `getPurchasesByProviderId(inventoryId, providerId)` | `get_provider_purchases` | `inventoryId`, `providerId` | `ProviderPurchase[]` |

`getAllPurchases` and `getPurchaseById` keep rejecting with `NOT_IMPLEMENTED` (FR-014).

## Ordering

- Paged list: research R1 (parity shapes, no tie-break) and `rowid ASC` tie-break for `totalCost` and
  `remainingCost`. No sort → `id ASC`.
- Items: the order of `PurchaseItem WHERE purchaseId = ?` without `ORDER BY` (insertion order).
- Provider purchases: `date DESC`, no tie-break; items in the order of the `purchaseId IN (…)` read.

## Errors

| Code | Commands | detail |
|------|----------|--------|
| `PROVIDER_NOT_IN_INVENTORY` | create, edit | — |
| `PRODUCT_NOT_IN_INVENTORY` | create, edit | — |
| `PURCHASE_NOT_IN_INVENTORY` | edit | — |
| `PHONE_CONFLICT` | create, edit (new provider) | — |
| `INSUFFICIENT_STOCK` | edit | `"<productId>:<floor>"` |
| `PURCHASE_STOCK_SOLD` | delete | — |
| `NOT_FOUND` | create (missing user or inventory), payment, delete | — |
| `DB_BUSY`, `DATABASE`, `INTERNAL` | all (spec 1) | — |

A malformed input (unknown field, non-integer quantity, bad date) is `INTERNAL`, as in spec 3.
