-- Spec 010: stock movements and payment records (Tauri-only migration, research R8).
-- Order inside this file: tables and indexes (this block) -> upgrade backfill (T040) -> triggers last.
-- The triggers are created after the backfill so that filling the tables never fires them.

CREATE TABLE "StockMovement" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "batchId" TEXT NOT NULL,
    "change" INTEGER NOT NULL CHECK ("change" <> 0),
    "type" TEXT NOT NULL CHECK ("type" IN ('starting_quantity', 'purchase_received', 'purchase_edited', 'purchase_deleted', 'sale', 'sale_edited', 'sale_deleted', 'stock_correction', 'opening_balance')),
    "createdAt" DATETIME NOT NULL,
    "userId" TEXT,
    "userName" TEXT,
    "note" TEXT,
    "saleId" TEXT,
    "purchaseId" TEXT,
    "reference" TEXT,
    "beforeUpgrade" INTEGER NOT NULL DEFAULT 0,
    CONSTRAINT "StockMovement_batchId_fkey" FOREIGN KEY ("batchId") REFERENCES "ProductBatch" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CHECK (NOT ("saleId" IS NOT NULL AND "purchaseId" IS NOT NULL))
);
CREATE INDEX "StockMovement_batchId_createdAt_idx" ON "StockMovement"("batchId", "createdAt");
CREATE INDEX "StockMovement_saleId_idx" ON "StockMovement"("saleId");
CREATE INDEX "StockMovement_purchaseId_idx" ON "StockMovement"("purchaseId");

CREATE TABLE "Payment" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "saleId" TEXT,
    "purchaseId" TEXT,
    "amountCents" INTEGER NOT NULL CHECK ("amountCents" <> 0),
    "kind" TEXT NOT NULL CHECK ("kind" IN ('payment', 'correction', 'before_upgrade')),
    "createdAt" DATETIME NOT NULL,
    "userId" TEXT,
    "userName" TEXT,
    CONSTRAINT "Payment_saleId_fkey" FOREIGN KEY ("saleId") REFERENCES "Sale" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "Payment_purchaseId_fkey" FOREIGN KEY ("purchaseId") REFERENCES "Purchase" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CHECK (("saleId" IS NULL) <> ("purchaseId" IS NULL)),
    CHECK ("kind" <> 'payment' OR "amountCents" > 0)
);
CREATE INDEX "Payment_saleId_idx" ON "Payment"("saleId");
CREATE INDEX "Payment_purchaseId_idx" ON "Payment"("purchaseId");

CREATE TABLE "DataIssue" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "inventoryId" TEXT NOT NULL,
    "kind" TEXT NOT NULL CHECK ("kind" IN ('negative_stock', 'paid_out_of_range', 'rounded', 'mismatch')),
    "batchId" TEXT,
    "saleId" TEXT,
    "purchaseId" TEXT,
    "detail" TEXT,
    "detectedAt" DATETIME NOT NULL,
    "resolvedAt" DATETIME,
    "resolvedBy" TEXT,
    CONSTRAINT "DataIssue_inventoryId_fkey" FOREIGN KEY ("inventoryId") REFERENCES "Inventory" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "DataIssue_batchId_fkey" FOREIGN KEY ("batchId") REFERENCES "ProductBatch" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "DataIssue_saleId_fkey" FOREIGN KEY ("saleId") REFERENCES "Sale" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "DataIssue_purchaseId_fkey" FOREIGN KEY ("purchaseId") REFERENCES "Purchase" ("id") ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT "DataIssue_resolvedBy_fkey" FOREIGN KEY ("resolvedBy") REFERENCES "User" ("id") ON DELETE SET NULL ON UPDATE CASCADE,
    CHECK ((("batchId" IS NOT NULL) + ("saleId" IS NOT NULL) + ("purchaseId" IS NOT NULL)) = 1)
);
CREATE INDEX "DataIssue_inventoryId_resolvedAt_idx" ON "DataIssue"("inventoryId", "resolvedAt");
CREATE UNIQUE INDEX "DataIssue_open_kind_record_key" ON "DataIssue"("kind", COALESCE("batchId", "saleId", "purchaseId")) WHERE "resolvedAt" IS NULL;

-- Upgrade backfill (data-model.md "Upgrade backfill"; research R7 and R8). No trigger exists yet,
-- so these inserts cannot change ProductBatch.quantity or Sale/Purchase.paidAmount.
-- Every id is a random version 4 UUID. Every date is the text form the app writes: UTC, with
-- milliseconds. Every insert joins to the rows it refers to, so no foreign key can dangle.

