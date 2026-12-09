import { createRequire } from 'node:module';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

/*
 * Run only on purpose. This overwrites only electron-purchases.db and purchases-golden.json.
 * Golden schema: inventories; listCases with closed paging/filter params, ordered rows (including
 * current list totals, remaining, status and source fields) and total; itemCases with ordered merged
 * purchase-item rows; providerHistory with the current action's historyRemainingCost and the list's
 * listRemainingCost side by side; operations with each action and the complete ProductBatch and
 * PurchaseItem table state after it. The history remaining deliberately preserves the current
 * action's omission of discount for parity comparison.
 */
process.env.TZ = 'Africa/Cairo';

const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = join(repoRoot, 'src-tauri/tests/fixtures');
const dbPath = join(fixtureDir, 'electron-purchases.db');
const goldenPath = join(fixtureDir, 'purchases-golden.json');
const currentApp = '/Volumes/external/inventory-management';
const migrationDir = join(currentApp, 'prisma/migrations');
const currentAppRequire = createRequire(join(currentApp, 'package.json'));
const { createClient } = currentAppRequire('@libsql/client') as typeof import('@libsql/client');
const { PrismaLibSql } = currentAppRequire('@prisma/adapter-libsql') as typeof import('@prisma/adapter-libsql');
const { PrismaClient } = await import(pathToFileURL(join(currentApp, 'generated/prisma/client.ts')).href);
const purchaseActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/purchases.action.ts')).href);
const saleActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/sales.action.ts')).href);
const productActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/product.action.ts')).href);

const INVENTORY_A = 'default';
const INVENTORY_B = 'purchases-inventory-b';
const USER_A = 'purchases-user-a';
const USER_B = 'purchases-user-b';
const PROVIDER_IDS = [
  'purchases-provider-a-001', 'purchases-provider-a-002', 'purchases-provider-a-003',
  'purchases-provider-a-004', 'purchases-provider-a-005', 'purchases-provider-b-001',
];
const PRODUCT_MAIN = 'purchases-product-main';
const PRODUCT_LEGACY = 'purchases-product-legacy';
const PRODUCT_PARTIAL = 'purchases-product-partial';
const PRODUCT_OPERATION = 'purchases-product-operation';
const FIXED_DATE = new Date('2026-01-02T03:04:05.000Z');
const SORTS = ['date', 'payDueDate', 'paidAmount', 'discount', 'createdAt', 'providerName', 'purchasedBy', 'itemsCount', 'totalCost', 'remainingCost'] as const;

type GoldenFilter = {
  date: { from: string; to: string } | null;
  providerName: string | null;
  itemsCount: number | null;
  totalCost: number | null;
  paidAmount: number | null;
  remainingCost: number | null;
  status: 'paid' | 'partial' | null;
};
type GoldenParams = { page: number; sort: string | null; direction: 'asc' | 'desc' | null; filter: GoldenFilter };
type FixtureLine = { productId: string; batchId: string; quantity: number; unitPrice: number };
type AppListRow = {
  id: string; date: Date; providerName: string; purchasedBy: string; itemsCount: number;
  totalCost: number; paidAmount: number; discount: number; remainingCost: number;
};
type AppItemRow = {
  id: string; purchaseId: string; productId: string; batchId: string; quantity: number;
  unitPrice: number; name: string; description: string | null; isExpirable: boolean;
  productionDate: Date | null; expirationDate: Date | null; createdAt: Date; updatedAt: Date;
};
type AppHistoryRow = {
  id: string; date: Date; payDueDate: Date; totalCost: number; paidAmount: number;
  remainingCost: number; items: Array<{ name: string; quantity: number }>;
};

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

function localDate(hour: number, minute: number, second = 0, millisecond = 0, day = 10): Date {
  return new Date(2026, 5, day, hour, minute, second, millisecond);
}

function iso(date: Date | string | null): string | null {
  if (date === null) return null;
  return (date instanceof Date ? date : new Date(date)).toISOString();
}

