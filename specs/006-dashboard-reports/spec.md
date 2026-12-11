# Feature Specification: Dashboard and reports (inventory alerts, payment reminders, financial summaries)

**Feature Branch**: `006-dashboard-reports`
**Created**: 2026-12-10
**Status**: Draft
**Input**: User description: "Dashboard and reports: inventory alerts, payment reminders and financial
summaries. Sixth spec of the Electron → Tauri rewrite; ports the read-only dashboard figures that drive
the Dashboard and Reports pages, with parity, plus named fixes to discount double counting,
overpayments, zero-quantity batches, products without batches and local-time-zone dates; no schema
changes and no writes."

## Clarifications

### Session 2026-12-10

- Q: Should already-expired batches that still have stock appear on the Dashboard? → A: Yes, as a
  separate "Expired" group above the expiring list (US1/AC7, FR-013, D10).
- Q: What should "Total sales" show? → A: Cash received: the sum of paid amounts over sales, matching
  "Total purchases" (US4/AC1, D1).
- Q: Should "Profit" stay money in minus money out? → A: No. Profit becomes real gross profit: what the
  goods sold were sold for minus what they cost (US4/AC3, FR-014, D9).
- Q: What does a unit cost for a batch never bought through a purchase (created on the Inventory
  page)? → A: Its product's current unit price, even if that price was typed by hand (Terms, US4/AC8).
- Q: Should purchases made after a sale count in that sale's batch cost? → A: No. Only purchase items
  whose purchase is dated at or before the sale count; with none, the product's current unit price is
  used (Terms, US4/AC9).

## Context

This is the sixth spec of the rewrite of the current (Electron) app. It builds on spec 1
(`001-tauri-foundation`: shell, database, typed bridge), spec 3 (`003-products-batches`), spec 4
(`004-purchases`) and spec 5 (`005-sales`), and reuses their money terms (gross, total, remaining,
status), the 0.005 money tolerance and spec 5's definition of "expired". It moves the eleven dashboard
figures to the new backend and drives two existing pages: the **Dashboard** and **Reports**. The
current app is the reference for every behavior, except where this spec names a fix. There are no
schema changes, the only layout changes are on the Dashboard (the new "Expired" group, D10, and the batch
quantity on each expiring entry), and nothing in this spec writes to the database.

Every figure is scoped to the **active inventory**.

Facts about the existing data:

- Dates are stored as UTC in several forms side by side: text ending in `+00:00`, text ending in `Z`,
  text in the form `YYYY-MM-DD HH:MM:SS` (database defaults and some older batch dates), and, in
  principle, integer milliseconds (spec 1 research R8). Every form must be read as the same instant.
- The expiry-warning window (default 90 days) and the low-stock threshold (default 15 units) come from
  the user's Settings and are sent with each request. The current backend's own defaults (10 and 10)
  are never used by the screens.

Terms (computed only on the backend, FR-004):

- Per sale and per purchase: **gross**, **total**, **remaining** and **status** as defined in specs 4
  and 5 (gross is 0 when there are no items; remaining that is only floating-point noise is 0).
- **Today**, **this month** and **day boundaries** mean the user's local time zone, never UTC.
- **Expired** (spec 5): expiration date before today. A batch expiring today is not expired. A batch
  with no expiration date never expires.
- **Due from customers** = sum of remaining over the inventory's sales whose remaining is above 0.
- **Due to providers** = sum of remaining over the inventory's purchases whose remaining is above 0.
- **Overdue payments** = the count and the sum of remaining of the inventory's **sales** whose remaining
  is above 0 and whose payment due date is before today. Purchases are not included (as today).
