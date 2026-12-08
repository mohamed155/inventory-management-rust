import { createRequire } from 'node:module';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = join(repoRoot, 'src-tauri/tests/fixtures');
const currentApp = '/Volumes/external/inventory-management';
const migrationDir = join(currentApp, 'prisma/migrations');
const currentAppRequire = createRequire(join(currentApp, 'package.json'));
const { createClient } = currentAppRequire('@libsql/client') as typeof import('@libsql/client');
const { PrismaLibSql } = currentAppRequire('@prisma/adapter-libsql') as typeof import('@prisma/adapter-libsql');
const { PrismaClient } = await import(pathToFileURL(join(currentApp, 'generated/prisma/client.ts')).href);
const users = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/users.action.ts')).href);
const inventories = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/inventory.actions.ts')).href);
const customers = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/customer.actions.ts')).href);
const providers = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/provider.actions.ts')).href);
const products = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/product.action.ts')).href);
const purchases = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/purchases.action.ts')).href);
const sales = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/sales.action.ts')).href);

// Needs `bunx prisma generate` to have been run in the current app.
// The older-schema fixtures are seeded with SQL because the current app's actions
// only work against the latest schema.

mkdirSync(fixtureDir, { recursive: true });

// Keep this runner in lockstep with src/electron.ts ensureDatabase. Electron intentionally
// applies each statement separately; parity fixtures must retain that legacy behavior.
async function ensureDatabase(dbUrl: string, migrationStop?: string): Promise<void> {
  const client = createClient({ url: dbUrl });
  try {
    await client.execute(
      `CREATE TABLE IF NOT EXISTS "_applied_migrations" ("name" TEXT NOT NULL PRIMARY KEY)`,
    );

    const { rows: purchaseCols } = await client.execute(`PRAGMA table_info("Purchase")`);
    if (
      purchaseCols.length > 0 &&
      !purchaseCols.some((r) => (r as Record<string, unknown>).name === 'inventoryId')
    ) {
      await client.execute({
        sql: `DELETE FROM "_applied_migrations" WHERE name IN (?, ?)`,
        args: ['20260528001455_multi_inventory', '20260528003620_fix_cascade_chain'],
      });
    }

    const migrations = readdirSync(migrationDir)
      .sort()
      .filter((name) => existsSync(join(migrationDir, name, 'migration.sql')))
      .map((name) => ({ name, file: join(migrationDir, name, 'migration.sql') }));

    for (const { name, file } of migrations) {
      const { rows } = await client.execute({
        sql: 'SELECT 1 FROM "_applied_migrations" WHERE name = ?',
        args: [name],
      });
      if (rows.length === 0) {
        const sql = readFileSync(file, 'utf-8');
        const statements = sql
          .split('\n')
          .filter((line) => !line.trim().startsWith('--'))
          .join('\n')
          .split(';')
          .map((s) => s.trim())
          .filter(Boolean);

        for (const stmt of statements) {
          await client.execute(stmt);
        }

        await client.execute({
          sql: 'INSERT OR IGNORE INTO "_applied_migrations" (name) VALUES (?)',
          args: [name],
        });
      }
      if (name === migrationStop) break;
    }
  } finally {
    client.close();
  }
}

async function createCurrentAppData(dbPath: string): Promise<void> {
  const dbUrl = `file:${dbPath}`;
  await ensureDatabase(dbUrl);
  const adapter = new PrismaLibSql({ url: dbUrl });
  const prisma = new PrismaClient({ adapter });
  try {
    const longPassword = 'مخزون'.repeat(8);
    const adminOne = await users.createUser(prisma, {
      firstname: 'Mona', lastname: 'Admin', username: 'mona.admin', password: 'Admin-001!', role: 'admin',
    });
    await users.createUser(prisma, {
      firstname: 'Omar', lastname: 'Admin', username: 'omar.admin', password: 'Admin-002!', role: 'admin',
    });
    const assistant = await users.createUser(prisma, {
      firstname: 'Nour', lastname: 'Assistant', username: 'nour.assistant', password: longPassword, role: 'assistant',
    });

    const defaultInventory = await inventories.getInventoryById(prisma, 'default');
    if (!defaultInventory) throw new Error('Electron migration did not seed the default inventory');
    const inventoryList = [
      defaultInventory,
      await inventories.createInventory(prisma, 'Cairo Branch'),
      await inventories.createInventory(prisma, 'Alexandria Branch'),
    ];
    const transactionDate = new Date('2026-06-01T10:15:30.123Z');
    const dueDate = new Date('2026-07-01T10:15:30.123Z');

    for (const [index, inventory] of inventoryList.entries()) {
      const suffix = `${index + 1}`;
      await customers.createCustomer(prisma, inventory.id, {
        firstname: `Customer${suffix}`, lastname: 'Fixture', phone: `+20100000000${suffix}`, address: `Address ${suffix}`,
      });
      await providers.createProvider(prisma, inventory.id, {
        name: `Provider ${suffix}`, phone: `+20200000000${suffix}`, address: `Warehouse ${suffix}`,
      });
      await products.createProduct(prisma, inventory.id, {
        name: `Fixture Product ${suffix}`, description: 'Golden fixture product', unitPrice: 12.5, isExpirable: true,
      });

      await purchases.createPurchase(prisma, inventory.id, {
        userId: assistant.id,
        providerName: `Purchase Provider ${suffix}`,
        providerPhone: `+20300000000${suffix}`,
        paidAmount: 50,
        discount: 2,
        date: transactionDate,
        payDueDate: dueDate,
        products: [{ name: `Purchased Product ${suffix}`, quantity: 10, unitPrice: 5, isExpirable: true }],
      });
      const purchasable = await prisma.product.findFirst({
        where: { inventoryId: inventory.id, name: `Purchased Product ${suffix}` },
      });
      if (!purchasable) throw new Error(`Purchase action did not create product in inventory ${suffix}`);
      await sales.createSale(prisma, inventory.id, {
        userId: assistant.id,
        customerFirstname: `Sale Customer ${suffix}`,
        customerLastname: 'Fixture',
        customerPhone: `+20400000000${suffix}`,
        paidAmount: 20,
        discount: 1,
        date: transactionDate,
        payDueDate: dueDate,
        products: [{ id: purchasable.id, quantity: 2, unitPrice: 10 }],
      });
    }

    const credentials = [
      { username: 'mona.admin', password: 'Admin-001!', role: 'admin' },
      { username: 'omar.admin', password: 'Admin-002!', role: 'admin' },
      { username: 'nour.assistant', password: longPassword, role: 'assistant' },
    ];
    writeFileSync(join(fixtureDir, 'credentials.json'), `${JSON.stringify(credentials, null, 2)}\n`);
    if (Buffer.byteLength(longPassword, 'utf8') !== 80) throw new Error('Arabic credential must be 80 UTF-8 bytes');
    if (adminOne.username !== credentials[0].username) throw new Error('Created user/action mismatch');
  } finally {
    await prisma.$disconnect();
  }
}

