# Feature Specification: Conflict popup and list

**Feature Branch**: `012-resolve-conflicts`

**Created**: 2026-12-23

**Status**: Draft

**Input**: User description: "Conflict popup and list: let the user see and resolve every sync conflict.
Twelfth spec, and the third of the five sync specs in the constitution (v2.0.0, Principle X: the user
resolves conflicts). Spec 11 detects conflicts, holds back what can't be applied, and stores a resolution as a
synced change. This spec adds what the user sees and the choices they can make. No networking."

## Context

Spec 11 detects conflicts, holds back what can't be applied, and stores a resolution as a change that reaches
every device. This spec adds what the user sees and the choices they can make. It contains no networking.
Conflicts are created in tests and in development builds with spec 11's test-only tool.

Sync MUST NOT be released to users before this spec is complete.

### Principles for this feature

- The app never chooses for the user. No option is preselected, and nothing resolves after a time limit.
- Every conflict explains, in plain language, what happened, what is applied now, and what each choice will do.
- The words "merge", "sync log" and "movement", and record IDs, never appear in the interface.
- Waiting is always safe. An unresolved conflict never blocks selling, buying or other records.

### Terms

Spec 11's terms (device, change, side, held, agreed order, concurrent, shortage) keep their meaning. Also:

- **Unresolved conflict**: one that is open, or that was resolved and now needs to be checked again.
- **Visible conflict**: an unresolved conflict that the signed-in user is allowed to see (FR-030, FR-031).
- **Choice**: one way to settle a conflict, offered in its dialog.
- **Preview**: the values, stock and totals that a choice will produce, shown before saving.
- **Held username**: a username chosen for one user that already belongs to another.

## Clarifications

### Session 2026-12-23

- Q: What can an admin do when the delete of an inventory is held? → A: Keep it, or delete it with everything in
  it after a confirmation. If it is the last one, the admin can bring back the other deleted inventory instead.
  Records never move between inventories.
- Q: Can the admin settle one shortage with a mix of choices? → A: Yes. The dialog shows how many units are still
  uncovered, and saving is possible only when none are. The mix is saved as one decision.

### Session 2026-12-24

- Q: Should the popup interrupt an assistant about conflicts that only an admin can decide? → A: No. The popup
  counts only conflicts the signed-in user's role can resolve. The others still appear in the count, list and marks.
- Q: What does "correct" do when a settled shortage turns out never to have existed? → A: The dialog shows what the
  old decision changed and the current stock of every batch it touched, and the admin can enter the real count of
  each. Cancelled or reduced sales are not brought back; the dialog says so.
- Q: Should "Please check this decision again" also appear when a settled shortage turns out smaller, not only when it
  never existed? → A: Yes. Otherwise the extra units would appear in stock without anyone noticing.
- Q: Can "handed over" or "another batch" cover more units than are missing? → A: No. Only reducing or cancelling a sale
  can return extra units.
- Q: How long may the slowest preview or save of a resolution take on a mid-range phone? → A: 5 seconds.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Notice conflicts (Priority: P1)

When new conflicts appear that the user can resolve, one popup says how many there are and offers "Review now" and "Later". It never
interrupts work. The navigation shows how many visible conflicts there are, in every inventory. Affected
records show a "Needs review" mark in their list and details, which opens the conflict.

**Why this priority**: a conflict nobody sees is never resolved, and a popup over a half-entered sale would
cost the shop a sale.

**Independent Test**: create conflicts on a database while a form is open and while none is open, and check the
popup, the count and the marks.

**Acceptance Scenarios**:

1. **Given** a half-filled sale form, **When** 5 conflicts arrive, **Then** the form is untouched, the count
   shows 5, and one popup appears after the form is closed.
2. **Given** no open dialog or unsaved form, **When** 10 conflicts arrive together, **Then** one popup says 10.
3. **Given** the popup, **When** the user chooses "Later", **Then** it closes, the count stays, and the same
   conflicts don't bring it back until the next app start or sign-in.
4. **Given** the user chose "Later" for 3 conflicts, **When** 2 new ones arrive, **Then** one popup says that
   there are 2 new conflicts.
