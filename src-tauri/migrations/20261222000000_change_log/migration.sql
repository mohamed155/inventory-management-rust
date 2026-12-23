-- Spec 011: change log, merging and conflict detection (data-model.md; research R1, R3, R5, R8, R11, R12).
-- Tauri-only migration: it creates the append-only triggers on Change (research R8).
-- It also creates the capture triggers, which refuse unlogged writes (R1), and replaces five spec 010 triggers.
-- Singleton tables use id = 1 so that their one-row rule is enforced by the database.

-- Changed table: currency per inventory (R12). Empty for existing inventories until the handover.
ALTER TABLE "Inventory" ADD COLUMN "currency" TEXT CHECK ("currency" IN ('EGP', 'USD', 'EUR', 'SAR', 'AED', 'GBP'));

-- Shared tables (included in backups).

CREATE TABLE "Device" (
    "localId" INTEGER NOT NULL PRIMARY KEY,
    "deviceId" TEXT NOT NULL,
    CONSTRAINT "Device_deviceId_key" UNIQUE ("deviceId")
);

CREATE TABLE "Change" (
    "id" INTEGER NOT NULL PRIMARY KEY,
    "device" INTEGER NOT NULL,
    "seq" INTEGER NOT NULL,
    "clockMs" INTEGER NOT NULL,
    "counter" INTEGER NOT NULL,
    "formatVersion" INTEGER NOT NULL,
    "appVersion" TEXT NOT NULL,
    "userId" TEXT,
    "userName" TEXT,
    "recordedAt" DATETIME NOT NULL,
    -- Before "payload", so reading them does not walk the payload's overflow pages.
    "status" TEXT NOT NULL CHECK ("status" IN ('waiting', 'ready', 'needs_update', 'rejected')),
    -- Whether the uncompressed payload holds the text "resolve" (no default: every insert must say).
    "resolves" INTEGER NOT NULL CHECK ("resolves" IN (0, 1)),
    -- The change's JSON bytes, zlib-compressed (T090). Exchanged uncompressed.
    "payload" BLOB NOT NULL,
    CONSTRAINT "Change_device_seq_key" UNIQUE ("device", "seq"),
    CONSTRAINT "Change_device_fkey" FOREIGN KEY ("device") REFERENCES "Device" ("localId") ON DELETE RESTRICT ON UPDATE CASCADE
);
CREATE INDEX "Change_clockMs_counter_idx" ON "Change"("clockMs", "counter");
-- Every commit searches for the changes that need an update.
CREATE INDEX "Change_needs_update_idx" ON "Change"("device", "seq") WHERE "status" = 'needs_update';
-- A replay of part of the log first searches for a resolution.
CREATE INDEX "Change_resolves_idx" ON "Change"("id") WHERE "resolves" = 1 AND "status" = 'ready';
-- Every received set searches for the changes that wait.
CREATE INDEX "Change_waiting_idx" ON "Change"("device", "seq") WHERE "status" = 'waiting';

CREATE TABLE "ChangeTouch" (
    "recordType" TEXT NOT NULL,
    "recordId" TEXT NOT NULL,
    "device" INTEGER NOT NULL,
    "seq" INTEGER NOT NULL,
    "role" TEXT NOT NULL CHECK ("role" IN ('write', 'child', 'refer')),
    CONSTRAINT "ChangeTouch_pkey" PRIMARY KEY ("recordType", "recordId", "device", "seq", "role")
) WITHOUT ROWID;

CREATE TABLE "SyncDataset" (
    "id" INTEGER NOT NULL PRIMARY KEY CHECK ("id" = 1),
    "datasetId" TEXT
);

CREATE TABLE "BatchBaseline" (
    "batchId" TEXT NOT NULL PRIMARY KEY,
    "quantity" INTEGER NOT NULL
);

CREATE TABLE "PaidRemainder" (
    "recordId" TEXT NOT NULL PRIMARY KEY,
    "amount" REAL NOT NULL
);

CREATE TABLE "AppliedAmount" (
    "recordId" TEXT NOT NULL PRIMARY KEY,
    "applied" INTEGER NOT NULL,
    "held" INTEGER NOT NULL
);

