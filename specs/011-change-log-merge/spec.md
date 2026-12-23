# Feature Specification: Change log, merging and conflict detection

**Feature Branch**: `011-change-log-merge`

**Created**: 2026-12-22

**Status**: Draft

**Input**: User description: "Change log, merging and conflict detection: let separate copies of the
database merge safely. Eleventh spec, and the second of the five sync specs in the constitution (v2.0.0).
It builds on spec 10. No networking and no conflict popup. Each device records every change made on it,
can produce the changes another device is missing, and can apply received changes, merging them when the
result is certain and holding them as conflicts when it is not. Currency moves into the database."

## Context

This is the second of the five sync specs in the constitution. Spec 10 made stock and payments permanent
records. This spec gives each device:

- a record of every change made on it;
- a way to produce the changes another device is missing;
- a way to apply received changes: merge them when the result is certain, and hold them as **conflicts**
  when it is not.

It is tested with several databases in one test run. Specs 12–14 add the popup, pairing and transport.

Nothing in this spec is visible to users, except that currency becomes a shop setting (story 6). A
test-only tool may exchange change files between databases, but it MUST NOT be included in release builds.

### Terms

- **Device**: one installation of the app, with a random device ID.
- **Change**: one recorded action, such as creating a customer, editing a price, recording a sale or a
  payment, or deleting a purchase. It records the device, the user, an ordering timestamp, the record, the
  fields and values it set, and which changes its device already had.
- **Change set**: a group of changes delivered together. ("Batch" in this spec always means a product
  batch.)
- **Agreed order**: one order of all changes that every device computes the same way. A change always comes
  after every change its device already had when it was made, even when a clock is wrong.
- **Concurrent**: two changes are concurrent when neither device had the other's change when it made its
  own. An edit made after receiving another edit is a normal later edit, never a conflict with it.
- **Conflict**: a change that can't be fully applied without breaking a business rule or losing someone's
  data (constitution, Principle X).
- **Side**: one or more edits of the same thing, each made after its device had the one before. Two sides
  conflict when they are concurrent. A side's value is its latest one.
- **Held**: stored in full and listed with a conflict, but not applied to the data.
- **Starting changes**: the changes that record a device's existing data at the upgrade.

## Clarifications

### Session 2026-12-22

- Q: When two offline devices each correct the count of the same batch, or the paid amount of the same sale
  or purchase, do both corrections add up? → A: No. The one earlier in the agreed order applies and the
  second is held as a conflict, even when both people entered the same number.
- Q: Can two databases that hold the same shop but were upgraded separately merge? → A: No. The whole
  exchange is refused and nothing changes. One database is the source, and other devices join by receiving
  its changes.
- Q: When a change that removes or limits a user's access is held, does the old access keep working until the
  conflict is resolved? → A: No. A user whose delete is held stays in the records but can't sign in, a held
  demotion takes effect at once, and with two different new passwords neither works until an admin resolves
  it. The last working admin is never locked out.
- Q: When one device updates first, which of its changes do older devices still apply? → A: All they can
  understand. Only changes the old app can't understand wait, with later changes to the same records or that
  refer to them. "Update needed" is reported only when something waits.
- Q: How much slower may the app get for a one-device shop now that every save records a change? → A: No
  fixed limit. The plan measures the difference and reports it.

## User Scenarios & Testing *(mandatory)*

The "user" here is mostly the shop. These stories describe outcomes that later specs make visible.

### User Story 1 - Every change is recorded (Priority: P1)

Every change to business data is recorded in the same transaction as the change itself. This covers
inventories, users, products, batches, customers, providers, purchases, sales, items, stock movements and
payments. A change is either fully saved and logged, or not saved at all. Existing data is recorded once
at the upgrade as this device's starting changes, after an automatic backup. A device can list the changes
another device is missing, given a summary of what that device already has.

**Why this priority**: a change that is not recorded can never reach another device. Everything else
depends on this.

**Independent Test**: run every write operation in the app on one database, check that each produces a
logged change, and rebuild an identical database from the log alone.

