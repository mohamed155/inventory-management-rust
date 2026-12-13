# Research: Invoice printing

All findings below were checked against the code on branch `008-invoice-printing` and the crate
sources in the local Cargo registry (`tauri` 2.13.0, `wry` 0.58.2). There are no open
NEEDS CLARIFICATION items.

## R1. How printing starts in the Windows app

- **Decision**: print the main window with the standard `window.print()`, called from one
  frontend function (`src/lib/print.ts`, see [contracts/print.md](./contracts/print.md)).
- **Rationale**:
  - Tauri's own `Webview::print()` on Windows is exactly this: `wry` 0.58.2
    (`src/webview2/mod.rs:1932`) runs `self.eval("window.print()")`. Calling it from Rust adds
    an IPC round trip, a new command and an ACL entry for no gain.
  - WebView2 opens its print dialog, which lists the installed printers, including
    "Microsoft Print to PDF", and offers "Save as PDF". "Save as PDF" also works when no printer
    is installed, which covers the spec's no-printer case (US1 scenario 8).
  - It needs no new window, so it does not depend on window permissions (FR-008). It works
    offline and needs nothing installed (FR-003).
  - The function is the single replaceable seam that FR-005 asks for. The mobile spec swaps its
    body for the phone's print or share screen.
- **Alternatives considered**:
  - *Keep `window.open` and write HTML into it (today's `src/util/print.ts`)*: rejected. It
    fails silently when the window is blocked, and it builds HTML from strings (FR-002 risk).
  - *WebView2 `ShowPrintUI` with the system dialog through `webview2-com`*: rejected. It needs
    `unsafe` COM calls, which Principle V forbids without a strong reason, and the WebView2 dialog
    already meets the spec.
  - *Rust-side PDF generation*: rejected. It adds a heavy dependency (Principle VIII) and
    duplicates the invoice layout, which breaks FR-001.
  - *Hidden `<iframe>` with its own document*: rejected. It needs the invoice serialized to an
    HTML string or React rendered into a second document with copied styles. That gives two
    renderings that can drift (FR-001).

## R2. Printing only the invoice

- **Decision**: while the invoice dialog is open, the same `InvoiceDocument` component is also
  rendered into a print root (`<div id="invoice-print-root">`), a React portal that is a direct
  child of `<body>`. A print stylesheet hides every other child of `<body>` (the app root, the
  dialog portal and toasts) and shows only the print root. On screen the print root is
  `display: none`.
- **Height and scroll reset**: the app layout uses `overflow-hidden` containers
  (`src/layout.tsx`), and the dialog's scroll lock sets `overflow: hidden !important` on `<body>`
  while it is open. Chromium can print such a page as one clipped page. So under `@media print`,
  `html, body { height: auto !important; overflow: visible !important }`, and the print root is
  static, with no height or overflow limits.
- **Rationale**: the dialog and the paper use one component with one view model, so they cannot
  show different values (FR-001). Hiding everything else is pure CSS, so the sidebar, window
  frame, dialog frame and buttons can never reach the paper (FR-012). React renders all text as
  text nodes, so user text is never parsed as markup (FR-002).
- **Alternatives considered**: printing the dialog's own DOM node. Rejected, because the dialog
  is inside a scrolling, centered, height-limited container. Undoing all of that in print CSS is
  fragile, and the dialog's buttons would need hiding one by one.

## R3. Light printing in dark mode

- **Decision**: the print root uses fixed colors (black text, white background, grey borders)
  in `src/styles/print.css`, not the theme variables. Paid and remaining amounts keep their
  label text, so they never depend on color (black-and-white printers).
- **Rationale**: the theme variables change under `.dark`. Fixed colors make the paper the same
  in both themes (FR-020).

## R4. Pages: A4, repeated header, no split rows, page numbers

- **Decision**: in `src/styles/print.css`:
  - `@page { size: A4 portrait; margin: … }`;
  - the products table uses a real `<thead>`, which Chromium repeats on each page;
  - `tr { break-inside: avoid }`, and the totals block has `break-inside: avoid`;
  - user text cells use `overflow-wrap: anywhere`, and the table uses `table-layout: fixed` with
    set column widths, so long names wrap and no column is cut off.
- **Page number and running line** (clarification 3): CSS page-margin boxes:
  - `@page { @bottom-center { content: <"Page "> counter(page) <" of "> counter(pages) } }`;
  - `@page { @top-center { content: <title · name · date> } }`, with
    `@page :first { @top-center { content: none } }`.

  The strings are translated, and the name is user text. They are written into a `<style>`
  element's `textContent` (never `innerHTML`). Each value goes through a small CSS string
  escaper, `cssString()` in `src/lib/invoice.ts`: it escapes `\`, `"` and line breaks (as
  `\a `) and wraps the result in quotes. So a quote, backslash or `</style>` in a name stays
  literal text (FR-002). `CSS.escape` is not used, because it is meant for identifiers.
  `<bdi>` cannot be used inside a CSS `content` string. Instead each user value is wrapped in
  Unicode isolate marks, U+2068 (first-strong isolate) and U+2069 (pop isolate), so mixed
  Arabic/English text keeps its order in the running line (FR-018).
- **Rationale**: WebView2 is the evergreen Chromium engine. Chromium supports page-margin boxes
  and `counter(pages)` since version 131 (late 2024). This is the only way to get "Page N of M"
  and a header that skips the first page without measuring pages in script.
- **Risk and fallback**: margin-box support MUST be confirmed on a real Windows 10 and Windows 11
  machine (quickstart §4). If a machine's WebView2 lacks it, the invoice still prints correctly,
  only without page numbers and the running line. Nothing else depends on them.
- **Alternatives considered**: computing page breaks in script. Rejected: it depends on the
  printer's margins and fonts, which the page cannot know.

