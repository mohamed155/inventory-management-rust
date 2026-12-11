# Research: Dashboard and reports

Every decision below was checked against the current app's
`src/prisma-actions/dashboard.actions.ts` and `tests/unit/prisma-actions/dashboard.test.ts`, the
pages `src/pages/dashboard.tsx` and `src/pages/reports.tsx` (the same in both repositories), and the
stored data in the committed fixtures.

## R1. Time zone: the backend reads the operating system's zone

**Facts**

- The machine this was planned on runs `Africa/Cairo`. It is UTC+2 in January and UTC+3 in July (Egypt
  has observed daylight saving time again since 2023). A single UTC offset sent with each request
  would put summer records near midnight on the 1st in the wrong month.
- Dates are picked as local midnight: the sales fixture stores `2026-06-09T21:00:00.000+00:00` for 10
  June in UTC+3.
- `chrono` is already a dependency with the `clock` feature, so `chrono::Local` is available without a
  new crate. The backend runs on the same machine as the WebView, and both read the operating
  system's zone.

**Decision**

- The commands read the zone through `chrono::Local`. The core functions take two injected values:
  `today: NaiveDate` (the local calendar date) and a converter from a UTC instant to a local date and
  time. The commands pass `Local::now().date_naive()` and `Local`.
- Conversions only go from UTC to local. Nothing in this spec converts a local time back to UTC, so
  daylight-saving gaps and repeated hours never matter. (Egypt's spring change skips local midnight:
  a "start of today" instant would not exist on that day.)
- Rules written in local dates:
  - expiring: the batch's local expiry date is between `today` and `today + N` days, both included,
    using calendar-date arithmetic;
  - expired: the local expiry date is before `today`;
  - overdue (card and `overdue` flag): the local due date is before `today`;
  - month: the record's local year and month.
- The cost-as-of-sale rule (R4) compares instants and does not involve the zone.
- Tests pass a converter of a few lines: UTC+2 for January dates and UTC+3 for July dates. One request
  then covers the daylight-saving case: 00:30 local on 1 January lands in January and 00:30 local on
  1 July lands in July. Tests never change the `TZ` environment variable: that is shared between test
  threads and has no effect on Windows.

**Spec amendment**: FR-002 and an Assumption said the screens supply the zone, "as in specs 3–5".
They now say the backend uses the operating system's zone, the same zone the screens use. Specs 3–5
send day ranges picked in date filters; this spec has no date filter, and sending month boundaries
from the screen would need the data's date range first.

**Residual risk**: WebView2 takes its zone rules from Chromium's own data, while `chrono` on Windows
uses the Win32 API. They could disagree for past years of Egyptian daylight saving time. A manual
Windows check (quickstart §3.6) covers it.

**Alternatives rejected**

- Screens send the local UTC offset: wrong for half the year in Egypt.
- Screens send month-start instants: the screen does not know which months have data, so it needs a
  second request or a fixed range that could miss old records.
- Screens send the zone name and the backend adds `chrono-tz`: a new crate with its own copy of the
  zone rules (Principle VIII), which may disagree with the operating system the screens use.

## R2. Stored date forms and comparing instants

**Facts**

- Spec 1 research R8 lists every form the app reads as UTC. The spec named two of them; there are
  four:
  1. `2026-12-08T10:15:30.123+00:00` (Prisma's writes and the new backend's writes);
  2. `…Z` (values written by other paths);
  3. `YYYY-MM-DD HH:MM:SS[.fff]` (SQL defaults and `datetime('now')`; also legacy batch dates in spec 3
     research);
  4. integer milliseconds (Prisma accepts them when reading; none has been seen in real data).
- Plain text comparison orders forms 1–3 wrongly against each other (a space sorts before `T`, and `+`
  sorts before `Z`). `MIN` over raw text has the same problem.
- `julianday()` reads forms 1–3 as UTC but would read an integer as a Julian day number.

**Decision**

- One SQL helper, `instant_ms(column)`, produces integer milliseconds:
  `CASE typeof(x) WHEN 'integer' THEN x ELSE CAST(round((julianday(x) - 2440587.5) * 86400000) AS INTEGER) END`.
  The helper is a Rust `const` string formatted with a fixed column name (never user input).
- Every comparison and `MIN` in this spec uses it: the earliest due date in the top-5 lists, and the
  purchase-date ≤ sale-date rule. Comparisons are exact integers, so equal instants written in
  different forms compare equal.
