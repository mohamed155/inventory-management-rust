# Quickstart: validating invoice printing

## 0. Automated checks (any OS)

Run the required gates from `CLAUDE.md`. The ones that cover this spec:

```sh
cargo test --manifest-path src-tauri/Cargo.toml          # includes the netTotal parity test
cargo test --manifest-path src-tauri/Cargo.toml --test bindings && git diff --exit-code src/lib/bindings.ts
bun run test                                             # invoice model, dialog and print tests (SC-004)
bun run lint && bun run typecheck
```

Expected: everything passes, and `bindings.ts` has no diff after regeneration.

## 1. Development smoke test (macOS or Windows)

1. `bun run tauri dev` (uses `./dev.db`).
2. Record a sale as user A that takes 6 units of one product from two batches at the same price,
   with a discount. Sign out, and sign in as user B.
3. In Settings, choose a non-default date format and currency.
4. Open the sale's invoice from the Sales page. Check:
   - one line with quantity 6;
   - Created By = user A;
   - dates in the chosen format;
   - amounts like `12.50 EGP`;
   - discount rows shown.
5. Click Print five times quickly. Exactly one print dialog appears, and its preview shows only
   the invoice. Cancel; the same invoice is still open.
6. Time it: for the 100-item invoice from §4, the print dialog appears within 1 second of the
   click.

Note: on macOS, WKWebView may ignore `window.print()`. The real printing checks are §2–§4 on
Windows.

## 2. Installed release build on Windows 10 and Windows 11 (SC-001)

Install a release build (`bun run tauri build`, or the CI pre-release). On each machine, and in
each language (English and Arabic):

1. Print one sale and one purchase invoice to **Microsoft Print to PDF**, and open the PDFs.
2. Arabic: the page reads right to left, the first table column is on the right, the letters are
   joined and the labels are Arabic. English: left to right.
3. A product named like `زيت Olive 500ml` and a customer phone number read in the same order as
   in the dialog.
4. Switch to dark mode and print again: black text on white.
5. SC-006: click Print five times quickly, then cancel the dialog. Repeat 20 times. Exactly one
   print dialog must open every time.

## 3. Physical printer (SC-003)

Print one sale invoice on a real printer, in black and white if possible. All values, including
paid and remaining, are readable.

## 4. Long invoices and page features (SC-002, FR-019)

Create sales with 1, 20 and 100 items (long product names included), and print each to PDF:

- the 20- and 100-item PDFs have more than one page; nothing is clipped after the first page;
- no missing, repeated or split rows;
- the table header repeats on every page;
- the totals are together on one page;
- "Page N of M" appears on every page, with the correct numbers;
- every page after the first starts with the title, name and date line.

If page numbers or the running line are missing, record the installed "Microsoft Edge WebView2
Runtime" version (Settings → Apps), as in research R4.

## 5. No printer installed (US1 scenario 8)

On a machine or VM where every printer has been removed, print: the dialog still offers
**Save as PDF**, or a clear message appears. Printing never fails silently.

## 6. Comparison with the Electron app (SC-005)

Using a copy of a real database, never the user's `dev.db` or live data folder:

1. Open the same 10 sales and 10 purchases in the Electron app (2.2.1) and in this build.
2. For each one, compare the products, quantities, unit prices, totals, discount, paid and
   remaining.
3. Differences are allowed only for the intentional fixes:
   - Created By;
   - the date format;
   - the 2-decimal rounding and currency;
   - merged sale lines.

Record the results in `validation.md`.
