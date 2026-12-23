# Contract: IPC changes and internal API

## Changed commands

`userId` is required and must name an existing user (`NOT_FOUND`), as in spec 010.

| Command | Change |
|---|---|
| `create_user` | + `userId: string \| null`; null only while no user exists, otherwise `NOT_FOUND` |
| `update_user`, `delete_user` | + `userId` |
| `create_inventory` | + `userId`, + `currency: CurrencyCode \| null` (null → EGP) |
| `update_inventory` | + `userId`; `name` and `currency` both optional |
| `delete_inventory` | + `userId` |
| `create/update/delete_customer`, `create/update/delete_provider` | + `userId` |
| `sign_in` | can return `SIGN_IN_BLOCKED` |
| `User` results (`SafeUser`) | + `signInBlocked: boolean`, true while an open conflict stops this user from signing in. An open session of such a user ends |
| `create_user`, `update_user` | refuse a role other than `admin` and `assistant`. An update may keep another role that old data holds |
| product, sale and purchase create and update | refuse a price below 0. An update may keep one already stored: a product's own price, or a line with the same product and price |
| `get_batch_history` | `change` is what applied of each movement, and the order is the agreed order |
| `Inventory` result | + `currency: CurrencyCode \| null` |

## New command

`adopt_device_currency(currency: CurrencyCode) -> void`. Fills empty currencies once after an upgrade; does nothing
afterwards (R12). It needs entries in `collect_commands!`, `build.rs` and **both** capability files.

## New event

`DataChanged { records: { type, id }[] }`. An empty list means "everything".

## New error codes (en and ar)

| Code | When |
|---|---|
| `SIGN_IN_BLOCKED` | a conflict about this user is open. The text says to ask an admin and does not mention sync |
| `CHANGE_TOO_LARGE` | one save above 4 MiB |
| `INVALID_ROLE` | `create_user` or `update_user` with an unknown role |
| `PRICE_BELOW_ZERO` | a new price below 0 |

## Not exposed

No command lists, sends, receives, merges or resolves anything (FR-080).

## Internal API (`src-tauri/src/sync/`)

| Function | Use |
|---|---|
| `LoggedTransaction::begin(conn, &Actor)`, `.commit()` | the only way to write business data |
| `summary(conn)`, `missing_for(conn, &Summary)` | FR-015 |
| `receive(conn, bytes) -> ReceiveReport` | one change set, one transaction |
| `rebuild_all(conn)` | after an update, and as the test oracle |
| `conflicts(conn, filter)`, `conflict(conn, id)` | for spec 12; passwords replaced by a marker |
| `resolve(conn, &Actor, conflict_id, Resolution)` | tests now, spec 12 later |

`ReceiveReport`: counts of applied, known, waiting, needs-update and rejected changes, the changed records, and
`updateNeeded`.
