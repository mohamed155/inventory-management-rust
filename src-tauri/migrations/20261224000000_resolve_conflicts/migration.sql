-- Spec 012: conflict popup and list (data-model.md). Tauri-only migration: it adds columns and two
-- tables, rebuilds no table and changes no business row, so spec 11's triggers stay as they are.
-- All new columns and tables are filled by replay or on the device.

ALTER TABLE "StockMovement" ADD COLUMN "conflictId" TEXT;
ALTER TABLE "StockMovement" ADD COLUMN "purpose" TEXT CHECK ("purpose" IN ('handed_over', 'other_batch', 'recount'));

ALTER TABLE "Payment" ADD COLUMN "conflictId" TEXT;
ALTER TABLE "Payment" ADD COLUMN "purpose" TEXT CHECK ("purpose" IN ('removed', 'returned'));
ALTER TABLE "Payment" ADD COLUMN "removesId" TEXT;

ALTER TABLE "Conflict" ADD COLUMN "recordType" TEXT NOT NULL DEFAULT '';
ALTER TABLE "Conflict" ADD COLUMN "inventoryId" TEXT;
ALTER TABLE "Conflict" ADD COLUMN "fork" TEXT NOT NULL DEFAULT '';
ALTER TABLE "Conflict" ADD COLUMN "originalId" TEXT;
ALTER TABLE "Conflict" ADD COLUMN "originalType" TEXT;
ALTER TABLE "Conflict" ADD COLUMN "originalField" TEXT;
ALTER TABLE "Conflict" ADD COLUMN "sinceMs" INTEGER NOT NULL DEFAULT 0;

ALTER TABLE "SignInBlock" ADD COLUMN "claimed" TEXT;

ALTER TABLE "ConflictNote" ADD COLUMN "type" TEXT;
ALTER TABLE "ConflictNote" ADD COLUMN "field" TEXT;
ALTER TABLE "ConflictNote" ADD COLUMN "recordType" TEXT;
ALTER TABLE "ConflictNote" ADD COLUMN "recordId" TEXT;
ALTER TABLE "ConflictNote" ADD COLUMN "inventoryId" TEXT;
ALTER TABLE "ConflictNote" ADD COLUMN "label" TEXT;
ALTER TABLE "ConflictNote" ADD COLUMN "inventoryName" TEXT;
ALTER TABLE "ConflictNote" ADD COLUMN "reason" TEXT CHECK ("reason" IN ('record_deleted', 'changed_here', 'changes_received'));

-- Shared (included in backups): one row per resolution in the log, written only by replay. A version 1
-- resolution does not name its conflict's type or record, so those columns may be null.
CREATE TABLE "Decision" (
    "device" INTEGER NOT NULL,
    "seq" INTEGER NOT NULL,
    "conflictId" TEXT NOT NULL,
    "round" INTEGER NOT NULL,
    "decisionKey" TEXT,
    "type" TEXT,
    "field" TEXT,
    "recordType" TEXT,
    "recordId" TEXT,
    "inventoryId" TEXT,
    "choice" TEXT NOT NULL,
    "state" TEXT NOT NULL CHECK ("state" IN ('applied', 'same', 'held', 'not_allowed')),
    CONSTRAINT "Decision_pkey" PRIMARY KEY ("device", "seq")
);
CREATE INDEX "Decision_conflictId_idx" ON "Decision"("conflictId");

-- Local only (not in backup counts, not compared): stored results of the "would it still exist" check.
CREATE TABLE "ReviewCheck" (
    "device" INTEGER NOT NULL,
    "seq" INTEGER NOT NULL,
    "basis" TEXT NOT NULL,
    "stillExists" INTEGER NOT NULL CHECK ("stillExists" IN (0, 1)),
    CONSTRAINT "ReviewCheck_pkey" PRIMARY KEY ("device", "seq")
);
