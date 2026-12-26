---

description: "Task list for spec 012: conflict popup and list"
---

# Tasks: Conflict popup and list

**Input**: Design documents from `/specs/012-resolve-conflicts/`

**Prerequisites**: plan.md, spec.md, research.md (R1–R14), data-model.md, contracts/resolution-format.md,
contracts/ipc-and-ui.md, quickstart.md

**Tests**: required. SC-001 to SC-004 and SC-007 are tests, and Constitution VI is test-first. Each story writes its tests
first and sees them fail.

**Organization**: tasks are grouped by user story (spec.md). US1–US5 are P1; US6 and US7 are P2.

**Safety**: never open or copy the repository's `dev.db` or real databases inside the repository, which is public. Never
touch `/Volumes/external/inventory-management`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: can run in parallel (different files, no dependency on an unfinished task)
- **[Story]**: US1–US7 from spec.md

## Conventions

- Backend: `src-tauri/src/`, tests in `src-tauri/tests/`. Frontend: `src/`, tests in `tests/unit/`.
- `cargo …` means with `--manifest-path src-tauri/Cargo.toml`, from the repository root.
- "data-model.md `X.y`" names the canonical definition of a field. Don't restate or loosen it.
- "The format contract" is contracts/resolution-format.md; "the IPC contract" is contracts/ipc-and-ui.md.
- **Every new command** also goes into `collect_commands!` in `src-tauri/src/lib.rs`, `src-tauri/build.rs`,
  `src-tauri/capabilities/main.json`, `src-tauri/capabilities/mobile.json` and `src-tauri/tests/commands_acl.rs`, and is wrapped in
  `src/lib/backend.ts`. Regenerate `src/lib/bindings.ts` with `cargo test --test bindings`.
- **Every new text** goes into `src/i18n/locales/en.ts` and `ar.ts`, with all plural forms of each language.
- The new migration may be edited, with its `CHECKSUMS` entry, until this branch is merged.
- Version 1 of the change format is frozen: no task may change its bytes, checks or results, except the effect of a
  resolution that wasn't allowed (R1).
- No `unwrap`, `expect` or `panic!` outside tests. All SQL is parameterized. No business data in logs.

---

## Phase 1: Setup

- [X] T001 On branch `012-resolve-conflicts`, run every gate in `CLAUDE.md` and record any failure in `specs/012-resolve-conflicts/quickstart.md` before changing code
- [X] T002 Freeze version 1: add a test to `src-tauri/tests/change_format.rs` that stores a fixed log with every version 1 operation, resolutions included, as `src-tauri/tests/fixtures/changes-v1.jsonl`, and compares its bytes and replayed result. An admin makes every resolution in it, because version 1 resolutions that aren't allowed lose their effect later (R1). It must pass before any change and stay unchanged

---

## Phase 2: Foundational (blocks every story)

**Purpose**: the columns, the permission class and the module that every screen reads from.

- [X] T003 Create `src-tauri/migrations/20261224000000_resolve_conflicts/migration.sql` with all columns, tables and indexes of data-model.md: `StockMovement.conflictId`, `StockMovement.purpose`, `Payment.conflictId`, `Payment.purpose`, `Payment.removesId`, `Conflict.recordType`, `Conflict.inventoryId`, `Conflict.fork`, `Conflict.originalId`, `Conflict.originalType`, `Conflict.originalField`, `Conflict.sinceMs`, `SignInBlock.claimed`, `ConflictNote.type`, `ConflictNote.field`, `ConflictNote.recordType`, `ConflictNote.recordId`, `ConflictNote.inventoryId`, `ConflictNote.label`, `ConflictNote.inventoryName`, `ConflictNote.reason`, `Decision.device`, `Decision.seq`, `Decision.conflictId`, `Decision.round`, `Decision.decisionKey`, `Decision.type`, `Decision.field`, `Decision.recordType`, `Decision.recordId`, `Decision.inventoryId`, `Decision.choice`, `Decision.state`, `ReviewCheck.device`, `ReviewCheck.seq`, `ReviewCheck.basis` and `ReviewCheck.stillExists`. Rebuild no table. Update `src-tauri/migrations/CHECKSUMS` and `src-tauri/tests/migrations.rs`
- [X] T004 In `src-tauri/src/backup/export.rs` add `ReviewCheck` to `LOCAL_ONLY_TABLES`, and extend `src-tauri/tests/backup_restore.rs`: `Decision` survives a backup and restore, `ReviewCheck` is emptied (data-model.md "Backups")
- [X] T005 [P] Write failing tests in `src-tauri/tests/sync_conflicts.rs`: every conflict type stores data-model.md `Conflict.recordType`, `Conflict.inventoryId`, `Conflict.fork` and `Conflict.sinceMs`; a `resolution` conflict stores data-model.md `Conflict.originalId`, `Conflict.originalType` and `Conflict.originalField`; the ID computed from the stored columns equals the stored ID
- [X] T006 Fill those columns in `store` in `src-tauri/src/sync/conflicts.rs`, for new and for existing rows, and from `losers` in `src-tauri/src/sync/replay/resolutions.rs`. T005 passes
- [X] T007 Create `src-tauri/src/sync/replay/permission.rs` with `class` (data-model.md "Permission class"; the table in R5), including the class of the original for a `resolution` conflict, with unit tests for every type, record type and field
- [X] T008 Create the module `src-tauri/src/conflicts/` (`mod.rs`, `commands.rs`, `view.rs`), declare it in `src-tauri/src/lib.rs`, and define the read types of the IPC contract. In `view.rs`: visible and resolvable per user, group, device labels ("this", "other" with a number), record titles from current names
- [X] T009 Split the `MERGING` list in `src-tauri/tests/sync_not_exposed.rs`: exchange calls stay forbidden in every command file, and resolving is allowed only in `src-tauri/src/conflicts/` (R13, FR-070). State the reason in the file's header
- [X] T010 Add the six error codes of the IPC contract in `src-tauri/src/error.rs` and `src/lib/backend-errors.ts`, with texts in `src/i18n/locales/en.ts` and `src/i18n/locales/ar.ts`
- [X] T011 [P] Extend `src-tauri/tests/common/sync.rs` with one builder per conflict type on 2 or 3 databases, in two inventories, with an admin and an assistant on each. All later tests use them
- [X] T012 Create `src/components/conflicts/` and `src/services/conflicts.ts` with query keys, date conversion and conflict type labels, including the fallback text for an unknown type (FR-006). Add `tests/unit/lib/conflict-texts.test.ts`: the texts of this feature contain none of the words of FR-009 in either language, and all plural forms exist

