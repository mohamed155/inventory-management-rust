# Quickstart: check the conflict popup and list

Formats and types are in [contracts/](./contracts/), tables in [data-model.md](./data-model.md). Run commands from the
repository root. Test databases stay outside the repository.

## 1. Automated checks

Run all gates listed in `CLAUDE.md`. The files that matter most here:

| File (`src-tauri/tests/` unless noted) | Proves |
|---|---|
| `resolution_format.rs` | version 2 checks; version 1 bytes and results unchanged |
| `resolution_choices.rs` | every type × choice × role, local and received, on 3 databases in every order (SC-001, SC-002, SC-007). Fails if the contract's table has a row without a case |
| `resolution_stock.rs` | handed over, any sale, other batch, mixes, needs review, later corrections (FR-040–FR-042, FR-047a) |
| `resolution_money.rs` | removed and returned payments, extra money after a reduced sale (FR-043, FR-044) |
| `resolution_twice.rs` | same and different decisions; the same delete or cancel on two devices; a third device that saw only one of them; `adopt` after a later edit; deciding again (FR-045, FR-046) |
| `resolution_permission.rs` | roles as the deciding device saw them; held demotion; a forged record type; a version 1 resolution by an assistant; no effect when not allowed |
| `resolution_preview.rs` | preview equals result and changes nothing; stale token; failure while saving |
| `resolution_speed.rs` | number of replays (R7) and of queries for the list (R10) |
| `sync_properties.rs` | spec 11's property test, now with resolutions; partial equals full replay (SC-004) |
| `sync_not_exposed.rs` | resolving is reachable, exchanging is not (FR-070) |
| `users.rs` | held username, `unlock_session` (FR-060, FR-061) |
| `tests/unit/` (frontend) | popup and queue, list, dialog for each choice, marks, forbidden words, plurals |

```sh
cargo test --manifest-path src-tauri/Cargo.toml --all-features --test resolution_choices
```

**Baseline before the first code change** (T001, 2026-12-24, branch `012-resolve-conflicts` at `62579fc`): every gate
passed. Rust 948 tests (971 with all features), frontend 651 tests in 95 files.

## 2. Try it by hand

1. Make two databases that share data: copy one development database, and open each once with the app so that it gets its own
   device ID.
2. In each, make edits that clash, for example sell the last 3 units of the same batch.
3. Close the app and exchange:

   ```sh
   cargo run --manifest-path src-tauri/Cargo.toml --features sync-testing --example exchange_changes -- a.db b.db
   ```

4. Open one with `bun run tauri dev`.

| Do | Expect |
|---|---|
| Sign in as an admin | one popup with the number; "Later" keeps the count in the navigation |
| Lock and unlock (phone) | no new popup |
| Open the shortage, choose nothing | no choice is selected; Save is disabled |
| Hand over 1 unit, then reduce a sale by 2 | the uncovered units go from 3 to 2 to 0; the preview shows stock and total |
| Reduce a fully paid sale | the same dialog asks about the extra money before Save is possible |
| Save, exchange, open the other database | the conflict is in its history, with who decided and on which device |
| Decide differently on both, then exchange | a new conflict shows both decisions |
| Leave the dialog open, change the record in a second window of the same database, save | refused; the new situation is shown |
| Sign in as an assistant | sees the shortage without choices; conflicts about users are not listed or counted |
| Arabic, 360 px, keyboard only, screen reader | everything readable and reachable; nothing cut off |

## 3. One device

Open a database that never exchanged changes. There must be no Conflicts entry, count, mark or popup, and the Conflicts
address must lead to the dashboard.

## 4. Measurements (fill in)

| Measurement | Target | Result |
|---|---|---|
| Phone model and Android version | mid-range (spec 11, R13) | |
| List with 500 conflicts, phone | < 1 s (SC-006) | |
| Full replay, typical year | reported | 1.3 s (Apple M4, 2026-12-24); phone: |
| Preview of a shortage, typical year, phone | ≤ 1 s | |
| Preview of a conflict that needs a full replay, phone | ≤ 5 s (release condition) | |
| Save a sale, no settled conflicts, phone | reported (baseline) | |
| Save a sale with 500 settled conflicts in the log, phone | within 10% of the baseline | |

## 5. Trial (SC-005)

At least 3 people who don't know the design. Each resolves one shortage and one edited-field conflict without help, on the
language they normally use. Record the time and whether the decision was the intended one. Target: under 1 minute each.
No names in the repository.

## 6. For the pull request

- **IPC**: 11 new commands, 6 new error codes, changed `SafeUser`, `sign_in`, batch and payment history.
- **Migration**: `20261224000000_resolve_conflicts`: new columns and 2 tables, no table rebuilt.
- **Change format**: version 2, for resolutions only.
- **Changed tests**: listed in [plan.md](./plan.md), with reasons.
