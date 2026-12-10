# Contract: Sale Commands (005)

This contract adds 7 commands to spec 1's
[contract](../../001-tauri-foundation/contracts/ipc-commands.md) and follows its conventions and
spec 4's additions:

- Adapter methods keep the old `window.electronAPI` names and arguments (FR-001).
- Each resolves `IpcResponse<T>` with `T` as listed below.
- A failure rejects with `BackendError { code, message, detail? }`.
- Dates cross as ISO-8601 strings; the services turn them into `Date`.
- Every input type is closed: unknown fields are rejected (`deny_unknown_fields`).

Each command is registered in three places (`collect_commands!`, `AppManifest` in `build.rs`,
`allow-<command>` in `capabilities/main.json`); `tests/commands_acl.rs` checks that.

## Shapes

```ts
type Sale = {
  id: string; userId: string; customerId: string; inventoryId: string;
  paidAmount: number; discount: number;
  date: string; payDueDate: string; createdAt: string; updatedAt: string;
};

type SaleStatus = 'paid' | 'partial';

type SaleRow = Sale & {                  // one row of the Sales page
  soldBy: string;                        // "firstname lastname"
  customerName: string;                  // "firstname lastname"; '' if the customer row is missing
  itemsCount: number;
  gross: number;                         // Σ unitPrice × quantity, 0 with no items
  totalCost: number;                     // gross − discount  ("Total")
  remainingCost: number;                 // gross − discount − paidAmount
  status: SaleStatus;                    // paid when remainingCost < 0.005
};

type DayRange = { from: string; to: string };   // local startOfDay / endOfDay as ISO instants

type SaleListParams = {
  page: number;                          // ≥ 1
  sort?: 'date' | 'payDueDate' | 'paidAmount' | 'discount' | 'createdAt'
       | 'customerName' | 'soldBy' | 'itemsCount' | 'totalCost' | 'remainingCost' | null;
  direction?: 'asc' | 'desc' | null;     // ignored without sort
  filter: {
    date?: DayRange | null;
    customerName?: string | null;        // "contains" on first or last name
    itemsCount?: number | null;          // integer, exact
    totalCost?: number | null;           // ±0.005, after discount
    paidAmount?: number | null;          // ±0.005
    remainingCost?: number | null;       // ±0.005
    status?: SaleStatus | null;
  };
};

type SaleLineInput = {
  id: string;                            // existing product id
  quantity: number;                      // integer
  unitPrice: number;
};                                       // no batchId: allocation is automatic (D8)

type SaleInput = {                       // create and edit
  userId: string;
  paidAmount: number;
  discount?: number | null;              // default 0
  date: string; payDueDate: string;      // ISO
  customerId?: string | null;            // existing customer; absent/empty = new customer
  customerFirstname?: string | null;
  customerLastname?: string | null;
  customerPhone?: string | null;         // trimmed; blank = no phone (spec 2)
  customerAddress?: string | null;
  products: SaleLineInput[];
};

type SalePaymentInput = {                // updateSale
  amount: number;                        // added to paidAmount (D7)
  payDueDate: string;                    // ISO
};

type SaleItemRow = {                     // { ...product, ...batch, ...item }, nested objects dropped
  id: string;                            // item id
  saleId: string; productId: string; batchId: string;
  quantity: number; unitPrice: number;   // item's
  name: string; description: string | null; isExpirable: boolean; inventoryId: string;
  updatedAt: string;                     // product's
  productionDate: string | null; expirationDate: string | null;
  createdAt: string;                     // batch's
};

type CustomerSale = {
  id: string; date: string; payDueDate: string;
  totalCost: number; paidAmount: number; remainingCost: number; status: SaleStatus;
  items: { name: string; quantity: number }[];
};

type Page<T> = { data: T[]; total: number };
```

## Commands

| Adapter method | Command | Input | Result |
|----------------|---------|-------|--------|
| `getAllSalesPaginated(inventoryId, params)` | `get_sales_paginated` | `inventoryId`, `SaleListParams` | `Page<SaleRow>` |
| `createSale(inventoryId, body)` | `create_sale` | `inventoryId`, `SaleInput` | `Sale` |
| `updateSaleWithItems(inventoryId, id, body)` | `update_sale_with_items` | `inventoryId`, `id`, `SaleInput` | `Sale` |
| `updateSale(id, payment)` | `update_sale` | `id`, `SalePaymentInput` | `Sale` |
| `deleteSale(id)` | `delete_sale` | `id` | `Sale` (the deleted row) |
| `getAllSaleItems(saleId)` | `get_sale_items` | `saleId` | `SaleItemRow[]` |
| `getSalesByCustomerId(inventoryId, customerId)` | `get_customer_sales` | `inventoryId`, `customerId` | `CustomerSale[]` |

`getAllSales` and `getSaleById` keep rejecting with `NOT_IMPLEMENTED` (FR-013).

## Ordering

- Paged list: research R1 (parity shapes, no tie-break) and `rowid ASC` tie-break for `totalCost` and
  `remainingCost`. No sort → `id ASC`.
- Allocation: data-model.md (stored-text order, as today).
- Items: the order of `SaleItem WHERE saleId = ?` without `ORDER BY` (insertion order).
- Customer sales: `date DESC`, no tie-break; items in the order of the `saleId IN (…)` read.

## Errors

| Code | Commands | detail |
|------|----------|--------|
| `CUSTOMER_NOT_IN_INVENTORY` | create, edit | — |
| `PRODUCT_NOT_IN_INVENTORY` | create, edit | — |
| `SALE_NOT_IN_INVENTORY` | edit | — |
| `PHONE_CONFLICT` | create, edit (new customer) | — |
| `INSUFFICIENT_STOCK` | create, edit | `"<productId>:<available>"` |
| `NOT_FOUND` | create (missing user or inventory), payment, delete | — |
| `DB_BUSY`, `DATABASE`, `INTERNAL` | all (spec 1) | — |

## Screen-side limits (not commands)

- Payment dialog (both modules): amount ≥ 0.01 and ≤ current remaining + 0.005. The 0.005 is the
  cent tolerance (FR-006): a remaining shown as 0.50 may be stored as 0.4999…, and FR-014's "at most
  the current remaining" is read at cent precision.

A malformed input (unknown field, `batchId` on a line, non-integer quantity, bad date) is `INTERNAL`,
as in specs 3–4.