**Checkpoint**: the app builds, all existing tests pass, and nothing new is visible.

---

## Phase 3: User Story 1 - Notice conflicts (P1) 🎯 MVP

**Goal**: one popup, a count in the navigation, and a mark on each affected record.

**Independent test**: create conflicts while a form is open and while none is, and check popup, count and marks.

### Tests first

- [X] T013 [P] [US1] Write failing tests in `src-tauri/tests/conflict_views.rs` for the summary and marks: counts across inventories; assistants without user conflicts; `resolvableIds` by role; changes in a newer format; `updateNeeded` the same for every role; `everHad` false on a database that never had one, true after the last one is closed, and true with only a change in a newer format (FR-012 to FR-015)
- [X] T014 [P] [US1] Write failing tests in `tests/unit/components/conflict-notice.test.tsx`: the nine scenarios of story 1 that concern the popup, waiting for dialogs, unsaved Settings text, lock and sign-in, nothing shown when all closed meanwhile, changes in a newer format announced to admins only, and a conflict that was postponed, resolved and opened again is announced again (FR-010, FR-011, FR-014)
- [X] T015 [P] [US1] Write failing tests in `tests/unit/components/confirm-queue.test.tsx`: two questions are shown one after the other and each gets its own answer (FR-003)

### Implementation

- [X] T016 [US1] Implement `get_conflict_summary` and `get_conflict_marks` in `src-tauri/src/conflicts/view.rs` and `commands.rs`, reading stored columns only. T013 passes
- [X] T017 [US1] Create `src/store/dialogs.store.ts`, feed it from `src/components/ui/dialog.tsx` and the unsaved text of `src/pages/settings.tsx` and `src/components/settings/backup-section.tsx`, and give `src/context/confirm-context.tsx` a queue (R11). T015 passes
- [X] T018 [US1] Create `src/store/conflict-notice.store.ts` (in memory, cleared at sign-in, not at unlock) and `src/components/conflicts/conflict-notice.tsx`, shown beside the lock screen in `src/App.tsx`. It reads the summary again before it opens, and forgets each postponed ID that is no longer in `resolvableIds` (R11). T014 passes
- [X] T019 [US1] Add the Conflicts entry and count to `src/components/sidenav.tsx`, `src/components/mobile-nav.tsx` and the phone's menu button in `src/layout.tsx`: hidden until `everHad`, with a spoken label. Extend `tests/unit/components/sidenav.test.tsx`
- [X] T020 [US1] Create `src/components/conflicts/review-mark.tsx`: icon and text, different from "needs attention", a button that opens the conflict or the record's list (FR-013). Test in `tests/unit/components/review-mark.test.tsx`
- [X] T021 [US1] Show the mark in the lists `src/pages/customers.tsx`, `providers.tsx`, `inventory.tsx`, `sales.tsx`, `purchases.tsx`, in `src/components/dialogs/customer-details-dialog.tsx`, `provider-details-dialog.tsx`, `invoice-dialog.tsx`, `manage-inventories-dialog.tsx` and in `src/components/settings/user-management/`, and extend their tests. The mark must not be printed
- [X] T022 [US1] Add the route and an empty `src/pages/conflicts.tsx` in `src/router.tsx`, so "Review now" and marks have a target. It leads to the dashboard while `everHad` is false. Extend `tests/unit/router.test.ts`

**Checkpoint**: conflicts can be noticed. A database that never exchanged changes shows nothing new.

---

## Phase 4: User Story 2 - Conflict list (P1)

**Goal**: all visible unresolved conflicts in one page, ordered and filtered.

**Independent test**: create several types in two inventories, and check order, filters and empty states.

- [X] T023 [P] [US2] Extend `src-tauri/tests/conflict_views.rs` with failing tests for the list: group and age order, both filters, roles, deleted inventory, `updateNeeded`. Assert one query for 500 conflicts and no payload read (R10, SC-006)
- [X] T024 [P] [US2] Write failing tests in `tests/unit/pages/conflicts.test.tsx`: order, filters, both empty states, unknown type, "An admin needs to decide this", long names at 360 px
- [X] T025 [US2] Implement `list_conflicts` in `src-tauri/src/conflicts/view.rs` and `commands.rs`. T023 passes
- [X] T026 [US2] Build the "To review" tab in `src/pages/conflicts.tsx` and `src/components/conflicts/conflict-list.tsx`, with the filters and the record in the address. T024 passes

**Checkpoint**: every conflict can be found.

---

## Phase 5: User Story 3 - Resolve a conflict (P1)

**Goal**: every type can be settled with each of its choices, with a preview that equals the result.

**Independent test**: create each type, resolve it with each choice, and compare data, stock and totals with the preview.

### Tests first

