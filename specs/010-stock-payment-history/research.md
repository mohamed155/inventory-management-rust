# Research: Stock movements and payment records

Phase 0 for [plan.md](./plan.md). Each item records the decision, why, and what was rejected. Code
references are to the state of `main` at `51aba7d`.

## R1. Who writes a batch quantity

**Facts.** `ProductBatch.quantity` is written in six places: `products/repo.rs` (create, and `update`
sets it directly), `purchases/write.rs` (receive, edit, delete: `quantity ± ?`), `sales/write.rs`
(allocate, edit puts all stock back, delete puts it back).

**Decision.** `ProductBatch.quantity` stays as a stored copy (FR-004). After the upgrade, the only
thing that changes it is an `AFTER INSERT ON StockMovement` trigger
(`UPDATE ProductBatch SET quantity = quantity + NEW.change`). Every `UPDATE ProductBatch SET quantity`
and every non-zero `INSERT INTO ProductBatch (... quantity ...)` in Rust is replaced by "insert the
batch with quantity 0, then insert movements". A test greps the sources so no new direct write appears.

**Why.** Keeps every list, dashboard and report query unchanged (FR-005, FR-043): they keep reading
`quantity`. One writer makes "quantity = sum of movements" true by construction, and the startup check
(R9) proves it.

**Rejected.** Computing quantity on every read from `SUM(change)`: touches every product, sale-dialog
and dashboard query and slows them (FR-005). Keeping direct writes plus movements written beside them:
two writers can drift.

## R2. Net change on a sale edit while keeping allocation identical

**Facts.** `update_with_items` adds every old item back to its batch, deletes the items, then
re-allocates with `SELECT id, quantity FROM ProductBatch WHERE productId = ?1 AND quantity > 0 ORDER BY …`.
Adding the stock back first is what lets allocation see it.

**Decision.** Allocate against an **effective quantity**: current quantity plus what this sale held in
that batch before the edit. The old per-batch totals go into a `TEMP` table (`_sale_edit_held`, dropped
at the end of the transaction). The allocation statement becomes
`SELECT b.id, b.quantity + COALESCE(h.quantity, 0) FROM ProductBatch b LEFT JOIN temp._sale_edit_held h ON h.batchId = b.id WHERE b.productId = ?1 AND b.quantity + COALESCE(h.quantity, 0) > 0`
with the **same ORDER BY text**. After allocating every line, the code compares old and new totals per
batch and inserts one `sale_edited` movement per batch whose total changed (FR-013). Create uses the
same function with an empty held table, so create and edit share one code path.

**Why.** The order clause is untouched, so the spec 5 golden replay (`sales-golden.json`) still
passes, including legacy date formats. No reversal movement is ever written.

**Rejected.** Writing a reversal and a new deduction, then hiding them in the history: breaks FR-013
and doubles movement counts. Allocating in Rust over rows read in the original order: same result, but
duplicates the order logic that spec 5 pinned in SQL.

**Purchases.** `purchases/write.rs` already computes a per-batch delta on edit (`current + delta`,
lines ~530–590). It is kept; each non-zero delta becomes one `purchase_edited` movement. A purchase
line may add to an existing batch shared with other purchases (batches are matched by product and
dates); that is still one movement on that batch.

## R3. "Never below 0" in the database, while keeping old negatives

**Decision.** Two triggers on `ProductBatch`:

- `BEFORE INSERT … WHEN NEW.quantity < 0` → `RAISE(ABORT, 'NEGATIVE_STOCK')`.
- `BEFORE UPDATE OF quantity … WHEN NEW.quantity < 0 AND NEW.quantity < OLD.quantity` →
  `RAISE(ABORT, 'NEGATIVE_STOCK')`.

A batch that is −2 after the upgrade may rise (to −1 or to 5) but never fall. Allocation already
filters `quantity > 0`, so no sale takes stock from it with no new code (FR-044). Rust still checks
first and returns `INSUFFICIENT_STOCK` with today's detail; the trigger is the backstop and maps to the
same code if ever reached.