**Acceptance Scenarios**:

1. **Given** any write operation in the app, **When** it succeeds, **Then** the log holds a change with the
   device, user, ordering timestamp, record, and the fields and values it set.
2. **Given** any write operation, **When** it fails or is interrupted at any point, **Then** neither the
   business data nor the log changed.
3. **Given** code that changes business data without logging it, **When** the tests run, **Then** they fail.
4. **Given** an existing database, **When** the app is upgraded, **Then** a backup is made, all existing data
   is recorded once as starting changes, and every displayed value is identical.
5. **Given** a device that already has some changes, **When** it sends a summary of them, **Then** it is
   offered exactly the changes it is missing and none that it has.
6. **Given** an empty database, **When** it receives every change of another device, **Then** its business
   data is identical to that device's.

---

### User Story 2 - Merge without losing anything (Priority: P1)

When a device receives changes, it ignores those it has, keeps those whose records have not arrived yet
waiting, and merges the rest. Edits to different fields of one record both apply. New records from
different devices are all kept. The result depends only on **which** changes a device has, not on the order
they arrived in.

**Why this priority**: this is what lets the shop work on several devices offline and trust that they end
up the same.

**Independent Test**: three databases each record sales, purchases and edits; exchange their changes in
every order and compare the results.

**Acceptance Scenarios**:

1. **Given** three databases that each record sales, purchases and edits offline, **When** their changes are
   exchanged in every possible order, including repeats and interruptions, **Then** all three end with
   identical data, identical stock and identical conflicts, and no change is lost.
2. **Given** a change already received, **When** it is received again, **Then** nothing changes.
3. **Given** one device changes a product's price and another changes its description, **When** they merge,
   **Then** both edits apply and there is no conflict.
4. **Given** a sale for a customer this device has not received yet, **When** the sale arrives, **Then** it
   waits, no conflict is created, and it applies once the customer arrives.
5. **Given** a change made on device A, **When** device C receives it through device B, **Then** it still
   shows device A, its original user and its original time.
6. **Given** two devices whose clocks are a day apart, **When** the second edits a value after receiving the
   first's edit, **Then** the second's edit applies as the later one and there is no conflict.
7. **Given** two devices that both set a field to the same value, or both delete the same sale, **When** they
   merge, **Then** there is no conflict, and the deleted sale's stock returns only once.

---

### User Story 3 - Stock is never negative (Priority: P1)

Each batch's stock is computed by applying its movements in the agreed order. When a received change comes
before others already applied, the affected batches are recomputed. If movements would take a batch below
0, it stops at 0 and the missing units are recorded as a **shortage conflict** linked to the sales or other
changes involved. Completed sales are always kept, with their items, totals and payments unchanged.

**Why this priority**: two devices selling the last units is the most likely conflict in a shop, and the
constitution forbids a negative batch.

**Independent Test**: sell the same last units on two databases, merge them, and check stock, sales and the
shortage on both.

**Acceptance Scenarios**:

1. **Given** a batch of 3 on both devices, **When** each device sells 3 offline and they merge, **Then** on
   both devices the batch is 0, both sales exist, and one shortage of 3 units links both sales.
2. **Given** that open shortage, **When** a purchase of 3 units of the batch arrives that comes before the
   sales in the agreed order, **Then** the shortage closes automatically with a note.
3. **Given** that open shortage, **When** 10 units are received later in the agreed order, **Then** the batch
   is 10 and the shortage stays open. New stock never hides a past shortage.
4. **Given** a shortage the user already resolved, **When** a recomputation shows it no longer exists,
   **Then** the resolution stays and the shortage is flagged for review.
5. **Given** that open shortage of 3, **When** the sale that was short is deleted, **Then** the shortage closes
   and the batch stays 0, because that sale never took any units.
6. **Given** a sale larger than the stock this device knows, **When** the user saves it, **Then** it is
   rejected with today's message.

---

### User Story 4 - Detect conflicts the same way on every device (Priority: P1)

