import { createRequire } from 'node:module';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

/*
 * Run only on purpose. This overwrites only electron-dashboard.db and dashboard-golden.json.
 * Golden shape: inventories, each with totalPurchases, current-app totalSales and its totalSalesDiscount,
 * dueFromCustomers, dueToProviders, lowStockProducts, topCustomers, topProviders, and monthly rows.
 * Each monthly row preserves the current app's month key, sales and purchases, plus that month's
 * salesDiscount so dashboard replay can account for D1 without reopening the database.
 */
process.env.TZ = 'Africa/Cairo';

const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = join(repoRoot, 'src-tauri/tests/fixtures');
const dbPath = join(fixtureDir, 'electron-dashboard.db');
const goldenPath = join(fixtureDir, 'dashboard-golden.json');
const currentApp = '/Volumes/external/inventory-management';
const migrationDir = join(currentApp, 'prisma/migrations');
const currentAppRequire = createRequire(join(currentApp, 'package.json'));
const { createClient } = currentAppRequire('@libsql/client') as typeof import('@libsql/client');
const { PrismaLibSql } = currentAppRequire('@prisma/adapter-libsql') as typeof import('@prisma/adapter-libsql');
const { PrismaClient } = await import(pathToFileURL(join(currentApp, 'generated/prisma/client.ts')).href);
const dashboardActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/dashboard.actions.ts')).href);
const productActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/product.action.ts')).href);
const customerActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/customer.actions.ts')).href);
const providerActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/provider.actions.ts')).href);
const purchaseActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/purchases.action.ts')).href);
const saleActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/sales.action.ts')).href);

const INVENTORIES = [
  { id: 'default', name: 'Default inventory' },
  { id: 'dashboard-inventory-b', name: 'Dashboard Inventory B' },
] as const;
const USERS = [
  { id: 'dashboard-user-a', firstname: 'Dashboard', lastname: 'Recorder A', username: 'dashboard.recorder.a' },
  { id: 'dashboard-user-b', firstname: 'Dashboard', lastname: 'Recorder B', username: 'dashboard.recorder.b' },
] as const;
const FIXED_DATE = new Date('2026-01-02T03:04:05.000Z');
const BATCH_PRODUCTION = new Date(2025, 0, 1, 12);
const BATCH_EXPIRATION = new Date(2035, 0, 1, 12);
const A_MAIN = 'dashboard-product-a-main';
const A_SIDE = ['dashboard-product-a-side-1', 'dashboard-product-a-side-2', 'dashboard-product-a-side-3'];
const A_MANUAL = 'dashboard-product-a-manual';
const B_MAIN = 'dashboard-product-b-main';
const B_SIDE = 'dashboard-product-b-side';

async function ensureDatabase(dbUrl: string): Promise<void> {
  const client = createClient({ url: dbUrl });
  try {
    await client.execute('CREATE TABLE IF NOT EXISTS "_applied_migrations" ("name" TEXT NOT NULL PRIMARY KEY)');
    const migrations = readdirSync(migrationDir).sort()
      .filter((name) => existsSync(join(migrationDir, name, 'migration.sql')))
      .map((name) => ({ name, file: join(migrationDir, name, 'migration.sql') }));
    for (const { name, file } of migrations) {
      const { rows } = await client.execute({ sql: 'SELECT 1 FROM "_applied_migrations" WHERE name = ?', args: [name] });
      if (rows.length > 0) continue;
      const statements = readFileSync(file, 'utf8').split('\n')
        .filter((line) => !line.trim().startsWith('--')).join('\n')
        .split(';').map((statement) => statement.trim()).filter(Boolean);
      for (const statement of statements) await client.execute(statement);
      await client.execute({ sql: 'INSERT OR IGNORE INTO "_applied_migrations" ("name") VALUES (?)', args: [name] });
    }
  } finally {
    client.close();
  }
}

function localDate(month: number, day: number, hour = 12): Date {
  return new Date(2026, month - 1, day, hour, 0, 0, 0);
}

function iso(value: Date | string | null): string | null {
  if (value === null) return null;
  return (value instanceof Date ? value : new Date(value)).toISOString();
}

