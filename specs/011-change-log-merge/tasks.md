---

description: "Task list for spec 011: change log, merging and conflict detection"
---

# Tasks: Change log, merging and conflict detection

**Input**: Design documents from `/specs/011-change-log-merge/`

**Prerequisites**: plan.md, spec.md, research.md (R1–R15), data-model.md, contracts/change-format.md,
contracts/ipc-and-internal.md, quickstart.md

**Tests**: required. SC-001 to SC-007 are tests and Constitution VI is test-first, so each story writes its
tests first and sees them fail.

**Organization**: tasks are grouped by user story (spec.md). US1–US5 are P1; US6 is P2.

**Safety**: never open or copy the repository's `dev.db` or real databases inside the repository, which is
public. Real databases are used only through `IM_REAL_DB_DIR`. Never touch
`/Volumes/external/inventory-management`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1–US6 from spec.md

## Conventions

- Backend: `src-tauri/src/`, tests in `src-tauri/tests/`. Frontend: `src/`, tests in `tests/unit/`.
- `cargo …` means with `--manifest-path src-tauri/Cargo.toml`, from the repository root.
- "data-model.md `X.y`" names the canonical definition of a field. Don't restate or loosen it.
- The new migration may be edited, with its `CHECKSUMS` entry, until this branch is merged. After that it is frozen.
- No `unwrap`, `expect` or `panic!` outside tests. All SQL is parameterized.

---

## Phase 1: Setup

- [X] T001 Confirm the baseline: run every gate in `CLAUDE.md` on the branch and record any failure in `specs/011-change-log-merge/quickstart.md` before changing code
- [ ] T002 Ask the user to run spec 010's check on at least two real databases (`src-tauri/tests/upgrade_real.rs`, quickstart §4) and record the result in `specs/011-change-log-merge/quickstart.md`. If it finds differences, stop: they must be fixed first
- [X] T003 Write `src-tauri/examples/make_typical_year.rs`: a repeatable typical year (R13) made only through the repository functions, so later it also fills the log. Run it to make `before.db` outside the repository (quickstart §5)
- [ ] T004 With `before.db`, record the "Before" column of quickstart §5 (saves, lists, dashboard, reports; Windows and phone) in `specs/011-change-log-merge/quickstart.md`. This must happen before Phase 2 changes any write path
- [X] T005 In `src-tauri/Cargo.toml`: move `sha2` to dependencies, enable `serde_json`'s `float_roundtrip`, add `proptest` 1.12 as a pinned dev-dependency, and add the non-default feature `sync-testing` (R2, R5, R15)

---

## Phase 2: Foundational (blocks every story)

**Purpose**: the tables, the log format and the logged transaction.