5. **Given** the popup, **When** the user chooses "Review now", **Then** the Conflicts page opens.
6. **Given** a conflict in inventory A, **When** the user works in inventory B, **Then** the count includes it.
7. **Given** a customer in a conflict, **When** the user opens the customer list or details, **Then** the
   customer has a "Needs review" mark that opens the conflict.
8. **Given** an assistant, **When** 1 conflict about a customer's address and 2 shortages arrive, **Then** the popup
   says 1 and the count shows 3.
9. **Given** a waiting popup whose conflicts all close before it is shown, **Then** no popup appears.

---

### User Story 2 - Conflict list (Priority: P1)

A Conflicts page lists the unresolved conflicts of all inventories with their type, records, inventory, devices,
users and time. A second tab shows resolved conflicts (story 6).

**Why this priority**: postponed conflicts must stay visible until they are resolved (constitution, Principle X).

**Independent Test**: create conflicts of several types in two inventories, and check the order, the filters and
the empty state.

**Acceptance Scenarios**:

1. **Given** conflicts in two inventories, **When** the page opens, **Then** it lists all of them. Those that
   affect stock or money come first, and within each group the oldest comes first.
2. **Given** the list, **When** the user filters by type, by inventory or by both, **Then** only matching
   conflicts are shown.
3. **Given** no unresolved conflicts, **Then** the page says that nothing needs review.
4. **Given** a filter that matches nothing while conflicts exist, **Then** the page says so and offers to clear
   the filter. It doesn't say that nothing needs review.
5. **Given** a conflict of a type this app version doesn't know, **Then** it is listed with "Update the app to
   resolve this".

---

### User Story 3 - Resolve a conflict (Priority: P1)

Opening a conflict shows its sides next to each other, or one above the other on narrow screens, with who made
each change, on which device, and when. Differences are highlighted by more than colour alone. The user picks a
choice, sees the resulting values, stock and totals, and saves. The choices for each type are listed below.

**Why this priority**: this is the purpose of the feature. Without it, held data can never be used.

**Independent Test**: create each type of conflict, resolve it with each of its choices, and compare the data,
stock and totals with the preview.

#### Choices for each type

| What happened | Choices |
|---|---|
| **Not enough stock** (shortage). Shows the batch, the missing units, and the sales or other changes involved | **The goods were handed over**: everything stays. A stock correction, marked with this conflict, covers the missing units, and the batch's quantity doesn't change (FR-040). **Take from another batch**: the units come from other batches of the same product, up to the stock they have. Offered only if at least one has stock. **Reduce or cancel a sale**: the user picks which linked sales to reduce, and by how much. Totals update. Offered only if a sale is linked. These choices can be mixed until every missing unit is covered (FR-020a) |
| **Same field edited differently** | Keep any one side's value, or enter a new one. Each field is decided separately. For a password, see FR-024 |
| **Edited and deleted** | Keep the record with its edits, or delete it. Delete is unavailable, with the reason shown, if normal delete rules forbid it |
| **Two edits of the same sale's or purchase's items** | Keep one complete version, or open the normal edit form filled with either version and save a corrected one. Item lists are never combined automatically |
| **Two stock counts of the same batch** | Keep the count that applies now, use the other one, or count again and enter the number |
| **Two corrections of the paid amount** of the same sale or purchase | Keep the amount that applies now, use the other one, or enter the correct amount |
| **Edits that together break a rule**, such as a discount larger than the new total | Keep the edit that applies now, or open the normal edit form filled with either edit and save a corrected one |
| **Duplicate phone** | Choose which record keeps the number, and enter another number for the other or leave it empty |
| **Duplicate username** | Choose which user keeps the username, and enter a new one for the other. Passwords are unchanged and never shown |
| **Last admin removed or demoted** | Keep the admin, or choose another user to be admin and then apply the held change |
| **Last inventory deleted** | Keep it, bring back the other deleted inventory with everything in it and delete this one instead, or, if another inventory exists by now, delete this one. See FR-049 |
| **Paid more than the total** | Remove a payment that was recorded twice, keep the payments and record the extra as returned to the customer (or by the provider), or correct the sale or purchase |
| **Paid less than zero** | Remove a correction that was recorded twice, or enter the correct paid amount |
| **Deleted while still in use** | Keep the deleted record, or, where normal rules allow, move the new records to another customer or provider and then delete it. For an inventory: keep it, or delete it with everything in it, including the new records. See FR-049 |
| **Decided differently on two devices** | Keep the decision that applies now, use the other one, or decide again with the choices of the original conflict |
| **Please check this decision again** (a resolved conflict that turned out not to exist, or a settled shortage that turned out smaller) | Confirm the decision. For a shortage, the admin can instead enter the real count of each batch the decision touched (FR-047a) |