**Rejected.** `CHECK (quantity >= 0)`: needs a table rebuild, which fails on any existing negative row
and would force us to change data (clarification 1).

## R4. Refusing deletes of used batches and products

**Facts.** `SaleItem.batchId`, `SaleItem.productId`, `PurchaseItem.batchId` and
`PurchaseItem.productId` are `ON DELETE CASCADE` (migration `fix_cascade_chain`). `products::repo::delete`
already refuses a used batch in code (`BATCH_IN_USE`). There is no product delete command;
`backend.ts` maps `deleteProduct` to `rejectNotImplemented`.

**Decision.** `BEFORE DELETE` triggers on `ProductBatch` and `Product` raise `BATCH_IN_USE` /
`PRODUCT_IN_USE` when a `SaleItem` or `PurchaseItem` references the row (FR-030). No item table is
rebuilt. `deleteProduct` stays not implemented; the trigger guarantees the rule if a delete path is
ever added. Inventory deletion keeps working because `inventories::repo::delete` deletes the
inventory's sales and purchases (and their items) before the inventory row; a test proves the whole
inventory, including movements, payments and data issues, is removed (FR-033).

**Rejected.** Rebuilding `SaleItem`/`PurchaseItem` with `ON DELETE RESTRICT`: a large rebuild of
the two busiest tables for the same guarantee.

## R5. Immutability and what deletes cascade

**Decision.** `StockMovement` and `Payment` have `BEFORE UPDATE` triggers that always abort, and
`BEFORE DELETE` triggers that abort **while the parent still exists**:

- a movement may only disappear when its batch is gone (`WHEN EXISTS (SELECT 1 FROM ProductBatch WHERE id = OLD.batchId)` → abort);
- a payment may only disappear when its sale or purchase is gone.

`StockMovement.batchId` is `ON DELETE CASCADE`; `Payment.saleId`/`purchaseId` are `ON DELETE CASCADE`.
So movements leave only with their batch (allowed only for an unused batch, R4, or with its
inventory), and payments only with their sale or purchase (FR-024) or inventory.

`StockMovement.saleId`, `StockMovement.purchaseId`, `StockMovement.userId` and `Payment.userId` have
**no foreign key**. An `ON DELETE SET NULL` would be an UPDATE on an immutable row, which the
`*_no_update` triggers abort, so deleting a sale or a user would fail. They are plain ids: a sale's
movements keep its id after the sale is deleted, and readers show a link only when a LEFT JOIN still
finds the sale. User deletion keeps its existing rules (spec 1); the history shows the copied
`userName`.

**Result (T005, `tests/ledger_triggers.rs::cascaded_child_trigger_does_not_see_deleted_parent`):** the
parent is already invisible. SQLite performs an `ON DELETE CASCADE` after the parent row is deleted, so a
cascaded child's `BEFORE DELETE` trigger sees no parent. Two temporary probe triggers recorded `0` for a
movement cascaded from its batch and for a payment cascaded from its sale. The guards above
(`WHEN EXISTS …`) are present in that test, so a visible parent would have aborted the cascade; the cascade
succeeded. Consequence: the `TEMP` flag fallback is not used, and the cascades need no explicit child deletes
(T035 still runs its own check).

**Spec note.** Story 3 AC3 lets an unused batch be deleted, but that batch has at least its
starting-quantity movement, while FR-011 allowed deleting movements only with the inventory. This plan
lets movements go with their batch, which can only happen when no sale or purchase ever used it. FR-011
is reworded to match (see plan, "Spec changes").

## R6. Money storage (FR-003, clarification 3)