## R5. Arabic, English and mixed text

- **Decision**: the print root gets `dir` and `lang` from the current i18next language (`rtl`
  for `ar`). Tables use logical alignment (`text-align: start`). Every user-entered value
  (names, product names) is wrapped in `<bdi>`, so an Arabic name with English words or digits
  keeps its own order inside either page direction. The page-margin strings get the same
  direction through `@page` inheriting the root's `direction`.
- **Rationale**: this meets FR-018 and Principle VII with no fonts to ship. The browser's own
  text shaping joins Arabic letters, and Windows always has Arabic-capable fonts (Segoe UI,
  Tahoma).

## R6. Invoice view model and formatting

- **Decision**: one pure function, `buildInvoice(record, items, settings, t)`, in
  `src/lib/invoice.ts` ([data-model.md](./data-model.md)). It returns everything both renderings
  show, already formatted:
  - **Dates**: the existing `formatDate(date, settings.dateFormat)` (`src/lib/format-date.ts`),
    used by the Sales and Purchases lists.
  - **Amounts**: `value.toFixed(2)` plus the translated currency (`t(settings.currency)`). This is
    the rounding the sale and purchase forms use (`sale-dialog.tsx:532`,
    `purchase-dialog.tsx:642`) and the currency style of the lists (clarification 1). Display
    only; nothing is written back.
  - **Created By**: `soldBy` / `purchasedBy` from the list row. The backend already fills these
    with the recording user's name (`src-tauri/src/sales/list.rs:380`). The signed-in user is no
    longer read.
  - **Grouping**: sale items are merged by `(productId, unitPrice)`, keeping the first
    appearance's order and adding quantities. Purchase items are never merged (clarification 2).
  - **Line total**: `quantity × unitPrice` per displayed line, then rounded for display. A
    missing unit price shows as 0, as today.
- **Rationale**: a single pure function is easy to unit-test for SC-004, and it guarantees FR-001.

## R7. Totals come from the backend (FR-017)

- **Finding**: the sale row already returns `gross` (before discount), `discount`, `totalCost`
  (after discount), `paidAmount`, `remainingCost` and `status`. The purchase row returns
  `totalCost` (before discount), `discount`, `paidAmount`, `remainingCost` and `status`, but no
  total after discount. Today's dialog computes it as `totalCost - discount`
  (`invoice-dialog.tsx:71`), which FR-017 forbids.
- **Decision**: add `netTotal: number` to the purchase list row (`PurchaseRow` in
  `src-tauri/src/purchases/`). It is computed in the same SQL expression family as
  `remaining_cost` (`COALESCE(a.totalCost, 0) - p.discount`) and exposed through the generated
  bindings. No schema change; only the IPC contract grows one field (Principle IV). A Rust
  parity test checks it against the purchases golden fixture (`totalCost - discount` per
  purchase).
- **Data path**: `hydratePurchase` (`src/services/purchases.ts:83`) copies every row field, so
  `netTotal` reaches the dialog once `PurchasesListResult` declares it. `printContent` is used
  only by `invoice-dialog.tsx`, so `src/util/print.ts` can be deleted.
- **Scope note**: this is a small change to spec 004's IPC contract: one read-only field, with no
  database or command change.
- **Alternatives considered**: computing it in the invoice. Rejected by FR-017. Showing only the
  pre-discount total. Rejected, because it changes the invoice's content order and the spec keeps
  it.

## R8. Loading, retry, single print, errors

- **Decision**:
  - The items query's `isPending`, `isError` and `refetch` drive the Print button. Print is
    disabled while pending or after an error. On error, a translated message and a Retry button
    (`refetch`) appear in the dialog (FR-009, FR-010).
  - `printInvoice()` keeps a module-level "printing" flag. A second call while one is running
    returns `busy` without printing (FR-009, SC-006).
  - If `window.print()` blocks, as it does in Chromium, clicks made while the dialog is open can
    be delivered just after it returns. So:
    - the dialog first sets a React `printing` state that disables the Print button;
    - it waits one animation frame so the disabled button is painted, then calls `print()`;
    - the flag and the state are cleared on `afterprint`, or 300 ms after `print()` returns,
      whichever comes first, never synchronously.
  - jsdom cannot reproduce this race. It is checked on Windows by the 20×5 click test (SC-006,
    quickstart §1 and §2).
  - If `window.print` is missing or throws, the function resolves to a failure result. The dialog
    shows the translated `print.failed` toast and reports error code `PRINT_START_FAILED` through
    Sentry. The existing allowlist `beforeSend` (`src/lib/error-reporting.ts`) keeps only the
    `error_code` tag and the stack, and drops the message, so no invoice content can leave
    (FR-007, FR-011).
  - If the dialog closes before printing starts, the print root unmounts and `printInvoice` does
    nothing (spec edge case).
- **Rationale**: these use React Query state that already exists. The flag lives in the single
  print function, so the mobile replacement inherits the guarantee.

## R9. Testing approach

- Unit tests (Vitest, jsdom) for `buildInvoice`: grouping, rounding, created-by, date format,
  no-discount, purchases not merged.
- Component tests for the dialog: Print disabled while pending, error with Retry, one print for
  rapid clicks (`window.print` stubbed), failure toast and report code, print root content equal
  to dialog content, and user text rendered as text.
- A unit test for `cssString()`: quotes, backslashes, line breaks, `</style>` and the isolate
  marks around user values.
- The existing `invoice-dialog.test.tsx` checks for raw amounts (`'100'`, `'5'`). They are
  updated to the new format (`'100.00 EGP'`), not deleted (Principle VI).
- A Rust parity test for `netTotal`.
- Real printing (SC-001 to SC-003, SC-005) is manual on Windows; see
  [quickstart.md](./quickstart.md).