**Acceptance Scenarios**:

1. **Given** a batch at 0 with 3 missing units and two sales of 3, **When** an admin cancels one sale, **Then**
   the other sale is unchanged, the batch is 0, the shortage is closed, and dashboard and report totals no
   longer include the cancelled sale. The result is the same whichever of the two sales is cancelled.
2. **Given** the same situation, **When** an admin chooses "The goods were handed over", **Then** both sales are
   unchanged, the batch is 0 and the shortage is closed.
3. **Given** the same shortage and a later delivery that brought the batch to 10, **When** an admin chooses "The
   goods were handed over", **Then** the shortage is closed and the batch is still 10.
4. **Given** the same shortage and another batch of the product with 5 units, **When** an admin takes the units
   from it, **Then** that batch is 2, both sales keep their products, quantities, prices and totals, and the
   shortage is closed.
5. **Given** a fully paid sale, **When** an admin reduces it to settle a shortage, **Then** the same dialog asks
   what happened to the extra money, and nothing is saved until that is settled too.
6. **Given** a price edited to 12 on one device and 13 on another, **When** the user keeps 13 or enters 12.50,
   **Then** that price applies and the conflict closes.
7. **Given** any conflict, **When** its dialog opens, **Then** no choice is selected and Save is unavailable.
8. **Given** a choice that cancels a sale, deletes a record or removes a payment, **When** the user saves,
   **Then** the app asks for confirmation first.
9. **Given** an open dialog, **When** the user closes it without saving, **Then** nothing changes.
10. **Given** an open dialog, **When** a received change alters its conflict and the user saves, **Then** saving
    is refused, the new situation is shown, no choice is selected, and nothing has changed.
11. **Given** a failure while saving, **Then** none of the resolution is applied and the conflict stays open.
12. **Given** a customer deleted on one device while another device sold to them, **When** the user moves that
    sale to another customer and deletes the first, **Then** both happen together.
13. **Given** two inventories, each deleted on a different device, **When** an admin chooses to bring back the
    deleted one, **Then** it returns with all its data, the other is deleted, and at least one inventory exists
    at every moment.
14. **Given** an inventory deleted on one device while a sale was added to it on another, **When** an admin
    chooses to delete it, **Then** the preview says how many sales, purchases and other records will be deleted,
    and nothing is deleted until the admin confirms.
15. **Given** 5 missing units and another batch with 3, **When** an admin takes those 3, **Then** the dialog shows
    2 units uncovered and Save is unavailable, until they reduce a sale by 2 or mark 2 as handed over. Saving then
    closes the shortage as one decision.

---

### User Story 4 - Who can resolve (Priority: P1)

Admins can resolve every conflict. Assistants see all conflicts except those about users, and can resolve only
some of them. For the others they see "An admin needs to decide this". The backend enforces this for resolutions
made on this device and for received ones.

**Why this priority**: resolving can cancel sales, remove payments and grant access, so the wrong person must not
be able to do it from any device.

**Independent Test**: as an admin and as an assistant, open every type and try to resolve it, both through the
interface and by sending the decision directly.

**Acceptance Scenarios**:

1. **Given** an assistant, **When** a customer's address was edited differently, **Then** they can resolve it.
2. **Given** an assistant, **When** a product's price was edited differently or stock is missing, **Then** they
   see both sides and "An admin needs to decide this", and no choices.
3. **Given** a conflict about a user, **When** an assistant uses the app, **Then** it is not in their popup,
   count, list, marks or history.
4. **Given** an assistant, **When** a decision they may not make is sent to the backend by any path, **Then** it
   is refused and nothing changes.
5. **Given** a received resolution made by a user who was not allowed to make it, **Then** it changes nothing on
   any device and the conflict stays open.

---

### User Story 5 - Resolutions from other devices (Priority: P1)

A conflict resolved on one device closes on the others. If two devices decided differently, nobody's decision is
lost and neither is applied twice.