**Decision.** `Payment.amountCents INTEGER`. `Sale.paidAmount` and `Purchase.paidAmount` stay `REAL`
as stored copies, always **recomputed** (`= (SELECT SUM(amountCents) FROM Payment …) / 100.0`) by an
`AFTER INSERT ON Payment` trigger, never incremented. Prices, discounts and item amounts stay `REAL`,
unchanged. The IPC values stay `f64` amounts (`paidAmount`, `amount`): conversion to cents happens in
Rust (`(amount * 100).round()`, rejecting non-finite values and more than 2 decimals beyond a 1e-9
tolerance).

**Why.** Adding payments is the only place where many values are summed and stored; summing integers
is exact. Keeping the other columns `REAL` leaves every list, dashboard and report query, every golden
fixture and SC-001's comparisons untouched.

**Consequence for FR-045.** Only paid amounts are converted, and even they are not changed (R7):
the `before_upgrade` payment holds the value rounded to the cent, while `paidAmount` keeps its exact
old value. Prices and discounts are not converted.

**Rejected.** Converting every money column to cents: rewrites every money query and fixture and
changes the representation Principle IV pins, for no gain this spec needs. Storing payments as `REAL`:
fails FR-003. Decimal text: SQLite cannot sum it.

## R7. Paid amounts with more than two decimals

**Facts.** Screens show amounts with `toFixed(2)` (dialogs, `lib/invoice.ts`); status uses spec 4's
0.005 tolerance; remaining zeroes noise below 1e-6 (`dashboard/sql.rs`). Constitution I: converting
existing data "MUST keep all … payment totals the same", and listing a change does not make it allowed.

**Decision (revised after /speckit-analyze, finding C1).** The upgrade never changes `paidAmount`.
A paid amount such as 33.333 gets a `before_upgrade` payment of 3333 cents, and `paidAmount` stays
33.333. The payment triggers keep that sub-cent remainder when later payments are added
(data-model.md, `payment_apply_sale`), so it never changes silently. Invariant 2 compares
`round(paidAmount * 100)` with the cents, so the record is consistent. Every such record gets a
`DataIssue` of kind `rounded` (detail: the exact paid amount), which tells an admin that the payment
history shows 0.003 less than the stored paid amount; acknowledging it closes the notice. Every
displayed figure, total, remaining and status is therefore identical to before for **every** record,
including these. This replaces clarification 3's "round each amount", which conflicted with
Constitution I.

## R8. The upgrade as one migration

**Facts.** `startup::migrate::apply_migration` runs each embedded migration inside `BEGIN IMMEDIATE`,
with foreign keys off, compares `PRAGMA foreign_key_check` before and after, records the name, and
rolls back on any error. Startup takes a pre-migration backup when anything is pending
(`BackupKind::Premigration`, 3 kept). The failure path already shows the translated
`DB_MIGRATION_FAILED` dialog and leaves the file as it was.

**Decision.** One new hand-written file, `src-tauri/migrations/20261221000000_stock_payment_history/migration.sql`,
added to `CHECKSUMS`. It creates the tables, indexes and triggers, then fills them with
`INSERT … SELECT`. IDs are generated in SQL as random UUID v4 text from `randomblob(16)`, matching the
format of `uuid::Uuid::new_v4()`. Order inside the file: tables → backfill movements → opening
balances → backfill payments → `DataIssue` rows → triggers last (so the backfill does not fire the
quantity and paid triggers and change any stored value).

**Tests that must change, with reasons** (Principle VI: a weakened test must be justified):

- `tests/migrations.rs::embedded_migration_names_are_exact_and_byte_sorted`: add the new name.
- `migrations_have_no_transaction_control_or_trigger_statements`: it splits on `;`, which breaks inside
  trigger bodies, and forbids triggers. Copied Electron migrations keep both rules. Tauri-only
  migrations (name ≥ `20261221000000`) may contain `CREATE TRIGGER … BEGIN … END;`, and the
  transaction-control check skips trigger bodies. The test lists the Tauri-only names explicitly.
- Fault injection (`apply_pending_with_fault_injection`) already targets the last migration, which
  is now this one: SC-005 for the upgrade reuses it.

