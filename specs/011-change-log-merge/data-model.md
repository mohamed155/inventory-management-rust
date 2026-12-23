# Data model: Change log, merging and conflict detection

Migration `20261222000000_change_log`. Decisions are in [research.md](./research.md).

## Changed tables

| Table | Change |
|---|---|
| `Inventory` | + `currency TEXT` (nullable; `CHECK` in EGP, USD, EUR, SAR, AED, GBP) |

The other business tables keep their columns. Nullable is only for the moment between the migration and the
currency handover (R12); a new inventory always has one.

## New tables: shared (included in backups)

**Device**: `localId INTEGER PK`, `deviceId TEXT UNIQUE`. Short numbers keep the log small.

**Change**: the log. Never updated except `status`; never deleted (trigger).

| Column | Notes |
|---|---|
| `id INTEGER` | primary key, local only; the target of `PendingOp.changeId` |
| `device`, `seq` | unique; `device` → `Device.localId` |
| `clockMs`, `counter` | agreed order, then `deviceId`; indexed |
| `formatVersion`, `appVersion` | |
| `userId`, `userName` | nullable, no foreign key; null only when the envelope's `start` is true and no user is known. "Before upgrade" is read from `start`; it is not a column |
| `recordedAt` | wall time, for display |
| `payload BLOB` | the exact received or created bytes, envelope and body |
| `status` | `waiting`, `ready`, `needs_update`, `rejected` |

**ChangeTouch**: `recordType`, `recordId`, `device`, `seq`, `role` (`write`, `child`, `refer`). Primary key in that
order. Finds the changes of a record; rebuildable. Inventory `child`
rows are read only when checking an inventory's delete.

**SyncDataset**: one row, `datasetId` (nullable: a new install).

**BatchBaseline**: `batchId PK`, `quantity`. From starting changes only.

**PaidRemainder**: `recordId PK`, `amount REAL`. The sub-cent part of an old paid amount.

**AppliedAmount**: `recordId PK` (movement or payment), `applied INTEGER`, `held INTEGER`. A row exists only when the
applied amount differs from the full one. `0 ≤ |applied| ≤ |full|`, same sign.
`held` is 1 for a row of a held branch or a repeated delete (applied 0, hidden from history), else 0. It is not a
unit count: a row only partly applied for lack of stock has `held` 0.

**FieldHead**: `recordId`, `field`, `device`, `seq`. The applied write of a field changed since creation; absent means
the creating change. A cache used to fill `replaces`; rebuildable.

**Conflict**: `id PK`, `type`, `scopeId`, `field`, `state` (`open`, `resolved`, `needs_review`), `units` (shortage only).
**ConflictPart**: `conflictId`, `device`, `seq`, `role` (`applied`, `held`, `involved`), `recordType`, `recordId`. Held values are
read from the log, so they are never copied or lost.

**SignInBlock**: `userId PK`, `reason` (`delete_held`, `password_conflict`, `username_held`).

`edit_delete` and `add_delete` are shown types of one kind in the ID (R5).

Conflict types: `field`, `edit_delete`, `items`, `count_correction`, `paid_correction`, `duplicate_username`,
`duplicate_phone`, `last_admin`, `last_inventory`, `payment_range`, `add_delete`, `combined_rule`, `shortage`, `resolution`.

## New tables: local only (not in backup counts, not compared)

**DeviceSelf**: one row, `device`, `lastSeq`. Cleared in exports, replaced on restore (R11).
**SyncState**: one row, `mode` (`none`, `local`, `apply`), `currentChange`, `currencyPending`.
**PendingOp**: `n PK`, `changeId` (deferred foreign key), `tableName`, `rowId`, `op`, `columns`. Empty outside a transaction.
**ConflictNote**: `conflictId`, `note`, `createdAt`. "Closed automatically" history (R5).
**SyncDiagnostic**: `createdAt`, `code`, `device`, `seq`. Never names, phones, amounts, passwords or conflict ids.