**Why this priority**: otherwise people would resolve the same conflict again on each device, or undo each other.

**Independent Test**: resolve one conflict on two of three databases, in the same way and in different ways, and
exchange the changes in every order.

**Acceptance Scenarios**:

1. **Given** a conflict in the list, **When** its resolution arrives from another device, **Then** it leaves the
   list and the count.
2. **Given** that conflict open on screen, **When** its resolution arrives, **Then** the user is told who resolved
   it and how, and can't save their own choice.
3. **Given** two devices that resolved one conflict with the same choice and values, **When** they exchange
   changes, **Then** it closes once, and any stock correction or payment it added counts once.
4. **Given** two devices that resolved it differently, **When** they exchange changes, **Then** a new conflict
   shows both decisions, who made them, and what is applied now. Neither is applied twice.
5. **Given** an open shortage, **When** earlier changes arrive that explain the missing units, **Then** it closes
   by itself and the history on that device says so.
6. **Given** a shortage that was already resolved, **When** earlier changes show that it never existed, **Then**
   it appears as "Please check this decision again" with what the old decision changed and the
   current stock, and can be confirmed or corrected by entering the real count of each batch.
7. **Given** a resolution that took units from another batch, **When** a sale of those same units arrives from a
   device that hadn't seen it, **Then** that batch stops at 0 and a new shortage appears.
8. **Given** a shortage of 3 that was settled as handed over, **When** earlier changes show that only 1 unit was missing,
   **Then** it appears as "Please check this decision again", as in scenario 6.

---

### User Story 6 - History (Priority: P2)

Resolved conflicts show the type, the original sides, the choice, who decided, when, on which device, and what
changed.

**Why this priority**: the owner needs to know why a sale was reduced. The shop can resolve conflicts without it.

**Independent Test**: resolve one conflict of each type and compare its history entry with what was done.

**Acceptance Scenarios**:

1. **Given** a resolved conflict, **When** the user opens the second tab, **Then** the entry shows everything
   listed above, and still shows the original values after the records are edited or deleted.
2. **Given** a history entry, **Then** it can't be edited or deleted. A wrong decision is corrected through
   normal edits.
3. **Given** a sale, purchase or stock correction changed by a resolution, **When** the user opens it, **Then** it
   links to the history entry.
4. **Given** a password conflict that was resolved, **Then** its entry never shows a password in any form.

---

### User Story 7 - Sign-in with a held username (Priority: P2)

A user whose username is held is told clearly why they can't sign in. A user already signed in stays signed in.

**Why this priority**: it affects few people, but without it the user only sees that their password is wrong.

**Independent Test**: create the same username on two databases, merge them, and sign in as each user.

**Acceptance Scenarios**:

1. **Given** a user whose username is held, **When** they enter the username they chose and their own password,
   **Then** they are told that someone else uses this username and that an admin must choose a new one.
2. **Given** the same user, **When** the password is wrong, **Then** they see the normal wrong-password message.
3. **Given** the user who keeps the username, **When** they sign in, **Then** nothing is different for them.
4. **Given** a signed-in user, **When** their username becomes held, **Then** they stay signed in and can still
   unlock the app.
5. **Given** an admin gave that user a new username, **When** they sign in with it and their old password,
   **Then** they are signed in.

---

### Edge Cases

**Popup and list**

- Conflicts arrive while the app is locked or on the sign-in page: the popup waits until a user is in the app.
- Another dialog, such as an update notice or a question, is due at the same time: they are shown one after the
  other, and neither replaces the other.
- An assistant is signed in and all new conflicts are about users: no popup, count or mark.
- An assistant is signed in and all new conflicts need an admin: no popup, but the count and marks show them.
- A record is in several conflicts: it has one mark, which opens the list of its conflicts.
- A conflict's inventory was deleted: the conflict stays in the history with the inventory's name.
- A very long name or a large number is compared on a 360 px screen: it wraps and is never cut off.

**Stock**

- The missing units come from a deleted purchase or a lowered count, and no sale is linked: "Reduce or cancel a
  sale" is not offered, and "The goods were handed over" is worded for that cause. At least one choice is always
  available.
- Other batches together have fewer units than are missing: the user can take what they have and must cover the
  rest with another choice. If they have none, "Take from another batch" is shown as unavailable, with the reason.
