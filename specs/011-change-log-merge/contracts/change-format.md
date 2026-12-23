# Contract: change format, version 1

Used by the change log and by change sets. Specs 13 and 14 carry these bytes; they do not change them.
The log stores each payload compressed (zlib). That is storage only: the bytes exchanged, the `ID_REUSED`
comparison and every size limit here are of the uncompressed bytes.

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
| `baseline` | `batchId`, `quantity`, `movements` | the starting stock of a batch; only in leading starting changes (below) |
| `resolve` | `conflictId`, `settles`, `ops` | `settles` lists the branch heads seen; never inside another `resolve` |

A **movement** carries every column of its row, because starting changes hold old movements with their own
dates and users: `id`, `batchId`, `change`, `kind` (the row's `type`), `saleId?`, `purchaseId?` (never both),
`note?`, `reference?`, `createdAt`, `userId?`, `userName?`, `beforeUpgrade`.

A **payment** likewise: `id`, `saleId` or `purchaseId` (exactly one), `cents`, `kind`, `createdAt`, `userId?`,
`userName?`.

A **line** of `items`: `id`, `productId`, `batchId`, `quantity`, `unitPrice`.

In a leading starting change (below), the `create` of a sale or purchase has the extra field
`paidRemainder` when its old paid amount had a part below one cent. Merging must keep it (`PaidRemainder`).

`items.replaces` is `[]` for a new sale or purchase.

`items.payment` is written like the `payment` operation: when it is a correction of a sale or purchase that
existed before the change, it has its own `replaces`, the earlier paid correction. The `items` link alone
would not name it.

In a version 1 body an unknown field is invalid. Only the envelope keeps unknown fields.

`replaces` is `[device, seq]`, `"builtin"` for the built-in inventory, or, in a resolution, a list of
`[device, seq]`. It must name writes of that field that the change had seen.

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

**Body checks**, only for a `v` this app knows, and after the `needs_update` rule (R3). A failure means
`rejected`:

- ids of records, movements, payments and lines are UUIDs (ids from before the upgrade may be any non-empty
  text up to 200 bytes);
- a record is not created twice within what the change had seen, and an id appears once among the movements
  and payments of one change and among the lines of one `items`;
- `user` is null only with `start`;
- integers in range, numbers finite, `cents` and `change` not 0, a payment of kind `payment` above 0, `quantity`
  of a line above 0;
- dates readable by `time::parse_db`; enum values known;
- references exist in what it had seen. A customer or provider, and each line's product and batch, belong to
  the same inventory. Where `items`
  replaces one write, a line on a batch that write already used is not checked for this;
- a price (a product's `unitPrice`, or a line's) is 0 or more. A line may keep a price below 0 that a line it
  replaces had;
- the movements of `items` name its sale or purchase and match the change of its lines, for each batch of a
  sale and each product of a purchase. With a list `replaces`, they match the lines of one of the listed
  writes;
- the movements of a `delete` name the deleted sale or purchase and take back the lines of one version of it
  that the change had seen. A `delete` of anything else carries none;
- `touches` equals the list computed from the body.

A resolution that settles a change which is `needs_update`, and which it had applied, is itself
`needs_update`. `conflictId` is not checked against a conflict: conflicts follow from replaying the whole log.
An unknown one closes nothing, and the operations are checked like any edit.

### Starting changes

Two conditions, which are not the same:

- **`start` is true.** This is the sender's claim; the currency handover sets it on changes made after
  ordinary ones too. It exempts only a null `user`.
- **Leading starting change:** `start` is true, `seen` is empty, and every earlier change of that device is
  `start` too. Only these are exempt for data from before the upgrade: ids that are not UUIDs, unreadable
  dates, unknown roles, lines of quantity 0 or below and the same-inventory checks. Only these may hold
  `baseline`, the extra field `paidRemainder`, `items` whose movements do not match the lines (the `items` of a
  starting sale or purchase have none, because they are all in the batches' `baseline`) and a price below 0.

A `baseline` is on a batch that such a change creates, and repeats the quantity the batch was created with. Its
movements may name a sale or purchase that is created later in the log, or never. A batch with more than
1,000 movements repeats `baseline` with the same `quantity` in later changes. The quantity counts once.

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
| `needs_update`, stored and passed on | newer `v`, it depends on such a change, or it resolves one |
| `rejected`, stored and passed on | valid envelope, but a ready or body check fails |
| left out as a whole, stays `ready`, diagnostic `rejected: a reused id` | it uses an id that is already taken (below) |

### Reused ids

Every app makes a new random id for each record, line, movement and payment, so only a faulty or altered change
reuses one. This is a rule of replay, not a check: it depends on the whole log, so the change keeps its status.

- The change later in agreed order is left out as a whole, and so is each change about what only it created.
- A record id is taken once a change creates it. A line, movement or payment id is taken only while two
  surviving records would both hold a row with it.
- What a left-out change moved or paid stays in history with nothing applied.
- A batch whose id was used twice does not start below 0, except as far as its own starting movements explain
  (R6).

A change holding a `resolve` holds nothing else; one that does is rejected ("a resolution with other operations").

A received `start` change after a device's starting data (the currency handover) holds no sale, purchase or payment
operation ("only starting data may hold money in a start change").

## Summary

```json
{"datasetId": "<uuid or null>", "have": {"<device uuid>": 42}, "extra": {"<device uuid>": [45, 46]}}
```

`have` is the highest `seq` without a gap; `extra` lists changes held beyond a gap. The answer is every
stored change outside both, in agreed order, split into sets.
