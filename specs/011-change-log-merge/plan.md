# Implementation Plan: Change log, merging and conflict detection

**Branch**: `011-change-log-merge` | **Date**: 2026-12-22 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/011-change-log-merge/spec.md`

## Summary

Record every write as a change, and compute the data from the changes, so that devices with the same changes
always show the same data:

- Database triggers capture every write. Writes outside a logged transaction are refused by the database, and
  a commit without its change fails (R1).
- A change records its device, user, order, what its device had seen, and for each edited field **which write
  it replaced** (R2, R3).
- Receiving stores the changes and recomputes the affected records from the log in one agreed order. Nothing
  is patched or undone. A full rebuild gives the same result and is the test oracle (R4).
- Two different values that replaced the same write are a conflict, and its ID comes from that write. So the
  ID is the same on every device and doesn't change when more changes arrive (R5).
- Stock is replayed per batch, stops at 0, and records what is missing (R6).
- The upgrade writes the starting changes in the same transaction as the migration (R10).
- Currency becomes a field of each inventory (R12).

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in specs 1–10.

**Primary Dependencies**: no npm packages. `flate2` becomes a direct dependency (stored payloads are
compressed, R2; it was already in `Cargo.lock`); `sha2` moves from dev-dependency to dependency (conflict IDs);
`serde_json` gains its `float_roundtrip` feature (R2). New dev-dependency:
`proptest` 1.12 (R15).

**Storage**: SQLite `app.db`: one migration with 16 new tables, capture triggers, one new column. A small
`device.json` beside it (R11).

**Testing**: `cargo test` on real migrated SQLite files, property tests with 3–5 databases, the ignored
real-database test, `vitest` for the frontend. See [quickstart.md](./quickstart.md).

**Target Platform**: Windows 10/11 x64, Android, iOS.

**Project Type**: desktop and mobile app (Tauri). Backend in `src-tauri/`, frontend in `src/`.

**Performance Goals**: 10,000 received changes in under 30 s on a mid-range phone without blocking the screen;
log ≤ 80 MB per typical year (R13). One-device speed is measured and reported, without a limit.

**Constraints**: no batch lowered below 0, even inside a transaction; no merge function reachable in release
builds; no personal data in diagnostics; no `unwrap`/`expect` outside tests; no real database committed.

**Scale/Scope**: up to a few hundred thousand changes; up to about 10 devices. 1 new and 12 changed commands (plus
a new error from `sign_in`), 1 event, 4 error codes, 14 conflict types.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-checked after Phase 1 design.*

| Principle | How this plan complies | Status |
|---|---|---|
| **I. Data Continuity** (NON-NEGOTIABLE) | One forward-only migration, atomic with its Rust step, after the automatic backup, tested on real copies. Every value is kept, invalid data stays flagged (R10) | ✅ |
| **II. Behavioral Parity** | After cutover. Only currency changes for users, as the spec says | ✅ |
| **III. Single IPC Seam** | Merging lives in Rust. The frontend only refreshes and shows a warning | ✅ |
| **IV. Typed IPC Contract** | Types generated. 12 commands gain arguments, listed in the contract and to be named in the PR | ✅ |
| **V. Transactional Integrity** (never negative: NON-NEGOTIABLE) | Change, movements and data in one transaction, enforced by the database. Batches already negative before spec 10 stay as they are, which constitution 2.1.0 allows | ✅ |
| **VI. Test-First** (NON-NEGOTIABLE) | Several real databases, all orders, no networking. Changed tests are listed below | ✅ |
| **VII. i18n and RTL** | New texts in `en` and `ar`; logical properties only | ✅ |
| **VIII. Lightweight** | One dev-only crate; one runtime crate that was already locked (`flate2`). No speed limit was set for one-device use, but "sync must not noticeably slow the app" still applies, so the SC-008 numbers need a decision before release | ⚠️ open until measured |
| **IX. Local-First** | No networking; devices are equal; database files are never exchanged | ✅ |
| **X. User Resolves Conflicts** (NON-NEGOTIABLE) | Anything without one correct result is held in full. Nothing reaches users before spec 12's popup | ✅ |
| **XI. Trusted Devices** | Every received change is checked. Room for proof of origin. No personal data in diagnostics | ✅ |

**Gate result (pre-research)**: PASS, since constitution 2.1.0 settled the old negative batches (V).
**Gate result (post-design)**: PASS. VIII is a release condition, not a design problem.

## Spec changes made by this plan

1. **FR-021 and an edge case**: a change waits for everything its device had already seen, not only for the
   records it names. One lost change therefore delays that device's later changes until it is sent again. It
   delays nothing that doesn't depend on it.
2. **FR-034, FR-044**: "closes with a note" is local history. A device that got the explaining change first never
   had the conflict, so the note can't be the same everywhere. Open, resolved and flagged conflicts are.
3. **FR-044**: a conflict with held values also closes when any received change shows it never existed.
4. **Story 5, scenario 2**: the valid changes apply unless they depend on the invalid one.
5. **FR-061**: the inventory every new install contains is not starting data. Without this, every new install
   would be refused under FR-047.
6. **FR-052**: "later" means made by a device that had already applied the newer change. A change made without it
   merges normally. Otherwise an old app's own new sales would wait too, or the result would depend on order.
7. **FR-008, SC-008, Key Entities**: wording only. SC-008 now says who decides on the speed results.

## Tests that change, with reasons (Principle VI)

- Tests that insert rows directly use `common::seed`, because unlogged writes are now refused. Their assertions
  stay the same.
- `migrations.rs`: the new name; the trigger rule already allows Tauri-only migrations.
- `single_writer.rs`: `sync/` may also write the ledger tables and the final quantity, and only `sync/` may set
  `SyncState.mode`.
- `ledger_triggers.rs`: the replaced triggers, with new cases for applied amounts and negative baselines.
- User, inventory, customer and provider tests pass a `userId`.

## Project Structure

### Documentation (this feature)

```text
specs/011-change-log-merge/
├── spec.md
├── plan.md                    # this file
├── research.md                # Phase 0: R1–R15
├── data-model.md              # Phase 1: tables, triggers, invariants, states
├── quickstart.md              # Phase 1: validation guide and measurements
├── contracts/
│   ├── change-format.md       # change set, envelope, operations, checks, summary
│   └── ipc-and-internal.md    # changed commands, event, error codes, internal API
├── checklists/requirements.md
└── tasks.md                   # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
src-tauri/
├── migrations/20261222000000_change_log/migration.sql   # new; + CHECKSUMS entry
├── Cargo.toml                    # sha2, flate2, float_roundtrip, proptest (dev), feature sync-testing
├── build.rs, capabilities/{main,mobile}.json            # + adopt_device_currency
├── examples/make_typical_year.rs # new, builds the measurement database
├── examples/exchange_changes.rs  # new, needs sync-testing
├── src/
│   ├── sync/                     # new: the only code that writes the log and merges
│   │   ├── mod.rs                #   types, public functions
│   │   ├── transaction.rs        #   LoggedTransaction, building a change
│   │   ├── actor.rs              #   acting user (moved from ledger)
│   │   ├── format.rs             #   envelope, operations, exact numbers
│   │   ├── validate.rs           #   all checks; no database state beyond "seen"
│   │   ├── clock.rs              #   agreed order, seen vectors, injectable clock
│   │   ├── receive.rs            #   change sets, readiness, summary, missing changes
│   │   ├── replay/               #   deletes, registers, unique, rules, stock, payments, access, write
│   │   ├── conflicts.rs          #   IDs, listing, resolve
│   │   ├── start.rs              #   starting changes (migration step)
│   │   ├── identity.rs           #   device ID, device.json, dataset ID
│   │   └── diagnostics.rs
│   ├── startup/migrate.rs        # optional Rust step per migration, same transaction
│   ├── startup/mod.rs            # identity check after migrations
│   ├── backup/{export,restore}.rs   # strip identity, new ID, counts
│   ├── ledger/{check,movements,payments,issues}.rs      # applied amounts
│   ├── users, inventories, customers, providers, products, sales, purchases   # LoggedTransaction, userId
│   ├── sales/write.rs, purchases/write.rs  # keep unchanged lines; partly short sales
│   └── lib.rs, error.rs, smoke.rs
└── tests/                        # new files in quickstart §2; common::seed