When changes can't all be applied, every device creates the same conflict, with the same ID, and shows the
same interim data. Held changes are stored in full.

| Conflict | What applies in the meantime |
|----------|------------------------------|
| Same field edited differently on two devices | The latest value of the side that started earlier in the agreed order stays applied; the other side's latest value is held. For a user's role or password, see FR-048 |
| Edited on one device, deleted on another | The record and the edit stay; the delete, with any stock it would return, is held |
| Items of the same sale or purchase edited on two devices | The same rule: the side that started earlier applies with its latest version; the other version, with its stock movements, is held |
| Stock count of the same batch, or paid amount of the same sale or purchase, corrected on two devices | The correction earlier in the agreed order applies; the other is held, even when both entered the same number |
| Duplicate username, or duplicate phone in the same inventory | Both records are kept and usable; the value on the later record is held. A user whose username is held cannot sign in until it is resolved |
| Last admin removed or demoted, or last inventory deleted | The change that would break the rule is held |
| Payments bring the paid amount above the total, or below 0 | All payments are kept; the wrong paid amount is the conflict |
| Record deleted on one device while another added to it (a sale for a deleted customer, a sale in a deleted inventory) | The new records are kept; the delete is held |
| Edits to different fields that together break a rule (a new discount larger than the newly edited items' total) | The edit earlier in the agreed order stays applied; the other is held |

**Why this priority**: Principle X: the app must not guess, and all devices must talk about the same
conflict.

**Independent Test**: create each conflict type on two databases, merge both ways, and compare the conflict
ID, held values and interim data.

**Acceptance Scenarios**:

1. **Given** each row of the table, **When** it is created on two databases and they merge, **Then** both hold
   one conflict with the same ID, type, held values and interim data.
2. **Given** an open conflict on one customer, **When** changes to other records arrive, **Then** they merge
   normally.
3. **Given** an open conflict, **When** a third device's concurrent edit of the same field arrives, **Then** it
   joins the same conflict and the ID does not change.
4. **Given** an open conflict on a field, **When** a user edits that field in the normal form, **Then** the edit
   applies, and the held value stays held and the conflict stays open.
5. **Given** a resolution recorded on one device, **When** it reaches the others, **Then** the chosen result
   applies and the conflict closes there.
6. **Given** two devices resolve one conflict differently, **When** they merge, **Then** the resolution earlier
   in the agreed order applies, a new conflict holds the other, and they are never both applied.
7. **Given** a device deleted a customer and its delete is later held, **When** it merges, **Then** the customer
   is back on that device with all its data, exactly as on the others.
8. **Given** one device changes a price from 10 to 11 and then 12, and another concurrently sets 13, **When**
   they merge and the first side started earlier, **Then** the price is 12 and 13 is held, never 11.
9. **Given** a batch of 7 on two devices, **When** each corrects the count to 5 offline and they merge, **Then**
   the batch is 5 on both, and the second correction is held as a conflict.
10. **Given** an admin deletes a user on one device while that user records a sale on another, **When** they
    merge, **Then** the user and the sale are kept, the delete is held, and the user can't sign in on any device.
11. **Given** an admin demotes a user on one device while another device changes the same user's role
    differently or deletes them, **When** they merge, **Then** the user has the lower access until it is resolved.
12. **Given** two devices set different passwords for one user, **When** they merge, **Then** neither password
    works until an admin resolves it, unless that user is the only admin who can sign in.

---

### User Story 5 - Treat received changes as untrusted (Priority: P1)

Every received change is checked before use. An invalid change is rejected, recorded for diagnostics without
business data, and never partly applied. A change this app version is too old to understand is stored but
not applied, and the app reports that an update is needed.

**Why this priority**: one damaged or malicious file must not corrupt a shop's records.

**Independent Test**: feed malformed, oversized, newer-version and rule-breaking changes to a database and
compare it before and after.

**Acceptance Scenarios**:

1. **Given** a change with a wrong format, size, ID, number or date, or a malformed reference, **When** it is received,
   **Then** it is rejected, the diagnostics name the reason without business data, and nothing else changes.
2. **Given** a change set with one invalid change, **When** it is received, **Then** only that change is
   rejected, and the valid ones apply unless they depend on it.
3. **Given** a change in a newer format this app can't understand, **When** it is received, **Then** it is
   stored, not applied, and the app reports that an update is needed. After the update it applies.
4. **Given** a change that reuses an existing change's ID with different content, **When** it is received,
   **Then** it is rejected and the original stays.
5. **Given** a change that would edit the log or make a batch negative, **When** it is received, **Then** it
   can't do so.
6. **Given** another device runs a newer version, **When** it sends a sale this app understands and a customer
   change it doesn't, **Then** the sale applies, and only the customer change and later changes to or about
   that customer wait.

---

### User Story 6 - Currency belongs to the shop (Priority: P2)

Currency moves from per-device settings into the database, per inventory, and is synced like other data.
At the upgrade each inventory takes the device's current currency. Language, theme, colour, date format and
the other settings stay per device.

**Why this priority**: two devices must not show the same amount in different currencies, but this matters
only once devices sync.

**Independent Test**: upgrade a database on a device set to SAR, and check that every inventory shows SAR.

**Acceptance Scenarios**:

1. **Given** a device set to SAR with two inventories, **When** it is upgraded, **Then** both use SAR and every
   screen and invoice looks the same as before.
2. **Given** two inventories, **When** the user changes the currency in Settings, **Then** it changes for the
   current inventory only.
3. **Given** the app is closed during the upgrade, **When** it starts again, **Then** the inventories still take
   the device's currency, and no amount is ever shown in a wrong one.
4. **Given** the user resets settings, **Then** the per-device settings return to defaults and the shop's
   currency does not change.

---

### Edge Cases

**Stock and money**

- A sale that was partly short is edited or deleted: only units it actually took return to stock. The
  shortage is reduced first.
- Old movements, put in date order, would pass below 0 on the way to today's quantity (a purchase entered
  late): today's quantity stays the same and the upgrade creates no shortage.
