# Quickstart: Sales (005)

How to check that the feature works. Shapes and rules are in
[contracts/ipc-commands.md](./contracts/ipc-commands.md) and [data-model.md](./data-model.md).

Never run any of this against `dev.db`, `app.db.adopted` or a real user database; use copies.

## 1. Automated checks

```sh
cargo test --manifest-path src-tauri/Cargo.toml --test sales        # translated write tests, allocation, rollback, concurrency, operation replay
cargo test --manifest-path src-tauri/Cargo.toml --test sales_list   # list, items, customer history, sorts, plans, SC-005
cargo test --manifest-path src-tauri/Cargo.toml                     # everything
bun run test                                                        # services, pages and dialog tests
```

Then every gate in `CLAUDE.md`. `git diff --exit-code src/lib/bindings.ts` must pass after the
bindings test runs.

## 2. Fixtures (only on purpose)

```sh
bun run scripts/make-sales-fixtures.ts
```

It runs the current app's own actions and overwrites only `src-tauri/tests/fixtures/electron-sales.db`
and `sales-golden.json`. Commit the result with the code that relies on it.

## 3. Manual scenarios

Start the app on a copy of `electron-sales.db` (`bun run tauri dev`, with the copy as the dev
database). Do each in English, then in Arabic.

1. **Browse**: page through inventory A; rows, totals and page count match the current app on the
   same copy. Switch to inventory B: only B's sales.
2. **Sort**: every sortable column, both directions. Parity columns match the current app (ties in the
   same order). Total and remaining: page 2 continues where page 1 ended.
3. **Filters**: a date with sales at 23:30 and 00:10 the next day (only the first shows); customer
   `fixture` and an Arabic name; items count, total (the after-discount value shown), paid amount and
   remaining, each also with `0`; status Paid and Partial.
4. **Record a sale** of a product with batches A (3, expires soonest), B (10) and C (5, no date):
   sell 6 → A 0, B 7, C 5; the invoice lists 3 + 3 at the same price. The product's unit price is
   unchanged. Press Add Sale again: the form is empty (D10); cancel a half-filled sale and reopen:
   the values are still there.
5. **Insufficient stock**: sell more than the product has: the dialog shows "Insufficient stock
   (Available Stock: n)"; nothing is saved. Two lines of the same product that together exceed the
   stock fail the same way with the stock left after the first line.
6. **Expired stock**: a product with an expired batch: the line shows "Expired units to be sold: n";
   saving still works and takes the expired units first. In the edit dialog of that sale the warning
   counts the sale's own expired units.
7. **New customer**: a new customer with an existing phone: the dialog stays open with its phone
   error; nothing is saved. With a blank phone: saved.
8. **Edit**: a sale of 5 with 2 more in stock: edit to 7 → saved; edit to 8 → "Available Stock: 7",
   nothing changes. A line split across batches loads as one line.
9. **Payment**: total 100, 50 paid: enter 20 → paid 70, remaining 30; enter 30 → Paid. A remaining of
   0.50 accepts 0.50. A sale of 3 × 0.7 saves with 2.1 paid and shows remaining 0 (D11). The field reads "Payment Amount" on the Sales and Purchases pages. Delete the
   sale with `sqlite3` and submit a payment: a translated message, the dialog stays open.
10. **Invoice, customer history, delete**: invoice, table row, payment dialog and customer details
    dialog show the same total, remaining and status; the history lists only this inventory's sales,
    newest first. Delete a sale: its units go back to the batches they came from.
11. **No raw errors**: none of the above shows a "Database error" toast, a blank screen or an
    unhandled rejection in the dev console. RTL layout is the same as the current app in Arabic.

## 4. Real-data and speed check (SC-004, SC-007)

On a copy of a production-sized database, with a `verify-db` build as in specs 2–4:

- Run the same create/edit/delete sequence in both apps on identical copies: identical batch
  quantities and sale items (`productId`, `batchId`, `quantity`, `unitPrice`, in order) afterwards.
- Compare the paged list for every parity sort × both directions × first and last page and the date,
  customer name and paid amount filters: same ids and totals.
- Time each page in both apps on the same machine (median of 10 runs): no more than 10% slower. For the
  total and remaining sorts and the filters the current app does not apply, compare with its
  unfiltered first page.
