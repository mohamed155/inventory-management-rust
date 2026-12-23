# Research: Change log, merging and conflict detection

Phase 0 for [plan.md](./plan.md). Each item records the decision, why, and what was rejected. Code
references are to `main` after spec 010 (`8c7330c`) plus PR #3.

## R1. Capturing every write

**Facts.** Twelve tables hold business data: `User`, `Inventory`, `Customer`, `Provider`, `Product`,
`ProductBatch`, `Purchase`, `PurchaseItem`, `Sale`, `SaleItem`, `StockMovement`, `Payment`. They are written
from six Rust modules, and deletes cascade.

**Decision.** Triggers on those tables, driven by `SyncState.mode`:

| Mode | Effect of a write |
|---|---|
| `none` (always, outside a logged transaction) | `RAISE(ABORT, 'UNLOGGED_WRITE')` |
| `local` | a row in `PendingOp`: table, row id, insert/update/delete, and which columns changed |
| `apply` | nothing; the merge code is writing the result of logged changes |

Every write goes through `sync::LoggedTransaction::begin(conn, actor)` … `commit()`. Commit reads the final
rows, builds one change, validates it with the same validator used for received changes, inserts it and
returns to `none`. `PendingOp.changeId` is a `DEFERRABLE INITIALLY DEFERRED` foreign key to `Change`, so a
commit that skipped that step fails. Opening a connection resets `mode` to `none`, in case a raw commit left it
behind.

Migrations run with foreign keys off, so the guard is inactive there, and rebuilding a table drops its
triggers. Rule for later migrations: one that changes business data must log it through a Rust step, and one that
rebuilds a table must create its capture triggers again. A test checks that all 36 exist after migrating.

**Checked** with SQLite 3.54.1: an unlogged insert is refused; a commit without its `Change` row fails with
`FOREIGN KEY constraint failed`; rows removed by `ON DELETE CASCADE` are captured.

**Why.** FR-010 and SC-003 hold by construction, including for writes added later. An older app version
opened on the upgraded database can't write unlogged data either.

**Rejected.** Building changes by hand in each repository function: one forgotten call is silent data loss.
SQLite's session extension: it records rows, not who did what, and has no commit guard.

**Found while implementing**: the capture triggers also fire while migrations run (turning foreign keys off does
not stop `RAISE`). A later migration that writes or deletes business rows must set mode `apply` itself, or startup
fails with `DB_MIGRATION_FAILED`.

## R2. What a change contains

**Decision.** One user action is one change. It has a stable **envelope** and a versioned **body**
([contracts/change-format.md](./contracts/change-format.md)).

- Identity is `(deviceId, seq)`, with `seq` counting up from 1 without gaps per device.
- `seen` is a vector: for each device, the highest `seq` that was **no longer waiting** here. Waiting changes are
  never in it: the user has not seen their effect, and claiming otherwise would let an edit silently overwrite
  them. A later change of a waiting change's device waits too, so the vector has no gaps.
- `unapplied` lists the changes covered by `seen` that are `needs_update` here. Every rule that asks "had this
  change seen that one?" (fields, deletes, resolutions) treats them as **not** seen.
- `touches` lists the records written or referred to, so an app that can't read the body still knows what it
  concerns (FR-052). For a readable body they are computed again, and a mismatch is rejected.
- The body lists operations. An update carries only the fields that really changed, and for each the write it
  `replaces` (R4).
- `quantity` and `paidAmount` are never logged as fields: they are derived. `updatedAt` is logged but never
  conflicts; the latest wins.
- Payloads are stored and passed on byte for byte.

**Normalising.** A row deleted because its parent is deleted is dropped, so deleting an inventory is one
operation, not one per sale. `sales::update_with_items` and `purchases::update_with_items` re-create every
line on any edit; they must instead keep the old rows when the lines and their batches are unchanged.
Otherwise changing a due date would count as an item edit and conflict.

**Exact numbers.** Values are read by Rust from the final rows and written by `serde_json` with its
`float_roundtrip` feature. Measured on 2,000,000 amounts: without the feature 232,274 came back changed; with it,
0. SQLite's `json_object` is not used for values: it writes 0.1 + 0.2 as 0.3.