- A batch that was already negative before spec 10 keeps its value and its warning, and merging never lowers
  it. Units that can't be taken from it become a shortage.
- A purchase is deleted on one device while another sells from its stock: the delete applies, the batch
  stops at 0, and the missing units are a shortage.
- One device lowers a sale's total while another records a payment: a payment conflict.
- A sale's items are edited on one device while another records a payment: both apply.
- The same product batch (same product and dates) is created on two devices: both batches are kept.

**Deletes**

- An inventory is deleted on one device while anything in it was added or edited on another: the whole
  delete is held, and all the inventory's data is back.
- A user is deleted on one device while they record a sale on another: the delete is held, and they can't sign in (FR-048).
- The safer access rule would leave no admin able to sign in: the last working admin keeps the access that
  the normal interim rule gives.
- A late edit arrives for a record deleted after that edit was seen: it is an old change, not a conflict.

**Devices and versions**

- A backup or safety copy is restored: the device gets a new device ID. Changes that exist on other devices
  come back at the next exchange; a restore does not undo them there.
- A clock is years ahead: its changes still merge, and later edits by other devices still come later.
- A change waits for a record that never arrives: it stays waiting and is counted in diagnostics. Later
  changes that depend on it wait too; nothing else does.
- A backup made before this upgrade is restored: the data is upgraded again with new starting changes, so it
  can no longer merge with the devices it came from (FR-047). A backup made after the upgrade still can.
- A phone was set up from a PC's backup, and each was then upgraded separately: see FR-047.
- A record with an open conflict is deleted by a user whose device has all its held changes: the delete
  applies, and the conflict closes with a note.
- A form is open while received changes update its record: the form keeps the user's input and warns them
  before they save.

## Requirements *(mandatory)*

### Functional Requirements

**General**

- **FR-001**: All logging, merging and conflict rules MUST live in the backend only. The frontend MUST never
  merge data.
- **FR-002**: Deletes MUST be recorded as changes. Deleted records MUST leave enough behind to detect late
  edits and to restore the record in full if its delete is held.