- [X] T006 Create `src-tauri/migrations/20261222000000_change_log/migration.sql` with all tables and indexes of data-model.md, including the constraints of data-model.md `Device.localId`, `Device.deviceId`, `Change.id`, `Change.userId`, `Change.userName`, `ChangeTouch.recordType`, `ChangeTouch.recordId`, `ChangeTouch.device`, `ChangeTouch.seq`, `BatchBaseline.batchId`, `PaidRemainder.recordId`, `AppliedAmount.recordId`, `Conflict.id`, `SignInBlock.userId`, `PendingOp.n`, `Change.device`, `Change.seq`, `Change.status`, `Change.payload`, `ChangeTouch.role`, `SyncDataset.datasetId`, `BatchBaseline.quantity`, `PaidRemainder.amount`, `AppliedAmount.applied`, `AppliedAmount.held`, `FieldHead.field`, `Conflict.type`, `Conflict.state`, `Conflict.units`, `ConflictPart.role`, `SignInBlock.reason`, `DeviceSelf.lastSeq`, `SyncState.mode`, `SyncState.currencyPending`, `PendingOp.changeId`, `PendingOp.op`, `ConflictNote.note`, `SyncDiagnostic.code` and `Inventory.currency`. Add the append-only triggers on `Change`. Leave the capture triggers for T009. Update `src-tauri/migrations/CHECKSUMS` and the name list in `src-tauri/tests/migrations.rs`
- [X] T007 [P] Write failing tests in `src-tauri/tests/change_format.rs`: envelope and every operation round-trip; exact numbers (0.1 + 0.2, 33.333 and a proptest over finite amounts); unknown envelope fields survive byte for byte
- [X] T008 Implement `src-tauri/src/sync/mod.rs` and `src-tauri/src/sync/format.rs` (envelope, operations, payload bytes) per contracts/change-format.md, and declare `pub mod sync` in `src-tauri/src/lib.rs`. T007 passes
- [X] T009 Add the capture triggers to the migration for the 12 tables × insert, update, delete: record table, row id, operation and really changed columns in mode `local`; nothing in modes `none` (for now) and `apply`. Exclude the derived columns named in data-model.md "Fields". Also replace the spec 010 triggers now, as data-model.md "Triggers" lists them (applied amounts, paid remainder, negative baseline exemption, silent in mode `apply`), with new cases in `src-tauri/tests/ledger_triggers.rs`; without merges they behave as before. Do not add the `UNLOGGED_WRITE` refusal yet (T032): every write path must be converted first
- [X] T010 [P] Implement `src-tauri/src/sync/clock.rs`: the hybrid clock, agreed-order comparison, `seen` vectors with `unapplied`, and an injectable time source. A new clock follows every change in `seen`, applied or not, and `seen` never includes a waiting change. Unit tests cover both rules, a clock set back, years ahead, a full counter, and equal times on two devices (R2, R3)
- [X] T011 Implement `src-tauri/src/sync/identity.rs`: create the device ID, allocate `DeviceSelf.lastSeq` inside the caller's transaction, and read or set `SyncDataset.datasetId` (data-model.md `DeviceSelf.lastSeq`, `SyncDataset.datasetId`)
- [X] T012 Move `Actor` and `acting_user` from `src-tauri/src/ledger/mod.rs` to `src-tauri/src/sync/actor.rs`, re-exporting them from `ledger` so callers still compile (R9)
- [X] T013 Implement `LoggedTransaction` in `src-tauri/src/sync/transaction.rs`: `begin` sets mode and current change; it derefs to `rusqlite::Transaction`; `commit` reads the final rows in Rust, drops children of deleted parents, fills `replaces` from `FieldHead`, computes `touches`, writes `Change`, `ChangeTouch` and `FieldHead`, clears `PendingOp`, and returns to `none`. A commit with no captured rows writes no change. Dropping it rolls back
- [X] T014 In `src-tauri/src/db.rs` and `connection_for` in `src-tauri/src/backup/restore.rs`, reset `SyncState.mode` to `none` when a connection opens, if the table exists (R1)
- [X] T015 Add the error codes `SIGN_IN_BLOCKED` and `CHANGE_TOO_LARGE` in `src-tauri/src/error.rs`, map the trigger text `UNLOGGED_WRITE` to an internal error, and add `en` and `ar` texts in `src/i18n/locales/en.ts`, `src/i18n/locales/ar.ts` and `src/lib/backend-errors.ts`. The `SIGN_IN_BLOCKED` text says to ask an admin and does not mention sync

**Checkpoint**: the app builds and all existing tests pass; nothing is logged yet.

---

## Phase 3: User Story 1 - Every change is recorded (P1) 🎯 MVP

**Goal**: every write produces exactly one logged change, existing data becomes starting changes, and a device
can list what another is missing.

**Independent test**: run every write command, check one change each, and rebuild an identical database from
the log alone.

### Tests first

- [X] T016 [P] [US1] Write `src-tauri/tests/change_log.rs`: a table of every write command with one success case each, asserting exactly one change with the right device, user, record and fields; failure and interruption leave data and log unchanged (reuse the patterns in `interruption.rs`). A test fails if a command in `collect_commands!` is neither in this table nor in an explicit list of commands that don't write business data (reads, window commands, backup and restore, acknowledging an issue) (SC-003). Editing or deleting a row of `Change` is refused in every mode, except its `status` (FR-014)
- [X] T017 [P] [US1] Write `src-tauri/tests/sync_upgrade.rs`: starting changes for each committed `electron-*.db` fixture with 0 differences in displayed values; out-of-order old movements create no shortage; negative batches and sub-cent paid amounts kept exactly; failure part-way leaves the file unchanged and gives the startup error, whose text exists in `en` and `ar` (FR-060); a new install gets no starting changes and no dataset ID; a deleted `default` inventory is recorded as deleted
- [X] T018 [P] [US1] Write `src-tauri/tests/sync_identity.rs`: the ID survives restarts; a restored backup, safety copy, copied file and rolled-back file each get a new ID; an export holds no `DeviceSelf` data but keeps past authors; backups made before and after this migration both restore