-- 1. Purchase lines: one receipt each, dated with the purchase.
INSERT INTO "StockMovement" ("id", "batchId", "change", "type", "createdAt", "userId", "userName", "note", "saleId", "purchaseId", "reference", "beforeUpgrade")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       pi."batchId", pi."quantity", 'purchase_received',
       COALESCE(strftime('%Y-%m-%dT%H:%M:%f+00:00', CASE typeof(pu."date") WHEN 'integer' THEN pu."date" / 86400000.0 + 2440587.5 ELSE julianday(pu."date") END), CAST(pu."date" AS TEXT)),
       pu."userId", u."username", NULL, NULL, pu."id",
       substr(COALESCE(strftime('%Y-%m-%dT%H:%M:%f+00:00', CASE typeof(pu."date") WHEN 'integer' THEN pu."date" / 86400000.0 + 2440587.5 ELSE julianday(pu."date") END), CAST(pu."date" AS TEXT)), 1, 10)
           || ' · ' || trim(COALESCE(pr."name", '')) || ' · #' || substr(pu."id", 1, 8),
       1
FROM "PurchaseItem" pi
JOIN "Purchase" pu ON pu."id" = pi."purchaseId"
JOIN "ProductBatch" b ON b."id" = pi."batchId"
LEFT JOIN "User" u ON u."id" = pu."userId"
LEFT JOIN "Provider" pr ON pr."id" = pu."providerId"
WHERE pi."quantity" <> 0;

-- 2. Sale lines: one sale movement each, dated with the sale.
INSERT INTO "StockMovement" ("id", "batchId", "change", "type", "createdAt", "userId", "userName", "note", "saleId", "purchaseId", "reference", "beforeUpgrade")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       si."batchId", -si."quantity", 'sale',
       COALESCE(strftime('%Y-%m-%dT%H:%M:%f+00:00', CASE typeof(s."date") WHEN 'integer' THEN s."date" / 86400000.0 + 2440587.5 ELSE julianday(s."date") END), CAST(s."date" AS TEXT)),
       s."userId", u."username", NULL, s."id", NULL,
       substr(COALESCE(strftime('%Y-%m-%dT%H:%M:%f+00:00', CASE typeof(s."date") WHEN 'integer' THEN s."date" / 86400000.0 + 2440587.5 ELSE julianday(s."date") END), CAST(s."date" AS TEXT)), 1, 10)
           || ' · ' || trim(COALESCE(c."firstname", '') || ' ' || COALESCE(c."lastname", '')) || ' · #' || substr(s."id", 1, 8),
       1
FROM "SaleItem" si
JOIN "Sale" s ON s."id" = si."saleId"
JOIN "ProductBatch" b ON b."id" = si."batchId"
LEFT JOIN "User" u ON u."id" = s."userId"
LEFT JOIN "Customer" c ON c."id" = s."customerId"
WHERE si."quantity" <> 0;

-- 3. Opening balance per batch: what its quantity holds beyond the movements above, dated with the
-- batch and without a user. The subquery reads StockMovement, which this statement inserts into;
-- SQLite evaluates the SELECT into a temporary table first, so every batch sees the same sums.
INSERT INTO "StockMovement" ("id", "batchId", "change", "type", "createdAt", "userId", "userName", "note", "saleId", "purchaseId", "reference", "beforeUpgrade")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       b."id",
       b."quantity" - COALESCE((SELECT SUM(m."change") FROM "StockMovement" m WHERE m."batchId" = b."id"), 0),
       'opening_balance',
       COALESCE(strftime('%Y-%m-%dT%H:%M:%f+00:00', CASE typeof(b."createdAt") WHEN 'integer' THEN b."createdAt" / 86400000.0 + 2440587.5 ELSE julianday(b."createdAt") END), CAST(b."createdAt" AS TEXT)),
       NULL, NULL, NULL, NULL, NULL, NULL, 1
FROM "ProductBatch" b
WHERE b."quantity" - COALESCE((SELECT SUM(m."change") FROM "StockMovement" m WHERE m."batchId" = b."id"), 0) <> 0;

-- 4. Paid amounts, in cents, as one payment each. Sale.paidAmount and Purchase.paidAmount are not
-- changed: the sub-cent remainder stays in them (research R7). The cents use the invariant's own
-- expression, so the invariant holds from the start.
INSERT INTO "Payment" ("id", "saleId", "purchaseId", "amountCents", "kind", "createdAt", "userId", "userName")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       s."id", NULL, CAST(ROUND(s."paidAmount" * 100) AS INTEGER), 'before_upgrade',
       COALESCE(strftime('%Y-%m-%dT%H:%M:%f+00:00', CASE typeof(s."date") WHEN 'integer' THEN s."date" / 86400000.0 + 2440587.5 ELSE julianday(s."date") END), CAST(s."date" AS TEXT)),
       s."userId", u."username"
