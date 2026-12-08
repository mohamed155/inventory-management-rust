# Contract: Backend Adapter and Tauri Commands (001)

This is the public contract between the React frontend and the Rust backend for this spec.

- **Frontend side**: `src/lib/backend.ts` exports `backend`, an object with the method names and
  signatures of the old `window.electronAPI` (FR-027). Services and the two shell components call only
  `backend`.
- **Backend side**: Tauri commands, each returning `Result<T, AppError>` (FR-028). Their TypeScript
  types and wrappers are generated into `src/lib/bindings.ts` (FR-030). That file is never edited by
  hand.

Conventions:

- Command names are snake_case. The adapter maps the camelCase method to the command.
- **Return shape**: every data method keeps its old signature and resolves with
  `IpcResponse<T> = { success: true, data: T }` on success. In the tables below, "Ok result" means `T`.
  Services keep `.then(unwrap)`. On failure the adapter **rejects** with
  `BackendError { code, message }` (`message` = the en/ar text for `code`). It never resolves
  `{ success: false }`.
- Date fields cross as ISO-8601 strings (`…Z`). The user and inventory services turn them into `Date`
  after unwrapping (FR-029).

## Shapes

```ts
type Role = 'admin' | 'assistant';            // stored as text; unknown values passed through as string

type SafeUser = {
  id: string; firstname: string; lastname: string; username: string;
  role: string; createdAt: string; updatedAt: string;   // ISO strings on the wire
};

type NewUser = {                              // createUser input (UserModel today)
  firstname: string; lastname: string; username: string; password: string;
  role?: string | null;                       // omitted → column default 'admin'
};

type UserUpdate = {                           // updateUser input; every field optional
  firstname?: string; lastname?: string; username?: string;
  role?: string; password?: string;           // '' or missing → keep current password
};

type Inventory = { id: string; name: string; createdAt: string; updatedAt: string };

type AppError = { code: ErrorCode; detail: string | null };
```

## Users and auth

| Adapter method (unchanged signature) | Command | Ok result | Error codes |
|--------------------------------------|---------|-----------|-------------|
| `signIn(username, password)` | `sign_in` | `SafeUser \| null` (null = bad credentials, same timing either way) | `DATABASE` |
| `getUsersCount()` | `get_users_count` | `number` | `DATABASE` |
| `getUsers()` | `get_users` | `SafeUser[]` (unordered, as today) | `DATABASE` |
| `getUserById(id)` | `get_user_by_id` | `SafeUser \| null` | `DATABASE` |
| `getUserByUsername(username)` | `get_user_by_username` | `SafeUser \| null` | `DATABASE` |
| `createUser(user: NewUser)` | `create_user` | `SafeUser` | `USERNAME_TAKEN`, `DATABASE` |
| `updateUser(id, data: UserUpdate)` | `update_user` | `SafeUser` | `USERNAME_TAKEN`, `LAST_ADMIN_DEMOTE`, `NOT_FOUND`, `DATABASE` |
| `deleteUser(id)` | `delete_user` | `SafeUser` | `LAST_ADMIN_DELETE`, `USER_HAS_RECORDS`, `NOT_FOUND`, `DATABASE` |

## Inventories

| Adapter method | Command | Ok result | Error codes |
|----------------|---------|-----------|-------------|
| `getAllInventories()` | `get_all_inventories` | `Inventory[]`, oldest first | `DATABASE` |
| `getInventoryById(id)` | `get_inventory_by_id` | `Inventory \| null` | `DATABASE` |
| `getInventoriesCount()` | `get_inventories_count` | `number` | `DATABASE` |
| `createInventory(name)` | `create_inventory` | `Inventory` | `DATABASE` |
| `updateInventory(id, name)` | `update_inventory` | `Inventory` | `NOT_FOUND`, `DATABASE` |
| `deleteInventory(id)` | `delete_inventory` | `void` | `LAST_INVENTORY`, `NOT_FOUND`, `DATABASE` |

## Window and platform

