# Quickstart: validating stock movements and payment records

Phase 1 for [plan.md](./plan.md). Shapes are in [contracts/ipc-commands.md](./contracts/ipc-commands.md)
and tables in [data-model.md](./data-model.md).

## 1. Prerequisites

- The repository gates from `CLAUDE.md` pass on `main`.
- For §4, a folder of real database copies outside the repository, for example
  `~/im-real-dbs/*.db`. Never copy them into the repository (it is public).

## 2. Automated gates

Run the required gates from `CLAUDE.md`. Expected: all pass, and `git diff --exit-code src/lib/bindings.ts`
is clean after regenerating bindings. The tests this spec adds:

| Test file | Proves |
|---|---|
| `src-tauri/tests/stock_movements.rs` | every stock operation writes the right movements, net on edit; invariants after each step (SC-002); story 1 AC1 (+10, −4, +1, −2 → 5) |
| `src-tauri/tests/payments.rs` | 600 + 400 = 1000 Paid; 600 + 0.50 = 600.50; edit correction −50; `PAID_EXCEEDS_TOTAL` (SC-003) |
| `src-tauri/tests/deletion_rules.rs` | used batch and product refused by code and by the database; invoice unchanged; inventory delete removes everything (SC-004) |
| `src-tauri/tests/upgrade.rs` | backfill on the committed `electron-*.db` fixtures: every quantity, paid, remaining, status, dashboard and report figure identical; negative, out-of-range and rounded records listed (SC-001 on fixtures) |
| `src-tauri/tests/interruption.rs` | rollback at every write step; killed child process during a sale and during the upgrade (SC-005) |
| `src-tauri/tests/migrations.rs` (changed) | new migration name and checksum; triggers allowed only in Tauri-only migrations |
| `tests/unit/...` (vitest) | services hydrate the new shapes; history dialogs; note field; payment dialog sends `userId`; issue badge; en/ar keys present |

## 3. Manual checks (`bun run tauri dev`, then a phone build)

1. Create a product with a batch of 10. Sell 4. Edit the sale to 3. Edit the batch quantity to 5 with
   the note "count". Open the batch history: four rows, newest first: −2 stock correction "count"
   (resulting 5), +1 sale edited (7), −4 sale (6), +10 starting quantity (10). Each row shows your
   username and the time.
2. Create a sale of 1000 with 600 paid. Update Payment 400: paid 1000, remaining 0, Paid. Open the
   payment history: 400 and 600.
3. Try Update Payment 0 and remaining + 0.01: both refused with the translated message; the dialog
   stays open.
4. Edit the sale's paid amount from 1000 to 950: a correction of −50 appears in the history.
5. Lower an item price so the total is below the paid amount: refused with the translated message.
6. Delete the sale: the batch history shows "sale deleted" with the reference and no link.
7. Try to delete a batch used on a purchase: refused with the translated message.
8. Switch to Arabic, then to a phone-width window or a phone: both history lists are right to left and
   need no horizontal scrolling.
9. Log in as a worker: the "needs attention" section is not shown; editing a flagged batch is refused.

## 4. Upgrade on real databases (SC-001, SC-006)

```sh
IM_REAL_DB_DIR=~/im-real-dbs cargo test --manifest-path src-tauri/Cargo.toml --test upgrade_real -- --ignored --nocapture
```

Expected for each database: "0 differences" for every record (including those listed as `rounded`), the list of
`negative_stock`, `paid_out_of_range` and `rounded` issues, and timings for the migration, the startup
check, the first page of each list, the dashboard and the reports, before and after. Pass: after is no
slower than before by more than 10% on the same machine; the startup check stays under 200 ms.

Then open one upgraded copy with `bun run tauri dev` (pointing the dev database at the copy) and log in
as an admin: the flagged records appear in Settings → "Needs attention" and show a warning in their
lists. Correct a negative batch to 0: its issue closes.

## 5. Upgrade failure

```sh
cargo test --manifest-path src-tauri/Cargo.toml --features fault-injection --test migrations
```

Expected: the database bytes are unchanged after the injected failure, and the startup dialog shows the
translated `DB_MIGRATION_FAILED` message.
