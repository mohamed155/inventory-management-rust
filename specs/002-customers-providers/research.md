# Research: Customers and Providers

Decisions for [plan.md](./plan.md). Spec 1's decisions still apply unless stated
([001 research](../001-tauri-foundation/research.md)): dates R8, identifiers R9, error model R7/R12,
no backend authorization R16.

Evidence for C1–C4 comes from a probe that ran the current app's own `customer.actions.ts` and
`provider.actions.ts` with Prisma query logging, against a scratch copy of
`src-tauri/tests/fixtures/electron-latest.db` with extra rows (2026-12-09). Nothing in the current
app's repository was written.

## C1. SQL the current app sends (verified)

**Facts**

| Operation | SQL shape (Customer; Provider is the same with its columns) |
|-----------|---------------------------------------------------------------|
| Paged list, no sort | `SELECT <all columns> FROM Customer WHERE inventoryId = ? [AND <filters>] ORDER BY id ASC LIMIT 10 OFFSET (page-1)*10` |
| Paged list, sort | same, but `ORDER BY <column> ASC\|DESC` only: **no tie-break column** |
| Total | `SELECT COUNT(*) FROM (SELECT id FROM Customer WHERE inventoryId = ? [AND <filters>] LIMIT -1 OFFSET 0)` |
| Filter (each column) | `<column> LIKE ('%' \|\| ? \|\| '%')`, joined with `AND`, **no `ESCAPE` clause** |
| Picker list | `SELECT … FROM Customer WHERE inventoryId = ? LIMIT -1 OFFSET 0`: **no `ORDER BY`**; the action then keeps id + name fields |
| Lookup by id | `WHERE id = ?`; missing → `null` |
| Create | phone check `WHERE inventoryId = ? AND phone = ?` (only for a non-empty phone), inventory existence check, `INSERT … RETURNING`, then re-select |
| Update | select existing (missing → `Error('Customer not found')`), phone check excluding own id, `UPDATE`, return row |
| Delete | `DELETE … WHERE id = ? RETURNING <all columns>`; missing → P2025; linked sale/purchase → P2003 (foreign key) |

- The sort column is the page's column key as is: `firstname`, `lastname`, `phone`, `address` for
  customers; `name`, `phone`, `address` for providers. The page sends only these.
- With a direction but no column (the page never does this) Prisma emits no sort, which falls back to
  `ORDER BY id ASC`.
- `page < 1` fails inside Prisma (negative offset), with an untranslated error.
- Names and address are stored exactly as sent (`" A "` stays `" A "`, an address of spaces stays).

**Consequences measured on the data**

- `LIKE` is case-insensitive for ASCII letters only (`AHMED` matches `ahmed` and `Ahmed`). Arabic
  matches as exact substrings (`شر` matches `شريف`).
- `%` and `_` in a filter act as wildcards: filter `%` matches every non-NULL value, `_` any
  non-empty value. A filter never matches rows where that column is NULL.
- Ordering uses SQLite's default `BINARY` collation (case-sensitive byte order) and puts NULLs first
  in `ASC`, last in `DESC`.
- Rows with equal sort values come back in insertion (rowid) order. The same result came from libsql's
  SQLite 3.45.1 (the current app) and the sqlite3 CLI 3.54.0, on the same file.

**Decision**: issue the same SQL shape, with the same `WHERE` order, `LIKE ('%' || ?n || '%')` with no
`ESCAPE`, no `COALESCE`, the same `ORDER BY` (implicit `id ASC` when no column), no extra tie-break and
no re-sorting in Rust. Values are always bound parameters. Only the `ORDER BY` column and direction are
spliced into the SQL text, and only from a closed enum (C5).

**Alternatives rejected**: escaping `%`/`_` (a behavior change, not requested); adding `, id` as a
tie-break (changes the order of tied rows today, and SC-002 compares real data with many NULL ties);
`COLLATE NOCASE` (changes non-ASCII ordering and matching).

## C2. Engine and query plans

- rusqlite's bundled SQLite (`libsqlite3-sys` 0.40.0) is **3.54.1**.
- `EXPLAIN QUERY PLAN` for the customers picker query uses `Customer_inventoryId_idx`, so rows come
  in rowid order, as in the current app, not in `(inventoryId, phone)` index order (which would be
  phone order).
