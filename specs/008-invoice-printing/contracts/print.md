# Contract: printing and the invoice view

## 1. `printInvoice` — the single print entry point (FR-005)

File: `src/lib/print.ts`. It replaces `src/util/print.ts`, which is deleted.

```ts
type PrintResult =
  | { ok: true }
  | { ok: false; reason: 'busy' }     // a print is already running; do nothing, no message
  | { ok: false; reason: 'failed' };  // printing could not start; caller shows an error

function printInvoice(): Promise<PrintResult>;
```

- **Precondition**: the print root (§2) is mounted and holds the invoice to print.
- It calls `window.print()` on the main window. It never opens a window (FR-008) and never
  changes data (FR-004).
- At most one print runs at a time. While one is running, every other call resolves to
  `busy` (FR-009). The flag is cleared on `afterprint`, or 300 ms after `window.print()`
  returns, whichever comes first, never synchronously (research R8).
- It resolves `failed` when `window.print` is missing or throws. It never throws itself.
- **Mobile seam**: spec 009 replaces only this function's body. Callers and the invoice
  components stay unchanged.

## 2. Print root and stylesheet

- `<InvoicePrintRoot invoice={…} />` renders `<InvoiceDocument>` through a React portal into
  `<div id="invoice-print-root" dir lang>`, a direct child of `<body>`. It is mounted only while
  the invoice dialog is open.
- `src/styles/print.css`, imported once from `src/index.css`:
  - `@media screen`: `#invoice-print-root { display: none }`.
  - `@media print`: every `body > *` except `#invoice-print-root` is `display: none`. The print
    root is shown with fixed black-on-white colors (FR-012, FR-020).
  - `@media print` also sets `html, body { height: auto !important; overflow: visible !important }`
    and gives the print root no height or overflow limits, so long invoices flow onto more pages
    (research R2).
  - It sets A4 portrait, the repeating `<thead>`, `break-inside: avoid` on rows and the totals,
    and wrapping user text (FR-019).
- **Page-margin strings** ("Page N of M" and the running line) are written by the print root
  into its own `<style>` element's `textContent`. Every value goes through `cssString()`, which
  escapes `\`, `"` and line breaks and adds quotes. User values are also wrapped in U+2068 and
  U+2069 isolate marks. `innerHTML` is never used (FR-002, FR-018).

## 3. `InvoiceDocument` — the shared rendering (FR-001)

- Props: `{ invoice: Invoice }` (see [data-model.md](../data-model.md)).
- It renders, in this order: the counterpart name, date, payment due date, status and created by;
  then the products table (Product, Quantity, Unit Price, Total); then the total, discount and
  total after discount (only when not `null`), paid and remaining.
- The title is rendered by the dialog header on screen, and as the first heading in the print
  root.
- User text (names) is wrapped in `<bdi>` and rendered as React text only.
- It contains no buttons and no formatting logic. It only places the strings it is given.

## 4. Invoice dialog behavior

| Items query | Print button | Extra UI |
|-------------|--------------|----------|
| pending | disabled | — |
| error | disabled | translated `invoice.loadFailed` text + **Retry** button (`refetch`) |
| success | enabled | — |

On click:
1. Set the dialog's `printing` state; the button is disabled while it is set.
2. Wait one animation frame.
3. If the dialog is still open, call `printInvoice()`; otherwise do nothing.
4. Clear `printing` when it resolves.
- `failed`: `toast.error(t('print.failed'))` plus `reportPrintFailure()`.
- `busy`: ignored.
- `ok`: nothing. The dialog stays open on the same invoice.

## 5. Error report

`reportPrintFailure()` in `src/lib/error-reporting.ts` captures
`new Error('print failed')` with tag `error_code: 'PRINT_START_FAILED'`. The existing allowlist
`beforeSend` already strips the message and keeps only the code, release, OS and stack (FR-007).

## 6. New translation keys (FR-006), in both `en` and `ar`

`print.failed`, `invoice.loadFailed`, `Retry` (not present today), and the three parts of the
page string used in the CSS `content` value: `print.pagePrefix` ("Page "), `print.pageMiddle`
(" of ") and `print.pageSuffix` ("" in English). Arabic fills the same three parts. `i18n-keys.test.ts` already checks that both languages have the same keys.

## 7. IPC change

`PurchaseRow` gains `netTotal: number` (see data-model). It is generated into
`src/lib/bindings.ts` by the bindings test. No new command; the ACL and capabilities are
unchanged.