### Write paths (convert to `LoggedTransaction`, tests of the module updated in the same task)

- [X] T019 [US1] Add `common::seed` to `src-tauri/tests/common/mod.rs`, running a test's setup SQL as one logged change with a test actor, and make the `seed_dashboard_*` helpers use it (R15)
- [X] T020 [P] [US1] Convert `src-tauri/src/users/repo.rs` and `commands.rs`; add `userId` (null only while no user exists) per contracts/ipc-and-internal.md; move the direct inserts in `src-tauri/tests/users.rs` to `common::seed`
- [X] T021 [P] [US1] Convert `src-tauri/src/inventories/repo.rs` and `commands.rs`; add `userId`; an inventory delete is logged as one operation, whatever it contains; update `src-tauri/tests/inventories.rs`
- [X] T022 [P] [US1] Convert `src-tauri/src/customers/repo.rs` and `commands.rs`, keeping `create_in_transaction` usable inside a sale; add `userId`; update `src-tauri/tests/customers.rs`
- [X] T023 [P] [US1] Convert `src-tauri/src/providers/repo.rs` and `commands.rs` in the same way; update `src-tauri/tests/providers.rs`
- [X] T024 [P] [US1] Convert `src-tauri/src/products/repo.rs`; log a quantity change as a `movement` with `replaces` for corrections; update `src-tauri/tests/products.rs` and `products_fixture.rs`
- [X] T025 [US1] Convert the four write functions in `src-tauri/src/sales/write.rs`. When an edit leaves lines and batches unchanged, keep the old rows so no `items` operation is logged; test an edit of only the due date in `src-tauri/tests/sales.rs`. Allocation order must not change (golden replay). Depends on T022
- [X] T026 [US1] Convert the four write functions in `src-tauri/src/purchases/write.rs`, with the same rule and test in `src-tauri/tests/purchases.rs`. Depends on T023
- [X] T027 [US1] Convert `src-tauri/src/smoke.rs` and `src-tauri/examples/make_typical_year.rs`, and move the direct writes in the remaining test files (`ledger_triggers.rs`, `payments.rs`, `stock_movements.rs`, `data_issues.rs`, `deletion_rules.rs`, `interruption.rs`, `startup_check.rs`, `sales_list.rs`, `purchases_list.rs`, `dashboard.rs`, `dashboard_dates.rs`, `backup_restore.rs`, `backup_safety.rs` in `src-tauri/tests/`) to `common::seed`, without changing any assertion. Also the direct setup writes left in `customers.rs` and `providers.rs` and `sales.rs`
- [X] T028 [US1] Regenerate `src/lib/bindings.ts` and pass `userId` through `src/lib/backend.ts`, `src/services/auth.ts`, `inventory.ts`, `customers.ts` and `providers.ts`, their callers in `src/pages/` and `src/components/`, and the tests in `tests/unit/`

### Upgrade and identity

- [X] T029 [US1] Let a migration have a Rust step in `src-tauri/src/startup/migrate.rs`, run in the same transaction after the SQL and before the foreign-key check. Fault injection fails after the step. Existing migrations are unaffected
- [X] T030 [US1] Implement `src-tauri/src/sync/start.rs`: starting changes in the order of R10, at most 1,000 movements per change; write data-model.md `BatchBaseline.quantity`; read `PaidRemainder.amount`, which the migration SQL already fills (T009); create the dataset ID; treat the untouched `default` inventory as built in, with fixed dates; set `SyncState.currencyPending` only when starting changes were written. T017 passes. Then remove `no_creating_change` in `src-tauri/src/sync/compose.rs` (a missing creating change becomes an internal error), and check what the `default` inventory replaces on an upgraded database
- [X] T031 [US1] Implement `device.json` in `src-tauri/src/sync/identity.rs` and call it from `src-tauri/src/startup/mod.rs`; clear `DeviceSelf` in the snapshot in `src-tauri/src/backup/export.rs`, count from the snapshot, and leave local-only tables out of `counts()`; assign a new ID before `promote` in `src-tauri/src/backup/restore.rs` (its `restore_safety_database` covers the safety copy). T018 passes (R11)
- [X] T032 [US1] Turn on the guard: in mode `none`, the triggers in the migration refuse every write with `UNLOGGED_WRITE`. Tests in `src-tauri/tests/change_log.rs`: an unlogged write is refused, a commit without its change fails, and all 36 capture triggers exist after migrating. Depends on T019–T027 and T030. Also add a partial index on `Change` for `status = 'needs_update'`, which every commit searches. Also refuse `INSERT OR REPLACE` over an existing `Change` row (by `id` or `(device, seq)`): it gets past the delete trigger. Rewrite the unlogged half of `capture_is_silent_outside_local_mode`, the `database()` setup in `tests/logged_transaction.rs`, and the unlogged insert in `tests/upgrade.rs`. From the measurements: put `status` before `payload` in `Change`, make `ChangeTouch` `WITHOUT ROWID` (the log of an upgraded typical year is 80.5 MB, over the 80 MB of R13), and set `temp_store = MEMORY` on connections (a large delete spills old rows to a temp file)