- [X] T027 [P] [US3] Write failing tests in `src-tauri/tests/resolution_format.rs` for every rule of the format contract: `about` and its hash, the record type, `sides`, `round` by the highest round seen, derived IDs, touches of each operation and of empty `ops`, `shown` without a password, unknown fields, and every operation in a version where it isn't allowed
- [X] T028 [P] [US3] Write `src-tauri/tests/resolution_choices.rs`: one table with every row of "Every type and choice". For each: preview, save, exchange between 3 databases in every order, compare data and `Decision`, and compare preview and result (SC-001, SC-002). It reads the rows of the contract file and fails for one without a case. Rows of US4 and US5 are marked as pending until then
- [X] T029 [P] [US3] Write failing tests in `src-tauri/tests/resolution_stock.rs`: handed over at 0 and after a delivery; cancelling either sale; other batch with and without a sale; split lines; mixes; `handed_over` or `other_batch` above the uncovered units is refused, on the device and by the validator; a reduced sale may return more, which becomes stock; a batch negative before spec 10; a later ordinary cancel after a cover across sales (R4, FR-040, FR-041, FR-042)
- [X] T030 [P] [US3] Write failing tests in `src-tauri/tests/resolution_money.rs`: removed once only, returned, below 0, a paid sale that is reduced, a cancelled paid sale (FR-043, FR-044)
- [X] T031 [P] [US3] Write failing tests in `src-tauri/tests/resolution_preview.rs`: a preview changes no table; a stale token is refused for each thing the dialog shows; an admin demoted before saving is refused; a `shown` that would be too large is cut and still saved; a failure at each step leaves nothing; no batch below 0 at any moment (FR-002, FR-023, FR-027, SC-003)
- [X] T032 [P] [US3] Write failing tests in `src-tauri/tests/resolution_speed.rs` that count replays: 500 settled conflicts and an ordinary sale need none; a sale of a batch that had a shortage needs one partial replay; a contact's address needs no full replay (R7)

### Format

- [X] T033 [US3] Add the version 2 body to `src-tauri/src/sync/format.rs`: `resolve` with its parts, `purpose`, `removes`, `pick`, `restore`, `adopt`, the canonical `choice` and the decision key with derived IDs (R2, R3)
- [X] T034 [US3] Create `src-tauri/src/sync/validate_v2.rs` and dispatch by version in `src-tauri/src/sync/validate.rs`; `KNOWN_BODY_VERSION` becomes 2 and ordinary changes stay at 1. T027 passes and T002 is unchanged
- [X] T035 [US3] Add a helper to `src-tauri/tests/common/sync.rs` that builds any version 2 resolution from its parts, valid or broken on purpose, and stores it as made here or received. The replay tests of this story use it, because the app itself can't make one before T054
- [X] T036 [US3] In `src-tauri/src/sync/compose.rs`, refuse `purpose`, `conflictId` and `removesId` outside a resolution, and carry them inside one (data-model.md `StockMovement.purpose`, `StockMovement.conflictId`, `Payment.purpose`, `Payment.conflictId`, `Payment.removesId`)

### Replay

- [X] T037 [US3] In `src-tauri/src/sync/replay/resolutions.rs` and `mod.rs`, read the resolutions of each conflict first and fill `Decision` (data-model.md `Decision.device`, `Decision.seq`, `Decision.conflictId`, `Decision.round`, `Decision.decisionKey`, `Decision.type`, `Decision.field`, `Decision.recordType`, `Decision.recordId`, `Decision.inventoryId`, `Decision.choice`, `Decision.state`). Settle conflicts from `sides` for version 2. Here with one decision per conflict; US5 adds more
- [X] T038 [US3] Write the new columns in `src-tauri/src/sync/replay/write.rs`, and compare them in `same_movement` and in the payment comparison
- [X] T039 [US3] In `src-tauri/src/sync/replay/registers.rs` and `rules.rs`, add `pick`, and place count and paid corrections of a resolution under the side that applies. Only `recount` takes part in the count rule (R8)
- [X] T040 [US3] In `src-tauri/src/sync/replay/stock.rs`, let increases on batches in `covers` cancel other sources too, in the order of R4. Decide `needs_review` for shortages here too, by the units that were really covered. A test in `resolution_stock.rs` proves that `cancel_shortage` is always corrected in the same transaction. T029's replay cases pass
- [X] T041 [US3] In `src-tauri/src/sync/replay/payments.rs`, count `removed` and `returned` entries outside the paid corrections, at most one removal per payment (data-model.md "Rules" 3 and 4)
- [X] T042 [US3] In `src-tauri/src/sync/replay/deletes.rs` and `rules.rs`, add `restore` for inventories, so that the rule for the last inventory sees it before a delete in the same change (R8, FR-049)
- [X] T043 [US3] In `src-tauri/src/sync/replay/unique.rs`, treat a value given up earlier in the same resolution as known, so `assign` works for phones and usernames
- [X] T044 [US3] Speed (R7) in `src-tauri/src/sync/replay/scope.rs`, `resolutions.rs` and `src-tauri/src/sync/transaction.rs`: partial replay with version 2 resolutions and for contacts, `needs_replay` without settled conflicts, and the check "would it exist without the resolution" with data-model.md `ReviewCheck.device`, `ReviewCheck.seq`, `ReviewCheck.basis` and `ReviewCheck.stillExists`. Include the wider rules for the types that R7 names. T032 passes
- [X] T045 [US3] Extend `src-tauri/tests/sync_properties.rs` with random version 2 resolutions built by the helper of T035 and made one after another, comparing partial with full replay, and no batch below 0 (SC-004)

### Resolving