- "Remaining above 0" uses the cent tolerance of specs 4 and 5: a remaining below 0.005 counts as paid.
- **Batch cost** (for a given sale) = the unit cost the batch was bought at as of that sale: the
  quantity-weighted average of the unit prices of the purchase items that put stock into it and whose
  purchase date is at or before the sale's date (compared as instants, FR-002). A batch can grow through
  several purchases (spec 4); purchases dated after the sale do not count. When no purchase item
  qualifies (the batch was created on the Inventory page, spec 3, or was only bought after the sale),
  the product's current unit price is used, which purchases keep set to the last unit cost paid (spec 4). This holds even
  when that price was typed by hand on the Inventory page and no purchase has replaced it.
- **Cost of goods sold** of a sale = the sum, over its items, of quantity × the item's batch cost for
  that sale.
- **Gross profit** of a sale = its total (gross − discount) − its cost of goods sold.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Products about to expire (Priority: P1)

On the Dashboard the user sees the active inventory's batches that expire soon, so they can sell or
discount them first. Each entry shows the product name, the expiration date, the batch quantity and the
days left. Today the quantity is not shown.

**Why this priority**: Expired stock is lost money; this list is the main reason to open the Dashboard.

**Independent Test**: On a fixture database with batches expiring yesterday, today, within the window,
on its last day and after it, with quantity 0 and above, compare the list with the expected batches and
order, in two time zones.

**Acceptance Scenarios**:

1. **Given** a window of 90 days, **When** the Dashboard opens, **Then** it lists every batch whose
   expiration date falls between today and today + 90 days (both ends included, local days), soonest
   first.
2. **Given** a batch expiring today, **Then** it is listed (it is not yet expired).
3. **Given** a batch that expired yesterday, **Then** it is not in this list (as today).
4. **Given** a batch in the window with quantity 0, **Then** it is not listed. Today it is (D3).
5. **Given** a batch with no expiration date, **Then** it is never listed.
6. **Given** the user changes the window in Settings, **Then** the list follows the new window.
7. **Given** batches that are already expired and still have stock, **Then** they are shown in a
   separate "Expired" group above the expiring list, each with the product name, expiration date,
   quantity and days since it expired, longest-expired first (D10). Expired batches with quantity 0
   are not shown. With no expired stock the group is not shown.

---

### User Story 2 - Stock alerts (Priority: P1)

On the Dashboard the user sees the active inventory's products that are running out, so they can
reorder. Each entry shows the product name and its total quantity (sum over all its batches), lowest
first. A total of 0 shows the existing "Out of stock" label; anything else shows "Low stock".

**Why this priority**: Running out of a product means lost sales; reordering depends on this list.

**Independent Test**: On a fixture database with products below, at and above the threshold, a product
whose batches are all at 0 and a product with no batches, compare the list with the expected products
and order.

**Acceptance Scenarios**:

1. **Given** a threshold of 15, **Then** every product with a total quantity of 15 or less is listed,
   lowest total first; a product with 16 is not.
2. **Given** a product with no batches at all, **Then** it is listed with total 0 and "Out of stock".
   Today it is missing (D4).
3. **Given** a product whose batches include expired ones, **Then** the expired units count toward its
   total, the same way spec 5 still counts and sells them.
4. **Given** two products with the same total, **Then** they are ordered by name, so the order is
   stable.
5. **Given** the user changes the threshold in Settings, **Then** the list follows the new threshold.

---

### User Story 3 - Customers about to pay and providers about to be paid (Priority: P1)

On the Dashboard the user sees up to 5 customers who owe money and up to 5 providers the shop owes, so
they can chase or plan payments. Each entry shows the name (customer first + last name, or provider
name), phone, the earliest payment due date among their unpaid sales (or purchases), and the amount due
(the sum of remaining over those sales or purchases).

**Why this priority**: Collecting money owed is the shop's cash flow; this is the reminder list.

**Independent Test**: On a fixture database with more than 5 customers with unpaid sales, a customer
with several unpaid sales, a customer whose sales are all paid or overpaid, and ties on due date, compare
both lists with the expected entries, amounts and order.

**Acceptance Scenarios**:

1. **Given** more than 5 customers with an unpaid sale, **Then** the 5 with the earliest due dates are
   listed, earliest first.