### Log use

- [X] T033 [US1] Implement `summary` and `missing_for` in `src-tauri/src/sync/receive.rs` per contracts/change-format.md "Summary", with tests in `src-tauri/tests/change_log.rs` for gaps, relayed changes and an up-to-date device (FR-015). Whatever offers changes must first call `identity::record_outside` (R11)
- [X] T034 [US1] Implement the replay frame in `src-tauri/src/sync/replay/mod.rs` and `write.rs`, with basic `stock.rs` and `payments.rs` beside them, for a log without conflicts: records, lines, baselines (also negative), movements and payments in agreed order, `PaidRemainder`, and `rebuild_all`. Shortages and held units come in US3. Writes run in mode `apply`, set each final quantity once, and defer foreign keys. Test: after every command of T016, `rebuild_all` changes nothing. All paid corrections of one change are applied or held together: a change never conflicts with itself. The `quantity` of a repeated `baseline` counts once; keep `paidRemainder`
- [X] T035 [US1] Extend `src-tauri/tests/single_writer.rs`: only `src/sync/` may set `SyncState.mode` or write the log tables; `src/sync/` may also write ledger tables and quantities; no module calls `Transaction::new_unchecked` for business data outside `LoggedTransaction`

**Checkpoint**: the app behaves as before, and every write is logged. This can be merged alone, but not released (see Implementation strategy).

---

## Phase 4: User Story 2 - Merge without losing anything (P1)

**Goal**: devices with the same changes have the same data, whatever the delivery.

**Independent test**: three databases with offline work, exchanged in every order, end identical.

- [X] T036 [P] [US2] Write `src-tauri/tests/sync_merge.rs` with a small multi-database harness in `src-tauri/tests/common/sync.rs`: story 2 scenarios 1–7, relaying, wrong clocks, interruption between and inside sets, dataset refusal with both files unchanged, a new install joining, two new installs merging, and the quickstart §2 case of a waiting change. Its sales never exceed the stock; shortages are tested in US3
- [X] T037 [P] [US2] Write `src-tauri/tests/sync_properties.rs`: proptest over 3–5 databases with random operations, delivery order, repeats, splits and interruptions, checking everything listed in R15. Start with customers and products only; later tasks add operations
- [X] T038 [US2] Implement set parsing, the three whole-set refusals and readiness in `src-tauri/src/sync/receive.rs`, one transaction per set. Check waiting for an update before missing references, by the rule of R3 that uses only `seen`, the device's own earlier changes, `unapplied` and `touches` (data-model.md `Change.status`)
- [X] T039 [US2] Implement registers in `src-tauri/src/sync/replay/registers.rs`: branches from `replaces`, equal values joined, latest value of the applied branch, `updatedAt` latest wins (R5)
- [X] T040 [US2] Implement deletes in `src-tauri/src/sync/replay/deletes.rs`: held when an unseen change touches the record or its contents, equal deletes counted once (only the earliest one returns stock), and the closure that repeats until stable (R4)
- [X] T041 [US2] Implement affected-record selection in `src-tauri/src/sync/replay/mod.rs`, reading inventory `child` touches only for an inventory's delete, and prove incremental = `rebuild_all` in `src-tauri/tests/sync_properties.rs`
- [X] T042 [US2] Rebuild an empty database from each upgraded fixture's log in `src-tauri/tests/sync_upgrade.rs` with 0 differences, and add the same check to `src-tauri/tests/upgrade_real.rs` (SC-007). Include a batch with a negative baseline (R6)

**Checkpoint**: names, prices, contacts, deletes and starting data converge.