- Dates read into Rust go through the existing `time::parse_db`, which accepts the same four forms.
- Tests: the same instant in all four forms normalizes to the same value in SQL and in `parse_db`; a
  batch or due date stored in each form lands on the same side of "today".

**Alternatives rejected**: text comparison (D5 is the bug); raw `julianday` doubles (an integer value
converted one way and a text value the other can disagree in the last bits); filtering dates in Rust
for the cost rule (it would load every purchase item).

## R3. Where each figure is computed

**Decision**

| Figure | SQL | Rust |
|--------|-----|------|
| Total sales, total purchases | `SUM(paidAmount)` per inventory, as today minus the discount (D1) | 0 when no rows |
| Profit | `SUM(total − cost of goods sold)` over the inventory's sales (R4) | 0 when no rows |
| Due from customers / to providers | `SUM(remaining)` over records with remaining ≥ 0.005 | — |
| Overdue | unpaid sales (remaining ≥ 0.005) with their due date | keep local due date before `today`; count and sum |
| Expiring, expired | the inventory's batches with an expiration date and quantity > 0, with the product name | local-date window, order, days since expiry |
| Stock alerts | products `LEFT JOIN` batches, `COALESCE(SUM(quantity), 0) <= threshold`, ordered by total, name, id | — |
| Top 5 | unpaid records grouped by customer or provider id: `MIN(instant_ms(payDueDate))`, `SUM(remaining)`; ordered by due instant, name, id; `LIMIT 5` | `overdue` flag from the local due date |
| Monthly | one row per sale (date, paid amount, total, cost of goods sold) and one per purchase (date, paid amount) | group by local month, sort months |

- Gross, total and remaining use the same SQL expressions as specs 4 and 5 (the gross subquery,
  `COALESCE(…, 0)` for no items, and remaining below 0.005 counted as paid). The dashboard module
  reuses them rather than redefining them (FR-004).
- Unpaid records are few, so filtering their due dates in Rust costs nothing. Batches per inventory are
  at most a few thousand.
- The overdue card and the top-5 `overdue` flag call the same Rust function (`is_overdue(due, clock)`,
  in `dashboard/dates.rs`), so they cannot disagree (D7). `due` is the parsed instant, not the stored
  text, because a date can be stored as integer milliseconds; `clock` carries today and the zone.
- Ties: stock alerts and top-5 lists are ordered by name, then id, so duplicate names keep a stable
  order (D8). Names compare with SQLite's default binary order. The expiring list is ordered by expiry
  instant, then name, then batch id; the expired group by expiry instant (oldest first), then name,
  then batch id.

## R4. Batch cost as of the sale

**Decision**: one correlated subquery per sale item:

```sql
COALESCE(
  (SELECT SUM(pi.quantity * pi.unitPrice) / NULLIF(SUM(pi.quantity), 0)
     FROM PurchaseItem pi JOIN Purchase pu ON pu.id = pi.purchaseId
    WHERE pi.batchId = si.batchId
      AND instant_ms(pu.date) <= instant_ms(s.date)),
  p.unitPrice)
```

- `NULLIF` avoids dividing by 0 when quantities sum to 0; the product's unit price is then used, as
  when no purchase qualifies.
- Dates are stored as local midnight, so a purchase and a sale on the same day usually have the same
  instant, and "at or before" includes the purchase. In practice the rule means "bought on the same
  local day or earlier".
- `PurchaseItem(batchId)` is already indexed. An `EXPLAIN QUERY PLAN` test pins its use.
- Cost of goods sold of a sale is `SUM(si.quantity * batch_cost)`; a sale with no items has cost 0 and
  profit −discount.

**Alternatives rejected**: loading purchase items into Rust and computing averages there (more code,
same result); storing costs (schema change, out of scope).

## R5. Money precision

**Decision**: no rounding in the backend. Money stays `REAL` (Principle IV), and rounding each month
would stop the months adding up to the cards. The card and the sum of the months add in a different
order, so tests compare them with a tolerance of 1e-6. Cash sums keep today's `SUM` statements so
SC-004 matches exactly. If the Profit card shows long decimals (the average cost divides), that is a
display follow-up, not part of this spec; the cards already show raw numbers today.

## R6. Validating the window and the threshold

**Facts**: the Settings page accepts any number of at least 1, decimals included. A Rust `u32`
parameter would fail during deserialization before the command runs, and the user would see an
untyped, untranslated error.