2. **Given** a customer with sales of remaining 30 (due on the 5th), 20 (due on the 2nd) and a paid one
   (due on the 1st), **Then** they show due date the 2nd and amount 50.
3. **Given** a customer whose sales are all paid or overpaid, **Then** they are not listed.
4. **Given** an entry whose earliest due date is before today, **Then** it stays in the list and shows
   the existing "(Overdue)" label. A due date of today is not overdue (D7).
5. **Given** two entries with the same earliest due date, **Then** they are ordered by name.
6. The same rules apply to providers and their purchases.

---

### User Story 4 - Reports summary cards (Priority: P1)

The Reports page shows six cards: total sales, total purchases, profit, due from customers, due to
providers, and overdue payments (count and amount), each in the user's chosen currency.

**Why this priority**: These are the owner's money figures; a wrong card leads to wrong decisions.

**Independent Test**: On a fixture database with discounted, partly paid, fully paid, overpaid and
overdue sales and purchases, compare every card with values computed by hand from the definitions.

**Acceptance Scenarios**:

1. **Total sales**: cash received, the sum of paid amounts over the inventory's sales. Today the
   discount is subtracted a second time (D1).
2. **Total purchases**: the sum of paid amounts over the inventory's purchases (cash paid out), as
   today.
3. **Profit**: the sum of gross profit over the inventory's sales (Terms). Today it is total sales −
   total purchases, which ignores what the goods sold cost and counts unsold stock as a loss (D9).
   For example, a sale of 3 units at 10 with a discount of 2, from a batch bought at 6, gives
   30 − 2 − 18 = 10, whether or not it is paid and however much other stock was bought.
4. **Due from customers** and **due to providers**: per the Terms. An overpaid sale (remaining below
   0) no longer lowers the total. Today it does (D2).
5. **Overdue payments**: per the Terms. A sale due today is not overdue until tomorrow; a sale due
   yesterday with remaining 10 counts once with amount 10.
6. **Given** an inventory with no sales or purchases, **Then** every card shows 0.
7. **Given** a sale from a batch that grew through two purchases dated before it (4 units at 5, then 6
   units at 10), **Then** that batch's cost for the sale is 8 per unit.
8. **Given** a sale from a batch created on the Inventory page (no purchase), **Then** its cost is the
   product's current unit price.
9. **Given** a batch bought as 4 units at 5 in March, a sale from it in April, and 6 more units bought
   at 10 in May, **Then** the April sale's batch cost is 5, before and after the May purchase.

---

### User Story 5 - Monthly trends and comparison charts (Priority: P2)