CREATE TABLE "FieldHead" (
    "recordId" TEXT NOT NULL,
    "field" TEXT NOT NULL,
    "device" INTEGER NOT NULL,
    "seq" INTEGER NOT NULL,
    CONSTRAINT "FieldHead_pkey" PRIMARY KEY ("recordId", "field")
);

CREATE TABLE "Conflict" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "type" TEXT NOT NULL CHECK ("type" IN ('field', 'edit_delete', 'items', 'count_correction', 'paid_correction', 'duplicate_username', 'duplicate_phone', 'last_admin', 'last_inventory', 'payment_range', 'add_delete', 'combined_rule', 'shortage', 'resolution')),
    "scopeId" TEXT NOT NULL,
    "field" TEXT,
    "state" TEXT NOT NULL CHECK ("state" IN ('open', 'resolved', 'needs_review')),
    "units" INTEGER
);

CREATE TABLE "ConflictPart" (
    "conflictId" TEXT NOT NULL,
    "device" INTEGER NOT NULL,
    "seq" INTEGER NOT NULL,
    "role" TEXT NOT NULL CHECK ("role" IN ('applied', 'held', 'involved')),
    "recordType" TEXT NOT NULL,
    "recordId" TEXT NOT NULL,
    CONSTRAINT "ConflictPart_pkey" PRIMARY KEY ("conflictId", "device", "seq", "role", "recordType", "recordId"),
    CONSTRAINT "ConflictPart_conflictId_fkey" FOREIGN KEY ("conflictId") REFERENCES "Conflict" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);
-- A save asks, for each record it touches, whether a conflict names it.
CREATE INDEX "Conflict_scopeId_idx" ON "Conflict"("scopeId");
CREATE INDEX "ConflictPart_recordId_idx" ON "ConflictPart"("recordId");

CREATE TABLE "SignInBlock" (
    "userId" TEXT NOT NULL PRIMARY KEY,
    "reason" TEXT NOT NULL CHECK ("reason" IN ('delete_held', 'password_conflict', 'username_held'))
);

-- Local-only tables (not in backup counts, not compared; research R11).

CREATE TABLE "DeviceSelf" (
    "id" INTEGER NOT NULL PRIMARY KEY CHECK ("id" = 1),
    "device" INTEGER NOT NULL,
    "lastSeq" INTEGER NOT NULL
);

CREATE TABLE "SyncState" (
    "id" INTEGER NOT NULL PRIMARY KEY CHECK ("id" = 1),
    "mode" TEXT NOT NULL DEFAULT 'none' CHECK ("mode" IN ('none', 'local', 'apply')),
    "currentChange" INTEGER,
    "currencyPending" INTEGER NOT NULL DEFAULT 0 CHECK ("currencyPending" IN (0, 1))
);
-- The starting-changes step sets currencyPending on an upgraded database (R12). A new install has nothing to hand over.
INSERT INTO "SyncState" ("id", "mode", "currentChange", "currencyPending") VALUES (1, 'none', NULL, 0);

