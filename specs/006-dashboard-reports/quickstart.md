# Quickstart: Dashboard and reports

How to prove this spec works. Shapes and rules are in [data-model.md](./data-model.md) and
[contracts/ipc-commands.md](./contracts/ipc-commands.md).

## 1. Prerequisites

- Specs 1–5 merged; the repository builds.
- Never run the app against the developer's own `dev.db` or `app.db.adopted`. Use a scratch copy (for
  example of `src-tauri/tests/fixtures/electron-dashboard.db`).

## 2. Automated checks

```sh
cargo test --manifest-path src-tauri/Cargo.toml --test dashboard          # translated tests and rules
cargo test --manifest-path src-tauri/Cargo.toml --test dashboard_fixture  # golden replay
bun run test tests/unit/services/dashboard.test.ts tests/unit/pages/dashboard.test.tsx tests/unit/pages/reports.test.tsx
```

Then run every required gate from `CLAUDE.md`.

Expected:

- The 20 translated reference tests pass; the ones changed by D1 and D9 say so in a comment.
- Time-zone tests pass for UTC+2 and UTC+3 and for all four stored date forms, including the
  daylight-saving case (1 January and 1 July in one request).
- The golden replay matches the current app's output for every clock-independent figure, with D1
  applied.
- Months add up to the cards (within 1e-6).

## 3. Manual checks (scratch database, English then Arabic)

1. **Expiring list**: batches expiring yesterday, today, in 30 days, on day 90 and in 91 days, plus one
   at quantity 0 in the window. With a 90-day window, today, 30 and 90 are listed, soonest first.
   Change the window to 30 in Settings: day 90 disappears.
2. **Expired group**: the batch from yesterday (quantity above 0) appears in the "Expired" group above
   the list, with "1 day ago". Set its quantity to 0: the group disappears.
3. **Stock alerts**: with threshold 15, a product at 15 is listed and one at 16 is not. A product with
   no batches shows "Out of stock". Two products with the same total are ordered by name.
4. **Top 5**: six customers with unpaid sales: the five earliest due dates are listed. A customer due
   today has no "(Overdue)"; one due yesterday has it. A customer with two unpaid sales shows their sum
   and the earlier date. The same for providers.
5. **Reports cards**: for a sale of 3 units at 10, discount 2, paid 20, from a batch bought at 6: total
   sales rises by 20, profit by 10, due from customers by 8. Overpay another sale: due from customers
   does not drop.
6. **Months and the time zone (Windows, primary target, zone Africa/Cairo)**: create a sale dated 1
   July 2025, then check it is stored as 21:00 UTC on 30 June 2025 (Egypt observes daylight saving
   time from 2023). It counts in July 2025 on both charts. Repeat for 1 January 2025 (22:00 UTC on 31
   December 2024): it counts in January 2025. This checks the Windows zone rules for
   Egyptian daylight saving time (research R1).
7. **Invalid setting**: a window saved as 2.5 shows the translated "whole numbers" message in place of
   the expiring list.
8. **Right-to-left**: in Arabic, both pages, the Expired group and the charts lay out correctly; amounts
   show the chosen currency.
9. **Empty inventory**: switch to an inventory with nothing in it: every card shows 0 and every list
   shows its empty state. Switch back: the figures follow the inventory.

## 4. Real data (SC-004, SC-005)

On two identical copies of a production-sized database, one opened by the current app and one by the
new app:

- Compare every figure. Each difference must be explained by D1–D10.
- Hand-compute gross profit for at least 20 sales: batches bought once, bought several times, bought
  again after the sale, and never bought. Each must match the sale's contribution to the Profit card.
- Time both pages from opening to all figures shown: each within 500 ms, and no more than 10% slower
  than the current app.