- A cancelled sale had payments: they are removed with it, as in a normal delete (spec 10 FR-024). The confirmation
  shows the paid amount, and the history entry keeps it.
- A sale is reduced by more than the missing units: the extra units return to stock, and the preview shows this.
- The version of a sale or purchase the user wants to keep needs more stock than there is: the missing units are
  shown, and the user must settle them in the same dialog or pick another choice.
- A batch that was already negative before spec 10 is involved: no choice lowers it.

**Sides and values**

- Three or more devices edited the same field: every side is shown and can be kept.
- Someone edited the field normally after the conflict appeared: the dialog shows this value as the one applied
  now, together with the original sides.
- A user's role was edited differently: the dialog shows the lower access that applies now.
- The deleted user has sales or purchases: normal rules forbid deleting them, so only "keep" is available, with
  the reason. The user can sign in again after that.
- The entered phone number or username is also taken, or the entered value is invalid: the normal message is
  shown and nothing is saved.
- The record in an open dialog is deleted by a received change: the user is told, and can't save.

**Devices and roles**

- The admin resolving a conflict is demoted by a received change before saving: saving is refused.
- An admin resolved a conflict on one device while another device was demoting them: the resolution stands,
  because that admin was still one on the device where they decided.
- A change made without knowing about a resolution arrives later: the conflict opens again (spec 11) and is
  announced like a new one.

## Requirements *(mandatory)*

### Functional Requirements

**General**

- **FR-001**: The backend MUST provide the conflict, the choices allowed for this user, and the preview. The
  frontend MUST only display them and send the decision. It MUST NOT work out choices, stock or totals.
- **FR-002**: A resolution, its business changes, its stock and payment records, and its sync record MUST be saved
  in one transaction, or not at all.
- **FR-003**: The popup MUST have its own queue and MUST NOT use the yes/no confirm dialog. Two dialogs MUST never
  replace each other.
- **FR-004**: Every text MUST exist in English and Arabic, with correct plurals and right-to-left layout. Sides
  MUST be identified by device and user, never by left or right.
- **FR-005**: Every screen MUST work from 360 px wide to desktop, with keyboard and with a screen reader. Numbers
  MUST be entered with the app's calculator input. Dates and currency MUST use the app's formats, with the currency of
  the conflict's own inventory.
- **FR-006**: A conflict type this app version doesn't know MUST be listed with "Update the app to resolve this"
  and MUST never be hidden.
- **FR-007**: Resolving MUST refresh every affected screen, including the dashboard and reports.
- **FR-008**: Logs, error reports and diagnostics MUST never contain names, phone numbers, amounts or the values
  being compared.
- **FR-009**: The interface MUST NOT contain the words "merge", "sync log" or "movement" (or their Arabic
  equivalents), or any record, device or conflict ID.

**Noticing**

- **FR-010**: New conflicts that the user can resolve (FR-014) MUST be announced by one popup with their number, however many arrive together or while it
  waits. It MUST wait while a dialog or an unsaved form is open, or while the app is locked or signed out.
- **FR-011**: After "Later", the same conflicts MUST NOT bring the popup back until the next app start or sign-in.
  Unlocking the app is not a sign-in. New conflicts MUST bring it back.
- **FR-012**: The navigation MUST show the number of visible conflicts of all inventories while there are any, in
  every inventory and on phones as well as desktop.
- **FR-013**: Every record in a visible conflict MUST show a "Needs review" mark in its list and its details that
  opens the conflict. The mark MUST be different from spec 10's "needs attention" mark.
- **FR-014**: The count, list, marks and history MUST include only conflicts the signed-in user may see. The popup
  MUST include only those the user's role can resolve. Conflicts that need an app update (FR-006) are announced to
  admins only.
- **FR-015**: The Conflicts page and its navigation entry MUST appear only once this shop has, or has had, a
  conflict, or a received change that needs an app update (FR-006). A shop with one device MUST NOT see anything new (constitution, Principle II; spec 11 FR-080).

**Resolving**

- **FR-020**: Each type in the story 3 table MUST offer the choices listed there. Every conflict MUST always
  have at least one choice available to an admin, except when the app must be updated first (FR-006).
