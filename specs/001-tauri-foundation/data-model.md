# Data Model: Tauri Foundation (001)

The schema is **not changed** (FR-008). This file describes the existing tables this spec reads and
writes, the rules the backend enforces on them, and the files the app keeps next to the database. Date
formats are defined in [research.md R8](./research.md#r8-dates).

## Database file

| Item | Value |
|------|-------|
| Production path | `<config dir>/Inventory Management/app.db` (probe order and open risk: research R4) |
| Development path | `<repo root>/dev.db` |
| Connection settings | `foreign_keys=ON`, `busy_timeout=5000`, journal mode left as found (R3) |

### Sidecar files (same folder as the database)

| File | Created when | Deleted |
|------|--------------|---------|
| `app.db.adopted` | Adoption launch (after the backup), or a fresh install right after the file is created | Never by the app |
| `app.db.backup-adoption-YYYYMMDD-HHMMSS-mmm` | Adoption launch, before any write | Never by the app |
| `app.db.backup-premigration-YYYYMMDD-HHMMSS-mmm` | Non-adoption launch with ≥1 pending migration, before any write | All but the newest 3 are deleted after each new one |
| `inventory-management.log` (+ `.log.1`) | First startup error/warning, a runtime `DATABASE`/`INTERNAL` error, or journal mode on each successful startup | Rotated at 1 MB. Falls back to the app log folder, then the temp folder, if this folder is not writable (research R7) |

### Startup state machine

```text
             ┌───────────── single-instance check ─────────────┐
             │ another instance running → focus it, exit 0     │
             └─────────────────────────────────────────────────┘
                                   │
          splash window shown; setup starts the startup worker thread (research R13)
                                   │
                         resolve database path (R4)
                                   │
            ┌──────────── file exists? ────────────┐
            no                                      yes
            │                                       │
   create file, open (CREATE),            open (no CREATE), busy_timeout 5 s
   write marker at once
            │                                       │ fail → DB_OPEN_FAILED / DB_BUSY
            │                         read-only: _applied_migrations, recovery-rule condition,
            │                                   pending list
            │                                       │
            │                   marker absent? ── yes → adoption backup ── fail → DB_BACKUP_FAILED
            │                          │ no
            │                   pending > 0? ── yes → pre-migration backup + retention ── fail → DB_BACKUP_FAILED
            │                          │ no
            └──────────────┬───────────┘
                           │
      CREATE TABLE IF NOT EXISTS "_applied_migrations"; recovery rule (own statement)
                           │
      apply each pending migration atomically (R1) ── fail → DB_MIGRATION_FAILED
                           │
      write marker if absent → register Db state → build main window →
      page load finished → show main, close splash
```

Every failure path writes the log entry, hides the splash (research R13), shows the bilingual error box with the
code and the log path that was actually written (from the worker thread), and exits with code 1. It never creates or replaces a database file
(FR-007, FR-007a).

## `_applied_migrations` (bookkeeping, shared with the current app)

| Column | Type | Rules |
|--------|------|-------|
| `name` | TEXT PK | The migration folder name, e.g. `20260528001455_multi_inventory` |

- Created with `CREATE TABLE IF NOT EXISTS` if missing.
- A row is inserted in the same transaction as the migration it records (R1).
- Unknown names (from newer builds) are left alone and never undone.
- The recovery rule may delete exactly the two named records (FR-005).

## Embedded migration set

The 14 folders of the current app's `prisma/migrations/`, copied **verbatim** into
`src-tauri/migrations/<name>/migration.sql`:

```text
20251113111102_init                     20260528001455_multi_inventory
20251121175922_structure                20260528003620_fix_cascade_chain
20251129221238_product_batch            20260602215541_product_unit_price
20251226201229_transaction_pay_due_date 20260628000000_optional_batch_dates
20260124164421_purchase_sale_price      20260629000001_purchase_discount
20260124193809_purchase_date            20260731000000_add_product_is_expirable
20260527004038_user_roles               20260812000000_optional_unique_phone
```

They are applied in byte-wise name order. A test compares each file's SHA-256 with a checksum list
taken from the current app. It also asserts that no file contains transaction-control statements
(`BEGIN`, `COMMIT`, `END`, `ROLLBACK`) or triggers, because the runner wraps each file in its own
transaction (research R1). All 14 files pass this check today.

## User

Existing table `"User"`.

| Column | Type | Rules |
|--------|------|-------|
| `id` | TEXT PK | v4 UUID, lowercase, generated on create |
| `firstname` | TEXT NOT NULL | Stored as given (validation stays in the frontend forms, as today) |
| `lastname` | TEXT NOT NULL | Stored as given |
| `username` | TEXT NOT NULL UNIQUE | Uniqueness is the SQLite unique index (case-sensitive, as today). A violation → `USERNAME_TAKEN` |
| `password` | TEXT NOT NULL | bcrypt hash, cost 10. **Never** selected into any response type |
| `role` | TEXT NOT NULL DEFAULT `'admin'` | `admin` or `assistant`. If omitted on create, the column default applies (parity with Prisma omitting `undefined`) |
| `createdAt` | DATETIME NOT NULL | Set explicitly on insert |
| `updatedAt` | DATETIME NOT NULL | Set explicitly on every insert and update |

Relations: referenced by `Purchase.userId` and `Sale.userId` with `ON DELETE RESTRICT` (verified in
the latest migrations). A user who recorded any purchase or sale cannot be deleted (research R17).

**Response shape `SafeUser`**: all columns except `password`.

**Rules**

- **Create**: hash the password, insert, return `SafeUser`.
- **Update** (partial):
  - Only `firstname`, `lastname`, `username`, `role` and `password` can change.
  - An empty or missing `password` keeps the stored hash.
  - The last-admin check runs only when `role` is given and is not `admin`, and the target is
    currently `admin`: if the number of admins is ≤ 1 → `LAST_ADMIN_DEMOTE`, and nothing changes.
  - A missing id → `NOT_FOUND`.
- **Delete**: if the target is `admin` and the number of admins is ≤ 1 → `LAST_ADMIN_DELETE`. A
  missing id → `NOT_FOUND`. A foreign-key failure (the user has purchases or sales) →
  `USER_HAS_RECORDS`, and nothing changes. Returns the deleted `SafeUser`.
- **Atomicity**: the check and the change it guards run in one `BEGIN IMMEDIATE` transaction (FR-018).
- **Sign-in**: look up by exact username. Exactly one bcrypt verification happens whether or not the
  user exists (dummy hash, R10). Returns `SafeUser` or `null`. It is never an error for bad
  credentials.

## Inventory

Existing table `"Inventory"`.

| Column | Type | Rules |
|--------|------|-------|
| `id` | TEXT PK | v4 UUID on create; the seeded `default` row keeps its id |
| `name` | TEXT NOT NULL | Stored as given |
| `createdAt` | DATETIME NOT NULL | Set explicitly on insert; may be `YYYY-MM-DD HH:MM:SS` in existing rows |
| `updatedAt` | DATETIME NOT NULL | Set explicitly on insert and rename |

Relations: `Product`, `Customer`, `Provider`, `Purchase` and `Sale` reference it with `ON DELETE
CASCADE`. Their children (`ProductBatch`, `PurchaseItem`, `SaleItem`) cascade in turn as the schema
defines.

**Rules**

- **List**: `ORDER BY "createdAt" ASC` (SQL text ordering, same as Prisma).
- **Get by id**: the row, or `null`.
- **Count**: integer.
- **Rename**: a missing id → `NOT_FOUND`.
- **Delete**: in one `BEGIN IMMEDIATE` transaction, count inventories; if ≤ 1 → `LAST_INVENTORY`;
  otherwise delete the inventory's `Sale` rows, then its `Purchase` rows (their items cascade), then
  the inventory row, whose cascades remove the rest. Sales and purchases go first because they
  restrict the deletion of their customers and providers (FR-020, D16). A missing id (with count > 1) →
  `NOT_FOUND`.
- **Default inventory**: when none exists, the frontend router creates "المخزن الرئيسي" and selects
  the oldest inventory when the remembered one is gone. That logic stays in the frontend (FR-022).

## Session (frontend only, unchanged)

The zustand stores `user` (`currentUser`: `SafeUser` without timestamps) and `inventory`
(`activeInventoryId`) are persisted in `localStorage` exactly as today. Logout clears both. The backend
keeps no session state (research R16).

## AppError

A serializable error returned by every command. The full list and their meanings are in
[contracts/ipc-commands.md](./contracts/ipc-commands.md#error-codes).

| Field | Type | Notes |
|-------|------|-------|
| `code` | string enum | Stable, machine-readable |
| `detail` | string \| null | For logs only. The adapter never shows it. It is always null for `DATABASE` and `INTERNAL`, so raw SQL text cannot leak |