FROM "Sale" s
LEFT JOIN "User" u ON u."id" = s."userId"
WHERE CAST(ROUND(s."paidAmount" * 100) AS INTEGER) <> 0;

INSERT INTO "Payment" ("id", "saleId", "purchaseId", "amountCents", "kind", "createdAt", "userId", "userName")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       NULL, pu."id", CAST(ROUND(pu."paidAmount" * 100) AS INTEGER), 'before_upgrade',
       COALESCE(strftime('%Y-%m-%dT%H:%M:%f+00:00', CASE typeof(pu."date") WHEN 'integer' THEN pu."date" / 86400000.0 + 2440587.5 ELSE julianday(pu."date") END), CAST(pu."date" AS TEXT)),
       pu."userId", u."username"
FROM "Purchase" pu
LEFT JOIN "User" u ON u."id" = pu."userId"
WHERE CAST(ROUND(pu."paidAmount" * 100) AS INTEGER) <> 0;

-- 5. Issues to review, detected now. Nothing they describe is changed by the upgrade.
-- negative_stock: a batch below zero (kept, not sellable, listed).
INSERT INTO "DataIssue" ("id", "inventoryId", "kind", "batchId", "saleId", "purchaseId", "detail", "detectedAt", "resolvedAt", "resolvedBy")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       p."inventoryId", 'negative_stock', b."id", NULL, NULL, NULL,
       strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now'), NULL, NULL
FROM "ProductBatch" b
JOIN "Product" p ON p."id" = b."productId"
JOIN "Inventory" i ON i."id" = p."inventoryId"
WHERE b."quantity" < 0;

-- paid_out_of_range for sales: paid below zero, or more than the total plus the 0.005 tolerance.
INSERT INTO "DataIssue" ("id", "inventoryId", "kind", "batchId", "saleId", "purchaseId", "detail", "detectedAt", "resolvedAt", "resolvedBy")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       s."inventoryId", 'paid_out_of_range', NULL, s."id", NULL, NULL,
       strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now'), NULL, NULL
FROM "Sale" s
JOIN "Inventory" i ON i."id" = s."inventoryId"
LEFT JOIN (SELECT "saleId", SUM("quantity" * "unitPrice") AS "gross" FROM "SaleItem" GROUP BY "saleId") a ON a."saleId" = s."id"
WHERE s."paidAmount" < 0 OR s."paidAmount" > (COALESCE(a."gross", 0) - s."discount") + 0.005;

-- paid_out_of_range for purchases: the same rule, with the purchase total (items less discount).
INSERT INTO "DataIssue" ("id", "inventoryId", "kind", "batchId", "saleId", "purchaseId", "detail", "detectedAt", "resolvedAt", "resolvedBy")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       pu."inventoryId", 'paid_out_of_range', NULL, NULL, pu."id", NULL,
       strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now'), NULL, NULL
FROM "Purchase" pu
JOIN "Inventory" i ON i."id" = pu."inventoryId"
LEFT JOIN (SELECT "purchaseId", SUM("unitPrice" * "quantity") AS "totalCost" FROM "PurchaseItem" GROUP BY "purchaseId") a ON a."purchaseId" = pu."id"
WHERE pu."paidAmount" < 0 OR pu."paidAmount" > (COALESCE(a."totalCost", 0) - pu."discount") + 0.005;

-- rounded: a paid amount with a sub-cent remainder. The tolerance is the one to_cents uses, so float
-- noise such as 0.1 + 0.2 is not flagged. The detail keeps the exact stored amount.
INSERT INTO "DataIssue" ("id", "inventoryId", "kind", "batchId", "saleId", "purchaseId", "detail", "detectedAt", "resolvedAt", "resolvedBy")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       s."inventoryId", 'rounded', NULL, s."id", NULL, CAST(s."paidAmount" AS TEXT),
       strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now'), NULL, NULL
FROM "Sale" s
JOIN "Inventory" i ON i."id" = s."inventoryId"
WHERE ABS(s."paidAmount" * 100 - ROUND(s."paidAmount" * 100)) > MAX(ABS(s."paidAmount" * 100) * 1e-13, 1e-9);

INSERT INTO "DataIssue" ("id", "inventoryId", "kind", "batchId", "saleId", "purchaseId", "detail", "detectedAt", "resolvedAt", "resolvedBy")
SELECT lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))),
       pu."inventoryId", 'rounded', NULL, NULL, pu."id", CAST(pu."paidAmount" AS TEXT),
       strftime('%Y-%m-%dT%H:%M:%f+00:00', 'now'), NULL, NULL