CREATE TABLE "PendingOp" (
    "n" INTEGER NOT NULL PRIMARY KEY,
    "changeId" INTEGER NOT NULL,
    "tableName" TEXT NOT NULL,
    "rowId" TEXT NOT NULL,
    "op" TEXT NOT NULL CHECK ("op" IN ('insert', 'update', 'delete')),
    "columns" TEXT,
    CONSTRAINT "PendingOp_changeId_fkey" FOREIGN KEY ("changeId") REFERENCES "Change" ("id") ON DELETE RESTRICT ON UPDATE CASCADE DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE "ConflictNote" (
    "conflictId" TEXT NOT NULL,
    "note" TEXT NOT NULL,
    "createdAt" DATETIME NOT NULL
);

CREATE TABLE "SyncDiagnostic" (
    "createdAt" DATETIME NOT NULL,
    "code" TEXT NOT NULL,
    "device" INTEGER,
    "seq" INTEGER
);

-- Append-only log (data-model.md "Triggers"): a change is never updated except its status, and never deleted.
CREATE TRIGGER "change_no_delete" BEFORE DELETE ON "Change"
BEGIN
    SELECT RAISE(ABORT, 'IMMUTABLE');
END;

CREATE TRIGGER "change_no_update" BEFORE UPDATE OF "id", "device", "seq", "clockMs", "counter", "formatVersion", "appVersion", "userId", "userName", "recordedAt", "resolves", "payload" ON "Change"
BEGIN
    SELECT RAISE(ABORT, 'IMMUTABLE');
END;

-- INSERT OR REPLACE deletes the row it replaces without firing change_no_delete, so it is refused here.
CREATE TRIGGER "change_no_replace" BEFORE INSERT ON "Change"
WHEN EXISTS (SELECT 1 FROM "Change" WHERE "id" = NEW."id") OR EXISTS (SELECT 1 FROM "Change" WHERE "device" = NEW."device" AND "seq" = NEW."seq")
BEGIN
    SELECT RAISE(ABORT, 'IMMUTABLE');
END;

-- Spec 011 research R7: the sub-cent remainder of each old paid amount is stored once, here, instead of being
-- derived again from the stored amount on every payment. Only nonzero remainders get a row.
INSERT INTO "PaidRemainder" ("recordId", "amount")
SELECT "id", "paidAmount" - round("paidAmount" * 100) / 100.0 FROM "Sale"
WHERE "paidAmount" <> round("paidAmount" * 100) / 100.0
UNION ALL
SELECT "id", "paidAmount" - round("paidAmount" * 100) / 100.0 FROM "Purchase"
WHERE "paidAmount" <> round("paidAmount" * 100) / 100.0;

-- Spec 011 (data-model.md "Triggers"): the spec 010 triggers below are replaced, not edited in their
-- original migration. Mode 'apply' is silent for them; the other spec 010 triggers stay as they were.
DROP TRIGGER IF EXISTS "stock_movement_apply";
DROP TRIGGER IF EXISTS "payment_apply_sale";
DROP TRIGGER IF EXISTS "payment_apply_purchase";
DROP TRIGGER IF EXISTS "product_batch_not_negative_insert";
DROP TRIGGER IF EXISTS "product_batch_not_negative_update";

-- A movement moves the batch by its applied amount (AppliedAmount) when that differs from its change.
CREATE TRIGGER "stock_movement_apply" AFTER INSERT ON "StockMovement"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    UPDATE "ProductBatch" SET "quantity" = "quantity" + COALESCE((SELECT "applied" FROM "AppliedAmount" WHERE "recordId" = NEW."id"), NEW."change") WHERE "id" = NEW."batchId";
END;

-- A paid amount is the applied payments in cents plus the stored sub-cent remainder, never incremented.
CREATE TRIGGER "payment_apply_sale" AFTER INSERT ON "Payment" WHEN NEW."saleId" IS NOT NULL AND (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    UPDATE "Sale" SET "paidAmount" = (SELECT COALESCE(SUM(COALESCE(a."applied", p."amountCents")), 0) FROM "Payment" p LEFT JOIN "AppliedAmount" a ON a."recordId" = p."id" WHERE p."saleId" = NEW."saleId") / 100.0
        + COALESCE((SELECT r."amount" FROM "PaidRemainder" r WHERE r."recordId" = NEW."saleId"), 0)
    WHERE "id" = NEW."saleId";
END;

CREATE TRIGGER "payment_apply_purchase" AFTER INSERT ON "Payment" WHEN NEW."purchaseId" IS NOT NULL AND (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    UPDATE "Purchase" SET "paidAmount" = (SELECT COALESCE(SUM(COALESCE(a."applied", p."amountCents")), 0) FROM "Payment" p LEFT JOIN "AppliedAmount" a ON a."recordId" = p."id" WHERE p."purchaseId" = NEW."purchaseId") / 100.0
        + COALESCE((SELECT r."amount" FROM "PaidRemainder" r WHERE r."recordId" = NEW."purchaseId"), 0)
    WHERE "id" = NEW."purchaseId";
END;

-- No batch is inserted below zero, except a batch in mode 'apply' whose matching negative baseline is being
-- restored (research R6: a new device may receive a batch that is at -2).
CREATE TRIGGER "product_batch_not_negative_insert" BEFORE INSERT ON "ProductBatch"
WHEN NEW."quantity" < 0 AND NOT ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS 'apply' AND EXISTS (SELECT 1 FROM "BatchBaseline" WHERE "batchId" = NEW."id" AND "quantity" = NEW."quantity"))
BEGIN
    SELECT RAISE(ABORT, 'NEGATIVE_STOCK');
END;

-- No batch is lowered below zero, except by replay: a batch whose baseline is negative may be written at
-- any value from that baseline up, also one below the value it holds now (constitution 2.1.0).
CREATE TRIGGER "product_batch_not_negative_update" BEFORE UPDATE OF "quantity" ON "ProductBatch"
WHEN NEW."quantity" < 0 AND NEW."quantity" < OLD."quantity" AND NOT ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS 'apply' AND EXISTS (SELECT 1 FROM "BatchBaseline" WHERE "batchId" = NEW."id" AND "quantity" < 0 AND NEW."quantity" >= "quantity"))
BEGIN
    SELECT RAISE(ABORT, 'NEGATIVE_STOCK');
END;

-- Capture triggers (spec 011 research R1; data-model.md "Triggers"). Each write to one of the 12 business tables
-- records one PendingOp row in mode 'local', with the reserved change id. Mode 'apply' records nothing. Any other
-- mode, 'none' included, refuses the write with UNLOGGED_WRITE. Derived columns (ProductBatch.quantity,
-- Sale.paidAmount, Purchase.paidAmount) are never recorded, so a logged update that changes only them logs
-- nothing. Update rows list only the columns whose value really changed (IS NOT).
--
-- The triggers also fire while migrations run: a later migration that writes business rows must handle the mode.

CREATE TRIGGER "capture_User_insert" AFTER INSERT ON "User"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'User', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_User_update" AFTER UPDATE ON "User"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."firstname" IS NOT NEW."firstname" OR OLD."lastname" IS NOT NEW."lastname" OR OLD."username" IS NOT NEW."username" OR OLD."password" IS NOT NEW."password" OR OLD."role" IS NOT NEW."role" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."updatedAt" IS NOT NEW."updatedAt")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'User', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."firstname" IS NOT NEW."firstname" THEN '"firstname",' ELSE '' END || CASE WHEN OLD."lastname" IS NOT NEW."lastname" THEN '"lastname",' ELSE '' END || CASE WHEN OLD."username" IS NOT NEW."username" THEN '"username",' ELSE '' END || CASE WHEN OLD."password" IS NOT NEW."password" THEN '"password",' ELSE '' END || CASE WHEN OLD."role" IS NOT NEW."role" THEN '"role",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."updatedAt" IS NOT NEW."updatedAt" THEN '"updatedAt",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_User_delete" AFTER DELETE ON "User"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'User', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_Inventory_insert" AFTER INSERT ON "Inventory"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Inventory', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_Inventory_update" AFTER UPDATE ON "Inventory"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."name" IS NOT NEW."name" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."updatedAt" IS NOT NEW."updatedAt" OR OLD."currency" IS NOT NEW."currency")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Inventory', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."name" IS NOT NEW."name" THEN '"name",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."updatedAt" IS NOT NEW."updatedAt" THEN '"updatedAt",' ELSE '' END || CASE WHEN OLD."currency" IS NOT NEW."currency" THEN '"currency",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_Inventory_delete" AFTER DELETE ON "Inventory"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Inventory', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_Customer_insert" AFTER INSERT ON "Customer"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Customer', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_Customer_update" AFTER UPDATE ON "Customer"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."firstname" IS NOT NEW."firstname" OR OLD."lastname" IS NOT NEW."lastname" OR OLD."phone" IS NOT NEW."phone" OR OLD."address" IS NOT NEW."address" OR OLD."inventoryId" IS NOT NEW."inventoryId" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."updatedAt" IS NOT NEW."updatedAt")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Customer', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."firstname" IS NOT NEW."firstname" THEN '"firstname",' ELSE '' END || CASE WHEN OLD."lastname" IS NOT NEW."lastname" THEN '"lastname",' ELSE '' END || CASE WHEN OLD."phone" IS NOT NEW."phone" THEN '"phone",' ELSE '' END || CASE WHEN OLD."address" IS NOT NEW."address" THEN '"address",' ELSE '' END || CASE WHEN OLD."inventoryId" IS NOT NEW."inventoryId" THEN '"inventoryId",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."updatedAt" IS NOT NEW."updatedAt" THEN '"updatedAt",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_Customer_delete" AFTER DELETE ON "Customer"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Customer', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_Provider_insert" AFTER INSERT ON "Provider"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Provider', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_Provider_update" AFTER UPDATE ON "Provider"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."name" IS NOT NEW."name" OR OLD."phone" IS NOT NEW."phone" OR OLD."address" IS NOT NEW."address" OR OLD."inventoryId" IS NOT NEW."inventoryId" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."updatedAt" IS NOT NEW."updatedAt")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Provider', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."name" IS NOT NEW."name" THEN '"name",' ELSE '' END || CASE WHEN OLD."phone" IS NOT NEW."phone" THEN '"phone",' ELSE '' END || CASE WHEN OLD."address" IS NOT NEW."address" THEN '"address",' ELSE '' END || CASE WHEN OLD."inventoryId" IS NOT NEW."inventoryId" THEN '"inventoryId",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."updatedAt" IS NOT NEW."updatedAt" THEN '"updatedAt",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_Provider_delete" AFTER DELETE ON "Provider"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Provider', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_Product_insert" AFTER INSERT ON "Product"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Product', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_Product_update" AFTER UPDATE ON "Product"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."name" IS NOT NEW."name" OR OLD."description" IS NOT NEW."description" OR OLD."unitPrice" IS NOT NEW."unitPrice" OR OLD."inventoryId" IS NOT NEW."inventoryId" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."updatedAt" IS NOT NEW."updatedAt" OR OLD."isExpirable" IS NOT NEW."isExpirable")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Product', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."name" IS NOT NEW."name" THEN '"name",' ELSE '' END || CASE WHEN OLD."description" IS NOT NEW."description" THEN '"description",' ELSE '' END || CASE WHEN OLD."unitPrice" IS NOT NEW."unitPrice" THEN '"unitPrice",' ELSE '' END || CASE WHEN OLD."inventoryId" IS NOT NEW."inventoryId" THEN '"inventoryId",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."updatedAt" IS NOT NEW."updatedAt" THEN '"updatedAt",' ELSE '' END || CASE WHEN OLD."isExpirable" IS NOT NEW."isExpirable" THEN '"isExpirable",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_Product_delete" AFTER DELETE ON "Product"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Product', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_ProductBatch_insert" AFTER INSERT ON "ProductBatch"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'ProductBatch', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_ProductBatch_update" AFTER UPDATE ON "ProductBatch"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."productId" IS NOT NEW."productId" OR OLD."productionDate" IS NOT NEW."productionDate" OR OLD."expirationDate" IS NOT NEW."expirationDate" OR OLD."createdAt" IS NOT NEW."createdAt")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'ProductBatch', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."productId" IS NOT NEW."productId" THEN '"productId",' ELSE '' END || CASE WHEN OLD."productionDate" IS NOT NEW."productionDate" THEN '"productionDate",' ELSE '' END || CASE WHEN OLD."expirationDate" IS NOT NEW."expirationDate" THEN '"expirationDate",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_ProductBatch_delete" AFTER DELETE ON "ProductBatch"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'ProductBatch', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_Purchase_insert" AFTER INSERT ON "Purchase"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Purchase', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_Purchase_update" AFTER UPDATE ON "Purchase"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."userId" IS NOT NEW."userId" OR OLD."providerId" IS NOT NEW."providerId" OR OLD."inventoryId" IS NOT NEW."inventoryId" OR OLD."date" IS NOT NEW."date" OR OLD."payDueDate" IS NOT NEW."payDueDate" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."updatedAt" IS NOT NEW."updatedAt" OR OLD."discount" IS NOT NEW."discount")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Purchase', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."userId" IS NOT NEW."userId" THEN '"userId",' ELSE '' END || CASE WHEN OLD."providerId" IS NOT NEW."providerId" THEN '"providerId",' ELSE '' END || CASE WHEN OLD."inventoryId" IS NOT NEW."inventoryId" THEN '"inventoryId",' ELSE '' END || CASE WHEN OLD."date" IS NOT NEW."date" THEN '"date",' ELSE '' END || CASE WHEN OLD."payDueDate" IS NOT NEW."payDueDate" THEN '"payDueDate",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."updatedAt" IS NOT NEW."updatedAt" THEN '"updatedAt",' ELSE '' END || CASE WHEN OLD."discount" IS NOT NEW."discount" THEN '"discount",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_Purchase_delete" AFTER DELETE ON "Purchase"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Purchase', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_PurchaseItem_insert" AFTER INSERT ON "PurchaseItem"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'PurchaseItem', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_PurchaseItem_update" AFTER UPDATE ON "PurchaseItem"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."purchaseId" IS NOT NEW."purchaseId" OR OLD."productId" IS NOT NEW."productId" OR OLD."batchId" IS NOT NEW."batchId" OR OLD."quantity" IS NOT NEW."quantity" OR OLD."unitPrice" IS NOT NEW."unitPrice")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'PurchaseItem', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."purchaseId" IS NOT NEW."purchaseId" THEN '"purchaseId",' ELSE '' END || CASE WHEN OLD."productId" IS NOT NEW."productId" THEN '"productId",' ELSE '' END || CASE WHEN OLD."batchId" IS NOT NEW."batchId" THEN '"batchId",' ELSE '' END || CASE WHEN OLD."quantity" IS NOT NEW."quantity" THEN '"quantity",' ELSE '' END || CASE WHEN OLD."unitPrice" IS NOT NEW."unitPrice" THEN '"unitPrice",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_PurchaseItem_delete" AFTER DELETE ON "PurchaseItem"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'PurchaseItem', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_Sale_insert" AFTER INSERT ON "Sale"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Sale', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_Sale_update" AFTER UPDATE ON "Sale"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."userId" IS NOT NEW."userId" OR OLD."customerId" IS NOT NEW."customerId" OR OLD."inventoryId" IS NOT NEW."inventoryId" OR OLD."date" IS NOT NEW."date" OR OLD."payDueDate" IS NOT NEW."payDueDate" OR OLD."discount" IS NOT NEW."discount" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."updatedAt" IS NOT NEW."updatedAt")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Sale', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."userId" IS NOT NEW."userId" THEN '"userId",' ELSE '' END || CASE WHEN OLD."customerId" IS NOT NEW."customerId" THEN '"customerId",' ELSE '' END || CASE WHEN OLD."inventoryId" IS NOT NEW."inventoryId" THEN '"inventoryId",' ELSE '' END || CASE WHEN OLD."date" IS NOT NEW."date" THEN '"date",' ELSE '' END || CASE WHEN OLD."payDueDate" IS NOT NEW."payDueDate" THEN '"payDueDate",' ELSE '' END || CASE WHEN OLD."discount" IS NOT NEW."discount" THEN '"discount",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."updatedAt" IS NOT NEW."updatedAt" THEN '"updatedAt",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_Sale_delete" AFTER DELETE ON "Sale"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Sale', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_SaleItem_insert" AFTER INSERT ON "SaleItem"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'SaleItem', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_SaleItem_update" AFTER UPDATE ON "SaleItem"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."saleId" IS NOT NEW."saleId" OR OLD."productId" IS NOT NEW."productId" OR OLD."batchId" IS NOT NEW."batchId" OR OLD."quantity" IS NOT NEW."quantity" OR OLD."unitPrice" IS NOT NEW."unitPrice")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'SaleItem', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."saleId" IS NOT NEW."saleId" THEN '"saleId",' ELSE '' END || CASE WHEN OLD."productId" IS NOT NEW."productId" THEN '"productId",' ELSE '' END || CASE WHEN OLD."batchId" IS NOT NEW."batchId" THEN '"batchId",' ELSE '' END || CASE WHEN OLD."quantity" IS NOT NEW."quantity" THEN '"quantity",' ELSE '' END || CASE WHEN OLD."unitPrice" IS NOT NEW."unitPrice" THEN '"unitPrice",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_SaleItem_delete" AFTER DELETE ON "SaleItem"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'SaleItem', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_StockMovement_insert" AFTER INSERT ON "StockMovement"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'StockMovement', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_StockMovement_update" AFTER UPDATE ON "StockMovement"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."batchId" IS NOT NEW."batchId" OR OLD."change" IS NOT NEW."change" OR OLD."type" IS NOT NEW."type" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."userId" IS NOT NEW."userId" OR OLD."userName" IS NOT NEW."userName" OR OLD."note" IS NOT NEW."note" OR OLD."saleId" IS NOT NEW."saleId" OR OLD."purchaseId" IS NOT NEW."purchaseId" OR OLD."reference" IS NOT NEW."reference" OR OLD."beforeUpgrade" IS NOT NEW."beforeUpgrade")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'StockMovement', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."batchId" IS NOT NEW."batchId" THEN '"batchId",' ELSE '' END || CASE WHEN OLD."change" IS NOT NEW."change" THEN '"change",' ELSE '' END || CASE WHEN OLD."type" IS NOT NEW."type" THEN '"type",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."userId" IS NOT NEW."userId" THEN '"userId",' ELSE '' END || CASE WHEN OLD."userName" IS NOT NEW."userName" THEN '"userName",' ELSE '' END || CASE WHEN OLD."note" IS NOT NEW."note" THEN '"note",' ELSE '' END || CASE WHEN OLD."saleId" IS NOT NEW."saleId" THEN '"saleId",' ELSE '' END || CASE WHEN OLD."purchaseId" IS NOT NEW."purchaseId" THEN '"purchaseId",' ELSE '' END || CASE WHEN OLD."reference" IS NOT NEW."reference" THEN '"reference",' ELSE '' END || CASE WHEN OLD."beforeUpgrade" IS NOT NEW."beforeUpgrade" THEN '"beforeUpgrade",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_StockMovement_delete" AFTER DELETE ON "StockMovement"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'StockMovement', OLD."id", 'delete', NULL);
END;

