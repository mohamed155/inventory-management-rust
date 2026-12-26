# Implementation Plan: Conflict popup and list

**Branch**: `012-resolve-conflicts` | **Date**: 2026-12-24 | **Spec**: [spec.md](./spec.md)

**Input**: Feature specification from `/specs/012-resolve-conflicts/spec.md`

## Summary

Let the user see and resolve every conflict that spec 11 detects:

- Resolutions get their own version of the change format. It carries the decision, what the device saw, and the effects. Every
  other change stays as it is (R1, R2).
- The same decision made on two devices has the same key and counts once. For different ones, one counts and the user
  settles which. Nothing is ever undone: replay computes the data as if only that decision was made (R3).
- One new stock rule lets a decision cover missing units whichever sale ran short (R4).
- Every device judges a decision by the role that the deciding device had seen (R5).
- Preview and save run the same code with the normal write functions. The preview is rolled back (R6).
- Settled conflicts must not slow down ordinary sales, which they would with spec 11's code as it is (R7).
- A popup, a page, marks and a history show all of this. Commands are new; exchanging changes stays impossible in releases (R9–R13).

## Technical Context

**Language/Version**: Rust stable (edition 2021) and TypeScript, as in specs 1–11.

**Primary Dependencies**: no new crate and no new npm package.

**Storage**: SQLite `app.db`: one migration with new columns on 5 tables and 2 new tables. No table is rebuilt.

**Testing**: `cargo test` on real migrated SQLite files, 3 databases per choice, spec 11's property test with resolutions,
`vitest` for the frontend. See [quickstart.md](./quickstart.md).

**Target Platform**: Windows 10/11 x64, Android, iOS.

**Project Type**: desktop and mobile app (Tauri). Backend in `src-tauri/`, frontend in `src/`.

**Performance Goals**: list of 500 conflicts in under 1 s on a mid-range phone; preview of a shortage in at most 1 s there, and
of any other conflict in at most 5 s; an ordinary save is not slowed by settled conflicts.

**Constraints**: change format version 1 is frozen; no batch lowered below 0, also not during a preview; no choice, stock or
total worked out in the frontend; no exchange in release builds; no business data in logs; no `unwrap`/`expect` outside tests.

**Scale/Scope**: 14 conflict types plus "check again", 30 or so choices, 11 new and 4 changed commands, 6 error codes, 1 page,
1 popup. Up to 500 unresolved conflicts and a few hundred thousand changes.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-checked after Phase 1 design.*

| Principle | How this plan complies | Status |
|---|---|---|
| **I. Data Continuity** (NON-NEGOTIABLE) | One forward-only migration after the automatic backup. It only adds columns and tables and changes no business row. Tested on real copies | ✅ |
| **II. Behavioral Parity** | After cutover, by an approved spec. A shop that never had a conflict sees nothing new (FR-015) | ✅ |
| **III. Single IPC Seam** | Choices, differences, stock and totals come from Rust. The frontend shows them and sends the decision | ✅ |
| **IV. Typed IPC Contract** | Generated types, stable error codes, ISO dates. All changes are listed for the PR | ✅ |
| **V. Transactional Integrity** (never negative: NON-NEGOTIABLE) | A resolution is one transaction and one change, made with the normal write functions. Covering entries never lower a batch | ✅ |
| **VI. Test-First** (NON-NEGOTIABLE) | One table lists every type, choice and role, and drives the tests. Changed tests are listed below | ✅ |
| **VII. i18n and RTL** | All texts in `en` and `ar`, with Arabic's six plural forms. Sides are named by device and user. `ArithmeticInput` for numbers | ✅ |
| **VIII. Lightweight** | No dependency. R7 removes a slowdown that spec 11's code would cause. Conflicts that need a full replay may take seconds on a phone, which must be measured | ⚠️ open until measured |
| **IX. Local-First** | No networking; every device computes the same result | ✅ |
| **X. User Resolves Conflicts** (NON-NEGOTIABLE) | No preselection, no time limit, no automatic choice. Postponed conflicts stay counted. Different decisions become a new conflict. Each decision records who, when, where and what | ✅ |
| **XI. Trusted Devices** | Received decisions are checked in form and for permission. Proof of who made them is spec 13, as the spec says | ✅ |

**Gate result (pre-research)**: PASS.
**Gate result (post-design)**: PASS. VIII is a release condition, not a design problem.

## Spec changes made by this plan

These refine spec 12. The first is now also in its text (FR-047).

1. **"Check again" (FR-047)** also appears when a shortage turned out *smaller* than the one that was settled, not only when it never
   existed. Otherwise the extra units would appear in stock without anyone knowing (R4).
2. **Unknown types (FR-006)** can't arrive as conflicts, because each device computes them. What is listed is the changes in a newer
   format, as one entry with their number (R10).
3. **A cancelled decision's later edits**: if another decision is chosen instead, edits made on top of the dropped one are held too.
   They are shown as sides of the conflict, so nothing disappears silently (R3).
4. **Same password for both users of one username**: the chosen name signs in the user who keeps it. The app can't tell them apart
   (R12).
5. **Spec 11**: a version 1 resolution by someone who wasn't allowed has no effect. No release could ever create one (R1).

## Tests that change, with reasons (Principle VI)

- `sync_not_exposed.rs`: resolving becomes reachable, from `conflicts/` only (FR-070). The checks on exchange stay as strict.
- `single_writer.rs`: names the new places that start a transaction and the new ledger functions.
- `commands_acl.rs`: 11 more commands. `bindings.ts` is regenerated.
- `sync_resolve.rs`: stays, for version 1. The new behaviour has its own files.
- `sync_stock.rs`, `sync_properties.rs`: gain cases. No assertion is weakened.
- `users.rs` and the session tests of the frontend: a held username alone no longer ends a session (FR-061).
- Backup tests: `Decision` and the new columns are included, `ReviewCheck` is not.