**Stored compressed.** `Change.payload` holds the zlib deflate (`flate2`) of the exact bytes. Without it a
typical year's log was 111 MB, over the R13 limit. Exchange, comparisons and size limits use the uncompressed
bytes, so the format does not change. Reading inflates to at most 64 MiB and refuses trailing bytes.

A compressed payload cannot be searched, so the row also has `resolves`, set when the change is stored, from
its parsed operations (not the text, which JSON may spell with escapes). A body this app cannot read counts as
one that may resolve: the column is never updated, and a later app may read the body. The cost of a wrong 1 is
speed only, but it lasts: once such a change is `ready`, every later replay on that database reads the whole
log, as it does after one real resolution.

**Rejected.** A binary format: smaller, but a new dependency and hard to inspect. A preset compression
dictionary: smaller still (38 MB), but it would have to ship unchanged in every version.

## R3. Agreed order and delivery

**Decision.** The agreed order sorts by `(clockMs, counter, deviceId)`, a hybrid logical clock. A new change
takes the later of the device's time and the highest clock among **all changes it had seen, its own included**, applied, set
aside or rejected, and raises `counter` when the time did not move. (Using only applied changes would create
changes that fail the check on the clock.) So it always
sorts after everything its device had, even if a clock is wrong. The real wall time is stored separately as
`recordedAt`, for display only. A device whose clock is years ahead pushes the others to its `clockMs`; order
then continues by `counter`.

Delivery is **causal**: a change is *ready* only when its device's previous change and everything in its
`seen` vector have been received. Until then it waits (FR-021). When it is ready:

1. It becomes `needs_update` too if a `needs_update` change is in what it had seen (its `seen`, or its own device's
   earlier changes) and **not** in its `unapplied`, and both concern the same record. That means: this change lists as `write` or `refer` a record the other one
   writes. A `child` link counts only when no readable change creates that record. This is checked **first**;
   otherwise the next check would reject it for good.
2. If it refers to a record that is unknown in everything it had seen, or its clock is not after everything it had
   seen, it can never become valid: `rejected`.

Rule 1 uses only what the change itself says, and what it had seen has always arrived before. So the status never
depends on arrival order. A change made without the newer one, for example by another old app, applies normally:
a shop with an old phone can keep selling to a customer that a newer PC edited.

**The checks of a body version never change.** Two app versions that judged the same change differently would
diverge. Any new or changed rule needs a new body version.

A change whose envelope is valid but whose body is not is kept in the log as `rejected`: never applied, but
counted as received and passed on, so every device rejects it the same way and later changes are not stuck.
A change whose envelope is invalid is not stored and is offered again at the next exchange. The contract says
which check belongs to which group. The limits on `clock` are envelope checks, so no stored change can push
other clocks out of range.

**Why.** The set of ready changes depends only on the set received, which gives FR-020. The vector also
serves as the summary for "what am I missing" (FR-015).

**Rejected.** Device clocks alone (FR-013). A plain counter without time: correct, but "earlier" would no longer
mean roughly earlier in real life, which matters for who got the last units.

## R4. State is computed, not patched

**Decision.** Current data is a pure function of the ready changes. Receiving a change set stores the
changes, finds the affected records, recomputes those records from their logged changes in agreed order, and
writes only the differences. Nothing is undone or patched. `sync::replay::rebuild_all` recomputes
everything; tests check that the incremental result equals it, and the app uses it after an update that can
read changes it had set aside.

Phases, in order:

1. **Ready** changes (R3), minus rejected ones and those waiting for an update.
2. **Deletes.** A delete applies unless some change it had not seen writes to, adds to or refers to the record
   (or anything inside it). Deletes of the same record never count against each other. Then, after phase 6,
   a **closure**: any record that a surviving record refers to survives too, so its delete is held. This repeats,
   with phases 3–6, until nothing changes. It ends, because deletes only move from applied to held. Example:
   one device deletes a sale and then its customer, and another edits the sale's due date. The sale comes
   back, so the customer must too.