async function makePreMigrationFixture(dbPath: string, markBrokenRecovery: boolean): Promise<void> {
  if (existsSync(dbPath)) rmSync(dbPath);
  const dbUrl = `file:${dbPath}`;
  // The cutoff migration is the exact schema immediately before multi-inventory support.
  const cutoff = '20260527004038_user_roles';
  await ensureDatabase(dbUrl, cutoff);
  const client = createClient({ url: dbUrl });
  try {
      // Put representative legacy records in each table that existed at this migration.
      await client.execute(`INSERT INTO "User" ("id", "firstname", "lastname", "username", "password", "role", "createdAt", "updatedAt") VALUES ('legacy-user', 'Legacy', 'User', 'legacy', 'fixture-hash', 'admin', datetime('now'), datetime('now'))`);
      await client.execute(`INSERT INTO "Provider" ("id", "name", "phone", "address", "createdAt", "updatedAt") VALUES ('legacy-provider', 'Legacy Provider', '100', 'Legacy address', datetime('now'), datetime('now'))`);
      await client.execute(`INSERT INTO "Customer" ("id", "firstname", "lastname", "phone", "address", "createdAt", "updatedAt") VALUES ('legacy-customer', 'Legacy', 'Customer', '200', 'Legacy address', datetime('now'), datetime('now'))`);
      await client.execute(`INSERT INTO "Product" ("id", "name", "description", "createdAt", "updatedAt") VALUES ('legacy-product', 'Legacy Product', 'Legacy', datetime('now'), datetime('now'))`);
      await client.execute(`INSERT INTO "ProductBatch" ("id", "productId", "productionDate", "expirationDate", "quantity", "createdAt") VALUES ('legacy-batch', 'legacy-product', datetime('now'), datetime('now', '+1 year'), 8, datetime('now'))`);
      await client.execute(`INSERT INTO "Purchase" ("id", "userId", "providerId", "paidAmount", "date", "payDueDate", "createdAt", "updatedAt") VALUES ('legacy-purchase', 'legacy-user', 'legacy-provider', 10, datetime('now'), datetime('now'), datetime('now'), datetime('now'))`);
      await client.execute(`INSERT INTO "Sale" ("id", "userId", "customerId", "paidAmount", "date", "payDueDate", "createdAt", "updatedAt") VALUES ('legacy-sale', 'legacy-user', 'legacy-customer', 5, datetime('now'), datetime('now'), datetime('now'), datetime('now'))`);
      await client.execute(`INSERT INTO "PurchaseItem" ("id", "purchaseId", "productId", "batchId", "quantity", "unitPrice") VALUES ('legacy-purchase-item', 'legacy-purchase', 'legacy-product', 'legacy-batch', 2, 5)`);
      await client.execute(`INSERT INTO "SaleItem" ("id", "saleId", "productId", "batchId", "quantity", "unitPrice") VALUES ('legacy-sale-item', 'legacy-sale', 'legacy-product', 'legacy-batch', 1, 5)`);
      if (markBrokenRecovery) {
        await client.execute({
          sql: 'INSERT INTO "_applied_migrations" ("name") VALUES (?)',
          args: ['20260528001455_multi_inventory'],
        });
        await client.execute({
          sql: 'INSERT INTO "_applied_migrations" ("name") VALUES (?)',
          args: ['20260528003620_fix_cascade_chain'],
        });
      }
  } finally {
    client.close();
    }
}

async function main(): Promise<void> {
  const latest = join(fixtureDir, 'electron-latest.db');
  if (existsSync(latest)) rmSync(latest);
  await createCurrentAppData(latest);

  const pre = join(fixtureDir, 'electron-pre-multi-inventory.db');
  await makePreMigrationFixture(pre, false);

  const broken = join(fixtureDir, 'electron-broken-multi-inventory.db');
  if (existsSync(broken)) rmSync(broken);
  await makePreMigrationFixture(broken, true);
}

await main();
console.log(`Fixtures written to ${fixtureDir}`);
