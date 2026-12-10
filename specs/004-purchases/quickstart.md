# Quickstart: Purchases (004)

How to check that the feature works. Shapes and rules are in
[contracts/ipc-commands.md](./contracts/ipc-commands.md) and [data-model.md](./data-model.md).

Never run any of this against `dev.db`, `app.db.adopted` or a real user database; use copies.

## 1. Automated checks

```sh
cargo test --manifest-path src-tauri/Cargo.toml --test purchases   # translated write tests, rules, rollback, operation replay
cargo test --manifest-path src-tauri/Cargo.toml --test purchases_list   # list, items, provider history, sorts, plans, SC-004
cargo test --manifest-path src-tauri/Cargo.toml                     # everything
bun run test                                                        # services, page and dialog tests
```

Then every gate in `CLAUDE.md`. `git diff --exit-code src/lib/bindings.ts` must pass after the
bindings test runs.

## 2. Fixtures (only on purpose)

```sh
bun run scripts/make-purchases-fixtures.ts
```

It runs the current app's own actions and overwrites only
`src-tauri/tests/fixtures/electron-purchases.db` and `purchases-golden.json`. Commit the result with
the code that relies on it.

## 3. Manual scenarios

Start the app on a copy of `electron-purchases.db` (`bun run tauri dev`, with the copy as the dev
database). Do each in English, then in Arabic.

1. **Browse**: page through inventory A; rows, totals and page count match the current app on the
   same copy. Switch to inventory B: only B's purchases.
2. **Sort**: every sortable column, both directions. Parity columns match the current app (ties in
   the same order). Total cost and remaining: page 2 continues where page 1 ended.
3. **Filters**: a date with purchases at 23:30 and 00:10 the next day (only the first shows); provider
   `ACME` and an Arabic name; items count, total cost, paid amount and remaining, each also with `0`;
   status Paid and Partial. A discounted, fully paid purchase shows "Paid".
4. **Record a purchase** with a new provider, a new product (blank name → "Unnamed Product") and an
   existing product with dates matching an existing batch: the batch grows, no new batch. Press Add
   Purchase again: the form is empty (D8); close a half-filled one and reopen: the values are still
   there.
5. **Phone conflict**: a new provider with an existing phone: the dialog stays open with its phone
   error; nothing is saved.
6. **Edit**: on a partly sold purchase, lower a line below the sold amount: "Cannot reduce below
   already sold quantity (Minimum: n)" with n the sold amount; nothing changes. Lower it to exactly n:
   saved, batch at 0. Change a line's dates: stock moves to the new batch.
7. **Payment**: on a purchase of 100 with 50 paid, enter 20 → paid 70, remaining 30; enter 30 → Paid.
   A purchase of 3 × 0.7 saved with 2.1 paid shows remaining 0 (D9).
   Then delete the purchase in a second window or with `sqlite3` and submit a payment: a translated
   message, the dialog stays open.
8. **Invoice and provider history**: total, discount, paid and remaining agree with the table row; the
   provider details dialog lists only this inventory's purchases, newest first.
9. **Delete**: an unsold purchase is removed and its stock taken back; a partly sold one shows
   "Cannot delete: some purchased stock has already been sold" and nothing changes.
10. **No raw errors**: none of the above shows a "Database error" toast, a blank screen or an
    unhandled rejection in the dev console. RTL layout is the same as the current app in Arabic.

## 4. Real-data and speed check (SC-003, SC-006)

On a copy of a production-sized database, with a `verify-db` build as in specs 2–3:

- Open the copy in the new app and compare every `ProductBatch.quantity` with the copy before opening:
  unchanged.
- Run the same create/edit/delete sequence in both apps on identical copies (no shared-batch delete):
  identical batch quantities afterwards.
- Compare the paged list for every parity sort × both directions × first and last page and the date
  and paid amount filters: same ids and totals.
- Time each page in both apps on the same machine (median of 10 runs): no more than 10% slower. For the
  total cost and remaining sorts and the filters the current app does not apply, compare with its
  unfiltered first page.