**Decision**

- The two commands take `f64` and validate it: finite, at least 0, and a whole number, as FR-001 says.
  Anything else returns `INVALID_DASHBOARD_SETTING` with the field name in `detail`. There is no upper
  limit: a window too large for calendar arithmetic (`checked_add_days` returns `None`) has no upper
  end, and the threshold is compared as a `REAL` in SQL, so a huge value just means "every product".
- New message key: `'Expiry warning and low stock threshold must be whole numbers of 0 or more'` (en,
  ar).
- The Dashboard shows the translated message in place of that list's empty state when its request
  fails. The app's query client does not retry this error and does not add its "Database error" toast.
- The expiring and stock-alert core functions validate their own argument, so tests through them also
  cover what the commands do.
- Risk: a user who saved 2.5 in Settings now sees this message instead of a list. Settings keeps its
  current validation (it is outside this spec).

## R7. Fixtures and golden output

**Facts**: the current app's expiring and overdue queries use SQLite's real clock (`datetime('now')`,
`CURRENT_TIMESTAMP`). Output generated today would not match a replay next month. The 20 reference
tests also use relative dates and a due date of 2026-12-31.

**Decision**

- `scripts/make-dashboard-fixtures.ts` builds `electron-dashboard.db` through the current app's own
  actions (`createPurchase`, `createSale`, the products and contacts actions). It then writes
  `dashboard-golden.json` with the outputs of the clock-independent functions:
  - total purchases;
  - total sales (compared as ours − Σ discount = golden, D1);
  - due figures (the fixture has no overpaid record; D2 is covered by rule tests);
  - stock alerts (every product has batches and totals are distinct; D4 and D8 are covered by rule
    tests);
  - top-5 lists (names, phones, amounts, order and due instants; the `overdue` flag is not in the
    golden output). Earliest due dates are distinct in both lists, because the current app orders only
    by due date and its order on ties is arbitrary;
  - monthly sales and purchases with a UTC converter (sales compared with the discount added back per
    month, D1). Profit is not compared (D9).
- The fixture data covers several months, discounts, partly paid, fully paid and unpaid records, a
  batch grown through two purchases at different costs, a batch bought again after a sale, and a
  batch created on the Inventory page.
- The expiring, expired and overdue rules, and the 20 translated tests, use an injected `today`
  (2026-12-10) and never the clock.

## R8. Translated tests (SC-001)

The 20 tests in `dashboard.test.ts` map to Rust integration tests in `tests/dashboard.rs`:

| Reference test | Change |
|----------------|--------|
| total sales: 0 with no sales | none |
| total sales: sum of (paid − discount) | now the sum of paid amounts (D1) |
| total purchases: 0 / sum of paid | none |
| total profit: sales − purchases | now gross profit (D9); new expected value computed from the batch cost |
| due from customers: 0 / outstanding amount | none |
| due to providers: 0 / outstanding amount | none |
| overdue: past due with balance / fully paid excluded | dates relative to the injected `today` |
| expiring: within the window / beyond it | dates relative to the injected `today` |
| low stock: at or below / above the threshold | none |
| top customers: at most 5 by due date / fully paid excluded / balance summed per customer | none (the order now also breaks ties by name; the reference data has none) |
| top providers: at most 5 by due date / balance summed per provider | none |

Each changed test carries a comment naming the D-number.

## R9. Performance (SC-005)

- The heaviest request is the monthly series on a production-sized copy: one row per sale with its
  cost of goods sold, one row per purchase. Tens of thousands of rows, each with an indexed
  subquery, then a single pass in Rust.
- `EXPLAIN QUERY PLAN` tests pin index use for: the cost subquery (`PurchaseItem(batchId)`), the gross
  subqueries (`SaleItem(saleId)`, `PurchaseItem(purchaseId)`), and the inventory filters.
- The manual timing check (quickstart §4) compares both apps on the same copy.

## R10. List keys on the Dashboard

The current app keys its rows by name and date (or by name). Two batches of one product with the same
expiration date, two products with one name, or two customers with one name and due date then share a
key, and React can keep a row that a refetch removed (seen after a refetch and after an inventory
switch). The results carry no ids (the contract is closed), so every row's key now ends with its
position in the list. Rows hold no state, so reusing them by position is safe. This is a deliberate
difference from the current app, checked in `tests/unit/pages/dashboard.test.tsx` (T033).
