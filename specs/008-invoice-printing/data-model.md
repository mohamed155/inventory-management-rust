# Data Model: Invoice printing

No table, column or migration changes. Everything here is a read-only view built in memory from
data the app already loads. The one IPC change is a new read-only field on the purchase list row
(R7).

## Inputs (existing)

| Source | Fields used |
|--------|-------------|
| `SaleRow` (sales list) | `id`, `customerName`, `date`, `payDueDate`, `status`, `soldBy`, `gross`, `discount`, `totalCost`, `paidAmount`, `remainingCost` |
| `PurchaseRow` (purchases list) | `id`, `providerName`, `date`, `payDueDate`, `status`, `purchasedBy`, `totalCost`, `discount`, **`netTotal` (new)**, `paidAmount`, `remainingCost` |
| `SaleItemRow` / `PurchaseItemRow` | `id`, `productId`, `name`, `quantity`, `unitPrice` |
| Settings store | `dateFormat`, `currency` |
| i18next | current language (`en` / `ar`), translations |

### `PurchaseRow.netTotal` (new IPC field)

- Type `number` (f64), never null.
- Value: `totalCost − discount`. It is computed by the backend in the same derived-SQL family as
  `remainingCost`; the frontend never computes it.
- Ordinary values, including 0. No new sort or filter column.

## Invoice (view model, `src/lib/invoice.ts`)

A plain object produced by `buildInvoice(record, items, settings, t)`. Both the dialog and the
print root render it. Every display string is final: no component formats a value itself.

| Field | Type | Rule |
|-------|------|------|
| `kind` | `'sale' \| 'purchase'` | from the record |
| `title` | string | `t('Sale Details')` / `t('Purchase Details')` |
| `counterpartLabel` | string | `t('Customer')` / `t('Provider')` |
| `counterpartName` | string | `customerName` / `providerName`, as plain text |
| `date` | string | `formatDate(date, dateFormat)` |
| `payDueDate` | string | `formatDate(payDueDate, dateFormat)`; empty when missing |
| `statusLabel` | string | `t('Paid')` / `t('Partial')` from the backend `status` |
| `createdBy` | string | `soldBy` / `purchasedBy`, never the signed-in user (FR-013) |
| `lines` | `InvoiceLine[]` | see below |
| `total` | string | sale: `gross`; purchase: `totalCost`; formatted as an amount |
| `discount` | string \| null | an amount when `discount > 0`, otherwise `null` (hides both rows) |
| `totalAfterDiscount` | string \| null | sale: `totalCost`; purchase: `netTotal`; `null` when there is no discount |
| `paid` | string | `paidAmount`, formatted |
| `remaining` | string | `remainingCost`, formatted |
| `dir` | `'ltr' \| 'rtl'` | `rtl` when the language is `ar` |
| `runningHeader` | string | `title · counterpartName · date` for pages after the first |

**Amount format** (FR-015, clarification 1): `(value ?? 0).toFixed(2) + ' ' + t(currency)`. This
is for display only.

## InvoiceLine

| Field | Type | Rule |
|-------|------|------|
| `key` | string | a stable React key: the first item `id` in the group |
| `name` | string | product name, plain text |
| `quantity` | number | a sum over the group; shown as stored |
| `unitPrice` | string | formatted amount (`null` shows as 0) |
| `lineTotal` | string | `quantity × (unitPrice ?? 0)`, formatted |

### Grouping rules (FR-016, clarification 2)

- **Sale**: items with the same `productId` and the same `unitPrice` (strict equality, with
  `null` equal only to `null`) become one line, with their quantities added. A line appears where
  its first item appeared; the order is otherwise unchanged.
- **Purchase**: no grouping. One line per item, in the backend's order.

## Print request state (`src/lib/print.ts`)

| State | Meaning | Transition |
|-------|---------|------------|
| `idle` | no print running | `printInvoice()` → `printing` |
| `printing` | a print dialog is open or opening; more calls return `{ ok: false, reason: 'busy' }` without printing | `window.print()` returns **or** `afterprint` fires → `idle` |
| (failure) | `window.print` missing or throws | → `idle`, result `{ ok: false, reason: 'failed' }` |