3. **Fields and units.** Each field is a register. A write applies only if it replaces the write that is
   currently applied. Otherwise it is held. The items of a sale or purchase with their movements, and a
   correction payment made in the same edit, are one unit. Stock and paid corrections are registers whose
   value never counts as equal (FR-024).
4. **Uniqueness**: phones per inventory and table, and usernames, claimed in agreed order.
5. **Combined rules**: a sale or purchase total must stay ≥ 0; the later unit is held.
6. **Last admin and last inventory**, in agreed order.
7. **Stock** (R6). 8. **Payments** (R7). 9. **Access** (R8).

**Why.** Convergence follows from the shape instead of from many special cases. A held delete or a
restored inventory needs no extra code: the records are simply computed as present.

**Rejected.** Applying changes one by one with undo: every rule needs an inverse. A general CRDT library: it
merges silently, and Principle X forbids that.

## R5. Conflicts and their IDs

**Decision.** Because each write names the write it replaced, the writes of a field form a tree. Two or more
different values replacing the same write are a **fork**, and each fork is one conflict:

`conflictId = hash(type, record, field, fork point)`

- The branch that starts earlier in agreed order applies, with its latest value. The other branches' latest
  values are held. A branch is the spec's *side*.
- Movements and correction payments are **differences**, not values. So on the applied branch every one of them
  counts, and on a held branch none does. Example: one device corrects 7 → 5 → 4 (−2, −1). If its branch
  applies, stock is 4; using only the latest would give 6.
- A third concurrent edit replaces the same write, so it joins with the same ID, whichever arrives first.
- A later, separate dispute has another fork point, so another ID. A fork inside a branch is its own conflict.
- Branches with the same value are one branch; its identity is `hash(parent, value)`.
- An edit made while a conflict is open replaces the applied write, so it extends that branch and the held
  value stays held (FR-044).

Conflicts without a field (duplicate, last admin, shortage, payment, combined) use the record or scope as the
key. After a resolution, what each change had seen decides: a change made without seeing the resolution reopens
the same conflict; one made after seeing it starts a new dispute, whose key includes that resolution.

`edit_delete` and `add_delete` share one kind, "delete", in the hash. The shown type is derived, so the ID stays the
same when first an edit and later a new sale arrives.

A duplicate stays a conflict, with the value held, even if the first record later gives up the phone or username.
Only a resolution, or a received change showing there never was a duplicate, frees it (FR-044).

**Local saves count too.** Deleting a short sale, bringing a paid amount back in range, or deleting a record
with an open conflict must close the conflict without receiving anything. At commit, records that have a
conflict or an `AppliedAmount` row are recomputed with the same replay. Other saves skip this, so a one-device
shop doesn't pay for it.

**Shared and local state.** `open`, `resolved` and `needs review` are computed, so they are the same on every
device. "Closed automatically, with a note" can't be: a device that received the explaining change first never
had the conflict. The note is therefore local history (spec change 2 in the plan).

**Resolutions** are changes with a `resolve` operation: the conflict, the branches seen, and the writes that
carry out the choice. They settle only those branches. Two concurrent resolutions with different results fork
like any other write. An internal `sync::resolve` function exists for tests and spec 12; no command exposes it.

The hash is SHA-256 (`sha2`, already locked as a dev-dependency). An ID of a phone or username conflict could be guessed from
the number, so diagnostics log a conflict's type and count, never its ID.

## R6. Stock

**Decision.** Per batch: start from the baseline, then apply movements in agreed order.

