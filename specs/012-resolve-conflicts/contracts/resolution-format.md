# Contract: change format, version 2 (resolutions)

Adds to [version 1](../../011-change-log-merge/contracts/change-format.md). The change set, the envelope and its checks, the
ready checks, size limits and ID rules are the same. **Version 1 stays frozen.**

- Only a resolution has `"v": 2`. Its body has exactly one operation, a `resolve`.
- Any other body with `v: 2` is `rejected`. Any other change keeps `v: 1`.
- An unknown field anywhere in the body is `rejected`.

## The operation

```json
{"op": "resolve",
 "about": {"type": "shortage", "recordType": "ProductBatch", "id": "<batch>", "field": null, "fork": ""},
 "sides": {"parts": [["<device>", 42, "held", "Sale", "<id>"]], "units": 3},
 "round": 1,
 "choice": {"kind": "cover", "parts": [{"how": "handed_over", "batchId": "<batch>", "units": 3}]},
 "covers": {"<batch>": 3},
 "ops": [],
 "shown": {"names": {}, "changes": [], "deletes": [], "cut": 0}}
```

| Field | Rule |
|---|---|
| `about` | The conflict ID is computed from `type`, `id`, `field` and `fork`, exactly as `conflict_id` does. For `last_admin` and `last_inventory`, `id` is `User` or `Inventory` and `recordType` is the same |
| `about.recordType` | The type of the record the conflict is about. `about.id` must be a known record of it. For duplicates, `id` is the inventory (`User` for usernames), as in spec 11, and `recordType` is `Customer`, `Provider` or `User`, the type of every side |
| `about.original` | Only for type `resolution`: the `about` of the original, with the same checks. May repeat, at most 8 deep. The validator doesn't derive `fork` from it, because a dispute that reopened has another one. Replay instead requires `original` to match the original it knows for this conflict ID, and takes the permission class from its own |
| `sides.parts` | As in `ConflictPart`, sorted, without repeats. Every change named must be in what the change had seen. At least one isn't `involved` |
| `sides.units` | above 0 for a shortage, otherwise null |
| `round` | 1 + the highest `round` of this conflict within what the change had seen; a version 1 resolution counts as round 1 |
| `choice` | one of the kinds below, with only its own fields |
| `covers` | batch ID → missing units seen, above 0. Every batch belongs to the product of the choice's lines or conflict |
| `ops` | exactly the operations that the choice allows |
| `shown` | at most 256 KiB, see below. Never checked against data. Refused if it has a value for the field `password` |

`shown.deletes` has a record type and a number for each kind of record that goes with a delete, never one entry per record.
`shown.changes` starts with the conflict's own records. If `shown` would be too large, entries are left out from the end of
`changes`, with the names only they use, and `cut` says how many. So its size never stops a decision from being saved.

The decision key is `hash(conflict ID, round, canonical choice, values written)`. Canonical JSON: keys sorted, no spaces, numbers as in
version 1. New IDs (movements, payments, lines, and the records of `create`) must equal the UUID made from the key and their
position in `ops`. The ID of a `create` can't be part of the key that it follows from, so the key holds `new:<n>` wherever
that ID appears in `choice` or `ops`, `n` counting the `create` operations from 0. This is done before anything is sorted.

One exception to "the same choice and values count once" (FR-045): the same new password typed on two devices becomes a
dispute. The value written is a hash, and each device hashes it for itself, so the two decisions have different keys.

Every operation's target must be `about`'s record, a side's record, or a record that the choice names (another batch, the new
admin, the taker of moved records, those records).

### Touches

The computed set must equal the listed one, as in version 1. For a resolution it is the union of:

- what `ops` touch, as in version 1; `pick` like the operation it chooses; `restore` as `write` on the inventory;
- `about`'s record as `write`, also when `ops` is empty (`keep`, `confirm`, `adopt`). For the types without one record (`last_admin`,
  `last_inventory`, duplicates), each side's record as `write` instead;