---

## Phase 5: User Story 3 - Stock is never negative (P1)

**Goal**: batches stop at 0 and missing units become a shortage.

**Independent test**: sell the same last units on two databases, merge, and compare stock, sales and the
shortage.

- [X] T043 [P] [US3] Write `src-tauri/tests/sync_stock.rs`: story 3 scenarios 1–6, a purchase deleted elsewhere after its stock was sold, one sale deleted on two devices, partly short sale edited and deleted locally, a negative baseline, and correction chains (7 → 5 → 4 must give 4)
- [X] T044 [US3] Implement the item unit in `src-tauri/src/sync/replay/registers.rs`: lines take the latest version of the applied branch, all its movements and correction payments count, and none of a held branch do (R5)
- [X] T045 [US3] Extend `src-tauri/src/sync/replay/stock.rs`: clamping at 0, shortage per source, returns cancelling the shortage first; write data-model.md `AppliedAmount.applied` and `AppliedAmount.held`, and shortage `Conflict.units`
- [X] T046 [US3] Use applied amounts in `src-tauri/src/ledger/check.rs` and `src-tauri/src/ledger/movements.rs` (local returns of a partly short sale write `AppliedAmount` before the movement; `batch_history` hides held rows and sums applied amounts). Update `src-tauri/tests/startup_check.rs` and `stock_movements.rs`
- [X] T047 [US3] Extend `src-tauri/src/sync/replay/payments.rs` with held correction payments, and switch `paid_cents` in `src-tauri/src/sales/write.rs` and `src-tauri/src/purchases/write.rs`, and payment history in `src-tauri/src/ledger/payments.rs` to applied amounts. Update `src-tauri/tests/payments.rs` (R7)
- [X] T048 [US3] Create missing "needs attention" rows for received starting data in `src-tauri/src/ledger/issues.rs` (negative stock, paid out of range, rounded). Acknowledgements stay local
- [X] T049 [US3] Add sales, purchases, corrections and payments to `src-tauri/tests/sync_properties.rs`, checking data-model.md invariants 1–6 after every step

**Checkpoint**: stock and money converge and no batch goes below 0.

---

## Phase 6: User Story 4 - Detect conflicts the same way on every device (P1)

**Goal**: every conflict has the same ID, held values and interim data everywhere.

**Independent test**: create each conflict type on two databases, merge both ways, and compare.

- [X] T050 [P] [US4] Write `src-tauri/tests/sync_conflicts.rs`: one case per row of the story 4 table (SC-002), story 4 scenarios 1–12, and every named case of quickstart §2
- [X] T051 [US4] Implement `src-tauri/src/sync/conflicts.rs`: IDs from type kind, record, field and fork point; `Conflict` and `ConflictPart` rows (data-model.md `Conflict.type`, `Conflict.state`, `ConflictPart.role`); listing with passwords replaced by a marker; local notes in `ConflictNote.note` (R5)
- [X] T052 [P] [US4] Implement `src-tauri/src/sync/replay/unique.rs`: phone and username claims in agreed order, deterministic placeholder usernames, values cleared before they are set (R8)
- [X] T053 [P] [US4] Implement `src-tauri/src/sync/replay/rules.rs`: total ≥ 0 after combined edits, last admin, last inventory, count and paid corrections that are never equal (FR-024)
- [X] T054 [US4] Add payment-range conflicts in `src-tauri/src/sync/replay/payments.rs`, leaving values that were already out of range before the upgrade to the "needs attention" list (FR-046)
- [X] T055 [US4] Implement `src-tauri/src/sync/replay/access.rs`: write data-model.md `SignInBlock.reason`, apply held demotions, and keep one admin able to sign in. Check the block in `sign_in` in `src-tauri/src/users/repo.rs`, which the lock screen also uses. Test in `src-tauri/tests/users.rs` (FR-048)
- [X] T056 [US4] Implement `resolve` in `src-tauri/src/sync/conflicts.rs` as a logged change: settles only the branches it saw, reopens for unseen ones, two different resolutions conflict, and `needs_review` when a resolved shortage disappears. No command exposes it (FR-045)
- [X] T057 [US4] At commit in `src-tauri/src/sync/transaction.rs`, replay touched records that have a conflict or an `AppliedAmount` row. Test in `src-tauri/tests/sync_conflicts.rs` that other saves skip this (R5)
- [X] T058 [US4] Add deletes, users, inventories, item edits and resolutions to `src-tauri/tests/sync_properties.rs`, including state = `rebuild_all` after every local save, and run it once with `PROPTEST_CASES=5000` (16 passed on f1b6995)

