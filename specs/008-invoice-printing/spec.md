# Feature Specification: Invoice printing (print and save sale and purchase invoices)

**Feature Branch**: `008-invoice-printing`
**Created**: 2026-12-13
**Status**: Draft
**Input**: User description: "Invoice printing: print and save sale and purchase invoices. Eighth
spec of the Electron → Tauri rewrite. It builds on spec 4 (purchases) and spec 5 (sales). It MUST
be finished before the bridge release in spec 7 reaches users. This spec makes printing reliable
in the Windows app and fixes known mistakes on the invoice. No database changes."

## Context

The invoice dialog opens from the Sales and Purchases pages. Today its Print button opens a blank
browser window, writes the invoice into it and prints it. If that window cannot open, nothing
happens and no message is shown. The new Windows app may not allow such windows, so printing
MUST NOT depend on one.

This spec makes printing reliable and fixes known mistakes on the invoice. It changes no stored
data and adds no database changes. It MUST be finished before the bridge release (spec 007)
reaches users, because users of the new app must be able to print invoices from day one.

Under Principle II of the constitution, every change from the current app's behavior is listed in
"Intentional fixes" below, with the reason for it. Everything else keeps today's behavior.

## Clarifications

### Session 2026-12-13

- Q: How should amounts appear: always two decimals, or with trailing zeros dropped? → A: Always two
  decimals, rounded the same way as the sale and purchase forms, followed by the translated
  currency ("100.00 EGP", "12.35 EGP").
- Q: Should a purchase invoice also merge items with the same product and unit price? → A: No.
  Purchases keep one line per item, as today; only sale items are merged.
- Q: What should each page of a multi-page invoice show besides the repeated table header? → A: A
  page number ("Page 2 of 3") on every page, and on every page after the first a short line with
  the title, customer or provider name, and date.

## Users

Any signed-in user who gives an invoice to a customer or keeps a purchase record.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Print an invoice (Priority: P1)

The user opens a sale or purchase invoice, clicks Print, and sees the Windows print dialog. There
they choose a printer or save the invoice as a PDF.

**Why this priority**: printing is the reason the invoice dialog exists. Today it can fail without
any message, and in the new app it may not work at all.

**Independent Test**: open any sale and any purchase invoice in an installed build, click Print,
and check that the print dialog opens with only the invoice in its preview; then cancel and check
that the same invoice is still open.

**Acceptance Scenarios**:

1. **Given** a sale with 3 products, **When** the user prints it, **Then** the paper shows the
   same products, quantities and amounts as the dialog.
2. **Given** the invoice is open, **When** the user prints, **Then** only the invoice is printed:
   never the sidebar, window frame, dialog frame or buttons.
3. **Given** the invoice items are still loading, **When** the user looks at the Print button,
   **Then** it is disabled.
4. **Given** loading the invoice items fails, **When** the dialog shows the failure, **Then** it
   shows a translated error with a retry option, and Print stays disabled.
5. **Given** the user clicks Print several times quickly, **Then** only one print dialog opens.
6. **Given** the print dialog is open, **When** the user prints or cancels, **Then** they return
   to the same open invoice.
7. **Given** printing cannot start, **When** the user clicks Print, **Then** a translated error is
   shown. Printing never fails silently.
8. **Given** no printer is installed, **When** the user prints, **Then** they can still save as
   PDF, or they see a clear message.

---

### User Story 2 - Correct invoice contents (Priority: P1)

The dialog and the printout show the same information, in the same order as today:

- the title (Sale Details or Purchase Details);
- the customer or provider name, date, payment due date, status and created by;
- the products: name, quantity, unit price and line total;
- the total amount; the discount and the total after discount (only when there is a discount);
  the paid amount; and the remaining amount.

**Intentional fixes** (changes from the current app, each fixing a known mistake):

- **Created By** shows the user who recorded the sale or purchase, not the user who is signed in.
  Why: today an invoice printed by Ahmed claims Ahmed recorded a sale that Sara recorded.
- **Dates** use the date format chosen in Settings. Why: today they ignore that setting and use a
  fixed English format, even in Arabic.
- **Amounts** show the currency chosen in Settings and are always shown with 2 decimal places,
  rounded the same way as the sale and purchase forms, for display only ("100.00 EGP",
  "12.35 EGP"). Stored values do not change. Why: today amounts show no currency and can show
  long floating-point tails such as 0.30000000000000004.
