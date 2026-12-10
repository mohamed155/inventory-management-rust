# IPC contract: Dashboard and reports

Twelve read-only commands. Each is registered in `collect_commands!` (`lib.rs`), `AppManifest`
(`build.rs`) and `capabilities/main.json` (`allow-<command>`), and typed in `bindings.ts` by
tauri-specta. Every command returns `Result<T, AppError>`. Dates cross the bridge as
`YYYY-MM-DDTHH:MM:SS.mmmZ` (spec 1); the service turns them into `Date`. Rust names are the snake_case
form of the adapter names.

## Adapter methods (names and arguments the pages use, FR-001)

| Adapter method | Command | Arguments | Result |
|----------------|---------|-----------|--------|
| `getTotalSalesAmount` | `get_total_sales_amount` | `inventoryId: string` | `number` |
| `getTotalPurchasesAmount` | `get_total_purchases_amount` | `inventoryId` | `number` |
| `getTotalProfit` | `get_total_profit` | `inventoryId` | `number` |
| `getDueFromCustomers` | `get_due_from_customers` | `inventoryId` | `number` |
| `getDueToProviders` | `get_due_to_providers` | `inventoryId` | `number` |
| `getAllOverduePayments` | `get_all_overdue_payments` | `inventoryId` | `OverduePayments` |
| `getExpiringProducts` | `get_expiring_products` | `inventoryId`, `days: number` (required) | `ExpiringBatch[]` |
| `getExpiredProducts` (new, FR-013) | `get_expired_products` | `inventoryId` | `ExpiredBatch[]` |
| `getLowStockProducts` | `get_low_stock_products` | `inventoryId`, `threshold: number` (required) | `LowStockProduct[]` |
| `getTopUpcomingPayingCustomers` | `get_top_upcoming_paying_customers` | `inventoryId` | `UpcomingPayment[]` |
| `getTopUpcomingPayingProviders` | `get_top_upcoming_paying_providers` | `inventoryId` | `UpcomingPayment[]` |
| `getMonthlyChartData` | `get_monthly_chart_data` | `inventoryId` | `MonthlyPoint[]` |

`days` and `threshold` are optional in today's adapter type; they become required. Both cross the
bridge as `number` (`f64` in Rust) so that a decimal or negative value reaches the validation and
returns a typed error instead of a deserialization failure (research R6).

## Result types (`deny_unknown_fields`, camelCase)

```text
OverduePayments  { totalRemainingAmount: number, count: number }
ExpiringBatch    { name: string, expirationDate: string, quantity: number }
ExpiredBatch     { name: string, expirationDate: string, quantity: number, daysSinceExpiry: number }
LowStockProduct  { name: string, totalQuantity: number }
UpcomingPayment  { name: string, phone: string | null, payDueDate: string, amountDue: number, overdue: boolean }
MonthlyPoint     { month: string /* "YYYY-MM", local month */, sales: number, purchases: number, profit: number }
```

- `count`, `quantity`, `totalQuantity` and `daysSinceExpiry` are 32-bit integers. A stock total that
  does not fit returns `INTERNAL`.
- `payDueDate` is the earliest due instant among the entry's unpaid records.
- `overdue` replaces the page's `new Date(payDueDate) < new Date()` comparison (D7, FR-004).
- `phone` is `null` when the customer or provider has none; the page shows nothing, as today. Today's
  adapter type says `string`; it becomes `string | null`.

## Service mapping (`src/services/dashboard.ts`)

- `expirationDate` and `payDueDate` become `Date`.
- `getExpiringProducts(days)` and `getLowStockProducts(threshold)` keep their signatures and pass the
  value through unchanged.
- New `getExpiredProducts()`.
- Errors go through `unwrap`, so a `BackendError` carries the translated message.

## Ordering

| Result | Order |
|--------|-------|
| `ExpiringBatch[]` | expiry instant, then product name, then batch id |
| `ExpiredBatch[]` | expiry instant (longest expired first), then product name, then batch id |
| `LowStockProduct[]` | total, then name, then product id |
| `UpcomingPayment[]` | earliest due instant, then name, then customer or provider id; at most 5 |
| `MonthlyPoint[]` | month, oldest first |

## Errors

| Code | When | Message key (en) |
|------|------|------------------|
| `INVALID_DASHBOARD_SETTING` (new) | `days` or `threshold` is negative, not finite or not a whole number; `detail` is `"days"` or `"threshold"` | `Expiry warning and low stock threshold must be whole numbers of 0 or more` |
| `DB_BUSY`, `DATABASE`, `INTERNAL` | as in spec 1 | existing |