**Checkpoint**: SC-001 and SC-002 pass at full size.

---

## Phase 7: User Story 5 - Treat received changes as untrusted (P1)

**Goal**: bad changes are rejected or set aside, never partly applied.

**Independent test**: feed malformed, oversized, newer and rule-breaking changes and compare the database
before and after.

- [X] T059 [P] [US5] Extend `src-tauri/tests/change_format.rs` with one case per check in contracts/change-format.md "Checks", story 5 scenarios 1–6, size limits, reused IDs, a change after a rejected one, the newer-format cases of quickstart §2, and random byte damage by proptest
- [X] T060 [US5] Implement `src-tauri/src/sync/validate.rs`: the envelope, ready and body checks, each with the result the contract gives; recompute `touches`; reject as in the contract's result table. Mark version 1 as frozen in the module comment. Call the same validator from `LoggedTransaction::commit` (R1)
- [X] T061 [US5] Call the same validator from `LoggedTransaction::commit` in `src-tauri/src/sync/transaction.rs`, returning `CHANGE_TOO_LARGE` for one save above the limit. Test that every fixture's starting changes pass it
- [X] T062 [US5] Handle newer versions in `src-tauri/src/sync/receive.rs`: store, pass on, make dependent changes wait, set `updateNeeded`, and call `rebuild_all` from `src-tauri/src/startup/mod.rs` when the app can now read changes it had set aside (FR-052)
- [X] T063 [US5] Implement `src-tauri/src/sync/diagnostics.rs` (data-model.md `SyncDiagnostic.code`), and test in `src-tauri/tests/reporting.rs` that names, phones, amounts, password hashes and conflict IDs never reach the table, the log file or error reports (FR-008)

**Checkpoint**: SC-006 passes.

---

## Phase 8: User Story 6 - Currency belongs to the shop (P2)

**Goal**: each inventory has its own currency, and nothing looks different after the upgrade.

**Independent test**: upgrade on a device set to SAR; every inventory shows SAR.

**Note**: needs only Phase 3. It can be done any time after it.

- [X] T064 [P] [US6] Write failing backend tests in `src-tauri/tests/inventories.rs`: handover fills only empty currencies, once, as one change marked "before upgrade"; a new inventory gets the given currency or EGP; new installs start with EGP and nothing pending
- [X] T065 [P] [US6] Write failing frontend tests in `tests/unit/hooks/use-currency.test.tsx`, `tests/unit/components/startup-gate.test.tsx` and `tests/unit/pages/settings.test.tsx`: no page renders before the handover, a failed handover is retried at the next start, only the active inventory changes, and reset leaves the currency alone
- [X] T066 [US6] Implement `adopt_device_currency` and the `currency` arguments and result in `src-tauri/src/inventories/repo.rs` and `commands.rs` (data-model.md `Inventory.currency`); register the command in `src-tauri/src/lib.rs`, `src-tauri/build.rs`, `src-tauri/capabilities/main.json` and `src-tauri/capabilities/mobile.json`; regenerate `src/lib/bindings.ts`. Add the command to the table in `src-tauri/tests/change_log.rs`
- [X] T067 [US6] Run the handover in `src/components/startup-gate.tsx` on every platform, after the preferences import and after startup is ready, and again after a restore in `src/components/settings/backup-section.tsx` and `src/pages/signup.tsx` (R12). On Windows it must not flash
- [X] T068 [US6] Add `src/hooks/use-currency.ts` and use it in `src/components/dashboard-card.tsx`, `src/components/dialogs/` (invoice, provider-details, customer-details, payment-history) and `src/pages/` (dashboard, inventory, purchases, sales, settings). Pass the active currency when creating an inventory in `src/components/dialogs/manage-inventories-dialog.tsx`
- [X] T069 [US6] In `src/store/settings.store.ts`, keep `currency` only as the handover source and leave it out of `resetSettings`; add a test that no other file reads it

**Checkpoint**: the app looks the same before and after the upgrade.

---

## Phase 9: Polish and cross-cutting

