# Contract: IPC, internal API and screens

All types are generated. Dates are ISO strings, converted to `Date` in `src/services/conflicts.ts`. Every command returns
`Result<T, AppError>`. `userId` is the signed-in user and must exist (`NOT_FOUND`), as for other commands.

## New commands

Each needs entries in `collect_commands!`, `build.rs` and **both** capability files.

| Command | Returns | Notes |
|---|---|---|
| `get_conflict_summary(userId)` | `ConflictSummary` | for the count, the popup and the page entry |
| `get_conflict_marks(userId)` | `ConflictMark[]` | all marks at once |
| `list_conflicts(userId, filter)` | `ConflictListItem[]` | unresolved and visible, in the order of story 2 |
| `get_conflict(userId, id)` | `ConflictDetails` | `NOT_FOUND` also when this user may not see it |
| `get_uncovered_units(userId, id, choice)` | `number` | reads only; for the shortage form |
| `preview_resolution(userId, id, token, choice)` | `ResolutionPreview` | changes nothing |
| `resolve_conflict(userId, id, token, choice)` | `HistoryDetails` | one transaction. `token` is the one from the preview |
| `list_conflict_history(userId, page, pageSize, filter)` | `{ items: HistoryItem[], total }` | newest first; decisions and notes together |
| `get_conflict_history(userId, entryId)` | `HistoryDetails` | |
| `get_record_history(userId, recordType, recordId)` | `HistoryItem[]` | links from a sale, purchase or batch (FR-052) |
| `unlock_session(userId, password)` | `SafeUser` | wrong password: the same error as `sign_in`. A held username doesn't stop it |

## Types

```ts
type ConflictSummary = {
  unresolved: number;          // visible to this user
  resolvableIds: string[];     // for "new since Later"; never shown
  updateNeeded: number;        // changes in a newer format, for every user; the popup uses it for admins only
  everHad: boolean;            // the page and its entry exist: a conflict now or earlier, or updateNeeded above 0
};
type ConflictMark = { recordType: string; recordId: string; conflictIds: string[] };
type ConflictFilter = { type: string | null; inventoryId: string | null };
type ConflictListItem = {
  id: string; type: string; field: string | null; state: 'open' | 'needs_review';
  title: string; inventoryId: string | null; inventoryName: string | null;
  makers: Maker[]; since: string; units: number | null; canResolve: boolean;
};
type Maker = { device: DeviceLabel; userName: string | null; at: string };
type DeviceLabel = { kind: 'this' | 'other'; number: number | null };  // number: only when there are several others

type ConflictDetails = ConflictListItem & {
  token: string; currency: CurrencyCode | null;
  sides: Side[];               // the one that applies now is marked
  records: RecordFigures[];    // current values, stock, totals, paid amounts
  choices: ChoiceOption[];     // empty when canResolve is false
  previous: HistoryDetails | null;   // for needs_review and two different decisions
};
type Side = Maker & {
  key: string; applied: boolean; deleted: boolean;
  value: SideValue | null;     // a password is { kind: 'hidden' }
  differs: string[];           // which parts differ, so the frontend compares nothing
  field: string | null;        // the field that value is, when it is one
  editLines: EditLine[] | null;  // when value has lines: what the edit form starts from
};
type EditLine = {
  productId: string; quantity: number; unitPrice: number;
  productionDate: string | null; expirationDate: string | null;  // of a purchase line, from its batch
};                             // the edit form converts these two, not the service
type ChoiceTarget = {
  recordType: string; id: string; title: string;
  amount: number | null;       // its stock, units or amount
  date: string | null; total: number | null;  // of a sale: when it was made, and its total after discount
  productionDate: string | null; expirationDate: string | null;  // of a batch
  reason: ErrorCode | null;    // why this one side cannot be kept; the other options stay choosable
};
type ChoiceOption = {
  kind: string; available: boolean; reason: ErrorCode | null;
  options: ChoiceTarget[];     // sides, batches with stock, sales with units, payments, users, inventories
  confirm: boolean;            // cancels, deletes or removes a payment (FR-028)
};
type ResolutionPreview = {
  token: string;
  changes: FigureChange[];     // record, field, before, after: values, stock, totals, paid amounts
  deletes: { recordType: string; count: number }[];
  removedPayments: number;     // paid amount that goes with cancelled sales
  problems: Problem[];         // Save is possible only when empty
};
type Problem = {
  code: 'EXTRA_MONEY' | 'MISSING_UNITS'; recordType: string; recordId: string; title: string; amount: number;
  sales: ChoiceTarget[];       // missing units: other sales to reduce or cancel, each with its units of the batch
  batches: ChoiceTarget[];     // missing units: other batches of the product with stock, as the choice leaves them
};                             // both empty for extra money
type LineInput = {             // a line of the `edit` choice
  productId: string;           // empty for a product that the line adds
  name?: string | null;        // that product's name, on a purchase line
  quantity: number; unitPrice: number; isExpirable?: boolean | null;
  productionDate?: string | null; expirationDate?: string | null;  // of a purchase line
};
```

`Choice` is a tagged union with the kinds and values of the [format contract](./resolution-format.md). A side is named by its
`key`. A new password is sent as text and hashed in Rust. A `write` never leaves Rust.