- [X] T046 [P] [US3] Split the write functions into an inner part that takes an open transaction, in `src-tauri/src/customers/repo.rs`, `providers/repo.rs`, `products/repo.rs`, `inventories/repo.rs` and `users/repo.rs`. The outer functions and their tests stay unchanged
- [X] T047 [P] [US3] The same in `src-tauri/src/sales/write.rs` and `src-tauri/src/purchases/write.rs`, with a function for exact lines per batch, and a mode that reports `PAID_EXCEEDS_TOTAL` and `INSUFFICIENT_STOCK` as problems (R6). Normal commands keep refusing
- [X] T048 [P] [US3] Add covering corrections, removed and returned payments to `src-tauri/src/ledger/movements.rs` and `payments.rs`, and name the new writers in `src-tauri/tests/single_writer.rs`
- [X] T049 [US3] Create `src-tauri/src/conflicts/choices.rs`: the choices of a conflict, their targets, and why one isn't available, for every type (FR-020, FR-025). Every conflict has at least one for an admin
- [X] T050 [US3] Create `src-tauri/src/sync/resolve.rs` with the steps of R6: check state, token, class and current role; savepoint; effects; compose; rewrite; replay; read the changes and problems; roll back or commit. Fill `shown`, with counts for deletes and cut to size as the format contract says. Name its transaction in `src-tauri/tests/single_writer.rs`
- [X] T051 [US3] Create `src-tauri/src/conflicts/effects.rs` for `field`, `edit_delete`, `duplicate_phone`, `duplicate_username`, `last_admin`, `last_inventory` and `add_delete`. A new password is hashed here. Bringing back an inventory runs in the two steps of R6
- [X] T052 [US3] Extend `src-tauri/src/conflicts/effects.rs` for `items`, `combined_rule`, `count_correction`, `paid_correction` and `payment_range`, with `also.money`. T030 passes
- [X] T053 [US3] Extend `src-tauri/src/conflicts/effects.rs` for `shortage` with all parts of `cover`, and `also.cover` for the others. T029 passes
- [X] T054 [US3] Implement `get_conflict`, `get_uncovered_units`, `preview_resolution` and `resolve_conflict` in `src-tauri/src/conflicts/view.rs` and `commands.rs`, with the token (R6) and hidden passwords (FR-024). `resolve_conflict` returns the entry's list fields until T077 adds the rest. T028's rows for this story and T031 pass
- [X] T055 [US3] Extend `src-tauri/tests/sync_properties.rs` with random resolutions of every kind made through `resolve_conflict`, one after another, and compare each preview with its result and partial with full replay (SC-004)

### Screens

- [X] T056 [P] [US3] Write failing tests in `tests/unit/components/conflict-dialog.test.tsx`: scenarios 5, 7 to 10, 14 and 15 of story 3; nothing preselected; focus and spoken preview; no side called left or right; closing changes nothing; every confirmation (FR-004, FR-005, FR-020a, FR-021, FR-022, FR-026, FR-028, FR-029)
- [X] T057 [P] [US3] Split the form part out of `src/components/dialogs/sale-dialog.tsx` and `src/components/dialogs/purchase-dialog.tsx`, so it can return lines and discount instead of saving. Their existing tests pass unchanged
- [X] T058 [US3] Create `src/components/conflicts/conflict-dialog.tsx`, `conflict-sides.tsx` and `resolution-preview.tsx`: sides, differences, choices with reasons, Review, problems, Save, confirmations, stale token (IPC contract "Rules"). It shows only what the backend sends (FR-001)
- [X] T059 [US3] Create the forms for value, keep, assign, promote, swap and move choices in `src/components/conflicts/choices/`
- [X] T060 [US3] Create the forms for a side, edit, count, amount and payment choices in `src/components/conflicts/choices/`, using `ArithmeticInput`
- [X] T061 [US3] Create `src/components/conflicts/choices/cover-form.tsx` for a shortage and for problems with missing units, showing the uncovered units from the backend. Units are entered with `ArithmeticInput`
- [X] T062 [US3] Open the dialog from the list, the marks and the address in `src/pages/conflicts.tsx`, and refresh every query after saving (FR-007). T056 passes

**Checkpoint**: an admin can settle every conflict on this device, and it reaches the others.

---

## Phase 6: User Story 4 - Who can resolve (P1)

**Goal**: only allowed decisions have an effect, wherever they were made.

**Independent test**: try every type as an admin and as an assistant, through the interface and by sending the decision directly.

- [X] T063 [P] [US4] Write failing tests in `src-tauri/tests/resolution_permission.rs`: a role as the deciding device knew it, before and after a demotion; a held demotion; a forged record type; a version 1 resolution by an assistant; a deleted user; no effect, conflict still open, diagnostics without business data, and later edits still shown (FR-030, FR-031, FR-032, FR-033, FR-034)
- [X] T064 [P] [US4] Write failing tests in `tests/unit/components/conflict-permissions.test.tsx`: an assistant sees sides and "An admin needs to decide this", and no choices; the ones FR-031 allows can be resolved
- [X] T065 [US4] Add `role_at` to `src-tauri/src/sync/replay/permission.rs` (R5): replay the user changes that the resolution had seen, with results kept in memory
- [X] T066 [US4] In `src-tauri/src/sync/replay/resolutions.rs`, give a decision that isn't allowed no effect and no touches for the delete rules, set data-model.md `Decision.state` to `not_allowed`, and note `RESOLUTION_NOT_ALLOWED` in `src-tauri/src/sync/diagnostics.rs`. The same for version 1, with its class from its operations. T063 passes
- [X] T067 [US4] Use `role_at` together with the current role before saving in `src-tauri/src/sync/resolve.rs`, and extend the property test in `src-tauri/tests/sync_properties.rs`: a decision accepted here is accepted everywhere
- [X] T068 [US4] Enable the assistant rows, local and received, in `src-tauri/tests/resolution_choices.rs` (SC-007)
- [X] T069 [US4] Show the assistant's view in `src/components/conflicts/conflict-dialog.tsx`. T064 passes

**Checkpoint**: the permission table holds on every device.

---

## Phase 7: User Story 5 - Resolutions from other devices (P1)

**Goal**: a decision closes the conflict everywhere. Equal ones count once; different ones are shown to the user.

**Independent test**: resolve one conflict on two of three databases, equally and differently, and exchange in every order.

