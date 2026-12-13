# Implementation Plan: Invoice printing (print and save sale and purchase invoices)

**Branch**: `008-invoice-printing` | **Date**: 2026-12-13 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/008-invoice-printing/spec.md`

## Summary

Make invoice printing reliable in the Windows app and fix the invoice's known mistakes, with no
database change.

- **Printing** (US1): one function, `printInvoice()` (`src/lib/print.ts`), calls the main
  window's `window.print()`. This is what Tauri's own `print()` does on Windows (R1). There is no
  new window and no new command. The function runs at most one print at a time and reports a
  failure instead of failing silently (R8).
- **Only the invoice on paper** (US1, US4): the dialog and a body-level print root render the
  same `InvoiceDocument` component. A print stylesheet hides everything except the print root,
  with fixed black-on-white colors, A4 portrait, a repeating table header, unsplit rows, totals
  kept together, and page-margin boxes for "Page N of M" and the running line (R2–R4).
- **Correct contents** (US2): one pure view-model builder, `buildInvoice()`
  (`src/lib/invoice.ts`), formats everything (R6):
  - dates use the Settings format;
  - amounts use `toFixed(2)` plus the currency;
  - Created By is the recording user from the list row;
  - sale lines are merged by product and unit price; purchase lines are not.

  Totals come only from backend values. Purchases gain a `netTotal` field on the list row, so the
  invoice no longer computes `totalCost − discount` itself (R7).
- **Arabic and English** (US3): `dir`/`lang` follow the language, alignment is logical, and user
  text is isolated in `<bdi>` (R5).
- **Scope note**: `netTotal` is a small change to spec 004's IPC contract: one read-only field on
  the purchase list row, computed in SQL. There is no database change and no new command (R7).
- **Errors**: loading failure shows a translated message with Retry; print failure shows a
  translated toast and a privacy-safe `PRINT_START_FAILED` report (R8).

## Technical Context

**Language/Version**: TypeScript 5 / React 19 (frontend); Rust stable, edition 2021 (one
backend field)

**Primary Dependencies**: existing only. TanStack Query, i18next, date-fns (`formatDate`),
sonner (toasts), `@sentry/react`, Tailwind v4; on the Rust side, the existing purchases module and
tauri-specta bindings. No new crate or npm package.

**Storage**: SQLite, unchanged. No migration.

**Testing**: Vitest + Testing Library (jsdom) for the frontend; `cargo test` parity test against
`fixtures/electron-purchases.db` and `purchases-golden.json`; manual Windows checks in
[quickstart.md](./quickstart.md).

**Target Platform**: Windows 10/11 (WebView2, evergreen Chromium). macOS/Linux best-effort
(WKWebView may ignore `window.print()`; not a release blocker).

**Project Type**: desktop app (Tauri 2 + React).

**Performance Goals**: the print dialog opens within 1 s of the click for invoices up to 100
lines (quickstart §1 step 6). There is no extra rendering besides one hidden copy of the
invoice.

**Constraints**: offline; no new window; no `unsafe`; no HTML string building; display-only
rounding; the invoice never recalculates totals.

**Scale/Scope**: invoices of 1–100+ lines; 2 dialog entry points (Sales and Purchases pages).

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Status | How this plan complies |
|-----------|--------|------------------------|
| I. Data Continuity | ✅ | No schema change, no writes; printing is read-only (FR-004). |
| II. Parity Before Improvement | ✅ | Each behavior change (Created By, dates, rounding/currency, merged sale lines) is a listed, justified fix in the spec; everything else keeps today's order and content. |
| III. Single IPC Seam | ✅ | Components use `src/services/*` only; `window.print` is a DOM API, not a Tauri import. The print entry point is one function, ready for the mobile seam. |
| IV. Typed IPC Contract | ✅ | `netTotal` is added in Rust and generated into `bindings.ts`; no hand-written types. |
| V. Transactional Integrity, Safe Rust | ✅ | The one Rust change is a read-only SQL expression; it is parameterized and has no `unsafe` (the `ShowPrintUI` alternative was rejected for this reason, R1). |
| VI. Test-First Parity | ✅ | Red tests first for `buildInvoice`, the dialog states, `printInvoice`, CSS escaping, and the `netTotal` parity test against the purchases golden fixture. |
| VII. i18n and RTL | ✅ | New keys in `en` and `ar`; RTL print root; logical properties and `text-align: start`; `<bdi>` for mixed text. |
| VIII. Lightweight | ✅ | No dependency added; one CSS file and two small modules. |
| IX–XI (sync, devices) | N/A | No sync or networking. The print seam is designed for the later mobile spec. |
| Scope and Phases | ✅ | Pre-cutover work, under the migration rules. |

No violations, so Complexity Tracking is empty.

**Post-design re-check**: unchanged. The design adds one IPC field and no commands, windows,
dependencies or schema changes.

## Project Structure

### Documentation (this feature)

```text
specs/008-invoice-printing/
├── plan.md              # This file
├── research.md          # Phase 0: R1–R9
├── data-model.md        # Phase 1: Invoice view model, grouping, print state, netTotal
├── quickstart.md        # Phase 1: automated and Windows validation steps
├── contracts/
│   └── print.md         # Phase 1: printInvoice, print root, InvoiceDocument, dialog states
├── checklists/
│   └── requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
src/
├── lib/
│   ├── invoice.ts                 # NEW: buildInvoice(), grouping, amount format
│   ├── print.ts                   # NEW: printInvoice() — single print entry point
│   └── error-reporting.ts         # + reportPrintFailure()
├── components/
│   ├── invoice/
│   │   ├── invoice-document.tsx   # NEW: shared rendering (dialog + paper)
│   │   └── invoice-print-root.tsx # NEW: body portal + page-margin <style>
│   └── dialogs/invoice-dialog.tsx # uses buildInvoice, InvoiceDocument, print root; load states
├── styles/print.css               # NEW: @media print rules, @page
├── index.css                      # imports print.css
├── models/purchases-list-result.ts# + netTotal
├── i18n/locales/{en,ar}.ts        # new keys
└── util/print.ts                  # DELETED (replaced by src/lib/print.ts)

src-tauri/src/purchases/           # PurchaseRow.net_total + SQL expression
src-tauri/tests/                   # netTotal parity test (purchases golden fixture)

tests/unit/
├── lib/invoice.test.ts            # NEW: grouping, rounding, created-by, dates, discount
├── lib/print.test.ts              # NEW: single print, failure result, afterprint
└── components/invoice-dialog.test.tsx  # extended: load states, retry, print, root content, escaping
```

**Structure Decision**: the existing single-repo layout (React in `src/`, Rust in `src-tauri/`).
New code goes into `src/lib/` (logic) and `src/components/invoice/` (rendering), next to the
existing dialog.

## Complexity Tracking

None.