- [X] T070 [P] Send the typed event `DataChanged` after a set is applied (`src-tauri/src/sync/receive.rs`, registered in `src-tauri/src/lib.rs`), only from code behind `sync-testing`
- [X] T071 Write failing tests, then add `src/hooks/use-data-changed.ts` (refresh all queries, used in `src/layout.tsx`) and `src/hooks/use-record-changed.ts` (refresh untouched fields, keep edited ones, warn before saving, and handle a deleted record), and use the second in the edit dialogs in `src/components/dialogs/`. Texts in `en` and `ar`. Tests in `tests/unit/hooks/` (FR-006, R14)
- [X] T072 [P] Write `src-tauri/examples/exchange_changes.rs` behind `sync-testing` (quickstart §3)
- [X] T073 [P] Write `src-tauri/tests/sync_not_exposed.rs`: no command, default feature or workflow in `.github/workflows/` reaches merging or enables `sync-testing` (FR-080)
- [X] T074 Add a phone benchmark for 10,000 received changes behind `sync-testing` in `src-tauri/src/smoke.rs`, checking that a read command answers between sets
- [X] T075 Review the plans of the new queries with `EXPLAIN QUERY PLAN` tests in `src-tauri/tests/sync_merge.rs`, so touch and agreed-order lookups stay on their indexes
- [X] T076 Run quickstart §3 and record the result in `specs/011-change-log-merge/quickstart.md`
- [ ] T077 Ask the user to run quickstart §4 on at least two real databases and record it in `specs/011-change-log-merge/quickstart.md` (SC-004, SC-007)
- [ ] T078 Fill the "After" column of quickstart §5 on Windows and the phone in `specs/011-change-log-merge/quickstart.md`, including the log size of `after.db`. Give the user the SC-008 numbers and record their decision there (Principle VIII). Don't release without it
- [X] T079 [P] Update `CLAUDE.md`: the `sync/` module, `LoggedTransaction` as the only way to write, the rule for later migrations (R1), the frozen format, `sync-testing`, and per-inventory currency
- [X] T080 Run every gate in `CLAUDE.md`, and list the IPC and migration changes for the pull request in `specs/011-change-log-merge/quickstart.md`

---

## Dependencies

```text
Setup ─▶ Foundational ─▶ US1 ─┬─▶ US2 ─▶ US3 ─▶ US4 ─▶ US5 ─▶ Polish
                              └─▶ US6 ───────────────────────▶ Polish
```

- **US1** blocks everything: without a complete log there is nothing to merge.
- **US3** needs US2's registers and deletes. **US4** needs US3 for shortages and payments.
- **US5**: its tests (T059) can be written after US2. T060 can start then too; T061–T063 follow US4 so all
  operations exist. Until T060, only the test harness feeds changes in.
- **US6** needs only US1.
- T003 must come before T009. T004 can be measured later from a build of `e15ab42`, the last commit before this work. T032 must be the last change to the write guard.
- The migration file is edited only by T006, T009 and T032, so it is complete at the end of US1.

## Parallel examples

- **US1**: T016, T017 and T018 together; then, after T019, T020–T024 together (separate modules).
- **US2**: T036 and T037 together.
- **US4**: T052 and T053 together, after T051.
- **US6**: T064 and T065 together, and the whole story beside US2–US5.
- **Polish**: T070, T072, T073 and T079 together.

## Implementation strategy

1. **MVP: Phases 1–3.** Every write is logged and nothing looks different. It can be merged on its own, which
   keeps the largest change to existing code in its own review. After that the migration file is frozen.
2. **Don't release before US5 (T060, T061) is done.** Until then, nothing proves that logged changes pass the
   version 1 checks, and a shop's log can't be corrected later.
3. **US6** next or beside US2. It is the only change users see, and must be in the same release as the migration.
4. **US2 → US3 → US4 → US5**, growing the property test in each. Don't start a story while it fails.
5. **Polish**, then the measurements and the real-database check, then release.

---

## Phase 10: Convergence

