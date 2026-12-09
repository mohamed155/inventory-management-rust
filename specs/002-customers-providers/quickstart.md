# Quickstart: Validate Customers and Providers

How to prove this feature works. Setup, gates and the dev database are the same as in
[spec 1's quickstart](../001-tauri-foundation/quickstart.md). The commands are in `CLAUDE.md`.

## 1. Automated checks

Run the required gates from `CLAUDE.md`. For this spec they include:

- `cargo test --manifest-path src-tauri/Cargo.toml --test customers --test providers`: parity with the
  current app's `customers.test.ts` and `providers.test.ts`, and the golden-matrix replay (C6). The
  replay compares row ids, order and totals for every page × sort × direction × filter case.
- `bun run test tests/unit/services/customers.test.ts tests/unit/services/providers.test.ts tests/unit/util/phone.test.ts`:
  the services build the closed params, hydrate dates, and the phone-conflict check uses the error
  code.
- `bun run test tests/unit/pages`: delete errors show a translated toast; the details dialogs show
  "not available yet" for the history.

## 2. Fixtures

- `src-tauri/tests/fixtures/electron-contacts.db` and `contacts-golden.json` are produced by
  `bun run scripts/make-contacts-fixtures.ts`. It runs the current app's own actions and overwrites
  only those two files. Run it only on purpose. It needs `prisma generate` in the current app, as in
  spec 1.
- To try the pages by hand with the same data: close the app, then
  `cp src-tauri/tests/fixtures/electron-contacts.db dev.db && rm -f app.db.adopted`, then
  `bun run tauri dev`. Sign in with `credentials.json`. Back up your own `dev.db` first if you want to
  keep it.

## 3. Manual scenarios (`bun run tauri dev`, English then Arabic)

| # | Scenario (spec ref) | Steps | Expected |
|---|---------------------|-------|----------|
| 1 | Paging and scope (US1-1, US1-5) | Select inventory A; open Customers; go to the last page; switch to inventory B | A: 10 rows per page, total matches A only; last page has the remainder. B shows only B's records |
| 2 | Filters (US1-2–4) | Filter phone "010" and address "Cairo"; then first name "AHMED"; then an Arabic fragment; then `%` | Only rows matching all filters; `ahmed` and `Ahmed` both shown; the Arabic match shown; `%` behaves as in the current app (matches every non-empty value) |
| 3 | Sorting (US1-6) | Sort each column ascending then descending; clear the sort | Same order as the current app on the same file (compare side by side); empty values first ascending |
| 4 | Phone rules (US2-1–6) | Create a customer with an existing phone padded with spaces; the same phone in inventory B; the same phone as a provider; two customers with blank phones; edit keeping its own phone; edit to another's phone | Phone error under the field and the dialog stays open; created; created; both saved; saved; phone error, unchanged |
| 5 | Missing record (US2-8, US5-3) | Open a customer's edit dialog; in a terminal, delete that row with `sqlite3 dev.db "DELETE FROM Customer WHERE id = '<id>'"`; save the dialog; then try deleting another already-removed row the same way | "Record not found" toast; nothing created |
| 6 | Pickers (US3) | Open the new-sale and new-purchase dialogs | The customer and provider pickers list the active inventory's records |
| 7 | Details (US4) | Open the details dialog of a customer and a provider | Contact info shown; history section shows "This feature is not available yet"; no error toast |
| 8 | Delete (US5-1, US5-2) | Delete a customer without sales; delete one with sales (fixture); the same for providers | First is removed and the table refreshes; second shows "Cannot delete a customer who has sales" (or the provider message) and stays |
| 9 | RTL (SC-004) | Repeat 1, 4 and 8 in Arabic, side by side with the current app | Same layout and behavior, mirrored |

## 4. Real-data check (SC-002, SC-005), before the cutover gate

Use the same production-sized copy and `verify-db` build as spec 1's quickstart §5. Open the
Customers and Providers pages in both apps on copies of the same file. For every sortable column in
both directions, and for each filterable column, compare rows and totals. Time the first page and a
filtered page in both apps on the same machine: the new app must be no more than 10% slower.