- **FR-003**: The device ID, ordering timestamps and what each device has received MUST survive app restarts
  and updates.
- **FR-004**: Applying received changes MUST be atomic per change set. An interruption MUST leave the
  database as it was before that change set.
- **FR-005**: Upgrading existing data MUST keep every displayed value identical and MUST be tested on copies
  of real databases.
- **FR-006**: When received changes are applied, open screens MUST refresh. A form being edited MUST never be
  overwritten without warning.
- **FR-007**: The change log MUST be kept permanently in this spec. The plan measures its size. Log
  compaction is out of scope.
- **FR-008**: App logs, error reports and diagnostics MUST never contain customer names, phone numbers, amounts or
  passwords. The change log is business data, not an app log; FR-016 covers passwords in it.

**Recording**

- **FR-010**: Every write to business data MUST save its change in the same transaction, and a test MUST
  cover every write operation, including those added later.
- **FR-011**: Every change MUST name the acting user. This includes changes that record no user today
  (inventories, users, customers, providers). The first sign-up names the user it creates. Starting changes
  with no known user are marked "before upgrade".
- **FR-012**: Every change MUST have a globally unique ID and MUST record what its device already had, so any
  device can tell whether two changes are concurrent.
- **FR-013**: The agreed order MUST place a change after everything its device already had, and MUST NOT
  depend on clocks being right. The date and time shown to users stay as recorded.
- **FR-014**: Recorded changes MUST never be edited or deleted, including when their inventory is deleted.
- **FR-015**: A device MUST list exactly the changes another device is missing, given that device's summary.
  It MUST include changes that came from other devices, and changes this app can't apply yet.
- **FR-016**: Passwords MUST appear in changes only in their stored protected form, and MUST never appear in
  conflict lists or diagnostics.

**Merging**

- **FR-020**: Devices with the same changes and the same app version MUST have identical business data, stock,
  totals and conflicts, whatever the order, grouping, repetition or interruption of delivery.
- **FR-021**: A change MUST wait until this device has everything the change's own device had when it was made,
  including the records it refers to. A reference to a deleted record
  MUST NOT wait; it is handled as a conflict (FR-040).
- **FR-022**: Only the conflicting value of a change MUST be held. Its other fields apply. Exception: the
  items of a sale or purchase, their stock movements, and any correction payment made in the same edit are
  one unit, held or applied together. A held delete also holds the stock movements it would add.
- **FR-023**: Concurrent changes with the same result (the same value, or the same record deleted) MUST NOT
  be a conflict, and their effect on stock and money MUST count once. Corrections are the exception (FR-024).
- **FR-024**: When two devices concurrently correct the count of the same batch, or the paid amount of the
  same sale or purchase, the side earlier in the agreed order MUST apply and the other MUST be held as a
  conflict, even when both entered the same number. A correction and a concurrent sale, purchase or payment
  both apply.

**Stock**

- **FR-030**: Applying a change set MUST NOT take any batch below 0, not even temporarily. A batch already
  negative before spec 10 is the only exception: it keeps its value and warning, and MUST never be lowered.
- **FR-031**: A batch's quantity MUST equal the sum of the **applied** part of its movements. A movement is
  never changed, but a shortage or a held edit can leave part or all of it unapplied. This refines spec 10
  FR-004, and its startup check MUST NOT report these cases as a mismatch. In the same way, a paid amount MUST equal the sum of its applied
  payments (plus any fraction of a cent kept by spec 10), because a held edit can hold a correction payment.
- **FR-032**: Missing units MUST be recorded as one open shortage per batch, linked to the changes that were
  short and the concurrent changes that took the stock.
- **FR-033**: Undoing or reducing a change that was short MUST reduce its shortage first. Only units that
  were actually taken return to stock.
- **FR-034**: When a recomputation shows a shortage no longer exists, an open shortage MUST close with a
  note. Such notes are kept on each device and may differ between devices (FR-020 covers the conflicts themselves). A resolved one MUST stay resolved and be flagged for review.