- [X] T070 [P] [US5] Write failing tests in `src-tauri/tests/resolution_twice.rs`: equal decisions of every kind, also the same delete and cancel; a third device that saw only one of them; equal again after reopening; different ones; `adopt` after a later edit; deciding again; edits on a dropped decision (FR-045, FR-046, SC-003)
- [X] T071 [P] [US5] Extend `src-tauri/tests/resolution_stock.rs` with failing tests for "check again": never existed, smaller than settled, confirm, real counts, equal and different counts on two devices, reopened after confirming, and units sold elsewhere from the other batch (FR-047, FR-047a, scenario 7)
- [X] T072 [P] [US5] Write failing tests in `tests/unit/components/conflict-dialog-received.test.tsx`: resolved while open says who and how; changed while open clears the choice; two decisions side by side; the "check again" view
- [X] T073 [US5] In `src-tauri/src/sync/replay/resolutions.rs`, `deletes.rs` and `registers.rs`, make equal and adopted decisions one group as R3 defines (what it had seen, who had seen it, touches, rows), and hold different ones with the edits made on them. Skip equal ones before the check for reused IDs in `reuse.rs`
- [X] T074 [US5] Add `adopt` and new decisions for a `resolution` conflict in `src-tauri/src/conflicts/choices.rs`, `effects.rs` and `src-tauri/src/sync/resolve.rs`. T070 passes
- [X] T075 [US5] Add `confirm`, for shortages with counts, in `src-tauri/src/conflicts/choices.rs` and `src-tauri/src/conflicts/effects.rs`. T071 passes
- [X] T076 [US5] Enable the remaining rows in `src-tauri/tests/resolution_choices.rs`, so none is pending, and add equal, different and not allowed decisions made at the same time to `src-tauri/tests/sync_properties.rs`
- [X] T077 [US5] In `src-tauri/src/conflicts/history.rs`, build `HistoryDetails` from the change and fill `ConflictDetails.previous`. Return it from `resolve_conflict` and for a conflict that was closed meanwhile
- [X] T078 [US5] React to received changes in `src/components/conflicts/conflict-dialog.tsx` (FR-048), and add the views for two decisions and for "check again" in `src/components/conflicts/choices/`, with `ArithmeticInput` for the real counts. T072 passes

**Checkpoint**: all P1 stories work. This is the least that spec 13 may build on.

---

## Phase 8: User Story 6 - History (P2)

**Goal**: what was decided, by whom, and what it changed, for good.

**Independent test**: resolve one conflict of each type and compare its entry with what was done.

- [X] T079 [P] [US6] Write failing tests in `src-tauri/tests/conflict_history.rs`: every type; complete after the record or inventory is deleted; no password in any form; closed by itself with each reason, also because its record or inventory was deleted, still with their names; which decision states are listed; paging and order; roles; links from records; no way to change an entry (FR-050, FR-051, FR-052, FR-053)
- [X] T080 [P] [US6] Write failing tests in `tests/unit/pages/conflict-history.test.tsx` for the tab, an entry, one that closed by itself, and the links
- [X] T081 [US6] In `src-tauri/src/sync/replay/mod.rs`, read the names of the open conflicts before `write::apply`, and pass them to `store` in `src-tauri/src/sync/conflicts.rs`, which saves them in the note with the reason (data-model.md `ConflictNote.type`, `ConflictNote.field`, `ConflictNote.recordType`, `ConflictNote.recordId`, `ConflictNote.inventoryId`, `ConflictNote.label`, `ConflictNote.inventoryName`, `ConflictNote.reason`)
- [X] T082 [US6] Implement `list_conflict_history`, `get_conflict_history` and `get_record_history` in `src-tauri/src/conflicts/history.rs` and `commands.rs`, listing decisions by state as the IPC contract says. T079 passes
- [X] T083 [US6] Add purpose, link and `removed` to the batch and payment history in `src-tauri/src/ledger/movements.rs` and `payments.rs`, with tests in `src-tauri/tests/stock_movements.rs` and `payments.rs`
- [X] T084 [US6] Build the "History" tab in `src/pages/conflicts.tsx` and `src/components/conflicts/history-entry.tsx`. T080 passes
- [X] T085 [US6] Show the named entries and links in `src/lib/ledger-labels.ts`, `src/components/dialogs/batch-history-dialog.tsx`, `src/components/dialogs/payment-history-dialog.tsx` and the details of a sale and purchase in `src/components/dialogs/invoice-dialog.tsx` (not printed), and extend their tests

**Checkpoint**: every decision can be explained later.

---

## Phase 9: User Story 7 - Sign-in with a held username (P2)

**Goal**: a held user knows why they can't sign in, and a signed-in one isn't thrown out.

**Independent test**: create the same username on two databases, exchange, and sign in as each user.

- [X] T086 [P] [US7] Write failing tests in `src-tauri/tests/users.rs`: the five scenarios of story 7; the wrong password gives the normal message; both users with the same password; a session still ends for a held delete and a password conflict (FR-060, FR-061)
- [X] T087 [P] [US7] Write failing tests in `tests/unit/hooks/use-session-refresh.test.tsx` and `tests/unit/components/lock-screen.test.tsx` for a held username
- [X] T088 [US7] Store data-model.md `SignInBlock.claimed` in `src-tauri/src/sync/replay/access.rs`
- [X] T089 [US7] In `src-tauri/src/users/repo.rs` and `commands.rs`, return `USERNAME_HELD` only after the correct password, add `heldUsername` to `SafeUser`, and add `unlock_session` (R12). T086 passes
- [X] T090 [US7] Use them in `src/hooks/use-data-changed.ts`, `src/components/lock-screen.tsx`, `src/pages/login.tsx` and `src/services/auth.ts`. T087 passes

**Checkpoint**: all stories work.

---

## Phase 10: Polish and cross-cutting

