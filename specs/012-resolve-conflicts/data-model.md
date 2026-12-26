# Data model: Conflict popup and list

One forward-only migration, `20261224000000_resolve_conflicts`, adds columns and two tables. It rebuilds no table, so
spec 11's triggers stay as they are. It changes no business row, so it needs no logged step. All new tables and columns are
filled by replay or on the device.

## Changed tables

| Table | Change |
|---|---|
| `StockMovement` | + `conflictId TEXT`, + `purpose TEXT` (`CHECK` in `handed_over`, `other_batch`, `recount`). Both null for normal work |
| `Payment` | + `conflictId TEXT`, + `purpose TEXT` (`CHECK` in `removed`, `returned`), + `removesId TEXT` (the payment that a `removed` entry cancels) |
| `Conflict` | + `recordType TEXT NOT NULL DEFAULT ''`, + `inventoryId TEXT`, + `fork TEXT NOT NULL DEFAULT ''`, + `originalId TEXT`, + `originalType TEXT`, + `originalField TEXT` (the last three only for type `resolution`), + `sinceMs INTEGER NOT NULL DEFAULT 0` |
| `SignInBlock` | + `claimed TEXT`: the chosen username, only for `username_held` |
| `ConflictNote` | + `type`, `field`, `recordType`, `recordId`, `inventoryId`, `label`, `inventoryName`, `reason` (`CHECK` in `record_deleted`, `changed_here`, `changes_received`); all nullable, for notes written before this version |

- The new columns of `StockMovement` and `Payment` never change after insert: spec 10's `*_no_update` triggers cover all columns.
- `kind` and `type` keep their values: purposes `removed` and `returned` have kind `correction`, and all three stock
  purposes have type `stock_correction`. So spec 10's sums, checks and triggers need no change.
- `ConflictNote.reason` is the first that fits: `record_deleted` if the record or its inventory is gone, `changed_here` if a
  change made on this device closed it, otherwise `changes_received`. Null is shown without a reason.
- The names in a note are read before replay writes its rows. Afterwards a deleted record has no name any more.
- An ordinary change never writes the new columns. `compose` refuses them outside a resolution, so version 1 bytes
  stay the same.
- `Conflict.recordType` is the type of the record in `scopeId`. For duplicates `scopeId` is the inventory (or `User`), and
  `recordType` is the type of the sides.
- `Conflict` is empty in every released database. In a test database from before this version, the new columns are
  filled by the next `rebuild_all`.
- Two devices that make the same decision make rows with the same ID but another time and user. Replay already replaces a
  stored row that differs from the log (`replace_row`), so all devices end with the first one's row.
  `same_movement` and the payment comparison must include the new columns.

## New tables

### `Decision` (shared, included in backups)

One row per resolution in the log. Written only by replay.

| Column | Notes |
|---|---|
| `device`, `seq` | primary key; the change |
| `conflictId` | indexed |
| `round` | from the change; 1 for the first |
| `decisionKey` | R3 |
| `type`, `field`, `recordType`, `recordId`, `inventoryId` | from `about`; the original's for a `resolution` conflict |
| `choice` | the kind only, such as `handed_over`; no value |
| `state` | `applied`, `same` (another change made the same decision), `held` (another decision counts), `not_allowed` |

Who, when and on which device come from `Change`. A version 1 resolution has `round` 1 and choice `legacy`.

### `ReviewCheck` (local only, not in backup counts, not compared)

| Column | Notes |
|---|---|
| `device`, `seq` | primary key; the resolution |
| `basis` | a hash of the changes that could matter (R7) |
| `stillExists` | 0 or 1: whether the conflict exists without the resolution. (`exists` is a reserved word in SQL) |

It is only a store of results. Deleting it changes nothing but the speed.

## Derived in Rust, not stored

| Name | Content |
|---|---|
| Permission class | `text`, `user` or `admin`, from type, record type and field (R5) |
| Unresolved | state `open` or `needs_review` |
| Visible | unresolved, and the class isn't `user`, or the user is an admin |
| Resolvable | visible, and the class is `text`, or the user is an admin |
| Group | stock and money first: `shortage`, `items`, `count_correction`, `paid_correction`, `payment_range`, `combined_rule`, and `field` for `unitPrice` and `discount`. Then the others. A `resolution` conflict has its original's group |

## States of a conflict

```text
            decision had seen every side             never existed, or was smaller (R4, R7)
   open ───────────────────────────────▶ resolved ──────────────────────────────▶ needs_review
    ▲                                       │  ▲                                        │
    │   a side no decision had seen         │  └──────────── confirm ───────────────────┘
    └───────────────────────────────────────┘
   open ──▶ (removed) + ConflictNote    when it closes by itself
```

- Two different decisions: the original is `resolved`, and a new `resolution` conflict is `open`.
- An edit made after seeing a decision, which starts a new dispute, gets a new conflict ID (spec 11).
- A decision that isn't allowed changes no state.

## Rules

1. A batch is never lowered below 0, also not by a resolution or during a preview.
2. A batch's quantity is still the sum of its applied movements. A covering increase is applied for 0 units.
3. The paid amount is still the sum of its counted payments. `removed` equals minus the amount of the payment it names,
   and a payment has at most one counted `removed` entry.
4. `returned` is below 0 for a paid amount above the total. It is never recorded for one below 0.
5. A conflict has at most one decision that counts per round. All others are `same`, `held` or `not_allowed`, and touch nothing.
6. `Decision` and `Conflict` are the same on every device with the same changes. `ConflictNote`, `ReviewCheck` and
   `SyncDiagnostic` may differ.
7. There is always at least one inventory and one admin who can sign in, also inside a resolution.
8. No column of these tables, and no `shown` value, holds a password or its hash.

## Backups

`Decision` is included and restored like the other shared tables. A restore doesn't replay the log, and needs none: a
backup made by an earlier release holds no resolution and no conflict, because no release could receive or resolve
anything. `ReviewCheck` is emptied by a restore.