- **FR-035**: A local sale MUST still be checked against the stock this device knows, and rejected if it
  isn't enough.

**Conflicts**

- **FR-040**: The app MUST detect every conflict in the story 4 table and apply the interim rule shown there.
- **FR-041**: A conflict MUST record its type, the records, devices and users involved, and the held values.
  Held changes MUST be stored in full and never discarded.
- **FR-042**: A conflict's ID MUST depend only on the situation, never on the device or the arrival order. A
  further concurrent change to the same situation joins the conflict without changing the ID.
- **FR-043**: A conflict MUST block only the records it involves.
- **FR-044**: A normal edit MUST NOT close a conflict that has held values. Such a conflict closes only by a
  resolution, when a newly received change shows that it never existed, or when its
  record is deleted by a user whose device had all the held changes (the held values stay in the log). A payment
  conflict holds nothing, so it closes with a note as soon as the paid amount is within range.
- **FR-045**: A resolution MUST be a recorded change that applies the chosen result, syncs, and closes the
  conflict on every device. It settles only the held changes its device had. Different concurrent
  resolutions MUST create a new conflict and never both apply. The choices offered belong to spec 12.
- **FR-046**: A payment conflict MUST NOT also appear in the "needs attention" list of spec 10.
- **FR-047**: Merging MUST NOT count the same stock or payment twice. Two databases whose starting changes
  come from different upgrades MUST NOT merge: the whole exchange is refused before anything is applied,
  neither database changes, and the reason is reported. This is a check on the exchange, not on single
  changes (FR-051). A database with no starting changes, such as a new install, can merge with any one of them.
- **FR-048**: While a conflict about a user's access is open, the safer access MUST apply on every device:
  a user whose delete is held MUST NOT sign in or unlock the app, a held demotion MUST take effect, and when
  two new passwords conflict neither MUST work. The records stay as the interim rule says, and the conflict
  stays open. This rule, and the sign-in block for a held username, MUST NOT leave the shop without an admin
  who can sign in; every device MUST choose the same admin to keep.

**Untrusted input**

- **FR-050**: Every received change MUST be checked for format, size, IDs, references, numbers, dates and
  business rules before use. Size limits are set in the plan.
- **FR-051**: A change MUST be rejected only for what it contains, never for what this device happens to hold
  or its clock. A problem that depends on other data MUST become a wait or a conflict, so that devices never
  disagree. The one exception is a change that reuses an existing change's ID with different content: the
  first one received stays, the fault is reported, and FR-020 does not cover it. Spec 13 prevents it.
- **FR-052**: A change this app version can't understand MUST be stored unapplied, passed on to other devices,
  and applied after the update. Later changes to the same record, or that refer to it, MUST wait with it. "Later"
  means made by a device that had already applied it; a change made without it merges normally. All
  other changes MUST keep merging, whatever app version made them. The app MUST report that an update is
  needed only when something waits for one. After the update the result MUST be the same as if the device had
  always had the new version (FR-020).
- **FR-053**: A received change MUST NOT alter who made earlier changes, edit the log, or make a batch
  negative.
- **FR-054**: The change format MUST leave room for proof of origin, which spec 13 adds.

**Upgrade and device identity**

- **FR-060**: The upgrade MUST run once, after an automatic backup, as one atomic step. On failure the
  database MUST be unchanged and the user MUST see a translated message.
- **FR-061**: Starting changes MUST reproduce the data exactly, including today's batch quantities without any
  shortage, flagged negative batches, and paid amounts with more than two decimal places. The one empty
  inventory that every new install contains is not starting data.
- **FR-062**: Each installation MUST get a random device ID on first start. Restoring a backup or a safety
  copy MUST give the device a new ID.
- **FR-063**: A backup MUST include the change log, with the device IDs of past authors, but MUST NOT include
  the identity of the device that made it. This refines spec 9 FR-007.

**Currency**

- **FR-070**: Each inventory MUST have its own currency, recorded and synced like its other fields. Every
  amount MUST use its inventory's currency.