src/
├── lib/backend.ts, bindings.ts (generated), backend-errors.ts
├── hooks/use-currency.ts, use-data-changed.ts, use-record-changed.ts   # new
├── components/startup-gate.tsx   # currency handover before the first page
├── components/dialogs/*          # stale-form warning; useCurrency
├── components/settings/backup-section.tsx, pages/signup.tsx   # handover after a restore
├── store/settings.store.ts       # currency kept only as the handover source
├── services/*, pages/*           # userId, useCurrency
└── i18n/locales (en, ar)
tests/unit/…                      # hooks, gate, dialogs, services
```

**Structure Decision**: same layout as before. `sync` owns the log and merging. `ledger` still owns local movements and
payments, inside a `LoggedTransaction`. `replay/` works on plain values and is tested without a database; only its
`write` step touches SQLite.

## Suggested order of work

1. Capture, log and starting changes. The app behaves the same, and every write is logged (story 1).
2. Currency (story 6). It is independent of merging.
3. Format, checks, receive and readiness (stories 2 and 5).
4. Replay: registers and deletes, then stock and payments, then the cross-record rules (stories 2–4).
5. Conflicts, resolutions and access (story 4), then the property tests at full size.
6. Screens (FR-006), measurements, `CLAUDE.md`.

The property test starts in step 3 with a few operations and grows with each step.

## Risks

- **Size of the change.** Every write path is touched in step 1. Step 1 can be merged alone, since it changes nothing
  visible, but not released before the format checks exist (tasks.md, strategy).
- **Format rules are permanent.** Once released, version 1 checks can't change without a new version (R3).
- **The upgrade roughly doubles the database file.** Quickstart §5 measures its time and size on a phone.
- **More price conflicts than expected.** Purchases update product prices, so two devices buying one product at
  different prices conflict. The spec asks for this. Spec 12 should make it quick to settle.

## Complexity Tracking

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | | |
