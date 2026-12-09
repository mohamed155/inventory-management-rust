# Implementation Plan: Customers and Providers

**Branch**: `002-customers-providers` | **Date**: 2026-12-09 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/002-customers-providers/spec.md`

## Summary

Port customer and provider management to the Rust backend:

- 12 commands (paged list, picker list, lookup, create, update, delete, for each domain).
- They send the same SQL shape the current app's Prisma sends, so rows, totals, sort order, tie order
  and filter matches stay the same. Research C1 records that shape, captured from the current app's
  own code.
- The screen no longer sends a free-form query object. It sends a closed set of filters and sort
  columns, which the services build from what the pages already produce (D3).
- Phone checks and writes run in one transaction, with the unique index as the final guard.
- Deleting a contact that has linked sales or purchases now gives a translated message instead of
  failing silently (D1).
- The details dialogs show "not available yet" for history until purchases and sales are ported (D4).

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in spec 1.

**Primary Dependencies**: no new crates and no new npm packages. The spec 1 stack is reused: Tauri 2,
`rusqlite` (bundled SQLite 3.54.1), `tauri-specta`, `uuid`, `chrono`. The scripts use the current
app's Prisma runtime only to generate fixtures, never at runtime.

**Storage**: the existing `Customer` and `Provider` tables in `app.db`, with no schema change
(data-model.md).

**Testing**:

- `cargo test`: integration tests against real migrated SQLite:
  - the translated `customers.test.ts` and `providers.test.ts`;
  - phone, delete and missing-record rules;
  - the golden-matrix replay against `contacts-golden.json` (C6);
  - a query-plan assertion for the pickers (C2).
- `vitest`: service tests (closed params, date hydration), `phone.test.ts` (code-based conflict
  check), page tests for the delete error and the details-dialog history.

**Target Platform**: Windows 10/11 x64 (primary), as in spec 1.

**Project Type**: desktop app (Tauri). Backend in `src-tauri/`, frontend in `src/`.

**Performance Goals**: a page of results, including after a sort or a filter, no more than 10% slower
than the current app on the same production-sized copy (SC-005). Each request is two indexed queries
of at most 10 rows plus a count, so no special work is expected.

**Constraints**: no schema change; same SQL semantics as Prisma (no escaping, no collation change, no
tie-break); sort column only from a closed enum; no raw database text in the UI; `unwrap`/`expect`
forbidden outside tests.

**Scale/Scope**: up to tens of thousands of contacts per inventory. 12 commands, 2 new error-message
keys, 3 new error codes.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-checked after Phase 1 design.*

| Principle | How this plan complies | Status |
|-----------|------------------------|--------|
| **I. Data Continuity** (NON-NEGOTIABLE) | No schema or migration change. Writes follow the current rules (trimmed phone, NULL for empty, exact names and address). Delete never cascades sales or purchases: `RESTRICT` plus an explicit check (C4) | ✅ |
| **II. Behavioral Parity** | SQL shape copied from the current app's logged queries (C1). Tie order and the picker plan verified (C2). Golden output from the current app's code (C6). Only D1–D4 differ, as listed in the spec. Unscoped lookup, update and delete by id kept for parity (C8) | ✅ |
| **III. Single IPC Seam** | Only `backend.ts` imports the bindings. Pages unchanged except the delete `.catch` (D1/D2). The two details dialogs change for D4. `util/phone.ts` checks the error code so the pages' conflict handling stays the same (C7) | ✅ |
| **IV. Typed IPC Contract** | 12 commands in `bindings.ts`. Closed `*ListParams` with `deny_unknown_fields`, and sort enums. Stable codes `PHONE_CONFLICT`, `CUSTOMER_HAS_SALES`, `PROVIDER_HAS_PURCHASES`. Dates hydrated in services. `Customer`/`Provider` types now generated (C9) | ✅ (Prisma types remain in pages: spec 1 deviation) |
| **V. Transactional Integrity, Safe Rust** | Create, update and delete run check plus write in one `BEGIN IMMEDIATE`. Constraint violations are mapped per operation, not globally (C3, C4). All values are bound parameters. The only spliced SQL text is an enum's fixed column name and direction | ✅ |
| **VI. Test-First Parity** (NON-NEGOTIABLE) | Translate `customers.test.ts` and `providers.test.ts` to Rust and build the golden fixtures before the repo code. Frontend tests for the services, `phone.ts` and the D1/D4 screens are written red first. The removed `mapPhoneConflict` tests are justified in C7 | ✅ |
| **VII. i18n and RTL** | Two new keys in en and ar. Every other message reuses existing keys. No layout change. Manual RTL check (quickstart scenario 9) | ✅ |
| **VIII. Lightweight** | No new dependencies | ✅ |

**Gate result (pre-research)**: PASS.
**Gate result (post-design)**: PASS. research.md, data-model.md and the contract were checked against
each row. No new deviation.

## Project Structure

### Documentation (this feature)

```text
specs/002-customers-providers/
├── spec.md
├── plan.md              # this file
├── research.md          # Phase 0: C1–C9
├── data-model.md        # Phase 1: tables, rules, list query
├── quickstart.md        # Phase 1: validation guide
├── contracts/
│   └── ipc-commands.md  # Phase 1: 12 commands, shapes, error codes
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
│   ├── lib.rs                     # + 12 commands in collect_commands!
│   ├── error.rs                   # + PhoneConflict, CustomerHasSales, ProviderHasPurchases
│   ├── contacts.rs                # NEW: shared phone normalization, page/offset, LIKE filter builder,
│   │                              #      unique/foreign-key error classification
│   ├── customers/{mod.rs, repo.rs, commands.rs}   # NEW
│   └── providers/{mod.rs, repo.rs, commands.rs}   # NEW
└── tests/
    ├── fixtures/electron-contacts.db, contacts-golden.json   # NEW (C6)
    ├── contacts_rules.rs          # NEW: shared helpers (phone, paging, filter builder, error classification)
    ├── customers.rs               # NEW: translated customers.test.ts + rules + golden replay + plan check
    └── providers.rs               # NEW: same for providers

scripts/
└── make-contacts-fixtures.ts      # NEW: current app's actions → contacts fixture + golden JSON

src/
├── lib/backend.ts                 # 12 methods wired to commands
├── lib/backend-errors.ts          # + 3 codes
├── lib/bindings.ts                # regenerated
├── util/phone.ts                  # code-based isPhoneConflictError; Prisma helpers removed
├── services/customers.ts, providers.ts            # closed params + hydrateDates
├── pages/customers.tsx, providers.tsx             # delete .catch → toast (D1, D2)
├── components/dialogs/customer-details-dialog.tsx, provider-details-dialog.tsx   # D4
└── i18n/locales/{en,ar}.ts        # + 2 keys

tests/unit/
├── services/customers.test.ts, providers.test.ts  # updated to the new params and hydration
├── util/phone.test.ts             # rewritten for the code-based check
└── pages/customers.test.tsx, providers.test.tsx, components/details-dialogs.test.tsx   # NEW
```

**Structure Decision**: one folder per domain, as spec 1 set out. Customers and providers share their
rules (phone, paging, filters, error mapping) through one small `contacts.rs`, while each domain keeps
its own repo and commands. Their columns differ, and later specs extend them separately.

## Phase Notes

- **Phase 0**: research.md C1–C9 resolve every unknown. Nothing is marked NEEDS CLARIFICATION.
- **Phase 1**: [data-model.md](./data-model.md), [contracts/ipc-commands.md](./contracts/ipc-commands.md),
  [quickstart.md](./quickstart.md).
- **Ordering constraints for tasks** (Principle VI):
  1. Write `scripts/make-contacts-fixtures.ts` and generate `electron-contacts.db` plus
     `contacts-golden.json`. Do not touch spec 1's fixtures.
  2. Write the Rust tests (translated tests, rules, golden replay, plan check) and see them fail.
  3. Add the error codes, `contacts.rs`, the repos and the commands, registered in all three places.
     Regenerate the bindings.
  4. Write the frontend tests red, then update `phone.ts`, services, adapter, pages, dialogs and
     locales.
  5. Run the gates. Manual scenarios (quickstart §3) and the real-data check (§4) are separate
     tasks.
- **Agent context**: add the customers and providers folders and the new fixture script to
  `CLAUDE.md`'s source layout and commands.

## Complexity Tracking

No new violations. Spec 1's time-boxed deviation continues: the pages and dialogs still import Prisma
types. `Customer` and `Provider` are now generated in the bindings and used by the adapter and
services. The pages' Prisma imports of these two types are removed when the deviation ends.