async function seedBase(prisma: InstanceType<typeof PrismaClient>, sql: ReturnType<typeof createClient>): Promise<void> {
  await prisma.inventory.create({ data: { id: INVENTORY_B, name: 'Purchases Inventory B', createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  const users = [
    { id: USER_A, firstname: 'Same', lastname: 'Recorder A', username: 'purchases.recorder.a' },
    { id: USER_B, firstname: 'Same', lastname: 'Recorder B', username: 'purchases.recorder.b' },
  ];
  for (const user of users) await prisma.user.create({ data: { ...user, password: 'fixture-only', role: 'admin', createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  const providerNames = ['Acme Supply', 'Acme Supply', 'شركة النور', '100% Market', 'Under_score Goods', 'Acme Supply'];
  for (let index = 0; index < PROVIDER_IDS.length; index += 1) {
    const inventoryId = index === 5 ? INVENTORY_B : INVENTORY_A;
    await prisma.provider.create({ data: { id: PROVIDER_IDS[index], name: providerNames[index], phone: null, address: `Fixture address ${index + 1}`, inventoryId, createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  }
  await prisma.customer.create({ data: { id: 'purchases-fixture-customer', firstname: 'Fixture', lastname: 'Buyer', phone: null, address: null, inventoryId: INVENTORY_A, createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });

  const products = [
    { id: PRODUCT_MAIN, name: 'Equal product', description: 'حساب', unitPrice: 5.25, isExpirable: true },
    { id: PRODUCT_LEGACY, name: 'Legacy product', description: null, unitPrice: 4.1, isExpirable: false },
    { id: PRODUCT_PARTIAL, name: 'Partly sold product', description: 'Arabic المنتج', unitPrice: 7.5, isExpirable: true },
    { id: PRODUCT_OPERATION, name: 'Operation product', description: null, unitPrice: 2.5, isExpirable: true },
    { id: 'purchases-product-b', name: 'B product', description: 'B inventory', unitPrice: 3.75, isExpirable: false, inventoryId: INVENTORY_B },
  ];
  for (const product of products) {
    const inventoryId = 'inventoryId' in product ? product.inventoryId : INVENTORY_A;
    const { inventoryId: _inventoryId, ...data } = { ...product, inventoryId };
    await productActions.createProduct(prisma, inventoryId, { ...data, createdAt: FIXED_DATE, updatedAt: FIXED_DATE });
  }

  const batchDefs: Array<{ id: string; productId: string; productionDate: Date | null; expirationDate: Date | null }> = [
    { id: 'purchases-batch-main-null', productId: PRODUCT_MAIN, productionDate: null, expirationDate: null },
    { id: 'purchases-batch-main-midnight', productId: PRODUCT_MAIN, productionDate: localDate(0, 0), expirationDate: null },
    { id: 'purchases-batch-main-2330', productId: PRODUCT_MAIN, productionDate: localDate(23, 30), expirationDate: null },
    { id: 'purchases-batch-main-235959', productId: PRODUCT_MAIN, productionDate: localDate(23, 59, 59, 999), expirationDate: null },
    { id: 'purchases-batch-main-next0010', productId: PRODUCT_MAIN, productionDate: localDate(0, 10, 0, 0, 11), expirationDate: null },
    { id: 'purchases-batch-partial', productId: PRODUCT_PARTIAL, productionDate: null, expirationDate: null },
    { id: 'purchases-batch-operation-null', productId: PRODUCT_OPERATION, productionDate: null, expirationDate: null },
    { id: 'purchases-batch-operation-moved', productId: PRODUCT_OPERATION, productionDate: localDate(12, 0, 0, 0, 12), expirationDate: null },
    { id: 'purchases-batch-b', productId: 'purchases-product-b', productionDate: null, expirationDate: null },
  ];
  for (const batch of batchDefs) {
    const inventoryId = batch.productId === 'purchases-product-b' ? INVENTORY_B : INVENTORY_A;
    await productActions.createProductBatch(prisma, inventoryId, {
      id: batch.id, productId: batch.productId, quantity: 0,
      productionDate: batch.productionDate, expirationDate: batch.expirationDate,
    });
  }
  await sql.execute({
    sql: 'INSERT INTO ProductBatch (id, productId, productionDate, expirationDate, quantity, createdAt) VALUES (?, ?, ?, ?, ?, ?)',
    args: ['purchases-batch-legacy', PRODUCT_LEGACY, '2026-06-10 23:00:00', '2026-06-11 23:00:00', 3, '2026-01-02T03:04:05.000+00:00'],
  });
  await sql.execute({ sql: 'UPDATE Inventory SET createdAt = ?, updatedAt = ? WHERE id = ?', args: ['2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00', INVENTORY_A] });
}

function purchaseLines(index: number): FixtureLine[] {
  if (index === 30) return [];
  if (index === 27) return [{ productId: PRODUCT_PARTIAL, batchId: 'purchases-batch-partial', quantity: 20, unitPrice: 7.5 }];
  if (index === 28) return [{ productId: PRODUCT_LEGACY, batchId: 'purchases-batch-legacy', quantity: 3, unitPrice: 4.1 }];
  if (index === 29) return [
    { productId: PRODUCT_MAIN, batchId: 'purchases-batch-main-null', quantity: 2, unitPrice: 5.25 },
    { productId: PRODUCT_LEGACY, batchId: 'purchases-batch-legacy', quantity: 1, unitPrice: 4.1 },
  ];
  const edgeBatch = index === 1 ? 'purchases-batch-main-midnight'
    : index === 2 ? 'purchases-batch-main-2330'
      : index === 3 ? 'purchases-batch-main-235959'
        : index === 4 ? 'purchases-batch-main-next0010'
          : 'purchases-batch-main-null';
  const quantity = index <= 20 ? 2 : index % 4 + 1;
  const unitPrice = index <= 20 ? 5 : 4.5;
  return [{ productId: PRODUCT_MAIN, batchId: edgeBatch, quantity, unitPrice }];
}

function purchaseDate(index: number): Date {
  if (index === 1) return localDate(0, 0);
  if (index === 2) return localDate(23, 30);
  if (index === 3) return localDate(23, 59, 59, 999);
  if (index === 4) return localDate(0, 10, 0, 0, 11);
  return localDate(12, index % 3 === 0 ? 30 : 0);
}

async function seedPurchases(prisma: InstanceType<typeof PrismaClient>): Promise<void> {
  const all = [
    ...Array.from({ length: 30 }, (_, offset) => ({ index: offset + 1, inventoryId: INVENTORY_A })),
    ...Array.from({ length: 5 }, (_, offset) => ({ index: offset + 1, inventoryId: INVENTORY_B })),
  ];
  const quantityByBatch = new Map<string, number>();
  for (const { index, inventoryId } of all) {
    const isA = inventoryId === INVENTORY_A;
    const id = `purchases-${isA ? 'a' : 'b'}-${String(index).padStart(3, '0')}`;
    const lines = isA ? purchaseLines(index) : [{ productId: 'purchases-product-b', batchId: 'purchases-batch-b', quantity: index, unitPrice: 3.75 }];
    const amount = lines.reduce((sum, line) => sum + line.quantity * line.unitPrice, 0);
    const discount = isA && index % 6 === 0 ? 1 : 0;
    const paidAmount = isA
      ? index === 1 ? amount : index === 2 ? 1.25 : index === 3 ? amount + 2 : index === 4 || index === 6 ? amount - discount : index % 5 === 0 ? 0 : 1.25
      : index === 1 ? amount : 0;
    await prisma.purchase.create({
      data: {
        id, userId: isA && index % 2 === 0 ? USER_B : USER_A,
        providerId: isA ? PROVIDER_IDS[(index - 1) % 5] : PROVIDER_IDS[5],
        inventoryId, paidAmount, discount, date: isA ? purchaseDate(index) : localDate(9, index),
        payDueDate: localDate(0, 0, 0, 0, 30), createdAt: FIXED_DATE, updatedAt: FIXED_DATE,
      },
    });
    for (let lineIndex = 0; lineIndex < lines.length; lineIndex += 1) {
      const line = lines[lineIndex];
      await prisma.purchaseItem.create({
        data: {
          id: `purchases-item-${isA ? 'a' : 'b'}-${String(index).padStart(3, '0')}-${lineIndex + 1}`,
          purchaseId: id, productId: line.productId, batchId: line.batchId,
          quantity: line.quantity, unitPrice: line.unitPrice,
        },
      });
      quantityByBatch.set(line.batchId, (quantityByBatch.get(line.batchId) ?? 0) + line.quantity);
    }
  }
  for (const [batchId, quantity] of quantityByBatch) {
    await prisma.productBatch.update({ where: { id: batchId }, data: { quantity } });
  }
}

async function sellPartOfPurchasedStock(prisma: InstanceType<typeof PrismaClient>): Promise<void> {
  const sale = await saleActions.createSale(prisma, INVENTORY_A, {
    userId: USER_A, customerId: 'purchases-fixture-customer', paidAmount: 0,
    date: FIXED_DATE, payDueDate: FIXED_DATE,
    products: [{ id: PRODUCT_PARTIAL, quantity: 7, unitPrice: 7.5 }],
  });
  const items = await prisma.saleItem.findMany({ where: { saleId: sale.id } });
  await prisma.sale.create({
    data: {
      id: 'purchases-fixture-sale', userId: sale.userId, customerId: sale.customerId,
      inventoryId: sale.inventoryId, paidAmount: sale.paidAmount, discount: sale.discount,
      date: FIXED_DATE, payDueDate: FIXED_DATE, createdAt: FIXED_DATE, updatedAt: FIXED_DATE,
    },
  });
  for (let index = 0; index < items.length; index += 1) {
    const item = items[index];
    await prisma.saleItem.create({
      data: {
        id: `purchases-fixture-sale-item-${String(index + 1).padStart(2, '0')}`,
        saleId: 'purchases-fixture-sale', productId: item.productId, batchId: item.batchId,
        quantity: item.quantity, unitPrice: item.unitPrice,
      },
    });
  }
  await prisma.saleItem.deleteMany({ where: { saleId: sale.id } });
  await prisma.sale.delete({ where: { id: sale.id } });
}

function goldenFilters(): Array<{ params: GoldenFilter; query: Record<string, unknown> | undefined }> {
  const from = localDate(0, 0).toISOString();
  const to = localDate(23, 59, 59, 999).toISOString();
  const empty: GoldenFilter = { date: null, providerName: null, itemsCount: null, totalCost: null, paidAmount: null, remainingCost: null, status: null };
  return [
    { params: empty, query: undefined },
    { params: { ...empty, date: { from, to } }, query: { date: { gte: new Date(from), lte: new Date(to) } } },
    { params: { ...empty, paidAmount: 1.25 }, query: { paidAmount: 1.25 } },
    { params: { ...empty, date: { from, to }, paidAmount: 1.25 }, query: { date: { gte: new Date(from), lte: new Date(to) }, paidAmount: 1.25 } },
  ];
}

function projectedListRow(row: AppListRow) {
  const remainingCost = Number(row.remainingCost);
  return {
    id: row.id, date: iso(row.date), providerName: row.providerName, purchasedBy: row.purchasedBy,
    itemsCount: row.itemsCount, totalCost: Number(row.totalCost), paidAmount: Number(row.paidAmount),
    discount: Number(row.discount), remainingCost,
    status: remainingCost < 0.005 ? 'paid' : 'partial',
  };
}

function projectedItem(row: AppItemRow) {
  return {
    id: row.id, purchaseId: row.purchaseId, productId: row.productId, batchId: row.batchId,
    quantity: row.quantity, unitPrice: row.unitPrice, name: row.name, description: row.description,
    isExpirable: row.isExpirable, productionDate: iso(row.productionDate),
    expirationDate: iso(row.expirationDate), createdAt: iso(row.createdAt), updatedAt: iso(row.updatedAt),
  };
}

async function collectList(prisma: InstanceType<typeof PrismaClient>) {
  const cases: Array<{ inventoryId: string; params: GoldenParams; expectedRows: ReturnType<typeof projectedListRow>[]; total: number }> = [];
  const sortOptions: Array<{ sort: string | null; direction: 'asc' | 'desc' | null }> = [
    { sort: null, direction: null }, ...SORTS.flatMap((sort) => [{ sort, direction: 'asc' as const }, { sort, direction: 'desc' as const }]),
  ];
  for (const inventoryId of [INVENTORY_A, INVENTORY_B]) {
    for (const { params: filterParams, query } of goldenFilters()) {
      const probe = await purchaseActions.getAllPurchasesPaginated(prisma, inventoryId, { page: 1, filter: query ?? {} });
      const pageCount = Math.max(1, Math.ceil(probe.total / 10));
      for (let page = 1; page <= pageCount; page += 1) for (const { sort, direction } of sortOptions) {
        const result = await purchaseActions.getAllPurchasesPaginated(prisma, inventoryId, {
          page, orderProperty: sort ?? undefined, orderDirection: direction ?? undefined, filter: query ?? {},
        });
        cases.push({
          inventoryId, params: { page, sort, direction, filter: filterParams },
          expectedRows: result.data.map((row: AppListRow) => projectedListRow(row)),
          total: result.total,
        });
      }
    }
  }
  return cases;
}

async function collectItemsAndHistory(prisma: InstanceType<typeof PrismaClient>, listCases: Awaited<ReturnType<typeof collectList>>) {
  const purchases = await prisma.purchase.findMany({ orderBy: { id: 'asc' } });
  const itemCases = [];
  for (const purchase of purchases) {
    const rows = await purchaseActions.getAllPurchaseItems(prisma, purchase.id);
    itemCases.push({ purchaseId: purchase.id, expectedRows: rows.map((row: AppItemRow) => projectedItem(row)) });
  }
  const listRemaining = new Map<string, number>();
  for (const row of listCases.flatMap((entry) => entry.expectedRows)) listRemaining.set(row.id, row.remainingCost);
  const providerHistory = [];
  for (const providerId of PROVIDER_IDS) {
    const inventoryId = providerId === PROVIDER_IDS[5] ? INVENTORY_B : INVENTORY_A;
    const rows = await purchaseActions.getPurchasesByProviderId(prisma, inventoryId, providerId);
    providerHistory.push({
      inventoryId, providerId,
      purchases: rows.map((row: AppHistoryRow) => ({
        id: row.id, date: iso(row.date), payDueDate: iso(row.payDueDate),
        totalCost: Number(row.totalCost), paidAmount: Number(row.paidAmount),
        historyRemainingCost: Number(row.remainingCost), listRemainingCost: listRemaining.get(row.id) ?? 0,
        items: row.items.map((item: { name: string; quantity: number }) => ({ name: item.name, quantity: item.quantity })),
      })),
    });
  }
  return { itemCases, providerHistory };
}

async function snapshotState(
  sql: ReturnType<typeof createClient>,
  activePurchaseIds: Map<string, string>,
  operation: { action: string; purchaseRef: string; input: Record<string, unknown> },
) {
  const [batchResult, itemResult] = await Promise.all([
    sql.execute('SELECT * FROM ProductBatch ORDER BY id'),
    sql.execute('SELECT * FROM PurchaseItem ORDER BY id'),
  ]);
  const itemIndexes = new Map<string, number>();
  const items = itemResult.rows.map((row) => {
    const value = { ...row } as Record<string, unknown>;
    const purchaseRef = activePurchaseIds.get(String(value.purchaseId));
    if (purchaseRef) {
      const nextIndex = (itemIndexes.get(purchaseRef) ?? 0) + 1;
      itemIndexes.set(purchaseRef, nextIndex);
      value.purchaseId = purchaseRef;
      value.id = `${purchaseRef}-item-${String(nextIndex).padStart(2, '0')}`;
    }
    return value;
  });
  return { operation, productBatches: batchResult.rows.map((row) => ({ ...row })), purchaseItems: items };
}

async function runOperations(prisma: InstanceType<typeof PrismaClient>, sql: ReturnType<typeof createClient>) {
  const snapshots = [];
  const dynamicPurchaseIds = new Map<string, string>();
  const body = (quantity: number, productionDate: Date | null, lines = true) => ({
    userId: USER_A, providerId: PROVIDER_IDS[0], paidAmount: 0, discount: 0,
    date: FIXED_DATE, payDueDate: FIXED_DATE,
    products: lines ? [{ id: PRODUCT_OPERATION, quantity, unitPrice: 2.5, productionDate, expirationDate: null }] : [],
  });
  const created = await purchaseActions.createPurchase(prisma, INVENTORY_A, body(10, null));
  dynamicPurchaseIds.set(created.id, 'operation-purchase');
  snapshots.push(await snapshotState(sql, dynamicPurchaseIds, { action: 'create', purchaseRef: 'operation-purchase', input: body(10, null) }));

  await purchaseActions.updatePurchaseWithItems(prisma, INVENTORY_A, created.id, body(12, null));
  snapshots.push(await snapshotState(sql, dynamicPurchaseIds, { action: 'edit', purchaseRef: 'operation-purchase', input: body(12, null) }));
  await purchaseActions.updatePurchaseWithItems(prisma, INVENTORY_A, created.id, body(8, null));
  snapshots.push(await snapshotState(sql, dynamicPurchaseIds, { action: 'edit', purchaseRef: 'operation-purchase', input: body(8, null) }));
  await purchaseActions.updatePurchaseWithItems(prisma, INVENTORY_A, created.id, body(8, localDate(12, 0, 0, 0, 12)));
  snapshots.push(await snapshotState(sql, dynamicPurchaseIds, { action: 'edit', purchaseRef: 'operation-purchase', input: body(8, localDate(12, 0, 0, 0, 12)) }));
  await purchaseActions.updatePurchaseWithItems(prisma, INVENTORY_A, created.id, body(0, null, false));
  snapshots.push(await snapshotState(sql, dynamicPurchaseIds, { action: 'edit', purchaseRef: 'operation-purchase', input: body(0, null, false) }));

  const deletion = await purchaseActions.createPurchase(prisma, INVENTORY_A, body(3, null));
  dynamicPurchaseIds.set(deletion.id, 'delete-candidate');
  snapshots.push(await snapshotState(sql, dynamicPurchaseIds, { action: 'create', purchaseRef: 'delete-candidate', input: body(3, null) }));
  await purchaseActions.deletePurchase(prisma, deletion.id);
  snapshots.push(await snapshotState(sql, dynamicPurchaseIds, { action: 'delete', purchaseRef: 'delete-candidate', input: { id: 'delete-candidate' } }));
  await purchaseActions.deletePurchase(prisma, created.id);
  snapshots.push(await snapshotState(sql, dynamicPurchaseIds, { action: 'delete', purchaseRef: 'operation-purchase', input: { id: 'operation-purchase' } }));
  return snapshots;
}

async function main(): Promise<void> {
  mkdirSync(fixtureDir, { recursive: true });
  for (const file of [dbPath, goldenPath]) if (existsSync(file)) rmSync(file);
  const dbUrl = `file:${dbPath}`;
  await ensureDatabase(dbUrl);
  const prisma = new PrismaClient({ adapter: new PrismaLibSql({ url: dbUrl }) });
  try {
    const sql = createClient({ url: dbUrl });
    try {
      await seedBase(prisma, sql);
      await seedPurchases(prisma);
      await sellPartOfPurchasedStock(prisma);
      await sql.execute({ sql: 'UPDATE ProductBatch SET createdAt = ? WHERE createdAt IS NOT NULL', args: ['2026-01-02T03:04:05.000+00:00'] });
      await sql.execute({ sql: 'UPDATE Purchase SET createdAt = ?, updatedAt = ?', args: ['2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00'] });
      await sql.execute({ sql: 'UPDATE Sale SET createdAt = ?, updatedAt = ?', args: ['2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00'] });

      const listCases = await collectList(prisma);
      const { itemCases, providerHistory } = await collectItemsAndHistory(prisma, listCases);
      const operations = await runOperations(prisma, sql);
      await sql.execute({ sql: 'UPDATE Product SET updatedAt = ? WHERE inventoryId IN (?, ?)', args: ['2026-01-02T03:04:05.000+00:00', INVENTORY_A, INVENTORY_B] });
      await sql.execute('VACUUM');
      const inventories = [
        { id: INVENTORY_A, name: 'Default inventory' },
        { id: INVENTORY_B, name: 'Purchases Inventory B' },
      ];
      writeFileSync(goldenPath, `${JSON.stringify({ inventories, listCases, itemCases, providerHistory, operations }, null, 2)}\n`);
    } finally { sql.close(); }
  } finally { await prisma.$disconnect(); }
}

await main();
console.log(`Wrote ${dbPath} and ${goldenPath}`);