- **Sale items** split across several batches appear as one line when the product and the unit
  price are the same, with the quantities added together. The same product at different prices
  stays on separate lines. Why: today a single product sold from two batches looks like two
  separate products to the customer.

Totals, remaining amount and status come from the backend values defined in specs 004 and 005.
The invoice MUST NOT calculate its own version of them.

**Why this priority**: an invoice that names the wrong person, shows wrong-looking amounts or
lists one product twice cannot be handed to a customer.

**Independent Test**: create sales and purchases with known contents (a recorder different from
the signed-in user, a non-default date format and currency, a product taken from two batches),
open their invoices and compare each field with the expected value.

**Acceptance Scenarios**:

1. **Given** a sale recorded by Sara, **When** Ahmed prints it, **Then** Created By shows Sara.
2. **Given** 6 units of a product taken from two batches at the same price, **Then** the invoice
   shows one line with quantity 6.
3. **Given** the same product sold at two different unit prices, **Then** the invoice shows two
   lines.
4. **Given** the date format in Settings is changed, **Then** the invoice dates use the new
   format.
5. **Given** an amount with more than 2 decimal places, **Then** the invoice shows it rounded to 2
   decimal places with the currency from Settings, and the stored value is unchanged.
6. **Given** amounts of 100, 12.5 and 0.1 + 0.2, **Then** the invoice shows "100.00", "12.50"
   and "0.30", each followed by the currency.
7. **Given** a sale or purchase without a discount, **Then** the discount and the total after
   discount are not shown.

---

### User Story 3 - Arabic and English (Priority: P1)

- In Arabic, the invoice prints right-to-left, with correctly joined letters, a right-to-left
  table and translated labels.
- In English, it prints left-to-right.
- Mixed content, such as an Arabic product name with English text, numbers or a phone number,
  stays readable.

**Why this priority**: Arabic users are first-class users (Principle VII), and many invoices mix
Arabic names with numbers.

**Independent Test**: print the same invoice once in each language and check direction, labels,
letter joining and the order of mixed text.

**Acceptance Scenarios**:

1. **Given** the app language is Arabic, **When** the user prints an invoice, **Then** the page
   reads right-to-left, the table's first column is on the right, the letters are joined and all
   labels are in Arabic.
2. **Given** the app language is English, **When** the user prints, **Then** the page reads
   left-to-right with English labels.
3. **Given** a product name mixing Arabic and English with a number, **When** printed in either
   language, **Then** its words and number appear in the same order as in the dialog.

---

### User Story 4 - Clean pages (Priority: P2)

- The invoice fits A4 in portrait without cutting off columns. Long names wrap.
- Long invoices continue on the next page, repeat the table header, and never split a row
  between pages.
- Every page shows its page number ("Page 2 of 3"). Every page after the first also starts with a
  short line giving the title, the customer or provider name, and the date.
- The totals stay together on one page.
- Printing is always dark text on a white background, including from dark mode, and stays
  readable in black and white.

**Why this priority**: short invoices already print acceptably once Story 1 works; this story
covers long invoices and print quality.

**Independent Test**: print invoices with 1, 20 and 100 items, in light and dark mode, to PDF and
in black and white, and check the pages.

**Acceptance Scenarios**:

1. **Given** an invoice with a very long product name, **When** printed on A4 portrait, **Then**
   the name wraps and no column is cut off.
2. **Given** an invoice with 100 items, **When** printed, **Then** every page after the first
   repeats the table header and the line with title, name and date, every page shows "Page N of
   M" with the correct numbers, no row is split between pages, and the totals are together on
   one page.
3. **Given** the app is in dark mode, **When** the user prints, **Then** the page has dark text on
   a white background.
4. **Given** a black-and-white printer, **When** the user prints, **Then** every value, including
   the paid and remaining amounts, is readable.

---

### Edge Cases

- The invoice dialog is closed while the print dialog is opening: no print dialog appears later,
  and no error is shown.
- A sale or purchase has no items: the invoice prints with an empty products table and the
  backend totals.
- A purchase with two items for the same product at the same unit price (for example two batches
  with different expiry dates) shows two lines: purchase items are never merged.
- The recording user has since been deleted or renamed: Created By shows the name the backend
  returns for that sale or purchase, as the Sales and Purchases lists do.