- The providers picker query differs: SQLite picks `Provider_inventoryId_phone_key` there, so provider
  pickers come back in `(inventoryId, phone)` order. The current app's golden output (C6) has that
  same order, and forcing `Provider_inventoryId_idx` breaks the golden replay. The tests pin the
  observed plan, not the plan this document first assumed.
- Neither app runs `ANALYZE`, so no `sqlite_stat1` steers the planner differently on user databases.

**Decision**: parity tests run through rusqlite against golden output captured from the current app
(C6). They include a fixture where phone order differs from insertion order, and one test asserts the
picker query's plan uses `Customer_inventoryId_idx` (customers) / `Provider_inventoryId_phone_key` (providers). If a future SQLite
update changes a plan, those tests fail first.

## C3. Phone uniqueness and races

**Facts**: the unique index `(inventoryId, phone)` exists on both tables (`Customer_inventoryId_phone_key`,
`Provider_inventoryId_phone_key`); SQLite treats NULLs as distinct. The current app checks first, then
writes, and maps Prisma P2002 to `PHONE_CONFLICT` because the check is not atomic. In the new app,
`Db` is one connection behind a mutex (spec 1), so two saves cannot interleave inside the app.

**Decision**

- Trim the phone and store an empty result as NULL (same rule as `normalizePhone`).
- Run check + write in one `BEGIN IMMEDIATE` transaction (Principle V). The check uses the same
  `WHERE inventoryId = ? AND phone = ? [AND id <> ?]`.
- Map `SQLITE_CONSTRAINT_UNIQUE` (extended code 2067) from the insert/update **in these commands
  only** to `PHONE_CONFLICT`. Do not map it in the global `From<rusqlite::Error>`, because users has
  its own unique index. Primary-key conflicts (`SQLITE_CONSTRAINT_PRIMARYKEY`) stay `DATABASE`.
- Test the guard without test-only code in the app: the test creates a `TEMP` trigger on its own
  connection, `BEFORE INSERT ON Customer` (and `BEFORE UPDATE`), that inserts a row with the same
  inventory and phone. The app's pre-check passes, and the write itself hits the unique index; the
  test expects `PHONE_CONFLICT` and nothing saved (the failed statement also rolls back the trigger's row; checked with sqlite3). This reproduces the race window
  without timing. Integration tests in `src-tauri/tests/` cannot see `#[cfg(test)]` code, which is why
  no seam in the app is used.

## C4. Delete, linked records and missing records

**Facts**: `Sale.customerId` and `Purchase.providerId` are `ON DELETE RESTRICT`; `foreign_keys = ON`
in `Db` (spec 1). Today a linked delete rejects with P2003 and the page ignores the rejection (no
`.catch`), so nothing visible happens.

**Decision**

- In one `BEGIN IMMEDIATE` transaction: select the row (missing → `NOT_FOUND`), check
  `EXISTS (SELECT 1 FROM Sale WHERE customerId = ?)` (or `Purchase … providerId`) → `CUSTOMER_HAS_SALES`
  / `PROVIDER_HAS_PURCHASES`, then `DELETE … RETURNING`. A foreign-key failure from the `DELETE` itself
  (`SQLITE_CONSTRAINT_FOREIGNKEY`, 787) maps to the same code, so the database stays the final guard.
  Tested like C3: a `TEMP` trigger `BEFORE DELETE ON Customer` inserts a `Sale` for that customer after
  the app's check, so the `DELETE` fails on the foreign key and the test expects `CUSTOMER_HAS_SALES`
  with the customer still present (the same for providers with a `Purchase`).
- On create, a foreign-key failure means the inventory is gone → `NOT_FOUND` (the current app's
  Prisma `connect` fails the same way, untranslated).
- Delete returns the deleted record, as today.

## C5. Closed request shape (FR-004)

**Decision**

- `CustomerListParams { page: u32, sort: Option<CustomerSort>, direction: Option<SortDirection>,
  filter: CustomerFilter }`, `CustomerFilter { firstname, lastname, phone, address: Option<String> }`.
  Providers: `ProviderSort { name, phone, address }`, `ProviderFilter { name, phone, address }`.
  All structs use `#[serde(deny_unknown_fields)]`.
- Sort enums serialize to the page column keys, so the services pass the page's `orderProperty`
  through unchanged when it is one of them.
- `page < 1` → `INTERNAL` (the page never sends it; logged by `Db::run`). Offset is computed with
  checked arithmetic.
- An empty-string filter is not sent (the page already omits it); a filter of spaces is sent and
  matched, as today.
- `total` goes through `ipc_count` inside `Db::run` (spec 1 T092).

**Alternatives rejected**: accepting a JSON "where" object and translating a subset in Rust (an open
query surface, against FR-004); one generic "contacts" command with a table parameter (weaker typing,
and the two domains already differ in fields).

## C6. Golden fixtures for this spec

**Decision**: do not regenerate `electron-latest.db`. `scripts/make-fixtures.ts` rewrites every
committed fixture, and spec 1's tests and `credentials.json` depend on the current ones. Add
`scripts/make-contacts-fixtures.ts`, run with Bun against the current app's code like the spec 1
script. It writes:

- `src-tauri/tests/fixtures/electron-contacts.db`: inventory A with ≥ 25 customers and ≥ 25
  providers, inventory B with 5 of each. Data includes ties on every sortable column (more ties than
  fit on one page), NULL and empty phones and addresses, `ahmed`/`Ahmed`, Arabic names and addresses,
  `%` and `_` in values, insertion order that differs from phone order, and customers with sales and
  providers with purchases.
- `src-tauri/tests/fixtures/contacts-golden.json`: the current app's output for a matrix of page ×
  sort column × direction (and no sort) × filter combinations, the picker lists, and lookups,
  captured by calling the current app's actions on that file.

Rust tests replay the matrix through the new commands' repo functions and compare row ids, order and
totals exactly.

## C7. Frontend edits

| File | Change | Why |
|------|--------|-----|
| `src/lib/backend.ts` | Customer and provider methods call the 12 generated commands instead of `rejectNotImplemented` | The single seam (Principle III) |
| `src/lib/backend-errors.ts` | Add `PHONE_CONFLICT`, `CUSTOMER_HAS_SALES`, `PROVIDER_HAS_PURCHASES` to the code → key map | Typed errors (FR-020) |
| `src/util/phone.ts` | `isPhoneConflictError` checks `error instanceof BackendError && error.code === 'PHONE_CONFLICT'`; the Prisma-only helpers go | Keeps the pages' conflict handling unchanged (FR-008); the message is now translated, so a message match no longer works |
| `tests/unit/util/phone.test.ts` | Replace the tests of the removed Prisma helpers (`mapPhoneConflict`, P2002) with tests of the code-based `isPhoneConflictError`; keep the `normalizePhone` tests only if the helper stays | The removed helpers' behavior now lives in Rust and is tested there (C3); Principle VI allows removal with this justification |
| `src/services/customers.ts`, `providers.ts` | Turn the page's `DataParams` (`orderProperty`, `orderDirection`, `filter` of `{ col: { contains } }`) into the closed params; `hydrateDates` on results; for the paged list, on `data` (the helper does not reach into `{ data, total }`) | FR-004, FR-021 |
| `src/pages/customers.tsx`, `providers.tsx` | Delete handler gets a `.catch` that shows the error's translated message, then refetches | D1, D2 |
| `src/components/dialogs/customer-details-dialog.tsx`, `provider-details-dialog.tsx` | When the history query fails with `NOT_IMPLEMENTED`, show "This feature is not available yet" instead of the empty-history text | D4, FR-014 |
| `src/i18n/locales/{en,ar}.ts` | Two new keys: "Cannot delete a customer who has sales", "Cannot delete a provider who has purchases" | FR-022 |

Reused keys: `PHONE_CONFLICT` → "This phone number is already registered", `NOT_FOUND` → "Record not
found", D4 → "This feature is not available yet".

## C8. Scope of the inventory boundary

FR-005 applies to the paged list and the picker list, which take an inventory id. Lookup, update and
delete by id are not limited to the active inventory today (they use the record id only). The new app
keeps that for parity, together with spec 1's R16 (no backend authorization). A later security spec
can scope them.

## C9. Types

`Customer` and `Provider` are generated into `src/lib/bindings.ts` by tauri-specta. The services and
the adapter use the generated types. The pages and dialogs keep importing the Prisma `Customer` and
`Provider` types for now (spec 1 Complexity Tracking). The shapes are identical once dates are
hydrated, so `tsc` stays green. The Prisma type imports in these files are removed when the last
domain spec ends the deviation.