## Project Structure

### Documentation (this feature)

```text
specs/012-resolve-conflicts/
├── spec.md
├── plan.md                    # this file
├── research.md                # Phase 0: R1–R14
├── data-model.md              # Phase 1: columns, tables, states, rules
├── quickstart.md              # Phase 1: validation guide and measurements
├── contracts/
│   ├── resolution-format.md   # change format version 2; every type and choice
│   └── ipc-and-ui.md          # commands, types, error codes, internal API, screens
├── checklists/requirements.md
└── tasks.md                   # Phase 2 (/speckit-tasks)
```

### Source Code (repository root)

```text
src-tauri/
├── migrations/20261224000000_resolve_conflicts/migration.sql   # new; + CHECKSUMS entry
├── build.rs, capabilities/{main,mobile}.json                   # 11 commands
├── src/
│   ├── conflicts/                # new: what the user sees and decides
│   │   ├── commands.rs           #   IPC
│   │   ├── view.rs, history.rs   #   list, details, counts, marks, history
│   │   ├── choices.rs            #   which choices are offered, and why not
│   │   └── effects.rs            #   a choice as calls of normal write functions
│   ├── sync/
│   │   ├── format.rs             #   version 2 body
│   │   ├── validate.rs           #   dispatch by version
│   │   ├── validate_v2.rs        #   new: checks of version 2
│   │   ├── resolve.rs            #   new: token, savepoint, compose, preview or save
│   │   ├── conflicts.rs          #   new columns, notes with content
│   │   ├── transaction.rs        #   needs_replay ignores settled conflicts
│   │   └── replay/
│   │       ├── permission.rs     #   new: class and role at a point in the log
│   │       ├── resolutions.rs    #   which decision counts; review checks
│   │       ├── registers.rs, rules.rs   # pick; corrections in a resolution
│   │       ├── stock.rs          #   covering increases
│   │       ├── payments.rs, deletes.rs  # purposes; restore
│   │       ├── scope.rs          #   partial replay with resolutions and contacts
│   │       └── access.rs, write.rs      # claimed username; Decision, new columns
│   ├── ledger/                   # covering, removed and returned entries; history fields
│   ├── sales, purchases, customers, providers, products, inventories, users   # *_in inner functions
│   ├── users/                    # USERNAME_HELD, unlock_session
│   ├── backup/                   # new table
│   └── lib.rs, error.rs
└── tests/                        # new files in quickstart §1

src/
├── lib/backend.ts, bindings.ts (generated), backend-errors.ts
├── services/conflicts.ts         # new
├── store/dialogs.store.ts, conflict-notice.store.ts            # new
├── context/confirm-context.tsx, components/ui/dialog.tsx       # queue; report open dialogs
├── components/conflicts/         # new: notice, list, dialog, choices/, preview, history, mark
├── components/dialogs/{sale,purchase}-dialog.tsx               # form part split out
├── components/dialogs/{batch,payment}-history-dialog.tsx       # purposes and links
├── components/{sidenav,mobile-nav,lock-screen}.tsx, router.tsx
├── hooks/use-data-changed.ts     # held username
├── pages/conflicts.tsx           # new; list pages and details show the mark
└── i18n/locales (en, ar)
tests/unit/…
```

**Structure Decision**: `sync/` keeps everything that decides results from the log. The new `conflicts/` holds what the user sees and
turns a choice into normal writes. It is outside `sync/` so that the rule "no command in `sync/`" stays.

## Suggested order of work

1. **Format**: version 2 body, checks, migration, and proof that version 1 is unchanged.
2. **Replay**: permission, which decision counts, covering increases, `pick`, `restore`, payments. The property test grows with each.
3. **Speed** (R7), before any screen depends on it.
4. **Resolving**: inner write functions, effects, preview, token, for every row of the choice table.
5. **Commands and lists**, then the page, dialog and choices (stories 2–4), then the popup, count and marks (story 1).
6. **Other devices** on screen (story 5), history (6), held usernames (7).
7. Measurements, the trial, `CLAUDE.md`.

Steps 1–4 can be tested completely without a screen. This is the order by technical dependency. `tasks.md` goes by user story, so the
popup and list come first there. **The order in `tasks.md` applies.**

## Risks

| Risk | Handling |
|---|---|
| The format is hard to change after release | It isn't in use until spec 13. Version 2 is frozen when that ships, not before |
| A replay rule gives different results in partial and full replay | The property test compares both after every step |
| Full replay on a phone takes seconds for conflicts about users, inventories and deletes | Measured in quickstart §4. Above 5 s, partial replay is extended to them before release |
| Splitting the write functions changes normal saves | Their existing tests must pass unchanged. The outer functions keep their signatures |
| The dialog is too hard for a shop owner | The trial (SC-005) runs as soon as the shortage and field dialogs work, not at the end |
| Arabic texts and plurals | Reviewed by a native reader before release |

## Complexity Tracking

No violation. Two choices need a reason:

| Choice | Why needed | Simpler alternative rejected because |
|---|---|---|
| A second body version | Version 1 can write only fields, and is frozen | Extending version 1 breaks the rule that every app reads the same bytes in the same way |
| Stored review checks (`ReviewCheck`) | Without them, each settled conflict can cost a full replay at every rebuild | Replaying each time: 500 settled conflicts would take minutes |