- **FR-071**: At the upgrade each inventory MUST take the device's current currency, including one imported
  from the old app. No amount MUST be shown before that is done, and an interruption MUST NOT lose it.
- **FR-072**: A new inventory MUST take the currency of the inventory in use, or EGP (today's default) when
  there is none.
- **FR-073**: Resetting settings MUST NOT change the currency. Anyone who can change it today still can.

**Release**

- **FR-080**: Release builds MUST record changes but MUST NOT offer any way to exchange them, and no screen
  may suggest that sync exists. The screen refresh, the form warning and the "update needed" report are
  built and tested here, and users first meet them in later specs.

### Key Entities

- **Device**: an installation, with a random ID.
- **Change**: one permanent recorded action (see Terms).
- **Received summary**: what a device already has, used to list what it is missing.
- **Waiting change**: a received change made after others that have not arrived yet (FR-021).
- **Set-aside change**: a change this app version can't understand yet, or that depends on one (FR-052).
- **Conflict**: a type, the records, devices and users involved, the held changes, and a state (open,
  resolved, flagged for review). One that closes by itself leaves only a note on that device (FR-034).
- **Shortage**: a conflict for one batch, with the number of missing units and the changes involved.
- **Resolution**: a change that settles a conflict: who decided, when, on which device, and the result.
- **Rejected change**: a diagnostic entry with the reason and no business data.
- **Inventory** (existing): gains a currency.
- **Stock movement** (spec 10): unchanged, but may be only partly applied to its batch.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Automated property tests with 3–5 databases and random operations prove that devices with the
  same changes end identical, whatever the order, repetition or interruption, that no change is lost, and
  that no batch ever goes below 0.
- **SC-002**: Each conflict type has a test that creates it on two databases and checks that both detect the
  same conflict, with the same ID, the same held values and the same interim data.
- **SC-003**: A test confirms that every write operation in the app produces a logged change, so nothing is
  silently left unsynced.
- **SC-004**: The upgrade leaves every value unchanged on copies of at least two real databases
  (0 differences).
- **SC-005**: On a mid-range Android phone, applying 10,000 received changes takes under 30 seconds and
  doesn't block the screen. The log for a year of a typical shop stays under a size set in the plan.
- **SC-006**: Malformed, oversized, newer-version and rule-breaking changes are rejected or held in tests, and
  nothing is partly applied. Two separately upgraded copies of one database are refused with both unchanged.
- **SC-007**: An empty database that receives every change of an upgraded real database ends with identical
  business data (0 differences).
- **SC-008**: With a production-sized database, the times to save a sale and a purchase and to load the lists,
  the dashboard and the reports are measured before and after this spec, on the same Windows machine and the
  same Android phone, and the differences are reported. There is no fixed limit: before release the user decides from these numbers
  whether the app is noticeably slower, and the decision is recorded with them.

## Assumptions

- Spec 10 is merged. Its two-real-database check (SC-001 there) is still open and is best done before this
  upgrade is built on it.
- Constitution Principle X requires the conflict popup before sync reaches users, so merging stays
  unreachable in release builds until spec 12.
- "Edits that together break a rule" and "paid amount below 0" were not in the original conflict list. They
  follow from the definition of a conflict, and without them a merge could save invalid data.
- The "needs attention" list is not business data. Each device works it out from its own data, and
  acknowledging an entry stays on that device.
- When a separately upgraded device joins, anything recorded only on it must be entered again. How a device
  that already has data joins another, and what the user is told, belongs to spec 13.
- Identical product batches from two devices are not merged automatically, although Principle X allows it.
- "Typical shop" and "mid-range Android phone" are defined in the plan, with the log size target.
- Changing the currency changes only the label. Amounts are never converted, as today.
- Out of scope: the conflict popup, list and resolution choices (spec 12); pairing, encryption, verifying the
  sending device and networking (spec 13); discovery, background sync and mobile behavior (spec 14);
  detecting duplicate products or customers by name, and merging them; syncing per-device settings other
  than currency.