## Records and scopes

| Record | Contains | Refers to |
|---|---|---|
| Inventory | everything with its `inventoryId` | |
| User | | |
| Customer, Provider | | Inventory |
| Product | its batches | Inventory |
| ProductBatch | its movements | Product |
| Sale, Purchase | items, payments | Inventory, User, Customer or Provider, Product, ProductBatch |

An edit or addition inside a record counts as touching every record that contains it, up to the inventory.

## Fields

| Kind | Fields |
|---|---|
| Registers | every editable column: names, username, password, role, phone, address, description, prices, dates, discount, currency, `customerId`, `providerId`, `isExpirable` |
| Units | `items` of a sale or purchase, with their movements and a correction payment from the same edit |
| Never equal | `count_correction` per batch, `paid_correction` per sale or purchase |
| Latest wins, no conflict | `updatedAt` |
| Derived, not logged | `quantity`, `paidAmount` |

A purchase sets its products' `unitPrice` and `isExpirable`. Two devices that buy one product at different
prices therefore get a `field` conflict on its price. Both purchases apply in full.

## Triggers

| Trigger | Change |
|---|---|
| Capture (12 tables × insert, update, delete) | new (R1) |
| `stock_movement_apply` | uses `AppliedAmount`; silent in mode `apply` |
| `payment_apply_sale`, `payment_apply_purchase` | sum applied amounts + `PaidRemainder`; silent in mode `apply` |
| `product_batch_not_negative_insert` | exempts a matching negative baseline in mode `apply` |
| `product_batch_not_negative_update` | exempts, in mode `apply`, a batch with a negative baseline whose new value is not below it |
| `*_no_update`, `*_in_use` | kept |
| `stock_movement_no_delete`, `payment_no_delete` | kept (they already allow a delete with the parent) |
| `change_no_delete`, `change_no_update` (all but `status`) | new |

## Invariants (checked in tests; 1–3 also at startup)

1. `quantity` = baseline (or 0) + applied amounts of movements after it. For starting movements: their sum equals the
   baseline.
2. `round(paidAmount × 100)` = sum of applied payment cents.
3. No batch is below 0, except one whose baseline was, and it is never below that baseline. The startup check does
   not list a record whose inventory is missing (only old data holds one), because an issue belongs to an inventory.
4. Every device's `seq` has no gaps among non-waiting changes.
5. Incremental state = `rebuild_all` state.
6. No surviving record refers to a deleted one.
7. `SyncState.mode = 'none'` and `PendingOp` is empty outside a transaction.

## States

**Change**: received → `waiting` → `ready`; or `needs_update` → `ready` or `rejected` after an update; or `rejected` (final).

**Conflict**: `open` → `resolved` → `needs_review` when a recomputation shows it no longer exists. An open conflict that no
longer exists is removed and leaves a local note. An unseen branch arriving after a resolution makes it `open` again.

## Storage notes added during implementation

- `Change.payload` is stored zlib-compressed. Exchange, the reused-ID comparison and the size limits use the
  uncompressed bytes. Decompression is capped at 64 MiB.
- `Change.resolves` marks a change holding a resolution (partial index `Change_resolves_idx`).
- Indexes: `Conflict(scopeId)`, `ConflictPart(recordId)`, and waiting changes.
- A change left out because it reuses an ID is marked in `ChangeTouch` with `recordType` `Ignored`; the diagnostic
  is `rejected: a reused id`.
- Upgrade: a row with a missing reference, directly or through another such row, gets no starting change and stays
  only in its own database. The counts go to `SyncDiagnostic` and the log.
- Accepted limit: an upgraded device keeps a record its peers deleted while one of its left-out rows refers to it
  (for example the batch and customer of an orphan sale). The device has received the delete, so its business data
  differs from its peers' there. Later saves to such a record still work and converge. Only received changes can
  cause this.