async function seedBaseline(prisma: InstanceType<typeof PrismaClient>): Promise<void> {
  await prisma.inventory.create({ data: { ...INVENTORIES[1], createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  for (const user of USERS) {
    await prisma.user.create({ data: { ...user, password: 'fixture-only', role: 'admin', createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  }

  for (const inventory of INVENTORIES) {
    const prefix = inventory.id === INVENTORIES[0].id ? 'a' : 'b';
    for (let index = 0; index < 6; index += 1) {
      await prisma.customer.create({ data: {
        id: `dashboard-customer-${prefix}-${index + 1}`,
        firstname: 'Fixture', lastname: `Customer ${prefix.toUpperCase()}${index + 1}`,
        phone: index % 2 === 0 ? `+20100000${prefix === 'a' ? '1' : '2'}${index + 1}` : null,
        address: null, inventoryId: inventory.id, createdAt: FIXED_DATE, updatedAt: FIXED_DATE,
      } });
      await prisma.provider.create({ data: {
        id: `dashboard-provider-${prefix}-${index + 1}`,
        name: `Fixture Provider ${prefix.toUpperCase()}${index + 1}`,
        phone: index % 2 === 0 ? `+20200000${prefix === 'a' ? '1' : '2'}${index + 1}` : null,
        address: null, inventoryId: inventory.id, createdAt: FIXED_DATE, updatedAt: FIXED_DATE,
      } });
    }
  }

  const products = [
    { id: A_MAIN, name: 'A Main Product', inventoryId: INVENTORIES[0].id, unitPrice: 3 },
    ...A_SIDE.map((id, index) => ({ id, name: `A Side Product ${index + 1}`, inventoryId: INVENTORIES[0].id, unitPrice: index + 2 })),
    { id: A_MANUAL, name: 'A Manual Stock Product', inventoryId: INVENTORIES[0].id, unitPrice: 7 },
    { id: B_MAIN, name: 'B Main Product', inventoryId: INVENTORIES[1].id, unitPrice: 4 },
    { id: B_SIDE, name: 'B Side Product', inventoryId: INVENTORIES[1].id, unitPrice: 2 },
  ];
  for (const product of products) {
    await productActions.createProduct(prisma, product.inventoryId, {
      ...product, description: null, isExpirable: false, createdAt: FIXED_DATE, updatedAt: FIXED_DATE,
    });
  }
  await productActions.createProductBatch(prisma, INVENTORIES[0].id, {
    id: 'dashboard-batch-a-manual', productId: A_MANUAL, quantity: 3,
    productionDate: null, expirationDate: null,
  });

  // Exercise the current contacts actions for records without a phone in each inventory.
  for (const inventory of INVENTORIES) {
    await customerActions.createCustomer(prisma, inventory.id, {
      firstname: 'Action', lastname: 'Customer', phone: null, address: null,
    });
    await providerActions.createProvider(prisma, inventory.id, {
      name: 'Action Provider', phone: null, address: null,
    });
  }
}

async function createPurchase(
  prisma: InstanceType<typeof PrismaClient>,
  inventoryId: string,
  providerIndex: number,
  productId: string,
  quantity: number,
  unitPrice: number,
  paidAmount: number,
  discount: number,
  month: number,
): Promise<void> {
  const suffix = inventoryId === INVENTORIES[0].id ? 'a' : 'b';
  await purchaseActions.createPurchase(prisma, inventoryId, {
    userId: USERS[providerIndex % USERS.length].id,
    providerId: `dashboard-provider-${suffix}-${providerIndex + 1}`,
    paidAmount, discount, date: localDate(month, 3), payDueDate: localDate(month + 1, providerIndex + 1),
    products: [{ id: productId, quantity, unitPrice, productionDate: BATCH_PRODUCTION, expirationDate: BATCH_EXPIRATION }],
  });
}

async function createSale(
  prisma: InstanceType<typeof PrismaClient>,
  inventoryId: string,
  customerIndex: number,
  productId: string,
  quantity: number,
  unitPrice: number,
  paidAmount: number,
  discount: number,
  month: number,
): Promise<void> {
  const suffix = inventoryId === INVENTORIES[0].id ? 'a' : 'b';
  await saleActions.createSale(prisma, inventoryId, {
    userId: USERS[customerIndex % USERS.length].id,
    customerId: `dashboard-customer-${suffix}-${customerIndex + 1}`,
    paidAmount, discount, date: localDate(month, 7), payDueDate: localDate(month + 1, customerIndex + 10),
    products: [{ id: productId, quantity, unitPrice }],
  });
}

async function seedTransactions(prisma: InstanceType<typeof PrismaClient>): Promise<void> {
  const inventoryA = INVENTORIES[0].id;
  await createPurchase(prisma, inventoryA, 0, A_MAIN, 10, 4, 0, 1, 1);
  await createPurchase(prisma, inventoryA, 1, A_MAIN, 6, 8, 20, 0, 2);
  // This sale falls after two purchase costs and before the third purchase into the same batch.
  await createSale(prisma, inventoryA, 0, A_MAIN, 1, 15, 2, 1, 3);
  await createPurchase(prisma, inventoryA, 2, A_MAIN, 4, 12, 0, 0, 4);
  await createPurchase(prisma, inventoryA, 3, A_SIDE[0], 6, 3, 2, 0, 5);
  await createPurchase(prisma, inventoryA, 4, A_SIDE[1], 7, 5, 30, 0, 6);
  await createPurchase(prisma, inventoryA, 5, A_SIDE[2], 11, 3, 33, 0, 7);

  for (let index = 1; index < 5; index += 1) {
    await createSale(prisma, inventoryA, index, A_MAIN, 1, 15, index, index === 1 ? 2 : 0, index + 4);
  }
  await createSale(prisma, inventoryA, 5, A_MAIN, 1, 15, 14, 1, 10);

  const inventoryB = INVENTORIES[1].id;
  for (let index = 0; index < 5; index += 1) {
    await createPurchase(prisma, inventoryB, index, B_SIDE, 1, 2, index % 2, 0, index + 1);
  }
  await createPurchase(prisma, inventoryB, 5, B_MAIN, 15, 4, 60, 0, 6);
  for (let index = 0; index < 5; index += 1) {
    await createSale(prisma, inventoryB, index, B_MAIN, 1, 10, index, index === 1 ? 1 : 0, index + 7);
  }
  await createSale(prisma, inventoryB, 5, B_MAIN, 1, 10, 10, 0, 12);
}

async function collectInventory(prisma: InstanceType<typeof PrismaClient>, sql: ReturnType<typeof createClient>, inventory: typeof INVENTORIES[number]) {
  const [totalPurchases, totalSales, dueFromCustomers, dueToProviders, lowStockProducts, customers, providers, monthly] = await Promise.all([
    dashboardActions.getTotalPurchasesAmount(prisma, inventory.id),
    dashboardActions.getTotalSalesAmount(prisma, inventory.id),
    dashboardActions.getDueFromCustomers(prisma, inventory.id),
    dashboardActions.getDueToProviders(prisma, inventory.id),
    dashboardActions.getLowStockProducts(prisma, inventory.id, 15),
    dashboardActions.getTopUpcomingPayingCustomers(prisma, inventory.id),
    dashboardActions.getTopUpcomingPayingProviders(prisma, inventory.id),
    dashboardActions.getMonthlyChartData(prisma, inventory.id),
  ]);
  const discountResult = await sql.execute({
    sql: 'SELECT SUM(discount) AS total FROM Sale WHERE inventoryId = ?', args: [inventory.id],
  });
  const totalSalesDiscount = Number(discountResult.rows[0]?.total ?? 0);
  const monthlyDiscountResult = await sql.execute({
    sql: `SELECT strftime('%Y-%m', date) AS month, SUM(discount) AS total
          FROM Sale WHERE inventoryId = ? GROUP BY strftime('%Y-%m', date)`,
    args: [inventory.id],
  });
  const salesDiscountByMonth = new Map(monthlyDiscountResult.rows.map((row) => [String(row.month), Number(row.total ?? 0)]));
  return {
    ...inventory,
    totalPurchases: Number(totalPurchases),
    totalSales: Number(totalSales),
    totalSalesDiscount,
    dueFromCustomers: Number(dueFromCustomers),
    dueToProviders: Number(dueToProviders),
    lowStockProducts: lowStockProducts.map((row: { name: string; totalQuantity: number }) => ({
      name: row.name, totalQuantity: Number(row.totalQuantity),
    })),
    topCustomers: customers.map((row: { name: string; phone: string | null; amountDue: number; payDueDate: Date | string }) => ({
      name: row.name, phone: row.phone, amountDue: Number(row.amountDue), payDueDate: iso(row.payDueDate),
    })),
    topProviders: providers.map((row: { name: string; phone: string | null; amountDue: number; payDueDate: Date | string }) => ({
      name: row.name, phone: row.phone, amountDue: Number(row.amountDue), payDueDate: iso(row.payDueDate),
    })),
    monthly: monthly.map((row: { month: string; sales: number; purchases: number }) => ({
      month: row.month, sales: Number(row.sales),
      salesDiscount: salesDiscountByMonth.get(row.month) ?? 0,
      purchases: Number(row.purchases),
    })),
  };
}

async function main(): Promise<void> {
  mkdirSync(fixtureDir, { recursive: true });
  for (const file of [dbPath, goldenPath]) if (existsSync(file)) rmSync(file);
  const dbUrl = `file:${dbPath}`;
  await ensureDatabase(dbUrl);
  const prisma = new PrismaClient({ adapter: new PrismaLibSql({ url: dbUrl }) });
  const sql = createClient({ url: dbUrl });
  try {
    await seedBaseline(prisma);
    await seedTransactions(prisma);
    await sql.execute('VACUUM');
    const inventories = await Promise.all(INVENTORIES.map((inventory) => collectInventory(prisma, sql, inventory)));
    writeFileSync(goldenPath, `${JSON.stringify({ inventories }, null, 2)}\n`);
  } finally {
    sql.close();
    await prisma.$disconnect();
  }
}

await main();
console.log(`Wrote ${dbPath} and ${goldenPath}`);
