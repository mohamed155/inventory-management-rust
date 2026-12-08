-- RedefineTables: make Customer.phone and Provider.phone nullable so that a
-- blank phone is stored as NULL. SQLite treats NULLs as distinct in a unique
-- index, so the (inventoryId, phone) uniqueness still holds for real numbers
-- while multiple phone-less records are allowed.
--
-- Legacy phones are normalized during the copy with the same rule the app uses
-- for new values: trimmed, and blank/whitespace-only collapsed to NULL. Because
-- no unique index existed before this migration, existing rows may already
-- collide on (inventoryId, TRIM(phone)); creating the unique index over raw
-- data would abort the migration (and, since ensureDatabase() runs migrations
-- at startup, block the app from booting). To avoid that, only the earliest row
-- (by createdAt, then id) in each colliding group keeps the phone; later
-- duplicates are set to NULL so the index can be built.
PRAGMA defer_foreign_keys=ON;
PRAGMA foreign_keys=OFF;
CREATE TABLE "new_Customer" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "firstname" TEXT NOT NULL,
    "lastname" TEXT NOT NULL,
    "phone" TEXT,
    "address" TEXT,
    "inventoryId" TEXT NOT NULL,
    "createdAt" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updatedAt" DATETIME NOT NULL,
    CONSTRAINT "Customer_inventoryId_fkey" FOREIGN KEY ("inventoryId") REFERENCES "Inventory" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);
INSERT INTO "new_Customer" ("address", "createdAt", "firstname", "id", "inventoryId", "lastname", "phone", "updatedAt") SELECT "address", "createdAt", "firstname", "id", "inventoryId", "lastname", CASE WHEN NULLIF(TRIM("phone"), '') IS NULL THEN NULL WHEN ROW_NUMBER() OVER (PARTITION BY "inventoryId", TRIM("phone") ORDER BY "createdAt", "id") = 1 THEN TRIM("phone") ELSE NULL END, "updatedAt" FROM "Customer";
DROP TABLE "Customer";
ALTER TABLE "new_Customer" RENAME TO "Customer";
CREATE INDEX "Customer_inventoryId_idx" ON "Customer"("inventoryId");
CREATE UNIQUE INDEX "Customer_inventoryId_phone_key" ON "Customer"("inventoryId", "phone");
CREATE TABLE "new_Provider" (
    "id" TEXT NOT NULL PRIMARY KEY,
    "name" TEXT NOT NULL,
    "phone" TEXT,
    "address" TEXT,
    "inventoryId" TEXT NOT NULL,
    "createdAt" DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    "updatedAt" DATETIME NOT NULL,
    CONSTRAINT "Provider_inventoryId_fkey" FOREIGN KEY ("inventoryId") REFERENCES "Inventory" ("id") ON DELETE CASCADE ON UPDATE CASCADE
);
INSERT INTO "new_Provider" ("address", "createdAt", "id", "inventoryId", "name", "phone", "updatedAt") SELECT "address", "createdAt", "id", "inventoryId", "name", CASE WHEN NULLIF(TRIM("phone"), '') IS NULL THEN NULL WHEN ROW_NUMBER() OVER (PARTITION BY "inventoryId", TRIM("phone") ORDER BY "createdAt", "id") = 1 THEN TRIM("phone") ELSE NULL END, "updatedAt" FROM "Provider";
DROP TABLE "Provider";
ALTER TABLE "new_Provider" RENAME TO "Provider";
CREATE INDEX "Provider_inventoryId_idx" ON "Provider"("inventoryId");
CREATE UNIQUE INDEX "Provider_inventoryId_phone_key" ON "Provider"("inventoryId", "phone");
PRAGMA foreign_keys=ON;
PRAGMA defer_foreign_keys=OFF;