| Adapter method | Implementation | Result |
|----------------|----------------|--------|
| `platform()` | command `platform` | `'win32' \| 'darwin' \| 'linux'` |
| `isMaximized()` | command `is_maximized` | `boolean` |
| `onWindowMaximized(cb)` | listens to event `window-maximized` (payload `boolean`), emitted only when the state changes | `void` |
| `minimizeWindow()` | Tauri window API `minimize()` | `void` |
| `maximizeWindow()` | Tauri window API `maximize()` | `void` |
| `restoreWindow()` | command `restore_window`: un-maximize if maximized, else un-minimize | `void` |
| `closeWindow()` | Tauri window API `close()` → app exits | `void` |
| `setWindowTitle(title)` | **New** (not in the old bridge; FR-024a). Tauri window API `setTitle(title)`. Called only from `src/i18n/i18n.ts` | `void` |

## Updates (no-ops in this spec, FR-026)

| Adapter method | Behavior |
|----------------|----------|
| `onUpdateAvailable(cb)` | Stores nothing, never calls `cb` |
| `onUpdateDownloaded(cb)` | Stores nothing, never calls `cb` |
| `downloadUpdate()` | Returns immediately |
| `installUpdate()` | Returns immediately |

## Out-of-scope methods (FR-032)

Every other method of the old bridge (customers, providers, products, product batches, purchases,
sales, dashboard) exists on `backend` with its old signature and returns a promise rejected with
`BackendError('NOT_IMPLEMENTED')`. The adapter never calls the backend for these. A test lists the old
bridge's method names (from the current app's `preload.ts`) and checks that each one exists on
`backend`.

## Error codes

| Code | Raised by | User-facing key (en → ar) |
|------|-----------|---------------------------|
| `USERNAME_TAKEN` | create/update user when the username unique index fails | "Username is already taken, please use another username" (existing key) |
| `LAST_ADMIN_DEMOTE` | update user | "Cannot remove the last admin" (existing key) |
| `LAST_ADMIN_DELETE` | delete user | "Cannot delete the last admin" (existing key) |
| `LAST_INVENTORY` | delete inventory | "Cannot delete the last inventory" (existing key) |
| `USER_HAS_RECORDS` | delete user when a purchase or sale references them (`ON DELETE RESTRICT`) | "Cannot delete a user who has purchases or sales" (new key) |
| `NOT_FOUND` | update/delete of a missing id | "Record not found" (new key) |
| `NOT_IMPLEMENTED` | adapter, out-of-scope methods | "This feature is not available yet" (new key) |
| `DB_BUSY` | any command whose lock wait exceeds 5 s | "The database is busy, please try again" (new key) |
| `DATABASE` | any other SQLite error (detail never sent; full detail written to the log file) | "Something went wrong, please try again" (new key) |
| `INTERNAL` | unexpected errors such as a poisoned lock or a task join failure (detail never sent; written to the log file) | same as `DATABASE` |

The window title adds one more new key, "Inventory Management System" (ar: "نظام إدارة المخزون"), so there are 6 new keys in total. All new keys MUST be added to both `en.ts` and `ar.ts`. The existing key-coverage test enforces it.

### Startup error codes (native dialog only; never sent over IPC)

| Code | English text | Arabic text |
|------|--------------|-------------|
| `DB_OPEN_FAILED` | The app could not open its database. Your data has not been changed. | تعذر على التطبيق فتح قاعدة البيانات. لم يتم تغيير بياناتك. |
| `DB_BUSY` | The database is being used by another program. Close it and try again. Your data has not been changed. | قاعدة البيانات مستخدمة من برنامج آخر. أغلقه وحاول مرة أخرى. لم يتم تغيير بياناتك. |
| `DB_BACKUP_FAILED` | The app could not make a backup of your database, so it did not continue. Check free disk space. Your data has not been changed. | تعذر على التطبيق إنشاء نسخة احتياطية من قاعدة البيانات، لذلك لم يكمل. تحقق من المساحة المتاحة. لم يتم تغيير بياناتك. |
| `DB_MIGRATION_FAILED` | The app could not update its database. Your data has not been changed. | تعذر على التطبيق تحديث قاعدة البيانات. لم يتم تغيير بياناتك. |

The dialog body is the English text, a blank line, the Arabic text, a blank line, `Code: <CODE>`, and
`Log: <path of the log file actually written>`. The path follows the fallback order in research R7. If
no log could be written, the last line is `Log could not be written`.