- **FR-020a**: The choices for a shortage MUST be combinable. The dialog MUST show how many units are still uncovered, and
  saving MUST be possible only when none are. The mix MUST be saved as one resolution. Units handed over or taken from another
  batch MUST NOT be more than the units that are missing.
- **FR-021**: The dialog MUST explain what happened, what is applied now, and what each choice will do. It MUST
  show every side, with who made the change, on which device and when.
- **FR-022**: No choice may be preselected or recommended by its position or style, and nothing may be resolved by
  a time limit.
- **FR-023**: Before saving, the user MUST see the resulting values, stock, totals and paid amounts of every
  record the choice changes.
- **FR-024**: Passwords MUST never be shown, sent to the interface or compared visibly. When two passwords were
  set, the choices are to keep the one set by a named user, on a named device, at a given time, or to set a new one.
- **FR-025**: Every choice MUST follow the same business rules as normal work, and MUST NOT take any batch below 0.
  A choice that normal rules forbid MUST be shown as unavailable, with the reason.
- **FR-026**: If a choice leads to a new problem, the user MUST settle it in the same dialog before saving.
- **FR-027**: If anything the dialog showed about the conflict changed while it was open, saving MUST be refused,
  the new situation MUST be shown, and the user MUST decide again.
- **FR-028**: Choices that cancel a sale, delete a record or remove a payment MUST ask for confirmation.
- **FR-029**: Closing the dialog without saving MUST change nothing. An unresolved conflict MUST NOT block any
  other work.

**Permissions**

- **FR-030**: Admins MUST be able to see and resolve every conflict.
- **FR-031**: Assistants MUST see every conflict except those about a user's record. They MUST be able to resolve
  edited-field and duplicate-phone conflicts of customers, providers and products, except product prices. For all
  other conflicts they MUST see "An admin needs to decide this" and no choices. Batches, sales, purchases and
  inventories are not included in "products".
- **FR-032**: A conflict between two decisions, or a decision to be checked again, MUST have the permissions of the
  original conflict.
- **FR-033**: The backend MUST enforce these rules for local resolutions, using the user's current role. It
  MUST also enforce them for received ones, using the role that user had in everything the deciding device knew at the
  time. It MUST NOT use what the receiving device happens to hold, so every device judges the same (spec 11 FR-051).
- **FR-034**: A received resolution that was not allowed MUST change no data, MUST leave the conflict open on every
  device, and MUST be noted in diagnostics without business data.

**Results that refine earlier specs**

- **FR-040**: "The goods were handed over" MUST close the shortage without changing the batch's current quantity
  or any sale. In spec 11, only undoing the change that was short closes a shortage.
  This adds a second way, through a resolution.
- **FR-041**: Cancelling or reducing **any** of the sales linked to a shortage MUST cover the missing units and
  close it, whichever sale was the one that was short. This refines spec 11 FR-033 for resolutions.
- **FR-042**: "Take from another batch" MUST change only which batch the units come from. The products, quantities,
  prices, totals and payments of the sales MUST stay the same.
- **FR-043**: "Remove a payment" MUST record an opposite entry linked to the conflict. The original payment stays
  visible in the payment history, marked as removed. Payments are never deleted (spec 10 FR-024).
- **FR-044**: Money recorded as returned MUST be a separate, clearly named entry in the payment history, linked to
  the conflict.
- **FR-045**: Two resolutions with the same choice and values MUST be treated as one, including any stock
  correction, payment or new sale version they contain. Their effect MUST count once. This is an exception to spec 11 FR-024,
  where two equal corrections made outside a resolution are still a conflict.
- **FR-046**: Different resolutions of one conflict MUST create a new conflict that shows both, who made them and
  what is applied now.
- **FR-047**: A resolved conflict MUST be checked again when it turns out never to have existed, or when a settled shortage
  turns out smaller than the units that were settled. It MUST then count as unresolved. Confirming or correcting
  it MUST be recorded and MUST reach every device.
- **FR-047a**: For a shortage to be checked again, the dialog MUST show what the old decision changed and the current
  stock of every batch it touched. Correcting MUST record a stock correction, linked to the conflict, for each batch
  whose entered count differs. It MUST NOT undo the old decision or bring back a cancelled or reduced sale, and the
  dialog MUST say so. For other types the user can confirm, and the dialog links to the records for normal edits.
