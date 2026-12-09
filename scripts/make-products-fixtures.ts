import { createRequire } from 'node:module';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

/*
 * Run only on purpose. This overwrites only electron-products.db and products-golden.json.
 * Golden schema: inventories have ids/names; cases contain inventoryId, closed ProductBatchListParams
 * (page, sort, direction, filter with DayRange ISO instants), ordered expectedRows ({id,totalQuantity})
 * and total; pickers contain ordered productIds and batchIds per inventory; dateText contains the
 * exact stored text for every batch's productionDate, expirationDate and createdAt.
 */
process.env.TZ = 'Africa/Cairo';

const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = join(repoRoot, 'src-tauri/tests/fixtures');
const dbPath = join(fixtureDir, 'electron-products.db');
const goldenPath = join(fixtureDir, 'products-golden.json');
const currentApp = '/Volumes/external/inventory-management';
const migrationDir = join(currentApp, 'prisma/migrations');
const currentAppRequire = createRequire(join(currentApp, 'package.json'));
const { createClient } = currentAppRequire('@libsql/client') as typeof import('@libsql/client');
const { PrismaLibSql } = currentAppRequire('@prisma/adapter-libsql') as typeof import('@prisma/adapter-libsql');
const { PrismaClient } = await import(pathToFileURL(join(currentApp, 'generated/prisma/client.ts')).href);
const products = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/product.action.ts')).href);

const INVENTORY_A = 'default';
const INVENTORY_B = 'products-inventory-b';
const FIXED_DATE = new Date('2026-01-02T03:04:05.000Z');
const DATE_DAY = new Date(2026, 5, 10);
const SORTS = ['name', 'description', 'quantity', 'productionDate', 'expirationDate', 'createdAt'] as const;

type Filter = { name: string | null; description: string | null; quantity: number | null; productionDate: { from: string; to: string } | null; expirationDate: { from: string; to: string } | null };
type Params = { page: number; sort: string | null; direction: 'asc' | 'desc' | null; filter: Filter };

async function ensureDatabase(dbUrl: string): Promise<void> {
  const client = createClient({ url: dbUrl });
  try {
    await client.execute('CREATE TABLE IF NOT EXISTS "_applied_migrations" ("name" TEXT NOT NULL PRIMARY KEY)');
    const migrations = readdirSync(migrationDir).sort()
      .filter((name) => existsSync(join(migrationDir, name, 'migration.sql')))
      .map((name) => ({ name, file: join(migrationDir, name, 'migration.sql') }));
    for (const { name, file } of migrations) {
      const { rows } = await client.execute({ sql: 'SELECT 1 FROM "_applied_migrations" WHERE name = ?', args: [name] });
      if (rows.length) continue;
      const statements = readFileSync(file, 'utf8').split('\n').filter((line) => !line.trim().startsWith('--')).join('\n')
        .split(';').map((statement) => statement.trim()).filter(Boolean);
      for (const statement of statements) await client.execute(statement);
      await client.execute({ sql: 'INSERT OR IGNORE INTO "_applied_migrations" ("name") VALUES (?)', args: [name] });
    }
  } finally { client.close(); }
}

function localDate(hour: number, minute: number, second = 0, millisecond = 0): Date {
  return new Date(2026, 5, 10, hour, minute, second, millisecond);
}