CREATE TRIGGER "capture_Payment_insert" AFTER INSERT ON "Payment"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Payment', NEW."id", 'insert', NULL);
END;

CREATE TRIGGER "capture_Payment_update" AFTER UPDATE ON "Payment"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply' AND ((SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local' OR OLD."saleId" IS NOT NEW."saleId" OR OLD."purchaseId" IS NOT NEW."purchaseId" OR OLD."amountCents" IS NOT NEW."amountCents" OR OLD."kind" IS NOT NEW."kind" OR OLD."createdAt" IS NOT NEW."createdAt" OR OLD."userId" IS NOT NEW."userId" OR OLD."userName" IS NOT NEW."userName")
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Payment', NEW."id", 'update',
        '[' || rtrim(CASE WHEN OLD."saleId" IS NOT NEW."saleId" THEN '"saleId",' ELSE '' END || CASE WHEN OLD."purchaseId" IS NOT NEW."purchaseId" THEN '"purchaseId",' ELSE '' END || CASE WHEN OLD."amountCents" IS NOT NEW."amountCents" THEN '"amountCents",' ELSE '' END || CASE WHEN OLD."kind" IS NOT NEW."kind" THEN '"kind",' ELSE '' END || CASE WHEN OLD."createdAt" IS NOT NEW."createdAt" THEN '"createdAt",' ELSE '' END || CASE WHEN OLD."userId" IS NOT NEW."userId" THEN '"userId",' ELSE '' END || CASE WHEN OLD."userName" IS NOT NEW."userName" THEN '"userName",' ELSE '' END, ',') || ']');
END;

CREATE TRIGGER "capture_Payment_delete" AFTER DELETE ON "Payment"
WHEN (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'apply'
BEGIN
    SELECT RAISE(ABORT, 'UNLOGGED_WRITE') WHERE (SELECT "mode" FROM "SyncState" WHERE "id" = 1) IS NOT 'local';
    INSERT INTO "PendingOp" ("changeId", "tableName", "rowId", "op", "columns")
    VALUES ((SELECT "currentChange" FROM "SyncState" WHERE "id" = 1), 'Payment', OLD."id", 'delete', NULL);
END;

