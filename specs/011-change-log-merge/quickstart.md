# Quickstart: validating the change log and merging

Formats: [contracts/change-format.md](./contracts/change-format.md). Tables: [data-model.md](./data-model.md).

## 1. Prerequisites

- The gates in `CLAUDE.md` pass on the branch before you start.
- Spec 010's check on real databases has been run (its SC-001).
- For §4: copies of at least two real databases in `~/im-real-dbs`. They stay outside the repository.

## 2. Automated tests

Baseline on 2026-12-22, before any code change (`origin/main` e15ab42): every gate in `CLAUDE.md` passes; 480 Rust
tests pass by default (2 ignored) and 499 with all features.

```sh
cargo test --manifest-path src-tauri/Cargo.toml
```

| Test file | Proves |
|---|---|
| `change_log.rs` | every write command logs one change; unlogged writes fail; rebuild from the log (SC-003, story 1) |
| `change_format.rs` | exact numbers, checks, limits, unknown fields kept (SC-006) |
| `sync_merge.rs` | story 2, waiting, relaying, wrong clocks, dataset refusal, new installs |
| `sync_stock.rs` | story 3, partly short sales, negative baselines |
| `sync_conflicts.rs` | every conflict type on two databases: same ID, held values, interim data (SC-002); resolutions; access rules |
| `sync_properties.rs` | 3–5 databases, random histories and deliveries (SC-001) |
| `sync_upgrade.rs` | starting changes, 0 differences, an empty database rebuilt from them (SC-004, SC-007), interruption |
| `sync_identity.rs` | new device ID after restore, safety copy, copied or rolled-back file; exports hold no identity |
| `sync_not_exposed.rs` | no IPC command and no default feature reaches merging |

Named cases that must exist, so they don't depend on the random tests:

| Case | Expected |
|---|---|
| One side corrects 7 → 5 → 4, the other 7 → 6; the first side applies | 4, never 6; 6 is held |
| A deletes a sale, then its customer; B edits the sale's due date | sale and customer both back, both deletes held |
| A newer-format change creates a customer; a sale for them follows | the sale waits for the update, is not rejected, and applies after it |
| An edit, then a new sale, arrive for a customer deleted elsewhere | one conflict, same ID throughout |
| A resolved conflict gets a branch that had not seen the resolution | the same ID opens again |
| The first owner of a duplicated phone changes theirs | the held phone stays held |
| C holds B's change as waiting and edits the same field | C's change doesn't list it as seen; the result is a conflict, not a silent overwrite |
| An old app holding a newer-format change saves something | its clock is after that change, and every device accepts it |
| A newer PC edits a customer; an old phone then sells to them | the sale applies on every device without waiting; the PC's own later changes about them wait on the phone |
| The same newer-format set arrives in every order | the same changes wait on every old app |
| The short sale is deleted locally | the shortage closes at once, and state equals a full rebuild |

A long property run:

```sh
PROPTEST_CASES=5000 cargo test --manifest-path src-tauri/Cargo.toml --release --test sync_properties
```

## 3. By hand: two databases

```sh
cargo run --manifest-path src-tauri/Cargo.toml --features sync-testing --example exchange_changes -- a.db b.db
```

1. Make two **new** databases, and exchange once so both have the same product with a batch of 3.
2. Sell 3 in each, then exchange. Expect in both: batch 0, two sales, one shortage of 3, the same conflict ID.
3. Exchange again. Expect 0 applied changes.
4. Upgrade two copies of one old database separately and exchange. Expect `DATASET_MISMATCH` and no change.

**Recorded 2026-12-23** (Mac):

- Step 4 with the tool, on two copies of the `electron-sales.db` fixture: `DatasetMismatch`, and both files have the
  same contents before and after the refused exchange. With two missing files the tool makes two new installs and
  applies 0 changes.
- Steps 1–3 were run as `tests/sync_quickstart.rs`, with the app's own save functions and the same library calls as
  the tool: batch 0, two sales, one shortage of 3 with the same conflict ID, and 0 applied on the second exchange.
- **Not checked by a person:** selling through the app's screens, signing in on the second database with a user that
  arrived, what the screens show afterwards, and step 4 on copies of a real old database.

## 4. Upgrade of real databases

```sh
IM_REAL_DB_DIR=~/im-real-dbs cargo test --manifest-path src-tauri/Cargo.toml --test upgrade_real -- --ignored --nocapture
```

Expect 0 differences per database, and 0 after rebuilding an empty database from its log.

Then in the app, starting from a device set to SAR: every screen and invoice still shows SAR, before and after
"Reset settings".

## 5. Measurements (fill in)

The "Before" column can be measured at any time from a build of `e15ab42`, using `before.db` (made 2026-12-22 with
the old write paths).

The database is made by the app's own save functions, always the same way, for the typical shop of R13:

```sh
cargo run --manifest-path src-tauri/Cargo.toml --release --example make_typical_year -- ~/im-measure/before.db
```

Make `before.db` **before** any write path changes. Use it for the "Before" column, then upgrade it for "After". Make
`after.db` with the finished app: the log it holds is a year of normal saves, which gives the log size. On the
phone, restore each one from a backup. Both files stay outside the repository.

| Measurement | Target | Before | After |
|---|---|---|---|
| Phone model and Android version | mid-range (R13) | | |
| 10,000 received changes on the phone | < 30 s, screen stays usable | n/a | |
| Longest single change set on the phone | ≤ 1 s | n/a | |
| Log size, typical year | ≤ 80 MB | n/a | 51.6 MB (Mac, 2026-12-23; 48.8 MB after VACUUM; payloads stored compressed) |
| Upgrade time and file size, real database, Windows and phone | reported | | |
| Save a sale / a purchase, Windows | reported (SC-008) | | |
| Save a sale / a purchase, phone | reported (SC-008) | | |
| Lists, dashboard, reports, Windows and phone | reported (SC-008) | | |

**Decision before release** (Principle VIII, made by the user): not noticeably slower? Yes / No. Date:

## 6. For the pull request: IPC and migration changes

**IPC**

- Every command that writes users, inventories, customers or providers now also takes `userId`.
- `create_inventory` and `update_inventory` take `currency`; `Inventory` has `currency`.
- New command `adopt_device_currency`. New event `data-changed` (`DataChanged`), sent only from `sync-testing` code.
- New error codes: `SIGN_IN_BLOCKED`, `CHANGE_TOO_LARGE`, `DATASET_MISMATCH`, `SET_TOO_LARGE`, `SET_MALFORMED`,
  `INVALID_ROLE`, `PRICE_BELOW_ZERO`.
- `SafeUser` has `signInBlocked`. Batch history shows the applied amount of a partly applied movement.
- No command lists, sends, receives, merges or resolves anything (FR-080).

**Database**

- One new migration, `20261222000000_change_log`: the sync tables, `Inventory.currency`, capture and protection
  triggers, and replaced stock and payment triggers. A Rust step then records existing data as starting changes.
- `Change.payload` is stored compressed, with a `resolves` column; `flate2` is a new direct dependency.
- A development database that ran an earlier form of this migration must be recreated.
- A later migration that writes business rows must set sync mode `apply`.