The Reports page shows a line chart and a bar chart with, for each month that has any sale or purchase
in the active inventory (oldest first): sales (cash received), purchases (cash paid) and profit
(gross profit of that month's sales).

**Why this priority**: Trends help planning, but no daily decision depends on them.

**Independent Test**: On a fixture database with sales and purchases near local midnight at month
boundaries, compare the months and values with the expected ones in two time zones, and check that the
months add up to the cards.

**Acceptance Scenarios**:

1. **Given** sales and purchases in several months, **Then** each month with at least one record is
   listed once, oldest first, and the sums of each series over all months equal the total sales, total
   purchases and profit cards. A sale counts in the month of its date, for its cash and its profit.
2. **Given** a sale dated 00:30 local time on 1 March in a UTC+2 zone (22:30 UTC on 28 February),
   **Then** it counts in March. Today it counts in February (D6).
3. **Given** a month with sales but no purchases, **Then** its purchases value is 0, and its profit is
   still its sales' gross profit (profit is no longer sales − purchases).
4. Month labels keep their current form, so the charts look the same.

### Edge Cases

- An inventory with no products, sales or purchases: every list is empty and every card shows 0; the
  pages show their existing empty states.
- A sale or purchase with no items: gross 0, so its remaining is −discount − paid amount (0 or below):
  it never counts as due or overdue. A sale with no items has gross profit −discount.
- A sale sold below cost has negative gross profit, which lowers the Profit card.
- A batch whose purchase items all have unit cost 0, or whose product's unit price is 0, costs 0.
- A later purchase into the same batch does not change the profit of earlier sales (US4/AC9). Editing
  a purchase's unit cost or date (spec 4) does change the cost of the sales dated at or after it: profit
  is always computed from the current data; no past figure is stored.
- Remaining between 0 and 0.005 counts as paid everywhere (not due, not overdue, not in the top 5).
- Dates stored in any of the stored forms compare and group the same way.
- A window of 0 days lists only batches expiring today. A threshold of 0 lists only products with total
  0.
- A window or threshold that is negative or not a whole number is rejected with a translated message
  rather than producing a wrong list.
- A customer or provider with no phone: the entry shows no phone, as today.
- A product name or customer name in Arabic sorts and displays as today.
- The active inventory changes: every figure follows the new inventory.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The bridge methods the pages use MUST keep their current names and arguments:
  `getTotalSalesAmount`, `getTotalPurchasesAmount`, `getTotalProfit`, `getDueFromCustomers`,
  `getDueToProviders`, `getAllOverduePayments`, `getExpiringProducts(inventoryId, days)`,
  `getLowStockProducts(inventoryId, threshold)`, `getTopUpcomingPayingCustomers`,
  `getTopUpcomingPayingProviders` and `getMonthlyChartData`, each taking the inventory. The window and
  the threshold MUST be required (no backend default) and MUST be whole numbers of 0 or more; anything
  else is rejected with a typed, translated error.
- **FR-002**: Every date comparison and grouping MUST work on the instant a stored date represents, not
  on its text, so every stored form behaves the same. "Today", day boundaries and months MUST use the
  user's local time zone: the operating system's zone, which is also the zone the screens use,
  daylight-saving changes included.
- **FR-003**: Dates in results (payment due dates, expiration dates) MUST cross the bridge as ISO-8601
  strings and reach the pages as dates, per spec 1. The pages MUST keep working (days left, overdue
  label, formatted dates).
- **FR-004**: Per-record money terms MUST come from the same backend definitions as specs 4 and 5. No
  page computes its own remaining, status or profit. The Dashboard's overdue label MUST use the same
  "before today" rule as the overdue card (D7).
- **FR-005**: Empty results MUST return 0 or an empty list, never a missing value.
- **FR-006**: The expiring list MUST follow User Story 1, including the quantity-0 exclusion (D3).
- **FR-007**: The stock alerts MUST follow User Story 2, including products without batches (D4) and
  counting expired units.
- **FR-008**: The top-5 lists MUST follow User Story 3: unpaid only (remaining at or above 0.005), at most
  5, earliest due date first, then name.
- **FR-009**: The summary cards MUST follow User Story 4, and due amounts MUST ignore overpaid records
  (D2).
- **FR-010**: The monthly series MUST follow User Story 5, grouping by local month (D6), and MUST use the
  same definitions as the cards, so the months add up to the cards.
- **FR-011**: The figures MUST be read-only: no action on these pages changes stored data.
- **FR-012**: Any new message MUST have English and Arabic translations. Both pages and their charts
  MUST work unchanged in right-to-left layout, and amounts MUST show the user's chosen currency, as
  today.
- **FR-013**: The Dashboard MUST show the "Expired" group of User Story 1 (AC7), read through one new
  bridge method that takes the inventory and returns expired batches with stock. Its title and its
  "days since expiry" text MUST be translated, and it MUST work in right-to-left layout.
- **FR-014**: Profit MUST be gross profit as defined in the Terms, in the card and in each month of the
  charts, using batch cost and cost of goods sold exactly as defined there.

### Deliberate Differences From the Current App

- **D1 Total sales**: the sum of paid amounts (cash received); today the sum of paid amount − discount,
  which subtracts the discount twice.
- **D2 Overpayments**: an overpaid sale or purchase no longer lowers "due from customers" or "due to
  providers", matching the overdue card and the top-5 lists.
- **D3 Empty batches**: batches with quantity 0 are not listed as expiring.
- **D4 Products without batches**: listed as out of stock; today the query cannot see them.
- **D5 Mixed date forms**: dates stored in different forms compare correctly; today the text
  comparison can put a batch or a due date on the wrong side of "now".
- **D6 Local months**: records are grouped by the month of their local date; today by UTC month, so
  records near local midnight on the 1st land in the previous month.
- **D7 Overdue by local day**: a payment due today is not overdue until tomorrow, in the overdue card
  and in the Dashboard's "(Overdue)" label; today both compare against the current instant, so a sale
  due today at midnight shows as overdue in the morning.
- **D8 Stable order**: ties in the stock alerts and the top-5 lists are broken by name.
- **D9 Real gross profit**: Profit is what the goods sold were sold for minus what they cost (Terms),
  in the card and the charts; today it is total sales − total purchases.
- **D10 Expired group**: the Dashboard lists expired batches that still have stock; today they appear
  nowhere on it.

### Key Entities *(include if feature involves data)*

- **Batch** (spec 3): product, optional expiration date, quantity. Read for the expiring and expired
  lists, stock totals and batch cost.
- **Product** (spec 3): name, inventory, unit price (the last unit cost paid, spec 4). Its stock total
  is the sum of its batches' quantities.
- **Purchase item** (spec 4) and **sale item** (spec 5): batch, quantity, unit price. Purchase items give
  a batch its cost; sale items give the quantity sold from it.
- **Sale** (spec 5) and **Purchase** (spec 4): date, payment due date, paid amount, discount, and their
  derived total, remaining and status.
- **Customer** (spec 2) and **Provider** (spec 2): name and phone, shown in the top-5 lists.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Each of the 20 tests of the current app's dashboard test suite has an equivalent test in
  the new app that passes against a real migrated database. Where a test asserts behavior this spec
  fixes (D1–D10), the test is changed to the new behavior and the change is noted next to it.
- **SC-002**: Time-zone tests in a UTC+2 and a UTC+3 zone show, for every stored date form: a sale dated
  local midnight on the 1st counts in that month, including across a daylight-saving change within one
  request; a payment due today is not overdue until tomorrow; a
  batch expiring today is listed as expiring and is not expired.
- **SC-003**: For 100% of customers in the top-5 list of the fixture database, the amount due equals the
  sum of remaining of their unpaid sales in the customer details dialog (spec 5), and due from customers
  equals the sum of remaining above 0 across the Sales page. The same holds for providers and purchases
  (spec 4).
- **SC-004**: On identical copies of a real production database, every figure in the new app matches
  the current app, and every difference is explained by one of D1–D10. On the same copy, the Profit
  card equals a hand-computed gross profit for a sample of at least 20 sales covering batches bought
  once, bought several times, bought again after the sale and never bought.
- **SC-005**: On a production-sized database copy, the Dashboard and the Reports page each show all
  their figures within 500 ms of opening, and no more than 10% slower than the current app on the same
  machine.
- **SC-006**: Both pages behave identically in English (left-to-right) and Arabic (right-to-left), and
  show their empty states correctly for an inventory with no products, sales or purchases.

## Assumptions

- The pages and their layout do not change, apart from the Dashboard's "Expired" group (D10). The
  Profit card keeps its label; only its meaning changes (D9).
- The window and threshold stay in Settings; the pages pass them as today.
- The backend reads the time zone from the operating system, the same zone the screens show dates in.
  Specs 3–5 send day ranges from date pickers instead; this spec has no date picker.
- Purchases have no "overdue" figure; overdue money owed to providers is out of scope.
- Date-range pickers, exports and new widgets other than the "Expired" group are out of scope. Stock
  valuation, inventory write-offs for expired goods and historical (frozen) costs are out of scope.
- Days left on the expiring list keep today's calculation on the page.