- [X] T081 CRITICAL Stop a received change from setting a batch negative or inventing stock through `start: true` and `baseline`: allow a baseline only for stock its own starting data creates, and add rejection tests (`src-tauri/src/sync/validate.rs`, `sync/replay/`) per Constitution V, FR-053, FR-030, US5/AC5 (contradicts)
- [X] T082 CRITICAL Make a change whose new ids already exist (record, line) rejected, held or ignored with a diagnostic, the same way in every arrival order, so it never fails the whole set; test each case per FR-050, FR-051, SC-006, US5/AC2 (missing)
- [X] T083 CRITICAL Make an upgraded database with orphan rows still send its other data, report the orphan rows, and keep later edits, deletes, rebuild and receive working (`src-tauri/src/sync/start.rs`, `sync/replay/`) per FR-061, FR-005, SC-007, Constitution I (partial)
- [X] T084 Make a resolution that settles a change set aside for an update wait with it (`needs_update`) instead of being rejected for good per FR-052, FR-020, FR-045 (contradicts)
- [X] T085 Add the missing version 1 checks, or record why each is accepted: a delete's movements tied to the deleted record, movements against lines when `items.replaces` is a list, a resolution naming a real conflict, prices not below 0 (`src-tauri/src/sync/validate.rs`) per FR-050, FR-022, FR-053 (partial)
- [X] T086 Fix `src-tauri/examples/make_typical_year.rs` (role `assistant`), and refuse an unknown role in `create_user`/`update_user` with a proper error code, not `INTERNAL` per SC-005, SC-008, T003 (contradicts)
- [X] T087 Reject or report a movement or payment id reused with other content, decided the same way on every device per FR-050, FR-041, Constitution X (missing)
- [X] T088 Apply access restrictions to an open session: re-read the signed-in user on start and on `data-changed`, sign out a blocked user (`src/hooks/use-data-changed.ts`, `src/store/user.store.ts`) per FR-048, US4/AC10-11 (partial)
- [X] T089 Order batch history so a cause comes before its effect, show the applied amount of a partly applied movement, and test with two clocks (`src-tauri/src/ledger/movements.rs`) per Constitution V, FR-013, FR-030, research R6 (partial)
- [X] T090 Measure the log of a full typical year and bring it to 80 MB or less, or get the user's agreement to a higher limit; record the number in quickstart §5 per SC-005, research R13 (contradicts)
- [X] T091 Settle what a stock count does while earlier corrections are short (research R6 against FR-033); keep or change local save and replay, and add the case to `sync_stock` per FR-033, FR-032, Constitution II (partial)
- [X] T092 Show the right applied claim when the kept admin takes back a held username (`src-tauri/src/sync/replay/unique.rs`, `access.rs`) per FR-042, FR-048 (partial)
- [X] T093 Do not adopt a dataset ID from a set that stores no change (`src-tauri/src/sync/receive.rs`) per FR-047 (partial)
- [X] T094 Call `record_outside` when a backup is exported (`src-tauri/src/backup/export.rs`) per research R11, FR-062 (partial)
- [X] T095 Check invariant 3 at startup, or correct data-model.md (`src-tauri/src/ledger/check.rs`) per data-model.md Invariants (partial)
- [X] T096 Warn in the user form when a received change altered the password, and stop the currency handover from overwriting a later choice after restoring a pre-upgrade backup, or record why both are accepted per FR-006, FR-072, US6 (partial)

---

## Phase 11: Convergence

- [X] T097 Bring `contracts/change-format.md`, `contracts/ipc-and-internal.md`, `plan.md` and `research.md` up to date with what version 1 and the commands now do per FR-050, FR-054, T060 (partial)
- [X] T098 Do not lift a genuinely negative upgraded batch to 0 when a reused batch ID is left out, or record why it is accepted (`src-tauri/src/sync/replay/reuse.rs`) per FR-030 (partial)
- [X] T099 Set `Change.resolves` from the parsed operations, so an escaped spelling in a received payload cannot miss it (`src-tauri/src/sync/format.rs`, `receive.rs`) per research R5 (partial)
- [X] T100 Add tests: a paid amount taken below 0 by a merge, and hand-written resolutions carrying `items` and `delete` (`src-tauri/tests/sync_conflicts.rs`, `sync_resolve.rs`) per SC-002, FR-045 (partial)
- [X] T101 Give the version 1 exemptions for starting data only to a device's real starting data, not to any change claiming `start: true`, with a test per exemption (`src-tauri/src/sync/validate.rs`), and update the contract per FR-050, FR-053, US5/AC1, Constitution V (partial)
- [X] T102 Keep the startup check working for a negative batch whose product's inventory is missing (`src-tauri/src/ledger/check.rs`) per data-model.md invariant 3, FR-005 (partial)
- [X] T103 Record in data-model.md that a device with orphan rows keeps records its peers deleted per FR-020 (partial)