- each batch in `covers`, and each side's sale or purchase, as `child`;
- the containers of all of these as `child`.

For `adopt`, also everything that the adopted resolution touches. These touches select what to replay. Whether they hold a
delete is decided by the rules under Replay.

## Changes to operations inside `ops`

`set`, `items`, `movement`, `payment` and `delete` are as in version 1, with these differences:

| Operation | Difference |
|---|---|
| `set`, `items`, corrections | `replaces` is a list: every side, and the write that applied |
| `movement` | + `purpose`: `handed_over`, `other_batch` or `recount`. Required when `kind` is `stock_correction`. Only `recount` has `replaces` |
| `payment` | + `purpose`: `removed` (with `removes`, the payment's ID) or `returned`. Then `kind` is `correction` and there is no `replaces` |

New operations, only in version 2:

| `op` | Fields | Meaning |
|---|---|---|
| `pick` | `type`, `id`, `field` (`items`, `count_correction`, `paid_correction`), `write` | the side whose latest write is `write` applies |
| `restore` | `type` (`Inventory`), `id`, `deletes` | the named deletes never applied. Lists every delete of it that was seen |
| `adopt` | `write` | this earlier resolution counts |
| `create` | `type` (`Product`, `ProductBatch`), `id`, `fields` as in version 1 | a product or batch that a new line adds |

`create` is allowed only with the choice `edit` of a purchase: each record it makes is named by a line of `choice`, and is in
the purchase's inventory. These operations come first in `ops`, products before batches, each in the order of the lines. Like
everything a decision does that was not allowed or is the same as another, they are skipped then. A `held` decision still
makes its records, with nothing applied to them, so that later changes that name them stay valid.

`baseline` and `resolve` are not allowed inside `ops`, and `create` only as above.

## Every type and choice

Class: **T** everyone, **A** admins only, **U** admins only and hidden from assistants (research R5).
"Edit" means `items`, `set` of `discount`, or both, for one sale or purchase.
This table is also the list of test cases (SC-001, SC-007).

| Type | Class | `choice.kind` | Values in `choice` | `ops` |
|---|---|---|---|---|
| `field` | T for customer, provider and product, except `unitPrice`; U for a user; otherwise A | `value` | the value; for a password, the change that set it (`write`) or a new hash | one `set` |
| `edit_delete` | A; U for a user | `keep` | | none |
| | | `delete` | | one `delete` |
| `items` | A | `keep_side` | `write` | `pick` |
| | | `edit` | the new lines and discount | edit |
| `count_correction` | A | `keep_side` | `write` | `pick` |
| | | `count` | the number | one `movement`, purpose `recount`; none if it doesn't differ |
| `paid_correction` | A | `keep_side` | `write` | `pick` |
| | | `amount` | the amount in cents | one `payment` correction; none if it doesn't differ |
| `combined_rule` | A | `keep` | | none |
| | | `edit` | the new lines and discount | edit |
| `duplicate_phone` | T | `assign` | the keeper; another phone or null for each other record | `set` of `phone`, the others first |
| `duplicate_username` | U | `assign` | the keeper; a new username for each other user | `set` of `username`, the others first |
| `last_admin` | U | `keep` | | none |
| | | `promote` | the new admin; the user whose held change applies | `set` of `role`, then `set` of `role` or `delete` |
| `last_inventory` | A | `keep` | | none |
| | | `swap` | the inventory that comes back | `restore`, then `delete` |
| | | `delete` | only if another inventory exists | one `delete` |
| `payment_range`, above the total | A | `remove` | the payments | one `payment` each, purpose `removed` |
| | | `returned` | | one `payment`, purpose `returned`, equal to the extra |
| | | `edit` | the new lines and discount | edit |
| `payment_range`, below 0 | A | `remove` | the corrections | one `payment` each, purpose `removed` |
| | | `amount` | the amount in cents | one `payment` correction |
| `add_delete` | A; U for a user | `keep` | | none |
| | | `move` | the customer or provider that takes the records | `set` of `customerId` or `providerId` for each, then `delete` |
| | | `delete` | inventory only | one `delete` |
| `shortage` | A | `cover` | a list of parts, below | the operations of all parts |
| `resolution` | the original's | `adopt` | `write` | `adopt` |
| | | any kind of the original type | as there | as there. All earlier decisions stop counting |
| any type, state `needs_review` | the original's | `confirm` | | none |
| | shortage only: A | `confirm` | the real count of each batch the decision touched | one `movement` per batch that differs, purpose `recount` |

**Parts of `cover`**, together at least the missing units of each batch. `reduce` and `cancel` count first, and may return more
than is missing. `handed_over` and `other_batch` cover exactly what they leave uncovered, never more:

| `how` | Values | Operations |
|---|---|---|
| `handed_over` | batch, units | one `movement` |
| `other_batch` | batch, other batch, units | `items` of the short sales; or two `movement`s if the shortage has no sale |
| `reduce` | sale, the units taken off its lines of this batch | `items` |
| `cancel` | sale | `delete` |

- In a `cover` choice, only a sale that is one of the conflict's sides can be reduced or cancelled. A sale appears in one part of
  `reduce` or `cancel`.
- A sale reduced or cancelled in `also.cover` holds units of a batch in `covers` (for `reduce`, of the part's batch). The device
  checks the sale's lines against the missing batches; the validator checks the lines that the change had seen.
- **Checked by the validator**: everything that follows from the change and what it had seen, such as types, targets, IDs, the
  operations of a kind, that removed payments exist and aren't removed twice, and that stock and money entries add up to the choice.
  Exception: it does not check that the movements or payments of `count`, `amount` or a counted `confirm` add up to the chosen
  number. The quantity or paid amount they are counted over is a result of replay, which the change does not carry, and it can be
  below 0 (and a paid amount above the total), so no bound holds either.
- Also checked by the validator: `handed_over` and `other_batch` together are at most the units in `covers` for their batch.
- **Checked only when resolving on the device**, because it needs current figures: that the extra money is exactly right, that the missing
  units are covered as described above, that another batch has the stock, that another inventory exists. If other changes made these untrue,
  replay stays safe: it finds a new shortage, payment or last-inventory conflict, or asks to check the decision again.
- **Answers to problems a choice causes** (FR-026) are part of the same `choice`, in `also`:
  `{"money": {"<sale or purchase>": "returned" | [removed payment IDs]}, "cover": [parts]}`. Only `edit`, `keep_side`, `cover` and
  `adopt` allow it. Its operations follow the choice's own.

## Replay

1. Read all resolutions of a conflict first. One about a `resolution` conflict whose `about.original` isn't the original that
   replay knows for that conflict ID has no effect, as one that isn't allowed. Decide permission, `same`, and which one counts (research R3, R5).
2. Those that don't count have no effect, and touch nothing for the delete rules.
   - `same`: skipped completely. Its writes stand for the counting one's writes.
   - `not_allowed`: skipped completely.
   - `held`: its stock and payment rows are kept with nothing applied.
   - Edits that replaced writes of a `held` or `not_allowed` one are held as well. They become sides of the open conflict, unless
     the counting decision had seen them.
   - The counting one, its `same` ones and the one that adopts it count as one: it had seen what any of them had seen, and a
     change that had seen any of them had seen it.
3. The one that counts is replayed at its place in agreed order, with the rules for `covers`, `pick`, `restore` and purposes.
4. Conflicts are settled as in version 1, with what the decision had seen as defined in step 2. Then `needs_review` is decided (research R4, R7).

A version 1 resolution keeps its replay rules, except that one that isn't allowed has no effect.

## Diagnostics

`RESOLUTION_NOT_ALLOWED`: device and number only. Noted once.