- **FR-048**: When a resolution arrives for a conflict that is open on screen, the user MUST be told who resolved
  it and how.
- **FR-049**: Records MUST NOT move between inventories. Deleting an inventory through a resolution MUST delete
  everything in it, as a normal delete does, after a confirmation that says how many records will be deleted.
  Bringing back a deleted inventory MUST restore all its data as it was when it was deleted. The shop
  MUST always have at least one inventory.

**History**

- **FR-050**: Each resolved conflict MUST show its type, original sides, choice, who decided, when, on which
  device, and what changed. It MUST stay complete after its records or inventory are edited or deleted.
- **FR-051**: History MUST NOT be editable or deletable.
- **FR-052**: Sales, purchases and stock corrections changed by a resolution MUST link to its history entry.
- **FR-053**: A conflict that closed by itself MUST appear in the history of each device that had shown it, with
  its type, records, time and reason. Other devices never had it, so these entries may differ (spec 11 FR-034).

**Sign-in**

- **FR-060**: A user whose username is held, who enters the username they chose and their own password, MUST be
  told that someone else uses it and that an admin must choose a new one. This MUST appear only after the correct password.
- **FR-061**: A user who is signed in when their username becomes held MUST stay signed in and be able to unlock
  the app. This refines spec 11, which ends the session. A session MUST still end for a held delete or a password conflict.

**Release**

- **FR-070**: Release builds MUST include these screens but MUST still offer no way to exchange changes (spec 11
  FR-080).

### Key Entities

- **Conflict** (spec 11): its type, records, devices, users, sides and state.
- **Side**: a value or version, with who made it, on which device, and when.
- **Choice**: what the user can do, whether it is available, and if not, why.
- **Preview**: the result of a choice before it is saved.
- **Resolution** (spec 11): the recorded decision, now with its choice and with every business change it makes.
- **History entry**: a resolved conflict, or one that closed by itself on this device.
- **Stock correction and payment entry** (spec 10): may now be linked to the conflict that caused them.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Every conflict type in spec 11 can be created, seen and resolved with each of its choices in an
  automated test. None can only be postponed, except by role or an outdated app version.
- **SC-002**: After each choice, tests on 3 databases show identical data, stock, totals and history on all three
  once changes are exchanged in any order. Only entries for conflicts that closed by themselves may differ (FR-053).
- **SC-003**: Tests cover the same and different resolutions made on two devices, and a conflict that changes
  while it is open.
- **SC-004**: No test ends with a negative batch, or a sale or payment that disappeared without a
  recorded decision.
- **SC-005**: In a trial with at least 3 people who don't know the design, each resolves a shortage and an
  edited-field conflict correctly without help, in under 1 minute each.
- **SC-006**: The list opens in under 1 second with 500 conflicts on a mid-range Android phone.
- **SC-007**: For every type, a test tries each choice as an admin and as an assistant, both made on this device and
  received, and only the allowed ones have any effect.

## Assumptions

- Spec 11 is merged. Its conflict types, IDs and interim rules don't change here.
- **More types than described.** Spec 11 also detects two stock counts, two paid-amount corrections, edits that
  together break a rule, a paid amount below zero, and two different decisions. The original description gave no
  choices for these. The choices in the story 3 table follow the pattern of the similar types.
- **Device names.** Devices have no names until pairing (spec 13). Until then they are shown as "This device" and
  "Another device", with a number when there are several, always together with the user and time.
- **Assistants outside conflicts.** These limits apply to resolving. What assistants can do in normal forms
  doesn't change, so a normal edit by an assistant can still make a conflict close by itself, as in spec 11.
- **Identity.** Until spec 13, a received change can claim any user. FR-033 checks the claimed user's role; proving
  who made it belongs to spec 13.
- "Mid-range Android phone" is the device class defined in spec 11's plan.
- **For the plan.** Spec 11's internal resolve function can only choose field values today, and its change format
  version 1 is frozen. The plan must decide whether each choice, the links to conflicts and the permission check
  fit that version or need a new one.
- **Out of scope**: changing how conflicts are detected or what is applied meanwhile (spec 11); pairing,
  networking, and notifications while the app is closed (specs 13–14); resolving several conflicts with one click;
  automatic rules such as "always keep the newest"; merging duplicate customers or products into one record; moving records
  between inventories.