async function seed(prisma: InstanceType<typeof PrismaClient>): Promise<string[]> {
  await prisma.inventory.create({ data: { id: INVENTORY_B, name: 'Products Inventory B', createdAt: FIXED_DATE } });
  const productDefs = [
    { id: 'products-a-001', name: 'Milk%_special', description: 'حليب عربي', unitPrice: 2.35, isExpirable: true, inventoryId: INVENTORY_A },
    { id: 'products-a-002', name: 'Milk%_special', description: 'حليب عربي', unitPrice: 1.125, isExpirable: false, inventoryId: INVENTORY_A },
    { id: 'products-a-003', name: 'Under_score', description: null, unitPrice: 9.99, isExpirable: true, inventoryId: INVENTORY_A },
    { id: 'products-a-004', name: 'Tea', description: 'شاي', unitPrice: 0.5, isExpirable: false, inventoryId: INVENTORY_A },
    { id: 'products-a-empty', name: 'No batches', description: null, unitPrice: 4.75, isExpirable: true, inventoryId: INVENTORY_A },
    { id: 'products-b-001', name: 'Milk%_special', description: 'B inventory', unitPrice: 3.14, isExpirable: true, inventoryId: INVENTORY_B },
  ];
  for (const product of productDefs) await products.createProduct(prisma, product.inventoryId, { ...product, createdAt: FIXED_DATE, updatedAt: FIXED_DATE });

  const ids: string[] = [];
  for (let index = 1; index <= 32; index += 1) {
    const id = `products-a-batch-${String(index).padStart(3, '0')}`;
    const productId = index <= 16 ? 'products-a-001' : index <= 22 ? 'products-a-002' : index <= 28 ? 'products-a-003' : 'products-a-004';
    const productionDate = index === 1 ? localDate(0, 0) : index === 2 ? localDate(23, 30) : index === 3 ? localDate(23, 59, 59, 999) : index === 4 ? new Date(2026, 5, 11, 0, 10) : index <= 15 ? localDate(9, 0) : index % 5 === 0 ? null : localDate(14, index % 60);
    const expirationDate = index <= 12 ? null : index === 13 ? localDate(0, 0) : index === 14 ? localDate(23, 30) : index === 15 ? localDate(23, 59, 59, 999) : index === 16 ? new Date(2026, 5, 11, 0, 10) : localDate(18, index % 60);
    await products.createProductBatch(prisma, INVENTORY_A, {
      id, productId, quantity: index <= 12 ? 10 : index % 7 + 1,
      productionDate, expirationDate,
    });
    ids.push(id);
  }
  for (let index = 1; index <= 5; index += 1) {
    const id = `products-b-batch-${String(index).padStart(3, '0')}`;
    await products.createProductBatch(prisma, INVENTORY_B, {
      id, productId: 'products-b-001', quantity: index * 3,
      productionDate: index === 1 ? null : localDate(8, index), expirationDate: null,
    });
    ids.push(id);
  }
  return ids;
}

function filters(): Filter[] {
  const range = { from: new Date(DATE_DAY).toISOString(), to: new Date(2026, 5, 10, 23, 59, 59, 999).toISOString() };
  const empty = { name: null, description: null, quantity: null, productionDate: null, expirationDate: null };
  return [
    empty,
    { ...empty, name: 'Milk' },
    { ...empty, name: '%' },
    { ...empty, name: '_' },
    { ...empty, description: 'حليب' },
    { ...empty, description: 'شاي' },
    { ...empty, quantity: 10 },
    { ...empty, productionDate: range },
    { ...empty, expirationDate: range },
    { ...empty, name: 'Milk', description: 'حليب', quantity: 10, productionDate: range },
    { ...empty, name: 'Milk', quantity: 10, expirationDate: range },
  ];
}

function prismaFilter(filter: Filter): Record<string, unknown> | undefined {
  const result: Record<string, unknown> = {};
  if (filter.name !== null || filter.description !== null) {
    result.product = {
      ...(filter.name !== null ? { name: { contains: filter.name } } : {}),
      ...(filter.description !== null ? { description: { contains: filter.description } } : {}),
    };
  }
  if (filter.quantity !== null) result.quantity = { equals: filter.quantity };
  for (const field of ['productionDate', 'expirationDate'] as const) {
    const range = filter[field];
    if (range) result[field] = { gte: new Date(range.from), lte: new Date(range.to) };
  }
  return Object.keys(result).length ? result : undefined;
}

