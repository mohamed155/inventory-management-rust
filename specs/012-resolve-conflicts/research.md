# Research: Conflict popup and list

Decisions for [plan.md](./plan.md). "011 R5" means a decision in [spec 11's research](../011-change-log-merge/research.md).
The formats are in [contracts/resolution-format.md](./contracts/resolution-format.md), the tables in
[data-model.md](./data-model.md).

## R1. A new body version, for resolutions only

**Facts**

- Version 1 can only write field values in a resolution. Its count and paid corrections don't work inside one:
  `State::replaced` ignores a list of writes, so the correction becomes one more side of the conflict and is held.
- Version 1 is frozen: a new check, operation or field needs a new version (`CLAUDE.md`).
- A change with a version the app doesn't know is stored as `needs_update` and passed on. What depends on it waits.
- No release has ever exchanged changes, so no app in use can receive a version 2 change it doesn't know.

**Decision**

- Resolutions are written with body version 2. Every other change stays at `v: 1`, byte for byte as today.
- `KNOWN_BODY_VERSION` becomes 2. Version 1 checks and replay don't change, version 1 resolutions included, except for the permission below.
- The app never writes a version 1 resolution again. Its internal function remains for spec 11's tests only.
- **A received version 1 resolution is judged for permission too** (R5). It doesn't name its conflict's type, so its class comes
  from its operations: everyone only if it has some and all set fields that everyone may decide, otherwise admins. This changes no check of version 1: the
  change is still accepted and stored. It only decides whether it has an effect. Without this, FR-034 could be
  avoided by sending version 1.

**Rejected**

- Extending version 1: it is declared frozen, and two apps could then disagree about the same bytes.
- Version 2 for every change: it would make ordinary sales unreadable to an app that only lacks this feature.

## R2. What a resolution contains

**Decision**: one `resolve` operation with these parts.

| Part | Purpose |
|---|---|
| `about` | the conflict's type, record, field and fork. The conflict ID is a hash of these, so the receiver can check it, and knows the permission class without finding the conflict |
| `sides` | what the deciding device saw: each change with its role and record, and the missing units |
| `round` | one more than the highest round of this conflict it had seen |
| `choice` | the decision in a canonical form, with every value the user entered |
| `covers` | the batches whose missing units this resolution covers, with the units it saw missing (R4) |
| `ops` | the effects, as operations |
| `shown` | what the preview showed: names, before and after. For the history only (R9). Never part of a decision |

`ops` is what replay applies. `choice` is what is compared and shown. The validator checks that the operations fit
the choice (the table in the contract), so a harmless-looking choice can't carry another effect.

**Why not only `choice`, with effects worked out in replay**: the effects would depend on code that may change
between versions. Operations are plain data, as in the rest of the log.

**Why not only `ops`, as in version 1**: two devices that make the same choice write different operations (IDs,
times, stock differences), so FR-045 could not recognise them. The history would have to guess the choice.

## R3. The same decision twice, and different decisions

**Decision**

- Each resolution has a **decision key**: a hash of the conflict ID, `round`, `choice` and the values it writes (field
  values, lines without IDs, removed payments). Times, users, line IDs and stock differences are not in it.
  "Keep the value 13" and "enter 13" write the same choice, so they have the same key.
- **Same key, and neither had seen the other: one decision.** The first in agreed order counts. The other's
  operations are skipped. Its writes are registered as the first one's writes, so a later edit made on that
  device still names a known write and creates no false conflict.
- New rows get IDs made from the decision key and their position, so both devices make the same IDs. Spec 11's "reused
  ID" rule doesn't apply between two such resolutions, because the second one's operations are skipped before it.
- `round` uses the **highest** round seen, not the number of resolutions. A device that saw both of two equal decisions
  and a device that saw one of them must reach the same round, or their next equal choice would get two keys.
- **Different keys, and neither had seen the other:** the earlier one counts, and the later one is held in a
  `resolution` conflict, as in spec 11. Edits made on top of the held decision are held with it. They are listed
  as sides, so nothing disappears silently.
- `round` separates "the same choice at the same time" from "the same choice again, after the conflict reopened".

**One decision, several changes**: equal decisions, and the later one that adopts them, act as one member group in replay:

- *What it had seen* is what any member had seen. So a third side that only one device knew is settled too, and an edit
  made before `adopt` doesn't reopen the conflict.
- *Who had seen it* is every change that had seen any member.
- *What it touches*, for the rule that an unseen change holds a delete, is only what the counting one touches. The skipped
  ones and those without effect touch nothing there. Otherwise two devices that both delete a record would hold each
  other's delete, and a decision that wasn't allowed could block one. `ChangeTouch` still lists all of them, for selecting what
  to replay.
- *Its rows* are the counting one's. A decision that is the `same` or `not_allowed` adds no row, because its IDs can equal those
  of the counting one. Only a `held` decision keeps its rows, with nothing applied.

**Settling a `resolution` conflict**: the choice names the decision that counts (`adopt`), or is a new decision
with its own operations. Before replay, the resolutions of each conflict are read first and the one that counts is
chosen. The others simply have no effect. So "use the other one" never needs to undo anything: replay computes
the data as if only the chosen decision had been made.

**Rejected**: undoing the first decision with opposite entries. It would need an inverse for every choice, and would
fill the stock and payment history with entries for things that never happened.

## R4. Stock choices

**Facts**: an increase cancels only the missing units of its **own** sale, purchase or corrections. Otherwise it adds
stock (011 R6). So a plain "+3" correction would add 3 units and leave the shortage open, and cancelling the sale
that was *not* short would too.

**Decision**: one new rule. For a batch in `covers`, an increase made by the resolution cancels missing units in this
order: its own source, then the batch's other sources in the order they ran short. What is left adds stock.

| Choice | Operations |
|---|---|
| Handed over | an increase on the batch, purpose `handed_over`. It is fully cancelled, so the quantity doesn't change (FR-040) |
| Reduce or cancel a sale | the sale's new lines, or its delete. The returned units cover the shortage, whichever sale it was (FR-041) |
| Another batch, shortage of a sale | the sale's lines move to that batch: same product, quantity and price (FR-042) |
| Another batch, shortage of a purchase or correction | a pair of corrections, purpose `other_batch`: less on that batch, more on this one |

- A line that moves is split when only some of its units move. If several sales are short, units move from the one
  that ran short first.
- **`handed_over` and `other_batch` are not stock counts**, so they never conflict with a count made at the same time.
  Only purpose `recount` takes part in the count rule.
- `handed_over` and `other_batch` never cover more than is missing when deciding: more would add units nobody has. Only a reduced or
  cancelled sale can return more. Units can still be left over when earlier changes arrive later.
- The units left over are kept as stock, not dropped. Dropping them would make the result depend on what arrives.
- **Check again**: if the resolution cancelled fewer units than it saw missing, the shortage was smaller or never
  existed, and the state is `needs_review`. This needs no extra replay. It is slightly wider than spec 12's "never
  existed": a shortage of 1 that was settled as 3 is shown too, because 2 units would otherwise appear unnoticed.
- `ledger`'s fast path for missing units (`cancel_shortage`) counts per source, so it is wrong after such a cover.
  `needs_replay` is already true for these batches, and the replay in the same transaction corrects it. A test proves it.

**Rejected**: moving a sale's units with a pair of corrections. A later cancel of that sale would return the units
to the wrong batch, with the wrong expiry date.

## R5. Who may decide

**Facts**

- The version 1 validator accepts resolutions by anyone. The user's role is data in the log.
- The latest `User.role` write is not always the role that applied: a demotion can be held by the last-admin rule, and
  a role edited differently applies the lower one (011 R8).
- `ConflictPart` has no record type for the conflict as a whole, and a `resolution` conflict doesn't name the original.

**Decision**

- **The class can't be forged.** The conflict ID has no record type in it, so the validator also requires that `about` names a known
  record of that type, that every side fits it, and that every operation's target is `about`'s record, a side's record, or
  one that the choice allows. The same holds for the original in `about`. Otherwise an assistant could call an inventory's name a
  customer's.
- One function gives a user's role at a point in the log: it replays only the changes that write or delete a user,
  among those the resolution had seen, with spec 11's access rules. Same input on every device, so same answer.
- The same function runs before a **local** resolution is saved, together with the user's current role. A
  resolution that others would refuse is therefore never written. A property test checks that both always agree.
- Users change rarely, so this replay is small. Results are kept in memory per user and set of user changes.
- The permission class comes from `about` (type, record type, field). For a `resolution` conflict, `about` contains the
  original's `about`, so its class is the original's (FR-032). The same holds for a decision to be checked again. Replay checks
  that claim against the original it knows itself, so a forged `original` can't lower the class.
- **A resolution that isn't allowed has no effect**: like a held decision (R3), but without a new conflict. The original
  stays open, and `RESOLUTION_NOT_ALLOWED` is noted in diagnostics, with device and number only.
- A deleted user keeps the last role they had: their decision was made before.

| Class | Who | Conflicts |
|---|---|---|
| contact and product text | everyone | `field` of a customer, provider or product, except `unitPrice`; `duplicate_phone` |
| user | admins; hidden from assistants | any conflict whose record is a user; `duplicate_username`; `last_admin` |
| everything else | admins; assistants only look | all others |

**Rejected**: judging in the validator, by raw role writes. It would refuse an admin whose demotion was held, whose own
device had shown them as an admin. **Rejected**: a role written in the change by the deciding device. Anyone could claim it.

## R6. Producing a resolution, and the preview

**Facts**

- The normal write functions each open their own transaction, and hold the rules FR-025 asks for.
- `commit_resolution` allows nothing else to be written in its transaction.
- `sales::write` divides quantities over batches itself, so it can't take "exactly 2 fewer from this batch".

**Decision**: preview and save run the same steps, and only the last one differs.

1. Begin a logged transaction. Check the state, the token (below), the role and the choice.
2. Set a savepoint. Run the **normal write functions** for each effect, split into an inner part that takes an open
   transaction. They refuse what normal work refuses, with the same error codes, except the two problems below.
3. Turn the captured rows into operations (`compose`), as for any save. Then go back to the savepoint.
4. Rewrite the operations for a resolution: `replaces` lists all sides, IDs come from the decision key.
5. Write the change and replay.
6. Read the figures that changed and any new conflicts. **Preview** rolls everything back. **Save** commits.

- The preview can't differ from the result, because it is the result (FR-023, SC-001).
- **Two refusals become problems** that the user settles in the same dialog (FR-026). The inner functions take a mode for it, and
  the normal commands keep refusing:
  - `PAID_EXCEEDS_TOTAL` → `EXTRA_MONEY`. The lines and discount are saved, and the paid amount is checked after the answer
    (`returned` or a removed payment) is applied.
  - `INSUFFICIENT_STOCK` → `MISSING_UNITS`. The exact lines are written and the units that are missing are reported. The answer is
    a list of covering parts, as for a shortage.
- `keep_side` and `adopt` write no lines. Their problems are the new shortage or payment conflicts found by the replay, and they
  take the same two answers.
- Any other new conflict makes the choice unavailable, with a reason. Every other refusal is shown as in normal work.
- **Bringing back an inventory** runs in two steps, because the normal delete needs the other inventory in the database: apply the
  restore and replay, then run the normal delete of this one.
- New functions are needed only where no normal edit exists: exact lines for a sale, a covering correction, removing
  or returning money, restoring an inventory, choosing a side.
- The preview runs when the user presses **Review**, not at each key. The number of units still uncovered comes from a
  small command that only reads (FR-001).
- **Token (FR-027)**: a hash of everything the dialog showed: sides, current values, choices, other batches' stock,
  sale totals and paid amounts. It is computed again inside the save transaction. If it differs, nothing is
  saved and `CONFLICT_CHANGED` is returned. The preview returns a new token that also covers its figures, and Save
  sends that one. A password contributes only the change that set it.

**Rejected**: computing the preview separately. It would be a second version of the stock and money rules.

## R7. Speed

**Facts**

- `scope::select` replays the whole log as soon as one resolution exists. Resolved conflicts stay in the `Conflict` table, so
  every later save of one of those records would do that, for ever.
- `resolutions::vanished` replays the log twice for each resolution whose conflict is no longer found. That is nearly
  every settled shortage, duplicate, delete and payment conflict, because settling removes the cause.
- One full replay of a typical year (21,253 changes, no conflicts) takes about 1.3 s in a release build on an Apple M4
  (measured 2026-12-24). A phone is several times slower; this must be measured (quickstart §4). So the slow path would
  add seconds to ordinary sales, and 500 settled conflicts would add 1,000 replays.

**Decision**

- **What the resolution saw** is in the change (`sides`), so the first of the two replays is not needed.
- **Would the conflict exist without it?** For shortages, R4's count answers it. For the others the answer is yes, without
  a replay, unless a change touches the same records and neither saw the resolution nor was seen by it. Only then is
  a replay needed. Its answer is stored with a hash of those changes and reused until they change.
- "The same records" is too narrow for some types, so more changes count there. For `last_admin`: every change to a user.
  For `last_inventory`: every change that creates or deletes an inventory. For `edit_delete` and `add_delete`: also every change to a
  sale or purchase that refers to the record. For duplicates: every change to the phone or username of a side.
- That replay is limited to the affected records where `scope::select` allows it.
- **Partial replay after resolutions**: a version 2 resolution lists its conflict's record as touched. So the
  history of a batch, sale, purchase or product contains every resolution about it, and spec 11's selection works again.
  Resolutions about users, inventories, deletes of customers and providers, and all version 1 ones, still replay everything.
- **Contacts**: a customer's or provider's fields other than `phone` depend only on its own writes, unless a delete is
  involved. Partial replay now also covers these, because they are the conflicts that assistants resolve.
- **Where a full replay remains, preview and save each need one.** The dialog shows that it is working. The app's
  single database connection is busy meanwhile. The time on the phone is measured. At most 5 s each is a condition for release.
- **A new decision on a dispute needs two**, in a preview and in a save: one sets the disputed decisions aside (the choice is
  checked and made on that data, and it is reused), one replays the new decision. Keeping a side with answers (`also`)
  there needs four, because the staged side sets them aside itself. A save that finds no kept preview needs one more.
  The 5 s condition applies to these totals; the phone measurement (T094) has to include such a dispute.
- `needs_replay` ignores a resolved conflict whose records have no held or partly applied amounts.
- A test counts replays: 500 settled conflicts and an ordinary sale must need none, and a sale of a batch that once had
  a shortage must need one partial replay.
- The slow path and the fast path must agree. The property test compares them with a full rebuild, as in spec 11.

## R8. Choices that need new operations

**Decision**: version 2 adds three operations and a `purpose` for stock and money entries.

- **`pick`** (`items`, `count_correction`, `paid_correction`): the named side applies, with the stock and
  payments it made; the other sides stay held. Without it, "use the other one" would need new differences worked
  out from both sides. Fields don't need it: their value is written again.
- **`restore`** (inventories only): names the deletes it cancels. Replay treats those deletes as never applied, so
  everything comes back exactly as it was, because an inventory's delete is logged as one operation and its contents
  are still in the log. A delete that the restore had not seen still counts as a new delete conflict.
- **`confirm`**: this decision was checked again. With entered counts, it also holds one `recount` per batch whose
  count differs.
- **Corrections in a resolution** are placed under the side that applies (`Register::resolve`), as version 1 does for fields.
- **Payments**: purpose `removed`, with the payment it removes, and purpose `returned`. Neither is a paid
  correction, so they never conflict with one. A payment can be removed only once.

**After `confirm`**: the conflict is `resolved`. If later changes make it exist again, it opens as in spec 11. If
they don't, it isn't asked again.

**Order inside one change**: values are given up before they are taken (duplicates), a new admin is made before the old
one is demoted, and a restore comes before a delete. So no rule is broken in between.

## R9. History

**Facts**: a conflict that closed by itself leaves only its ID and a time. Names of deleted records are only in the log.

**Decision**

- A **`Decision`** table holds one row per resolution: who, when, device, type, record, inventory, kind of choice, and
  whether it counts. Replay fills it from the log, so it is the same on every device and can't be edited. The list
  reads only this table.
- The details of one entry come from the change itself: `choice`, and `shown` with the names and figures at that time.
  So an entry stays complete after its records are deleted (FR-050), without copies of business data elsewhere.
- `shown` never holds a password or its hash. The validator refuses one that names the field `password` with a value.
- `ConflictNote` gains the type, record, names and reason, saved **before** the conflict is removed (FR-053). It stays local.
  `conflicts::store` runs after replay has written its rows, so the names of the open conflicts are read before `write::apply`.
- The history lists the decisions that count, and held ones as "Not used". Equal ones are named in the entry of the one that
  counts. One that wasn't allowed is not listed: it changed nothing and is only in diagnostics.
- Links from sales, purchases and corrections: `ChangeTouch` already joins records to changes, so no new link is stored
  for records. Stock and payment rows get a `conflictId` column (FR-052).

## R10. The list, counts and marks

**Decision**

- `Conflict` gains the columns the list needs: `recordType`, `inventoryId`, `fork`, and the original of a `resolution`
  conflict. Lists join the current names. No payload is read, and there is one query, not one per conflict (SC-006).
- One command returns the counts and the IDs the user can resolve. One returns all marks as pairs of record and
  conflict. List pages look up marks there, so no list query or DTO changes.
- **Unknown types (FR-006)**: conflicts are computed on each device and never received, so a type can't arrive that
  this app doesn't know. What arrives is a **change** in a newer version (`needs_update`). These are listed as one entry,
  "Update the app to resolve this", with their number. The frontend also has a fallback for an unknown type name.
- Order: stock and money types first, then the oldest first, by the time of the first held change.

## R11. Popup and dialogs

**Facts**: `ConfirmProvider` holds one question, so a second replaces the first. Every edit form is in a
dialog. Settings holds typed text in its page (backup passwords, limits). On phones an update of `appKey` rebuilds the router.

**Decision**

- `ui/dialog.tsx` and the confirm dialog report open and closed to one store that counts them. The popup is shown only
  while the count is 0, a user is in the app, and it is not locked. Settings reports typed but unsaved text to the same store.
- The popup is its own component at the top of the app, beside the lock screen. It never uses `useConfirm`.
- `ConfirmProvider` gets a queue: a second question waits for the first. This also satisfies "two dialogs never replace
  each other" for update notices and questions.
- "Later" is remembered in memory, by conflict. It is cleared at sign-in and lost when the app closes, and it is not
  touched by unlocking. A conflict is forgotten as soon as it is no longer in `resolvableIds`, so one that opens again with the
  same ID is announced like a new one. Before the popup is shown it reads the counts again, so closed conflicts are not announced.

## R12. Held usernames and sessions

**Facts**: a held user is stored as `<name>#<8 characters>`. `sign_in` looks up the exact name, so the chosen name finds the
other user and the answer is "wrong password". `refreshSession` signs out every blocked user.

**Decision**

- `SignInBlock` gains `claimed`, the username the user chose.
- `sign_in`: as today first. Only if the name and password don't match, users with this `claimed` name are checked. If
  one's own password is right, the answer is `USERNAME_HELD`. Otherwise it is the normal message (FR-060).
- The existing dummy hash check stays, so the time taken doesn't show whether a name exists. With a held claim there is
  one more check, which only shows that a name is claimed twice.
- `SafeUser` gains `heldUsername`. For that reason alone, `signInBlocked` is false in an open session (FR-061).
- Unlocking uses a new command that checks the password of the signed-in user by ID, because the stored name has changed.
- If both people chose the same password, the chosen name signs in the user who keeps it. The app can't tell them apart.

## R13. Release builds

**Decision**: listing and resolving become reachable; receiving and exchanging stay behind `sync-testing` (FR-070).

- Commands live in a new module `src-tauri/src/conflicts/`, outside `sync/`, because `sync_not_exposed.rs` allows no command there.
- That test's list is split. Exchange calls stay forbidden everywhere. Resolving is allowed only in `conflicts/`.
- A database that never received a change has no conflicts, so a one-device shop sees nothing new (FR-015).

## R14. Testing

**Decision**

- **One table drives the tests**: every conflict type, every choice, every class of user, local and received. A test
  fails if a type or choice of the contract has no case (SC-001, SC-007).
- Each case runs on 3 databases with every order of exchange, and compares data, decisions and previews (SC-002).
- Spec 11's property test gains resolutions: random choices, made at the same time on several devices, and also ones that are
  not allowed. It compares partial replay with a full rebuild, and checks that no batch goes below 0 (SC-004).
- Existing version 1 fixtures must give the same bytes and results as before.
- The list is measured with 500 conflicts, on the phone too (SC-006). The trial with 3 people is done by hand (SC-005).

No new dependency is needed in Rust or in the frontend.
