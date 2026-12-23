# Contract: change format, version 1

Used by the change log and by change sets. Specs 13 and 14 carry these bytes; they do not change them.

## Change set

UTF-8 text, one JSON value per line. The first line is the header, then one change per line, each device's
changes in `seq` order.

```json
{"format":"im-changes","version":1,"datasetId":"<uuid or null>","count":2}
```

The receiver refuses the **whole set**, changing nothing, when:

| Code | Reason |
|---|---|
| `DATASET_MISMATCH` | both sides have a dataset ID and they differ (FR-047) |
| `SET_TOO_LARGE` | more than 500 changes or 16 MiB |
| `SET_MALFORMED` | bad header, unknown set version, or a wrong count |

## Envelope

These fields keep their meaning in every later version. An unknown extra field is kept and passed on.

```json
{
  "v": 1,
  "app": "3.1.0",
  "device": "<uuid>", "seq": 42,
  "clock": [1766361600000, 0],
  "at": "2026-12-22T00:00:00.000+00:00",
  "user": {"id": "<id>", "name": "sara"},
  "seen": {"<device uuid>": 17},
  "unapplied": [],
  "touches": [["Sale", "<id>", "write"], ["Customer", "<id>", "refer"], ["Inventory", "<id>", "child"]],
  "start": false,
  "proof": null,
  "body": {"ops": []}
}
```

- `v` is the body version. A higher `v` than the app knows → `needs_update`.
- `seen` lists other devices only; its own previous changes are implied. It counts only changes that were no
  longer waiting on that device (R2).
- `unapplied` lists `[device, seq]` of changes within `seen` that were `needs_update` there.
- `user` is null only when `start` is true and no user is known.
- `proof` is reserved for spec 13.

## Operations

| `op` | Fields | Meaning |
|---|---|---|
| `create` | `type`, `id`, `fields` | a new record |
| `set` | `type`, `id`, `fields: {name: {"value", "replaces"}}` | changed fields only |
| `items` | `type`, `id`, `lines`, `movements`, `payment?`, `replaces` | the unit of FR-022 |
| `movement` | a *movement* (below), `replaces?` | outside `items`; `replaces` for corrections |
| `payment` | a *payment* (below), `replaces?` | `replaces` for corrections |
| `delete` | `type`, `id`, `movements` | removes the record and what it contains |
| `baseline` | `batchId`, `quantity`, `movements` | only when `start` is true |
| `resolve` | `conflictId`, `settles`, `ops` | `settles` lists the branch heads seen |

A **movement** carries every column of its row, because starting changes hold old movements with their own
dates and users: `id`, `batchId`, `change`, `kind` (the row's `type`), `saleId?`, `purchaseId?` (never both),
`note?`, `reference?`, `createdAt`, `userId?`, `userName?`, `beforeUpgrade`.

A **payment** likewise: `id`, `saleId` or `purchaseId` (exactly one), `cents`, `kind`, `createdAt`, `userId?`,
`userName?`.

A **line** of `items`: `id`, `productId`, `batchId`, `quantity`, `unitPrice`.

In a starting change, the `create` of a sale or purchase has the extra field `paidRemainder` when its old paid
amount had a part below one cent. Merging must keep it (`PaidRemainder`).

`items.replaces` is `[]` for a new sale or purchase.

`items.payment` is written like the `payment` operation: when it is a correction of a sale or purchase that
existed before the change, it has its own `replaces`, the earlier paid correction. The `items` link alone
would not name it.

In a version 1 body an unknown field is invalid. Only the envelope keeps unknown fields.

`replaces` is `[device, seq]`, `"builtin"` for the built-in inventory, or a list of these in a resolution. It must
name a write of that field that the change had seen.

## Checks

By content, or by content plus the changes it had seen, so every device decides the same (FR-051):

**Envelope checks**, on arrival, for every `v`. A failure means the change is not stored:

- size (one change ≤ 4 MiB), JSON, all envelope fields present with the right types, `v` ≥ 1;
- `device` and the devices in `seen` and `unapplied` are UUIDs; `seq` ≥ 1;
- `seen` doesn't name the change's own device; `unapplied` lies within `seen` or the device's own earlier changes;
- `clockMs` from 0 to the year 2200, `counter` from 0 to 2³¹ − 1 (when it is full, `clockMs` goes up by 1);
- `at` is readable by `time::parse_db`.

**Ready checks**, once everything in `seen` has arrived, for every `v`. A failure means `rejected`:

- `clock` is after every clock it had seen and after its own device's previous change.

**Body checks**, only for a `v` this app knows, and after the `needs_update` rule (R3). A failure means `rejected`:

- record ids are UUIDs (ids from before the upgrade may be any non-empty text up to 200 bytes);
- `user` is null only with `start`;
- integers in range, numbers finite, `cents` and `change` not 0, `quantity` of a line above 0;
- dates readable by `time::parse_db`; enum values known;
- references exist in what it had seen, and belong to the same inventory;
- `touches` equals the list computed from the body;
- `baseline` and a negative quantity only with `start`;
- movements of `items` match the change of its lines.

Starting changes (`start`) are exempt from two checks: the `items` of a starting sale or purchase have no
movements, because they are all in the batches' `baseline`; and those `baseline` movements may name a sale or
purchase that is created later in the log.

A batch with more than 1,000 movements repeats `baseline` with the same `quantity` in later changes. The
quantity counts once.

**Computed `touches`**: the record written is `write`, and every record that contains it is `child`. A delete
lists only the deleted record and the batches its movements change, with their containers, not its own
containers. A count or paid correction is `write`; other movements and payments are `child`. `customerId`,
`providerId`, `userId` and each line's product and batch are `refer`.

The checks of version 1 are frozen. A new or changed rule needs a new `v`.

| Result | When |
|---|---|
| ignored | same `(device, seq)` and the same bytes |
| `ID_REUSED`, first kept | same `(device, seq)`, other bytes |
| not stored | an envelope check fails |
| `needs_update`, stored and passed on | newer `v`, or it depends on such a change |
| `rejected`, stored and passed on | valid envelope, but a ready or body check fails |

## Summary

```json
{"datasetId": "<uuid or null>", "have": {"<device uuid>": 42}, "extra": {"<device uuid>": [45, 46]}}
```

`have` is the highest `seq` without a gap; `extra` lists changes held beyond a gap. The answer is every
stored change outside both, in agreed order, split into sets.