async function collectGolden(prisma: InstanceType<typeof PrismaClient>, dbUrl: string) {
  const cases: Array<{ inventoryId: string; params: Params; expectedRows: Array<{ id: string; totalQuantity: number }>; total: number }> = [];
  const pickers = [];
  const sortOptions: Array<{ sort: string | null; direction: 'asc' | 'desc' | null }> = [
    { sort: null, direction: null }, ...SORTS.flatMap((sort) => [{ sort, direction: 'asc' as const }, { sort, direction: 'desc' as const }]),
  ];
  for (const inventoryId of [INVENTORY_A, INVENTORY_B]) {
    const [productRows, batchRows] = await Promise.all([
      products.getAllProducts(prisma, inventoryId), products.getAllProductBatches(prisma, inventoryId),
    ]);
    pickers.push({ inventoryId, productIds: productRows.map((row: { id: string }) => row.id), batchIds: batchRows.map((row: { id: string }) => row.id) });
    for (const filter of filters()) {
      const where = prismaFilter(filter);
      const probe = await products.getAllProductBatchesPaginated(prisma, inventoryId, { page: 1, filter: where });
      const pages = Math.max(1, Math.ceil(probe.total / 10));
      for (let page = 1; page <= pages; page += 1) for (const { sort, direction } of sortOptions) {
        const result = await products.getAllProductBatchesPaginated(prisma, inventoryId, {
          page, orderProperty: sort ?? undefined, orderDirection: direction ?? undefined, filter: where,
        });
        cases.push({
          inventoryId, params: { page, sort, direction, filter },
          expectedRows: result.data.map((row: { id: string; totalQuantity: number }) => ({ id: row.id, totalQuantity: row.totalQuantity })),
          total: result.total,
        });
      }
    }
  }
  const client = createClient({ url: dbUrl });
  let dateText;
  try {
    const { rows } = await client.execute('SELECT id, productionDate, expirationDate, createdAt FROM ProductBatch ORDER BY id');
    dateText = rows.map((row) => ({ id: String(row.id), productionDate: row.productionDate === null ? null : String(row.productionDate), expirationDate: row.expirationDate === null ? null : String(row.expirationDate), createdAt: String(row.createdAt) }));
  } finally { client.close(); }
  return { inventories: [{ id: INVENTORY_A, name: 'Default inventory' }, { id: INVENTORY_B, name: 'Products Inventory B' }], cases, pickers, dateText };
}

async function main(): Promise<void> {
  mkdirSync(fixtureDir, { recursive: true });
  for (const file of [dbPath, goldenPath]) if (existsSync(file)) rmSync(file);
  const dbUrl = `file:${dbPath}`;
  await ensureDatabase(dbUrl);
  const prisma = new PrismaClient({ adapter: new PrismaLibSql({ url: dbUrl }) });
  try {
    const batchIds = await seed(prisma);
    const sqlClient = createClient({ url: dbUrl });
    try {
      for (const [index, id] of batchIds.entries()) {
        const createdAt = new Date(Date.UTC(2020, 0, 1, 0, 0, index)).toISOString().replace('Z', '+00:00');
        await sqlClient.execute({ sql: 'UPDATE ProductBatch SET createdAt = ? WHERE id = ?', args: [createdAt, id] });
      }
      for (const [id, date] of [['products-a-batch-030', '2026-06-10 23:00:00'], ['products-a-batch-031', '2026-06-10 23:59:59']]) {
        await sqlClient.execute({ sql: 'UPDATE ProductBatch SET productionDate = ?, expirationDate = ? WHERE id = ?', args: [date, date, id] });
      }
      await prisma.user.create({ data: { id: 'products-fixture-user', firstname: 'Fixture', lastname: 'User', username: 'products.fixture', password: 'fixture-only', role: 'admin', createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
      await prisma.provider.create({ data: { id: 'products-fixture-provider', name: 'Fixture supplier', inventoryId: INVENTORY_A, createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
      await prisma.customer.create({ data: { id: 'products-fixture-customer', firstname: 'Fixture', lastname: 'Buyer', inventoryId: INVENTORY_A, createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
      await prisma.purchase.create({ data: { id: 'products-fixture-purchase', userId: 'products-fixture-user', providerId: 'products-fixture-provider', inventoryId: INVENTORY_A, paidAmount: 2.35, date: FIXED_DATE, payDueDate: FIXED_DATE, createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
      await prisma.sale.create({ data: { id: 'products-fixture-sale', userId: 'products-fixture-user', customerId: 'products-fixture-customer', inventoryId: INVENTORY_A, paidAmount: 1.25, date: FIXED_DATE, payDueDate: FIXED_DATE, createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
      await prisma.purchaseItem.create({ data: { id: 'products-fixture-purchase-item', purchaseId: 'products-fixture-purchase', productId: 'products-a-001', batchId: 'products-a-batch-001', quantity: 1, unitPrice: 2.35 } });
      await prisma.saleItem.create({ data: { id: 'products-fixture-sale-item', saleId: 'products-fixture-sale', productId: 'products-a-001', batchId: 'products-a-batch-002', quantity: 1, unitPrice: 2.35 } });
    } finally { sqlClient.close(); }
    const golden = await collectGolden(prisma, dbUrl);
    writeFileSync(goldenPath, `${JSON.stringify(golden, null, 2)}\n`);
  } finally { await prisma.$disconnect(); }
}

await main();
console.log(`Wrote ${dbPath} and ${goldenPath}`);