`HistoryItem` has the type, title, inventory name, choice kind, who, device, time, and `source`: `decision` or
`closed_by_itself`, and `used`. `HistoryDetails` adds the original sides, the choice's values, what changed (with the number of
entries left out), and the reason if it closed by itself. It also has `field` (of a conflict about one field), `currency` (of
the inventory's amounts), `deletes` (how many records of each kind went with a delete) and `alsoBy` (the `Maker`s who made the
same decision).

**Which decisions the history lists**, by `Decision.state`: `applied` as an entry; `same` not as an entry of its own, but named in
the details of the one that counts ("also decided by"); `held` as an entry with `used: false` and the text "Not used";
`not_allowed` never, because it changed nothing.

## Changed commands and types

| Item | Change |
|---|---|
| `sign_in` | can return `USERNAME_HELD`, only after the correct password (R12) |
| `SafeUser` | + `heldUsername: string \| null`. `signInBlocked` is no longer true for a held username alone |
| `get_batch_history` items | + `purpose`, + `conflictEntryId: string \| null` |
| payment history items | + `purpose`, + `conflictEntryId`, + `removed: boolean` |

`DataChanged` is unchanged. After `resolve_conflict` the frontend refreshes every query, as for that event.

## New error codes (en and ar)

| Code | When |
|---|---|
| `CONFLICT_CHANGED` | the token doesn't match. The dialog reads the conflict again and clears the choice |
| `CONFLICT_CLOSED` | it is no longer unresolved. The dialog shows who resolved it and how |
| `RESOLUTION_NOT_ALLOWED` | the user's role may not decide this |
| `CHOICE_NOT_AVAILABLE` | the choice isn't offered now, or its values are invalid |
| `CHOICE_INCOMPLETE` | units still uncovered, or a problem without an answer |
| `USERNAME_HELD` | sign-in, see above |

Normal rules keep their own codes, such as a phone or username already taken, or a customer with sales.

## Internal API

| Function | Module | Use |
|---|---|---|
| `commands` | `conflicts/` | thin IPC layer; the only code outside `sync/` that may resolve |
| `details`, `list`, `summary`, `marks`, `history` | `conflicts/view.rs`, `conflicts/history.rs` | read only |
| `options(conn, &Conflict, &Actor)` | `conflicts/choices.rs` | which choices, and why not |
| `apply(&LoggedTransaction, &Conflict, &Choice)` | `conflicts/effects.rs` | calls the normal write functions |
| `sync::resolve::run(conn, &Actor, id, token, Mode, effects)` | `sync/resolve.rs` | steps 1–6 of R6; `Mode` is `Preview` or `Save` |
| `sync::replay::permission::{class, role_at}` | `sync/replay/permission.rs` | R5; used locally and in replay |
| `*_in(&LoggedTransaction, …)` | `sales`, `purchases`, `customers`, `providers`, `products`, `inventories`, `users` | the inner part of each existing write function |
| `record_covering`, `remove_payment`, `return_payment` | `ledger/` | purposes and the conflict link |

Logs and diagnostics get codes, counts, device and number only (FR-008).

## Not exposed

No release command lists changes to send, sends, receives or exchanges anything (FR-070).

## Screens

| Part | File | Behaviour |
|---|---|---|
| Popup | `components/conflicts/conflict-notice.tsx` | R11. Text: the number, "Review now", "Later" |
| Dialog store | `store/dialogs.store.ts` | counts open dialogs and unsaved pages. Fed by `ui/dialog.tsx` |
| Later | `store/conflict-notice.store.ts` | in memory; cleared at sign-in |
| Entry and count | `sidenav.tsx`, `mobile-nav.tsx`, and on the phone's menu button | hidden until `everHad`; the badge has a spoken label |
| Page | `pages/conflicts.tsx`, route `/conflicts?tab=&type=&inventory=&record=` | tabs "To review" and "History" |
| Conflict | `components/conflicts/conflict-dialog.tsx` | sides → choice → Review → preview → Save. One form per choice kind in `components/conflicts/choices/` |
| Mark | `components/conflicts/review-mark.tsx` | an icon and text, not colour alone; a button that opens the conflict or its list |
| Edit forms | `sale-dialog.tsx`, `purchase-dialog.tsx` | their form part is split out, so it can return lines and discount instead of saving |
| Lock screen | `lock-screen.tsx` | `unlock_session` |

**Rules**

- Sides are a list with a heading each: two columns from `md`, otherwise one above the other. No text says left or right.
- Differences are marked by the `differs` list with an icon, bold text and a spoken label.
- No choice is preselected. All choices look the same. An unavailable one is shown with its reason.
- Save is disabled until a preview without problems is shown. Any change to the choice removes the preview.
- After choosing, the preview takes focus and is announced. Closing returns focus to the entry.
- A received change while the dialog is open reads the conflict again. If it is closed, the dialog says who resolved it and how. If it
  changed, the dialog says so and clears the choice.
- If the user may not resolve it, the dialog shows the sides and "An admin needs to decide this".
- Plurals use i18next's plural keys: `one` and `other` in English, all six forms in Arabic.
- A test checks the new texts for the words that FR-009 forbids, in both languages.
