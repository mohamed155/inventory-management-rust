# Implementation Plan: Dashboard and reports (inventory alerts, payment reminders, financial summaries)

**Branch**: `006-dashboard-reports` | **Date**: 2026-12-10 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/006-dashboard-reports/spec.md`

## Summary

Port the eleven dashboard figures to the Rust backend and add one for expired stock:

- 12 read-only commands: the 11 the pages already call, with their current names and arguments, plus
  `getExpiredProducts` (FR-001, FR-013). Nothing writes to the database (FR-011).
- The backend reads the operating system's time zone through `chrono::Local`, the same zone the
  screens use. It only converts from UTC to local, so daylight-saving changes (Egypt: UTC+2 in winter,
  UTC+3 in summer) never misplace a record (research R1). This amends the spec's FR-002 wording.
- One SQL helper turns every stored date form (four, not two) into integer milliseconds. Every
  comparison and `MIN` uses it (D5, R2).
- Money terms reuse the expressions of specs 4 and 5. Due figures and the top-5 lists only count
  records with remaining ≥ 0.005 (D2). Total sales is the sum of paid amounts (D1).
- Profit is gross profit: each sale's total minus its cost of goods sold. A batch's cost is the
  quantity-weighted average of the purchase items dated at or before the sale, falling back to the
  product's unit price (D9, R4).
- Expiring, expired, overdue and months are worked out in Rust on local dates. The top-5 rows carry an
  `overdue` flag from the same rule as the overdue card, which replaces the page's own comparison
  (D7).
- The Dashboard gets the "Expired" group, a translated error for an invalid window or threshold, and
  the `overdue` flag. The Reports page does not change.

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in specs 1–5.

**Primary Dependencies**: no new crates and no new npm packages. Reused: Tauri 2, `rusqlite` (bundled
SQLite), `tauri-specta`, `chrono` (already built with `clock`, which provides `Local`), `date-fns`,
`recharts`. The fixture script uses the current app's Prisma runtime only to generate fixtures.

**Storage**: reads `Product`, `ProductBatch`, `Purchase`, `PurchaseItem`, `Sale`, `SaleItem`,
`Customer`, `Provider` (data-model.md). No schema change, no writes.

**Testing**:

- `cargo test`: integration tests against real migrated SQLite.
  - The 20 reference tests, translated, with an injected `today` (R8).
  - Rules: every acceptance scenario of US1–US5. Dates in all four stored forms. UTC+2 and UTC+3, and
    the daylight-saving case in one request. Ties by name. Overpaid and float-noise records. A sale
    with no items. Cost from one purchase, two purchases, a purchase after the sale, and no purchase.
    Months adding up to the cards. Validation of the window and threshold through the command
    functions.
  - Golden replay against `dashboard-golden.json` for the clock-independent figures (R7).
  - `EXPLAIN QUERY PLAN` pins for the cost and gross subqueries (R9).
  - Consistency with spec 4's and spec 5's lists and histories (SC-003).
- `vitest`:
  - `services/dashboard.ts`: date hydration, the new method, required arguments.
  - Adapter wiring of the 12 commands.
  - The Dashboard page: Expired group (shown, hidden, days text), `overdue` flag, error message in
    place of a list.
  - The Reports page: cards and charts render from the service, unchanged.

**Target Platform**: Windows 10/11 x64 (primary), as in spec 1.

**Project Type**: desktop app (Tauri). Backend in `src-tauri/`, frontend in `src/`.

**Performance Goals**: each page shows all its figures within 500 ms on a production-sized copy, and no
more than 10% slower than the current app (SC-005, R9).

**Constraints**: no schema change and no writes; conversions only from UTC to local; every date
comparison through `instant_ms`; no rounding of money (R5); values bound as parameters, with only
fixed column names formatted into SQL; `unwrap`/`expect` forbidden outside tests.

**Scale/Scope**: up to tens of thousands of sales and purchases and a few thousand batches per
inventory. 12 commands, 1 new error code, 3 new message keys (and the existing `Expired`).

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-checked after Phase 1 design.*

| Principle | How this plan complies | Status |
|-----------|------------------------|--------|
| **I. Data Continuity** (NON-NEGOTIABLE) | No schema or migration change and no writes. Every stored date form is read as the same instant (R2) | ✅ |
| **II. Behavioral Parity** | Cash sums keep today's statements; golden output comes from the current app's own actions (R7); the 20 reference tests are translated (R8). Only D1–D10 differ, all listed in the spec | ✅ |
| **III. Single IPC Seam** | Only `backend.ts` imports the bindings. Page changes are the Expired group, the `overdue` flag and the error message, all required by the spec | ✅ |
| **IV. Typed IPC Contract** | 12 commands in `bindings.ts`; closed result types; `INVALID_DASHBOARD_SETTING` with `detail`; dates as ISO strings, hydrated in the service; money stays `REAL`, unrounded (R5) | ✅ (pages still import Prisma types where they did: spec 1 deviation) |
| **V. Transactional Integrity, Safe Rust** | Read-only: each figure is one statement or one read pass; all values bound; the date helper formats only fixed column names | ✅ |
| **VI. Test-First Parity** (NON-NEGOTIABLE) | Fixtures and golden output first; translated tests, rules and golden replay written red before the module; frontend tests red before the service, adapter and page changes | ✅ |
| **VII. i18n and RTL** | 3 new keys in en and ar; the Expired group reuses the existing alert layout and logical properties; manual RTL check (quickstart §3.8) | ✅ |
| **VIII. Lightweight** | No new dependencies; `chrono-tz` rejected (R1) | ✅ |

**Gate result (pre-research)**: PASS.
**Gate result (post-design)**: PASS. research.md, data-model.md and the contract were checked against
each row. No new deviation.

## Project Structure

### Documentation (this feature)

```text
specs/006-dashboard-reports/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0: R1–R9
├── data-model.md        # Phase 1: tables read, derived values, figures, validation
├── quickstart.md        # Phase 1: validation guide
├── contracts/
│   └── ipc-commands.md  # Phase 1: 12 commands, shapes, ordering, errors
├── checklists/
│   └── requirements.md
└── tasks.md             # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
src-tauri/
├── build.rs                       # + 12 commands in AppManifest
├── capabilities/main.json         # + 12 allow-<command> entries
├── src/
│   ├── lib.rs                     # + 12 commands in collect_commands!, pub mod dashboard
│   ├── error.rs                   # + INVALID_DASHBOARD_SETTING
│   └── dashboard/
│       ├── mod.rs                 # NEW: result types, LocalClock (today + UTC→local converter)
│       ├── sql.rs                 # NEW: instant_ms helper, gross/remaining/cost expressions
│       ├── figures.rs             # NEW: cards, due, overdue, top 5, stock alerts
│       ├── dates.rs               # NEW: expiring, expired, monthly (local-date rules)
│       └── commands.rs            # NEW: IPC, validation, chrono::Local
└── tests/
    ├── fixtures/electron-dashboard.db, dashboard-golden.json   # NEW (R7)
    ├── common/mod.rs              # + fixed-offset and two-season converters, dashboard seed helpers
    ├── dashboard.rs               # NEW: shared helpers, SQL figures, validation, plans
    ├── dashboard_dates.rs         # NEW: expiring, expired and monthly, by local date
    └── dashboard_fixture.rs       # NEW: golden replay, SC-003 consistency with specs 4 and 5