- A user name or product name contains characters such as `<`, `>` or `&`: they print as typed.
- The payment due date is missing: the field is shown empty, as today.
- A remaining amount below 0.005, but not zero, shows as "0.00" next to the Partial status. That
  is expected: the status comes from the backend (FR-017), and rounding is for display only.
- The language or theme changes while the dialog is open: the next print uses the current
  language and always prints light.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The dialog and the printout MUST use the same invoice data and the same formatting,
  so they cannot show different values.
- **FR-002**: Names and other text entered by users MUST always be treated as plain text, never as
  markup.
- **FR-003**: Printing MUST work offline and MUST NOT need extra software installed by the user.
- **FR-004**: Printing MUST NOT change any data.
- **FR-005**: Printing MUST be started through one function, so the mobile spec can later replace
  it with the phone's print or share screen without changing the invoice itself.
- **FR-006**: Every new text MUST have English and Arabic translations.
- **FR-007**: Print errors MUST be reported under the privacy rules of spec 007, without invoice
  contents.
- **FR-008**: Printing MUST NOT depend on opening a separate browser window.
- **FR-009**: The Print button MUST be disabled until the invoice items have loaded, and MUST
  start at most one print at a time.
- **FR-010**: A failure to load the invoice items MUST show a translated error with a retry
  option.
- **FR-011**: A failure to start printing MUST show a translated error.
- **FR-012**: The printout MUST contain only the invoice, never other parts of the window.
- **FR-013**: Created By MUST show the user who recorded the sale or purchase.
- **FR-014**: Dates MUST use the date format chosen in Settings.
- **FR-015**: Amounts MUST show the currency chosen in Settings and MUST always be shown with 2
  decimal places, rounded the same way as the sale and purchase forms, for display only.
- **FR-016**: Sale items with the same product and the same unit price MUST appear as one line
  with their quantities added; the same product at different unit prices MUST stay on separate
  lines. Purchase items MUST NOT be merged: each purchase item stays on its own line.
- **FR-017**: Total, discount, total after discount, paid, remaining and status MUST be the
  backend values from specs 004 and 005; the invoice MUST NOT recalculate them.
- **FR-018**: The invoice MUST print right-to-left in Arabic and left-to-right in English, with
  mixed-direction text kept readable.
- **FR-019**: The printout MUST fit A4 portrait, wrap long names, repeat the table header on each
  page, never split a row, and keep the totals together. Every page MUST show "Page N of M", and
  every page after the first MUST start with a line giving the title, the customer or provider
  name, and the date. Page texts MUST be translated (FR-006).
- **FR-020**: The printout MUST always be dark text on a white background, readable in black and
  white.

### Key Entities

- **Invoice**: a read-only view of one sale or purchase: its type, counterpart (customer or
  provider) name, date, payment due date, status, recording user, lines and backend totals.
- **Invoice line**: product name, quantity, unit price and line total. For sales, items with the
  same product and unit price are merged into one line.

## Out of Scope

- Shop name, logo, address, tax number and invoice numbers. The app does not store these today.
- Receipt (thermal) printer formats and printing without the print dialog.
- Printing reports or lists.
- Printing or sharing on phones (spec 009).
- Any database or schema change.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Sale and purchase invoices print correctly in Arabic and English from an installed
  release build, not only in development, on Windows 10 and Windows 11.
- **SC-002**: Invoices with 1, 20 and 100 items print with no missing, repeated or split rows.
- **SC-003**: Printing works on a physical printer and with Microsoft Print to PDF.
- **SC-004**: Automated tests cover the line grouping, rounding, created-by user, date format, and
  the disabled Print button while items load.
- **SC-005**: For 10 sales and 10 purchases from a real database copy, the amounts match the
  Electron invoices, apart from the fixes listed in User Story 2.
- **SC-006**: In 20 attempts that each click Print 5 times quickly, exactly one print dialog opens
  every time.

## Assumptions

- The date format and currency chosen in Settings already exist and are available to the
  frontend; this spec only uses them.
- The Sales and Purchases lists already return the name of the user who recorded each sale or
  purchase; Created By uses that value, so no backend change is needed for it.
- Quantities are shown as stored. Amounts have no thousands separator, as in the Sales and Purchases lists.
- "Clear message" when no printer is installed means a translated message, shown by the app or by
  Windows, that tells the user printing is not possible and that they can save as PDF.
- Error reporting is the one built in spec 007; this spec only adds print error codes to it.
- The current behavior described in Context comes from the current app's invoice dialog and
  print helper.