FROM "Purchase" pu
JOIN "Inventory" i ON i."id" = pu."inventoryId"
WHERE ABS(pu."paidAmount" * 100 - ROUND(pu."paidAmount" * 100)) > MAX(ABS(pu."paidAmount" * 100) * 1e-13, 1e-9);

-- Triggers, created last (research R3-R6). They put the ledger rules in the database, so every
-- writer, present or future, is held to them. The copies they keep (ProductBatch.quantity,
-- Sale/Purchase.paidAmount) are written only by these triggers after the upgrade.

-- StockMovement is append-only. Inserting a movement moves the batch quantity by its change.
CREATE TRIGGER "stock_movement_apply" AFTER INSERT ON "StockMovement"
BEGIN
    UPDATE "ProductBatch" SET "quantity" = "quantity" + NEW."change" WHERE "id" = NEW."batchId";
END;

CREATE TRIGGER "stock_movement_no_update" BEFORE UPDATE ON "StockMovement"
BEGIN
    SELECT RAISE(ABORT, 'IMMUTABLE');
END;

-- A movement leaves only with its batch (the cascade); while the batch exists it is refused.
CREATE TRIGGER "stock_movement_no_delete" BEFORE DELETE ON "StockMovement"
WHEN EXISTS (SELECT 1 FROM "ProductBatch" WHERE "id" = OLD."batchId")
BEGIN
    SELECT RAISE(ABORT, 'IMMUTABLE');
END;

-- Payment is append-only. A paid amount is recomputed from the cents, never incremented, and the
-- sub-cent remainder stored before the upgrade is kept (research R7).
CREATE TRIGGER "payment_apply_sale" AFTER INSERT ON "Payment" WHEN NEW."saleId" IS NOT NULL
BEGIN
    UPDATE "Sale" SET "paidAmount" = (SELECT COALESCE(SUM("amountCents"), 0) FROM "Payment" WHERE "saleId" = NEW."saleId") / 100.0
        + ("paidAmount" - round("paidAmount" * 100) / 100.0)
    WHERE "id" = NEW."saleId";
END;

CREATE TRIGGER "payment_apply_purchase" AFTER INSERT ON "Payment" WHEN NEW."purchaseId" IS NOT NULL
BEGIN
    UPDATE "Purchase" SET "paidAmount" = (SELECT COALESCE(SUM("amountCents"), 0) FROM "Payment" WHERE "purchaseId" = NEW."purchaseId") / 100.0
        + ("paidAmount" - round("paidAmount" * 100) / 100.0)
    WHERE "id" = NEW."purchaseId";
END;

CREATE TRIGGER "payment_no_update" BEFORE UPDATE ON "Payment"
BEGIN
    SELECT RAISE(ABORT, 'IMMUTABLE');
END;

-- A payment leaves only with its sale or purchase (the cascade); while that exists it is refused.
CREATE TRIGGER "payment_no_delete" BEFORE DELETE ON "Payment"
WHEN EXISTS (SELECT 1 FROM "Sale" WHERE "id" = OLD."saleId")
  OR EXISTS (SELECT 1 FROM "Purchase" WHERE "id" = OLD."purchaseId")
BEGIN
    SELECT RAISE(ABORT, 'IMMUTABLE');
END;

-- No batch is inserted below zero, and none is lowered below zero. A batch that was already below
-- zero before the upgrade may rise, but never fall (research R3).
CREATE TRIGGER "product_batch_not_negative_insert" BEFORE INSERT ON "ProductBatch" WHEN NEW."quantity" < 0
BEGIN
    SELECT RAISE(ABORT, 'NEGATIVE_STOCK');
END;

CREATE TRIGGER "product_batch_not_negative_update" BEFORE UPDATE OF "quantity" ON "ProductBatch"
WHEN NEW."quantity" < 0 AND NEW."quantity" < OLD."quantity"
BEGIN
    SELECT RAISE(ABORT, 'NEGATIVE_STOCK');
END;

-- A used batch or product cannot be deleted (research R4, FR-030).
CREATE TRIGGER "product_batch_in_use" BEFORE DELETE ON "ProductBatch"
WHEN EXISTS (SELECT 1 FROM "SaleItem" WHERE "batchId" = OLD."id")
  OR EXISTS (SELECT 1 FROM "PurchaseItem" WHERE "batchId" = OLD."id")
BEGIN
    SELECT RAISE(ABORT, 'BATCH_IN_USE');
END;

CREATE TRIGGER "product_in_use" BEFORE DELETE ON "Product"
WHEN EXISTS (SELECT 1 FROM "SaleItem" WHERE "productId" = OLD."id")
  OR EXISTS (SELECT 1 FROM "PurchaseItem" WHERE "productId" = OLD."id")
BEGIN
    SELECT RAISE(ABORT, 'PRODUCT_IN_USE');
END;