scripts/
└── make-dashboard-fixtures.ts     # NEW: current app's actions → dashboard fixture + golden JSON

src/
├── lib/backend.ts                 # 12 methods wired; required days/threshold; getExpiredProducts
├── lib/backend-errors.ts          # + INVALID_DASHBOARD_SETTING
├── lib/bindings.ts                # regenerated
├── services/dashboard.ts          # date hydration, getExpiredProducts
├── pages/dashboard.tsx            # Expired group, overdue flag, error in place of a list
└── i18n/locales/{en,ar}.ts        # + 4 keys

tests/unit/
├── services/dashboard.test.ts     # updated: hydration, new method
├── lib/backend.test.ts            # wiring of the 12 commands
├── pages/dashboard.test.tsx       # updated: Expired group, overdue flag, error message
└── pages/reports.test.tsx         # NEW: cards and charts from the service
```

New message keys (en; Arabic is written in the same change):

| Key | Arabic |
|-----|--------|
| `Expired products` | `منتجات منتهية الصلاحية` |
| `ago` | `مضت` |
| `Expiry warning and low stock threshold must be whole numbers of 0 or more` | `يجب أن يكون تحذير انتهاء الصلاحية وحد المخزون المنخفض أعدادًا صحيحة تساوي 0 أو أكثر` |

`Expired` already exists (`منتهي الصلاحية`, also used on the Inventory page) and is reused unchanged.

The expiring and Expired entries share one layout, with a quantity line (US1, US1/AC7). Expired: title =
product name, subtitle = `<quantity> units`, description = `Expired: <date>`, badge = `<n> day(s) ago` built from the existing `day`/`days` keys and `ago`.

**Structure Decision**: one `dashboard/` domain folder. `figures.rs` holds the SQL-only figures and
`dates.rs` holds the figures that need local dates and `is_overdue`, which `figures.rs` calls, so the
zone logic sits in one file. The money
expressions live in `dashboard/sql.rs`, written to match the expressions in `purchases/list.rs` and
`sales/list.rs`. Tests compare the dashboard's remaining with those modules' remaining on the same
data (SC-003), so they cannot drift apart. The purchases and sales modules are not refactored, to keep
their verified code untouched.

## Phase Notes

- **Phase 0**: research.md R1–R9 resolve every unknown. Nothing is marked NEEDS CLARIFICATION.
- **Phase 1**: [data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
  [quickstart.md](./quickstart.md).
- **Spec amendments made with this plan**:
  - FR-002 and the matching Assumption now say the backend uses the operating system's time zone, the
    same zone the screens use (R1).
  - The Context now lists the four stored date forms (R2).
- **Ordering constraints for tasks** (Principle VI):
  1. Write `scripts/make-dashboard-fixtures.ts`, then generate `electron-dashboard.db` and
     `dashboard-golden.json`. Do not touch the fixtures of specs 1–5.
  2. Add the error code and the `dashboard` module with stub commands registered in all three places.
     Regenerate the bindings, so backend and frontend work can proceed in parallel, as in specs 2–5.
  3. Write the Rust tests (translated, rules, time zones, validation, golden replay, consistency,
     plans) and see them fail.
  4. Implement `sql.rs`, `figures.rs`, `dates.rs`, then `commands.rs`.
  5. Write the frontend tests red. Then update `backend-errors.ts`, `backend.ts`, the service, the
     Dashboard page and the locales.
  6. Run the gates. The manual scenarios (quickstart §3) and the real-data check (§4) are separate
     tasks.
- **Agent context**: add the `dashboard/` folder, the new fixtures and `make-dashboard-fixtures.ts`
  to `CLAUDE.md`'s source layout and commands.

## Complexity Tracking

No new violations. Spec 1's time-boxed deviation continues: pages still import Prisma types where they
did before. The zone source differs from specs 3–5, which send day ranges from date pickers. This spec
has no date picker, and the operating system's zone is the one the screens use (R1).