- [X] T091 [P] Update `CLAUDE.md`: `src-tauri/src/conflicts/`, version 2 of the format for resolutions only, resolving is reachable in releases and exchanging is not, `purpose` and `conflictId`, the queue for dialogs
- [X] T092 [P] Add a check to `src-tauri/tests/error_logging.rs` that resolving, a refused decision and a failed one log no name, phone, amount or value (FR-008)
- [X] T093 Extend the benchmark in `src-tauri/src/smoke.rs` (behind `mobile-smoke` and `sync-testing`) with 500 conflicts, a shortage preview, a preview that needs a full replay, a sale without settled conflicts as the baseline, and a sale with 500 of them (SC-006)
- [ ] T094 Ask the user to run it on the phone, and record the results in `specs/012-resolve-conflicts/quickstart.md` §4. If a preview or save takes more than 5 s, extend partial replay before release
- [ ] T095 Run quickstart §2 and §3 by hand on desktop and a phone, in English and Arabic, at 360 px, with keyboard and screen reader, and record the result in `specs/012-resolve-conflicts/quickstart.md`
- [ ] T096 Ask the user to hold the trial with at least 3 people (SC-005, quickstart §5) and to have the Arabic texts read by a native speaker. The trial can start after T062. Record times and results in `specs/012-resolve-conflicts/quickstart.md`, without names
- [ ] T097 Run the upgrade check on real databases (`src-tauri/tests/upgrade_real.rs`, only through `IM_REAL_DB_DIR`), or ask the user to, and record the result in `specs/012-resolve-conflicts/quickstart.md` (Constitution I)
- [X] T098 Run every gate in `CLAUDE.md`, and prepare the pull request text from quickstart §6 with the IPC, migration, format and test changes

---

## Dependencies

```text
Setup → Foundational → US1 → US2 → US3 → US4 ─┐
                                    └→ US5 ───┼→ US6 → Polish
                        US7 (after Foundational) ┘
```

- **US1** needs only Phase 2. Its page is empty until US2.
- **US2** needs T022 (the page). Its backend task T025 needs only Phase 2.
- **US3** needs Phase 2 for the backend and US2 for opening a conflict.
- **US4** and **US5** both change `replay/resolutions.rs` and `sync/resolve.rs`, so do US4 first. US5's last test (T076) needs US4.
- **US6** needs T037 (`Decision`) and T077 (`HistoryDetails`).
- **US7** is independent of US1–US6. Its fifth scenario uses a normal username edit, so it needs no resolving.
- Within US3: T033 → T034 → T035 → T036 → T037 → T038 → T039–T043 → T044 → T045. T046–T048 → T050 → T051 → T052 → T053 → T054 → T055 → T058 → T062.
- `resolution_choices.rs` has pending rows until T068 and T076. No row may be pending when the branch is merged.

## Parallel examples

- **Phase 2**: T005 and T011 after T003.
- **US1**: T013, T014 and T015.
- **US2**: T023 and T024; then T025 and the markup of T026.
- **US3**: T027 to T032 together (six test files); T046, T047 and T048 beside the replay tasks; T056 and T057.
- **US4**: T063 and T064. **US5**: T070, T071 and T072. **US6**: T079 and T080. **US7**: T086 and T087.
- US7 can run beside US2 or US3 by another person.

T037–T043 change different files but share `replay/mod.rs`, so they run one after another. The same holds for all tasks that add
commands or texts: `lib.rs`, `backend.ts` and the locale files are shared.

## Implementation strategy

1. **First increment**: Phases 1–3 (US1). Conflicts can be noticed. It is testable alone, but not something to release: nothing can be settled yet.
2. **Usable**: US2 and US3. Start with the two choices of the trial, shortage and edited field, through all layers, and show them to someone early.
3. **Complete for sync**: US4 and US5. Sync must not reach users before these are done (constitution).
4. **P2**: US6 and US7, then Phase 10.

Commit after each task or small group. Stop at each checkpoint, and run the story's independent test.

## Phase 11: Convergence

- [X] T099 Make `adopt` report what the adopted decision deletes, cancels and removes, with record counts, and require confirmation for it, in `src-tauri/src/conflicts/choices.rs` and `src-tauri/src/sync/resolve.rs`; test an adopted delete, inventory delete, sale cancel and payment removal per FR-028, FR-023, US3/AC8 (contradicts)
- [X] T100 Check a received decision's `about.original` against the conflict replay knows before it has any effect, including its permission class and which decisions it replaces, in `src-tauri/src/sync/replay/resolutions.rs` (extends T066) per FR-032, FR-033, R5 (missing)
- [X] T101 Make a new non-`adopt` decision on a dispute stop the disputed decisions from counting in replay, with preview figures and offered choices computed without them, in `src-tauri/src/sync/replay/`, `src-tauri/src/conflicts/effects.rs` and `choices.rs` (prerequisite of T074) per contracts/resolution-format.md, US5/AC4 (partial)
- [X] T102 Supply the other batches from the backend, with production and expiration dates, for the cover, problem and check-again options, and remove the frontend's own batch filtering in `src/components/conflicts/choices/cover-form.tsx` per FR-001, FR-021, FR-047a (contradicts)
- [X] T103 Show each linked sale's date and total next to its customer in the reduce and cancel options per US3, FR-021 (partial)
- [X] T104 Select an existing inventory when the active one has been deleted by a saved or received decision, with a test, in `src/` per FR-007, edge case "Last inventory deleted" (missing)
- [X] T105 Refresh the conflict count and "Needs review" marks after normal writes that can close or change a conflict, with a test per FR-012, FR-013 (partial)
- [X] T106 Show the "Needs review" mark in `batch-history-dialog.tsx`, `inventory-dialog.tsx` and `user-form-dialog.tsx` under `src/components/dialogs/` per FR-013, US1/AC7 (partial)
- [X] T107 Let the edit form's saved version add a line with a new product or new purchase dates, which `src-tauri/src/conflicts/effects.rs` now refuses with `CHOICE_NOT_AVAILABLE` (needs a create operation in format version 2) per US3 choices table, FR-025 (partial)
- [X] T108 Name the batch, sale or record in the history figures of cover, assign and confirm decisions in `src-tauri/src/conflicts/history.rs` per FR-050 (partial)
- [X] T109 Make Save replay once instead of twice in `src-tauri/src/sync/resolve.rs`, or record why it can't per plan: R7 (contradicts)
- [X] T110 Restrict `also.money` to the sales and purchases for which the choice creates a money problem in `src-tauri/src/conflicts/effects.rs` per contracts/resolution-format.md (partial)
- [X] T111 Check in `src-tauri/src/sync/validate_v2.rs` that the movements and payments of `count`, `amount` and counted `confirm` decisions add up to the chosen number, or note in contracts/resolution-format.md why the validator can't per contracts/resolution-format.md (partial)
- [X] T112 Word the shortage explanation and the handed-over choice by cause (deleted purchase, lowered count) when no sale is linked, in `src/i18n/locales/` and the dialog per edge case "Stock", FR-021 (partial)
- [X] T113 Open the record itself, not the list page, from "Open {record}" in `src/components/conflicts/choices/check-again.tsx`, including inventories per FR-047a (partial)
- [X] T114 Call the backend through `src/services/` in `cover-form.tsx` and `value-form.tsx` under `src/components/conflicts/choices/` per Constitution III, plan: single IPC seam (partial)
- [X] T115 Test that two different conflicts removing the same payment take it off once, in `src-tauri/tests/resolution_twice.rs` per SC-002, US5 (missing)