- A decrease takes `min(needed, available)`. The rest is short, remembered per source (that sale, that
  purchase, or the batch's corrections).
- An increase from the same source first cancels that source's shortage; only the rest adds stock.
- The shortage conflict of a batch is the sum still short, linked to the short changes and to the concurrent
  changes that took stock.
- Several deletes of one sale return its stock once: only the earliest applied delete's movements count.

`AppliedAmount` stores the applied part of a movement or payment, only when it differs from the full amount. It is written before the movement or payment, because the insert
triggers read it.
Rows in `StockMovement` and `Payment` are never edited. These places must use the applied amount: the quantity
and paid triggers, `ledger::check`, `ledger::movements::batch_history`, payment history, `paid_cents` in sales and
purchases, and the local delete or edit of a sale that was partly short. Held rows are hidden from both
history lists.

**Baseline.** Starting movements are history only. Each batch's starting change carries today's quantity, and
replay starts there, so old movements out of date order create no shortage (FR-061).

**Negative batches.** Spec 010's triggers refuse to insert a batch below 0, so a new device could not receive
a batch that is at −2. The insert trigger gets one exemption: mode `apply` and a matching negative baseline.
Merging writes each final quantity once, so no batch passes below 0 on the way (FR-030).

**Reused batch ids** ([contracts/change-format.md](./contracts/change-format.md) "Reused ids"). Where two
changes create one batch id, the earlier stays, and it may be the forged one. So its starting quantity is raised
to `min(0, sum of its starting movements)` when it is below that. A batch that was below zero at the upgrade has
the records that explain it and keeps its value (FR-030). A forged quantity with no records becomes 0. A forger
that also writes matching records can still make such a batch negative, as it can with a new batch id; which
change is genuine cannot be told from the log, because the sender sets the clock, `start` and `seen`. That needs
proof of origin (spec 13).

## R7. Payments

**Decision.** Paid = applied payments in cents, plus the sub-cent remainder from the starting change, stored
once in `PaidRemainder`. Today's trigger derives the remainder again from the stored amount on each payment;
repeated in a different order on two devices that could differ in the last bit.

Paid above the total (0.005 tolerance) or below 0 is a payment conflict. A sale or purchase that was already out
of range in its starting change stays a "needs attention" item until it has been in range once, so FR-046 holds.
Devices receiving starting changes create the matching `DataIssue` rows themselves; acknowledgements stay local.

## R8. Users and access

**Decision.**

- A held username needs a value, because the column is `NOT NULL UNIQUE`. The record gets
  `<username>#<first 8 characters of its id>` (the full id if that is taken). An existing user keeps the
  previous username. Unique values are cleared before new ones are set, so swaps don't fail midway.
- `SignInBlock` lists users who can't sign in, with the reason (delete held, password conflict, username held).
  `users::repo::sign_in` checks it, and so does the lock screen, which uses the same call. New code: `SIGN_IN_BLOCKED`.
- If no admin could sign in, the block and held demotion are lifted for one admin: the earliest created in
  agreed order, preferring one whose username is not held. If only admins with a held username remain, that
  admin's claim to the username wins.

Password hashes are stored in changes like any field. Conflict listings and diagnostics replace them with a
fixed marker.

## R9. The acting user

**Facts.** `create/update/delete` for users, inventories, customers and providers take no user today.

**Decision.** They get a required `userId`, checked with `ledger::acting_user` (moved to `sync::actor`). `create_user`
accepts none only while no user exists; the change then names the user it creates. The change stores the user's
id and name, so history survives deletion. The trust model stays that of spec 010 R10.

## R10. Upgrade and starting changes

**Decision.** One new migration, `20261222000000_change_log`. The runner gets an optional Rust step per
migration that runs inside the same transaction, after the SQL and before the foreign-key check. It writes the
starting changes: users, inventories, products, batches (with baseline and movement history, at most 1,000
movements per change), customers, providers, purchases, sales. `backup::restore` uses the same runner, so
restoring an old backup is covered.

The step creates a random **dataset ID** when it writes starting changes. Two databases with different dataset
IDs refuse to exchange (FR-047). A database without one adopts the ID of the first it merges with.

**The built-in inventory.** Checked by running all migrations on an empty file: every new install already has
one inventory with the id `default`. So:

- A database holding only that untouched row is a new install: no starting changes and no dataset ID.
- Its row is a **built-in record** every device knows, with fixed dates and currency EGP, so two new installs are
  identical.
- In an upgraded database, the starting change of `default` replaces the built-in one. If the shop had deleted
  it, the starting changes include that delete, so it disappears from a device that joins.

**Rejected.** Doing the starting changes in SQL: hashing, exact numbers and grouping are clumsy there. Doing them
after the migration commits: two steps with a window in between (spec 010 R8 rejected the same).

## R11. Device identity and backups

**Decision.** `DeviceSelf` (one row) holds this device's ID and last `seq`, so both change in the same
transaction as the data. A small `device.json` beside the database holds an install ID and the highest `seq` known outside the database: it is
updated at startup, and before any change is offered to another device. If the file is missing, doesn't match, or is ahead of the database, the database was copied or rolled
back by hand, and the device takes a new ID. When in doubt a new ID is always safe; reusing one is not.

- **Export** (`backup::export`): clear `DeviceSelf` in the snapshot. Counts come from the snapshot.
- **Restore and safety copy**: assign a new ID in the temporary file before `promote`.
- **Row counts**: `validate_and_migrate` compares every table with the manifest, so local-only tables are left
  out of `counts()`. Otherwise valid backups would be refused as damaged.

## R12. Currency

**Facts.** Currency lives in `localStorage` (`app-settings`), which a migration can't read. On phones,
`main.tsx` runs the preferences import before the database is ready.

**Decision.** `Inventory.currency` is nullable. The upgrade leaves it empty and sets `SyncState.currencyPending`.
After the preferences import **and** the startup gate, and before any page renders, the frontend calls
`adopt_device_currency(code)`. It fills only empty values, logs one change marked "before upgrade" and clears the
flag, in one transaction. If interrupted, the next start repeats it. The old local value is kept but no
longer used. The same call runs after a backup restore, which can bring in an older database.

Pages read the active inventory's currency through one hook, `useCurrency()`. `Reset settings` no longer touches it.

## R13. Size and speed

**Definitions.** *Typical shop, one year*: 15,000 sales of 3 lines, 1,000 purchases of 10 lines, 3,000 later
payments, 2,000 other edits. *Mid-range Android phone*: 6 GB memory, released 2022 or later, Android 13+; the
model used is recorded in quickstart §5.

| Limit | Value |
|---|---|
| Log growth per typical year, with its indexes | ≤ 80 MB (measured 51.6 MB, 48.8 MB after `VACUUM`) |
| One change | 4 MiB |
| One change set | 500 changes and 16 MiB |
| Applying one change set on the phone | ≤ 1 s, so 10,000 changes (20 sets) take about 20 s |

All commands share one connection behind a mutex. Each change set is one transaction and the lock is
released between sets, so reads run in between.

Almost every change touches its inventory. That link is used only when checking an inventory's delete;
otherwise each set would replay the whole log.

A local save above 4 MiB (about 8,000 lines) is refused with `CHANGE_TOO_LARGE`, so no device can create a
change that others reject.

There is no speed limit for one-device use (spec clarification). SC-008 measurements are recorded in
quickstart §5, for a decision before release.

## R14. Screens

**Decision.** A typed event `DataChanged { records }` is sent after a set is applied. One hook in the layout
invalidates all queries. An open edit dialog whose record is listed refreshes the fields the user has not
touched, keeps the ones they have, and shows a warning that must be accepted before saving. Refreshing the
untouched fields matters: these forms send every field, so a stale form would otherwise undo the received
change. No release build can trigger the event.

## R15. Testing

**Decision.**

- `proptest` 1.12 as a dev-dependency. Random histories on 3–5 databases, delivered in random order with
  repeats, splits and interruptions. Shrinking is the reason to take a dependency: a failing history of 60
  steps is unreadable without it.
- Each run checks: equal data and conflicts; incremental = full rebuild, also after every local save; no lost change; quantity ≥ 0; every
  ledger invariant.
- The clock is injectable, including wrong clocks.
- "Equal data" compares all columns of the twelve tables except the ids of sale and purchase **lines**, which
  nothing refers to. Local-only tables are not compared.
- A Cargo feature `sync-testing` gates the exchange tool (`examples/exchange_changes.rs`) and the phone
  benchmark, like `mobile-smoke`. A test checks that no IPC command and no default feature exposes merging.
- Existing tests that insert rows directly will hit `UNLOGGED_WRITE`. One helper, `common::seed`, runs their SQL
  as a logged change. Assertions stay unchanged.
