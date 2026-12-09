# Quickstart: Products and Batches (003)

How to check that the feature works. Shapes and rules are in
[contracts/ipc-commands.md](./contracts/ipc-commands.md) and [data-model.md](./data-model.md).

Never run any of this against `dev.db`, `app.db.adopted` or a real user database; use copies.

## 1. Automated checks

```sh
cargo test --manifest-path src-tauri/Cargo.toml --test products   # translated tests, rules, golden replay
cargo test --manifest-path src-tauri/Cargo.toml                    # everything
bun run test                                                       # services, page tests
```

Then every gate in `CLAUDE.md`. `git diff --exit-code src/lib/bindings.ts` must pass after the
bindings test runs.

## 2. Fixtures (only on purpose)

```sh
bun run scripts/make-products-fixtures.ts
```

It runs the current app's own actions and overwrites only `src-tauri/tests/fixtures/electron-products.db`
and `products-golden.json`. Commit the result with the code that relies on it.

## 3. Manual scenarios

Start the app on a copy of `electron-products.db` (`bun run tauri dev`, with the copy as the dev
database). Do each in English, then in Arabic.

1. **Browse**: page through inventory A; rows, totals and page count match the current app on the
   same copy. Switch to inventory B: only B's batches.
2. **Total quantity**: for a product with several batches, filter so only one shows; its total still
   counts every batch.
3. **Sort**: each sortable column, both directions, matches the current app (equal names in the same
   order).
4. **Filters**: name `MILK` (case), an Arabic name, a `%` or `_`, quantity `10`, an expiration day
   that has a batch at 23:30 and one at 00:10 the next day (only the first shows). Expiry indicator
   shows the same days left as the current app.
5. **Add a new product** with a batch; then add a batch to an existing product with "Expirable"
   changed; both appear with the right values.
6. **Product of another inventory**: in a scratch copy, move a product to inventory B with `sqlite3`
   while the dialog is open in A, then save a batch for it: translated "Product not found in this
   inventory", nothing saved.
7. **Edit** a row (price, quantity, dates; uncheck "Expirable" so dates clear). Then delete the batch
   with `sqlite3` and save an edit: translated "Record not found", product unchanged.
8. **Delete**: a batch with no items is removed; a batch with a purchase or sale item shows "Cannot
   delete a batch used by purchases or sales" and nothing changes; deleting a product's last batch
   keeps the product in the add-batch picker.
9. **No raw errors**: none of the above shows a "Database error" toast, a blank screen or an
   unhandled rejection in the dev console. RTL layout is the same as the current app in Arabic.

## 4. Real-data and speed check (SC-002, SC-006)

On a copy of a production-sized database, with a `verify-db` build as in spec 2:

- Compare the paged list for every sortable column × both directions × first and last page, each
  filter, and date filters on days with batches near midnight, between the current app and the new
  app: same ids, `totalQuantity` and totals.
- Time each page in both apps on the same machine (median of 10 runs). The new app must be no more
  than 10% slower.