## Phase 12: Convergence

- [X] T116 Name the contested field in the dialog header and the list entry in `src/components/conflicts/conflict-dialog.tsx` and `conflict-list.tsx`, with a test per FR-021, US3 "Same field edited differently" (missing)
- [X] T117 Take the conflict type of a dispute from its original in `src/components/conflicts/choices/assign-form.tsx`, so a disputed duplicate phone asks for phones and may be left empty; test it per FR-020, FR-021, US3 "Decided differently" (contradicts)
- [X] T118 Require a sale reduced or cancelled in `also.cover` to hold units of a missing batch, in `src-tauri/src/conflicts/effects.rs` and `src-tauri/src/sync/validate_v2.rs`; state the rule in `contracts/resolution-format.md`; test a crafted and a received choice per contracts/resolution-format.md, FR-026 (contradicts)
- [X] T119 Offer a discount-only side and what applies now under "Start from" in `src/components/conflicts/choices/edit-form.tsx` per US3 "Edits that together break a rule", FR-020 (partial)
- [X] T120 Keep the cover form from being completed with more units than are missing or by emptying a sale, and say to cancel the sale instead, in `src/components/conflicts/choices/cover-form.tsx` per FR-020a, FR-021, US3/AC1 (partial)
- [X] T121 Make a new decision on a dispute set the disputed ones aside once per preview or save instead of replaying several times, or record the deviation and measured time in research.md R7, in `src-tauri/src/sync/resolve.rs` per plan: R7, SC-006 (contradicts)
- [X] T122 Judge who sees the history note of a self-closed dispute by the original conflict's type and field, in `src-tauri/src/sync/conflicts.rs` and `src-tauri/src/conflicts/history.rs`; test with an assistant per FR-014, FR-031 (partial)
- [X] T123 Send and show each payment's date in the remove-payment and answer options, in `src-tauri/src/conflicts/choices.rs` and `src/components/conflicts/choices/payments-form.tsx` and `also-form.tsx` per FR-021 (partial)
- [X] T124 Use the app's date picker for a date value in `src/components/conflicts/choices/value-form.tsx` per FR-005 (partial)
- [X] T125 Give "units of this batch" plural forms in `src/i18n/locales/en.ts` and `ar.ts` per FR-004 (partial)
- [X] T126 Give "Keep it" in a dispute a hint that does not say what applies now stays, in the conflict texts and locales per FR-021 (contradicts)
- [X] T127 State in `contracts/resolution-format.md` that the same new password typed on two devices becomes a dispute, per FR-045 (partial)
- [X] T128 Add the undocumented fields (`Problem.sales`/`batches`, `Side.field`/`editLines`, `ChoiceTarget` date, total and batch dates, `HistoryDetails` additions, `LineInput.name`) to `contracts/ipc-and-ui.md` per contracts/ipc-and-ui.md "Types" (unrequested)
- [X] T129 Let an inventory whose delete was once held be deleted later, in `src-tauri/src/sync/replay/rules.rs`; test that the delete applies and stays after a rebuild per spec 011 FR-044 and edge cases (contradicts)

## Phase 13: Convergence

- [X] T130 Refuse `also` (money, cover) on a decision whose innermost original is class Text, on the device and in the check of a received change, in `src-tauri/src/sync/validate_v2.rs` and `src-tauri/src/conflicts/effects.rs`; test a received change from an assistant on an address dispute and on a duplicate-phone dispute per FR-031, FR-033, FR-034, SC-007, research R2 (contradicts)
- [X] T131 Let an admin whose delete was once held be deleted later, in `src-tauri/src/sync/replay/rules.rs`; test that the delete applies, also after a `keep` decision, and stays after a rebuild per spec 011 FR-044 (contradicts)
- [X] T132 Close an open dispute when its record or its inventory is deleted, keeping it in the history with the inventory's name, in `src-tauri/src/sync/` per spec 011 FR-044 and spec 012 Edge Cases (partial)
- [X] T133 Apply the normal forms' rules to the value entered in "Change one field" (password length, discount not negative, due date not before the sale or purchase date, batch dates) in `src/components/conflicts/choices/value-form.tsx` per FR-025, Edge Cases "Sides and values" (partial)
- [X] T134 Do not mark a side "Applies now" once a later normal edit changed the record, and let the edit form start from that side's own version, in `src-tauri/src/conflicts/view.rs` and `src/components/conflicts/choices/edit-form.tsx` per FR-021, Edge Cases "Sides and values", US3 (contradicts)
- [X] T135 Say to cancel the sale instead in a disputed shortage whose current lines differ from the offered units, in `src/components/conflicts/choices/cover-form.tsx` per FR-020a, FR-021 (partial)