**Rejected.** Doing the backfill in Rust after the SQL migration: two steps, two failure points, and a
window where tables exist but are empty.

**Downgrade risk.** An older Tauri build ignores the unknown migration record (existing behavior,
`fresh_database_migrates_once_and_preserves_unknown_records`) and would write quantities and paid
amounts directly, breaking invariants 1 and 2 without an error. The updater only moves forward, so
this needs a manual reinstall; if it happens, the startup check (R9) of the next new version lists
every affected record as `mismatch`.

## R9. Startup consistency check (FR-004)

**Decision.** After migrations, startup runs two grouped queries:
batches where `quantity <> COALESCE(SUM(change), 0)`, and sales/purchases where
`round(paidAmount * 100) <> COALESCE(SUM(amountCents), 0)`. Each mismatch is written as an open
`DataIssue` of kind `mismatch` (idempotent: one open issue per record and kind). Nothing is changed.
It runs on the startup thread after the window is shown, not before the login screen, so the 2 s
cold-start budget is unaffected; tests run the same function directly. Expected cost on 100k movements
with the `(batchId)` index: one indexed aggregate, measured in quickstart §4.

## R10. The acting user and the admin check

**Facts.** There is no backend session. Sales and purchases already take `userId` from the frontend
(`useCurrentUserStore`). Payment updates, batch edits and deletes take no user. The only admin check
(`backup::auth::check_admin`) asks for the admin's username and password again.

**Decision.** Every command that writes a movement or payment gets a required `userId`, validated to
exist in `User` (`NOT_FOUND` otherwise). Movements and payments store `userId` (a plain id with no foreign key, R5)
plus `userName`, a copy of the username at that time, so the history survives a user deletion.
Admin-only actions (changing a record that has an open `DataIssue`, acknowledging a `rounded` issue)
check that the given `userId` has role `admin` and return `NOT_ADMIN` otherwise.

**Why.** Same trust model as sales and purchases today: the frontend is the only caller, behind the
login and lock screens. Spec 13 (pairing) will introduce device identity; a session can come then.

**Rejected.** Asking for the admin password on every fix (`check_admin`): right for backups, too much
friction for routine corrections. A new backend session: wider change than this spec needs.

## R11. Real databases for SC-001 (public repository)

**Decision.** `tests/upgrade_real.rs`, `#[ignore]` by default, reads every `*.db` under the folder in
`IM_REAL_DB_DIR`, copies each to a temp folder, records every batch quantity, paid, remaining, status,
dashboard figure and report figure through the existing Rust functions, runs the migration, records
them again and asserts equality with no exceptions (R7: the upgrade never changes a paid amount). Real databases are never
copied into the repository or fixtures. CI runs the committed fixture databases (`electron-*.db`)
through the same test body, which is not ignored.

## R12. Interrupting a sale (SC-005)

**Decision.** Two kinds of test. (1) Rollback: the existing pattern of a `TEMP` trigger that raises on
the N-th write, now also on `StockMovement` and `Payment` inserts, for create, edit and delete of sales
and purchases, batch corrections and payments. (2) A real kill: the test binary re-runs itself as a
child process (`--exact` on a helper test gated by an env var) that starts a sale transaction, signals
the parent, and blocks; the parent kills it, reopens the database and checks it is either fully saved
or unchanged, then runs the startup check. The same is done once during the migration.

## R13. History queries and performance

**Decision.** Batch history: `SELECT …, SUM(change) OVER (ORDER BY createdAt, rowid) AS resultingQuantity
FROM StockMovement WHERE batchId = ?1`, returned newest first. Payments: by `saleId` or `purchaseId`,
newest first. Indexes: `StockMovement(batchId, createdAt)`, `Payment(saleId)`, `Payment(purchaseId)`,
`DataIssue(inventoryId, resolvedAt)`. Existing list queries are not changed except to add one
`EXISTS` against `DataIssue` for the warning badge; `EXPLAIN QUERY PLAN` pins it to the index.