## Phase 14: Convergence

- [X] T136 Apply the normal date-order rules to a kept side's date too, not only to an entered value, showing the choice as unavailable with the reason, in `src/components/conflicts/choices/value-form.tsx` per FR-025 (partial)
- [X] T137 Say "cancel the sale instead" in a disputed shortage only when taking the units off would empty the sale, counting the lines of other products, in `src/components/conflicts/choices/cover-form.tsx` per FR-020a, FR-021 (contradicts)
- [X] T138 Make replay end when a decision's delete of a user is held and a later decision deletes the same user again, so the offered choices preview and save, in `src-tauri/src/sync/replay/rules.rs`; test the reproduced sequence, the received and rebuild cases, and the same shape for inventories and every other rule that bars or keeps something in rounds per spec.md "Last admin removed or demoted", spec 011 FR-044 (contradicts)
- [X] T139 Count a version 1 resolution by a non-admin only for a conflict of class Text, both when it closes the conflict and when it holds other decisions, in `src-tauri/src/sync/replay/permission.rs` and `resolutions.rs`, without changing the version 1 checks; test a forged `conflictId` with and without a concurrent admin decision, and after a rebuild, per FR-031, FR-033, FR-034, SC-007, research R1 (contradicts)
- [X] T140 Make "keep this side" apply that side's own version when a later normal edit changed the record, for items, counts, paid amounts and fields, on every device, in `src-tauri/src/sync/replay/registers.rs` and `src-tauri/src/conflicts/`; check what history shows for it per spec US3, FR-021, Edge Cases "Sides and values" (contradicts)
- [X] T141 Keep a rule conflict open when the decision made for it is itself held by that rule, in `src-tauri/src/sync/replay/resolutions.rs`, with the reproduced inventory case and the admin one per spec 011 FR-044, spec.md "Last admin removed or demoted" and "Last inventory removed" (contradicts)
- [X] T142 Make `keep_side` on an items conflict work, or show it as unavailable with the reason, when a later paid-only correction of the other device forks with the kept side, in `src-tauri/src/sync/replay/registers.rs` and `src-tauri/src/conflicts/` per FR-025, FR-026, US3 (contradicts)

## Phase 15: Convergence

- [X] T143 Give a kept side everything any member of a group of equal and adopting decisions had seen, so a set-aside edit stays set aside in every order, in `src-tauri/src/sync/replay/mod.rs`, `registers.rs` and `resolutions.rs` per contracts/resolution-format.md "Replay" 2, research R3, FR-045, US3 (contradicts)
- [X] T144 Keep an unseen edit that equals a seen, set-aside edit from vanishing: it must apply or open the conflict in both orders, in `src-tauri/src/sync/replay/registers.rs` per the constitution's no-lost-change principle and FR-021 (contradicts)
- [X] T145 Apply what a decision writes on a combined-rule conflict: `edit`, `value` and side choices on the held side must not be dropped when the rule bars the held edit, in `src-tauri/src/sync/replay/rules.rs` per spec.md "Edits that together break a rule", FR-023, contracts "`combined_rule` / `edit`" (contradicts)
- [X] T146 Keep the combined-rule conflict open when the decision made for it is itself held by the total rule, in `src-tauri/src/sync/replay/resolutions.rs` per spec 011 FR-044, as T141 does for the admin and inventory rules (contradicts)
- [X] T147 Let `keep_side` on the held side of a combined-rule items conflict save when the side is valid, keeping the refusal when the total would be below 0, in `src-tauri/src/sync/replay/mod.rs` and `rules.rs` (reproduction: done report of T145) per FR-025, FR-026 (contradicts)
- [X] T148 Apply what a decision writes on a last-admin conflict when the held role was edited twice, in `src-tauri/src/sync/replay/rules.rs`; reproduce first per FR-023, spec.md "Last admin removed or demoted" (partial)
- [X] T149 List `keep_side` as unavailable, with its reason, when keeping that side of a combined-rule items conflict would leave the total below 0, instead of refusing only at preview, in `src-tauri/src/conflicts/choices.rs` per FR-025 (partial)

## Phase 16: Convergence

- [X] T150 Keep a `duplicate_phone` or `duplicate_username` conflict open (reopen under a new fork) when an applied claim of the value comes from a change no counting decision had seen, so the chosen keeper never loses the value with nothing open, in `src-tauri/src/sync/replay/resolutions.rs` and `unique.rs`; test held-keeper and applied-keeper cases in every receive order and after rebuild, per FR-021, FR-025 and spec 011 FR-044, FR-045 (contradicts)
- [X] T151 Link a batch's history to the decisions that changed its stock corrections, including a `keep_side` that writes no movement of its own, by showing the batch's record history in `src/components/dialogs/batch-history-dialog.tsx` (as `decision-entries.tsx` does for sales and purchases) per FR-052, US6/AC3 (partial)
- [X] T152 Do not save a blank or spaces-only inventory name through "Change one field": trim and refuse with the normal message, in `src/components/conflicts/choices/value-form.tsx` and the backend write it calls, per FR-025 and Edge Cases "Sides and values" (contradicts)
- [X] T153 Replace the Arabic word for "movement" in the batch history text in `src/i18n/locales/ar.ts` (`Resulting quantity`) and cover it in `tests/unit/lib/conflict-texts.test.ts` per FR-009 (contradicts)
- [X] T154 Make `get_uncovered_units` for a shortage dispute read the missing units with the disputed decisions set aside (the same row `effects::cover` reads), so it agrees with preview and save when the original shortage is open again beside the dispute, in `src-tauri/src/conflicts/view.rs` per FR-001, FR-020a (contradicts)
