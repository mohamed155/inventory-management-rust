import { createRequire } from 'node:module';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

/*
 * Run only on purpose. This overwrites only electron-sales.db and sales-golden.json.
 * Golden schema: inventories; listCases with the current action's ordered rows, closed list params,
 * totals, gross and spec-derived status; itemCases with merged sale-item rows; customerHistory from
 * getSalesByCustomerId plus spec-derived status; and operations with each create/edit/delete input,
 * all ProductBatch rows and the touched sale's ordered (productId, batchId, quantity, unitPrice)
 * tuples after every step. Action-created sale/customer/item ids are represented by stable refs or
 * omitted from operation snapshots. Baseline sales use fixed ids.
 */
process.env.TZ = 'Africa/Cairo';

const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = join(repoRoot, 'src-tauri/tests/fixtures');
const dbPath = join(fixtureDir, 'electron-sales.db');
const goldenPath = join(fixtureDir, 'sales-golden.json');
const currentApp = '/Volumes/external/inventory-management';
const migrationDir = join(currentApp, 'prisma/migrations');
const currentAppRequire = createRequire(join(currentApp, 'package.json'));
const { createClient } = currentAppRequire('@libsql/client') as typeof import('@libsql/client');
const { PrismaLibSql } = currentAppRequire('@prisma/adapter-libsql') as typeof import('@prisma/adapter-libsql');
const { PrismaClient } = await import(pathToFileURL(join(currentApp, 'generated/prisma/client.ts')).href);
const salesActions = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/sales.action.ts')).href);

const INVENTORY_A = 'default';
const INVENTORY_B = 'sales-inventory-b';
const USER_A = 'sales-user-a';
const USER_B = 'sales-user-b';
const PRODUCT_A = 'sales-product-a';
const PRODUCT_A2 = 'sales-product-a2';
const PRODUCT_B = 'sales-product-b';
const PRODUCT_OPERATION = 'sales-product-operation';
const PRODUCT_OPERATION_ALT = 'sales-product-operation-alt';
const CUSTOMER_IDS_A = [
  'sales-customer-a-001', 'sales-customer-a-002', 'sales-customer-a-arabic',
  'sales-customer-a-percent', 'sales-customer-a-underscore',
];
const CUSTOMER_ID_B = 'sales-customer-b-001';
const FIXED_DATE = new Date('2026-01-02T03:04:05.000Z');
const SORTS = ['date', 'payDueDate', 'paidAmount', 'discount', 'createdAt', 'customerName', 'soldBy', 'itemsCount', 'totalCost', 'remainingCost'] as const;

type BatchLine = { productId: string; batchId: string; quantity: number; unitPrice: number };
type AppListRow = {
  id: string; date: Date; soldBy: string; customerName: string; itemsCount: number;
  totalCost: number; paidAmount: number; discount: number; remainingCost: number;
};
type AppItemRow = {
  id: string; saleId: string; productId: string; batchId: string; quantity: number;
  unitPrice: number; name: string; description: string | null; isExpirable: boolean;
  inventoryId: string; productionDate: Date | null; expirationDate: Date | null;
  createdAt: Date; updatedAt: Date;
};
type FilterCase = {
  name: string;
  params: {
    date: { from: string; to: string } | null;
    customerName: string | null;
    paidAmount: number | null;
  };
  query: Record<string, unknown>;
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

function iso(value: Date | string | null): string | null {
  if (value === null) return null;
  return (value instanceof Date ? value : new Date(value)).toISOString();
}

async function seedBase(prisma: InstanceType<typeof PrismaClient>, sql: ReturnType<typeof createClient>) {
  await prisma.inventory.create({ data: { id: INVENTORY_B, name: 'Sales Inventory B', createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  for (const user of [
    { id: USER_A, firstname: 'Same', lastname: 'Recorder A', username: 'sales.recorder.a' },
    { id: USER_B, firstname: 'Same', lastname: 'Recorder B', username: 'sales.recorder.b' },
  ]) {
    await prisma.user.create({ data: { ...user, password: 'fixture-only', role: 'admin', createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  }

  const customers = [
    { id: CUSTOMER_IDS_A[0], firstname: 'Fixture', lastname: 'Buyer One', inventoryId: INVENTORY_A },
    { id: CUSTOMER_IDS_A[1], firstname: 'Fixture', lastname: 'Buyer Two', inventoryId: INVENTORY_A },
    { id: CUSTOMER_IDS_A[2], firstname: 'سعيد', lastname: 'النور', inventoryId: INVENTORY_A },
    { id: CUSTOMER_IDS_A[3], firstname: '100% Market', lastname: 'Buyer', inventoryId: INVENTORY_A },
    { id: CUSTOMER_IDS_A[4], firstname: 'Under_score', lastname: 'Buyer', inventoryId: INVENTORY_A },
    { id: CUSTOMER_ID_B, firstname: 'Fixture', lastname: 'Buyer B', inventoryId: INVENTORY_B },
  ];
  for (const customer of customers) {
    await prisma.customer.create({ data: { ...customer, phone: null, address: null, createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  }

  const products = [
    { id: PRODUCT_A, name: 'Fixture product', description: 'حساب', unitPrice: 5.25, isExpirable: true, inventoryId: INVENTORY_A },
    { id: PRODUCT_A2, name: 'Second product', description: 'second product', unitPrice: 3.5, isExpirable: false, inventoryId: INVENTORY_A },
    { id: PRODUCT_B, name: 'B inventory product', description: 'separate inventory', unitPrice: 4.25, isExpirable: true, inventoryId: INVENTORY_B },
    { id: PRODUCT_OPERATION, name: 'Operation product', description: null, unitPrice: 2.5, isExpirable: true, inventoryId: INVENTORY_A },
    { id: PRODUCT_OPERATION_ALT, name: 'Operation swap product', description: null, unitPrice: 3.25, isExpirable: false, inventoryId: INVENTORY_A },
  ];
  for (const product of products) {
    await prisma.product.create({ data: { ...product, createdAt: FIXED_DATE, updatedAt: FIXED_DATE } });
  }

  const batchDefinitions = [
    { id: 'sales-batch-a-expired', productId: PRODUCT_A, expirationDate: new Date('2020-01-01T00:00:00.000Z'), productionDate: null, quantity: 40 },
    { id: 'sales-batch-a-valid-1', productId: PRODUCT_A, expirationDate: new Date('2099-01-01T00:00:00.000Z'), productionDate: new Date('2025-01-01T00:00:00.000Z'), quantity: 500 },
    { id: 'sales-batch-a-valid-2', productId: PRODUCT_A, expirationDate: new Date('2099-01-01T00:00:00.000Z'), productionDate: new Date('2025-01-01T00:00:00.000Z'), quantity: 500 },
    { id: 'sales-batch-a-no-expiry', productId: PRODUCT_A, expirationDate: null, productionDate: null, quantity: 100 },
    { id: 'sales-batch-a2-valid', productId: PRODUCT_A2, expirationDate: new Date('2099-06-01T00:00:00.000Z'), productionDate: null, quantity: 100 },
    { id: 'sales-batch-b-expired', productId: PRODUCT_B, expirationDate: new Date('2020-01-01T00:00:00.000Z'), productionDate: null, quantity: 100 },
    { id: 'sales-batch-b-valid', productId: PRODUCT_B, expirationDate: new Date('2099-01-01T00:00:00.000Z'), productionDate: null, quantity: 100 },
    { id: 'sales-batch-operation-expired', productId: PRODUCT_OPERATION, expirationDate: new Date('2020-01-01T00:00:00.000Z'), productionDate: null, quantity: 2 },
    { id: 'sales-batch-operation-legacy', productId: PRODUCT_OPERATION, expirationDate: new Date('2099-01-01T00:00:00.000Z'), productionDate: new Date('2024-01-01T00:00:00.000Z'), quantity: 4 },
    { id: 'sales-batch-operation-valid', productId: PRODUCT_OPERATION, expirationDate: new Date('2099-01-01T00:00:00.000Z'), productionDate: new Date('2025-01-01T00:00:00.000Z'), quantity: 8 },
    { id: 'sales-batch-operation-no-expiry', productId: PRODUCT_OPERATION, expirationDate: null, productionDate: null, quantity: 6 },
    { id: 'sales-batch-operation-zero', productId: PRODUCT_OPERATION, expirationDate: new Date('2020-01-01T00:00:00.000Z'), productionDate: null, quantity: 0 },
    { id: 'sales-batch-operation-alt', productId: PRODUCT_OPERATION_ALT, expirationDate: new Date('2099-01-01T00:00:00.000Z'), productionDate: null, quantity: 100 },
  ];
  for (const batch of batchDefinitions) {
    await prisma.productBatch.create({ data: { ...batch, createdAt: FIXED_DATE } });
  }
  // Legacy SQLite date text is intentional so allocation and date reads cover the old stored shape.
  await sql.execute({
    sql: 'UPDATE ProductBatch SET expirationDate = ?, createdAt = ? WHERE id = ?',
    args: ['2099-01-01 00:00:00', '2026-01-02T03:04:05.000+00:00', 'sales-batch-operation-legacy'],
  });
  await sql.execute({
    sql: 'UPDATE Inventory SET createdAt = ?, updatedAt = ? WHERE id = ?',
    args: ['2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00', INVENTORY_A],
  });
}

function baselineDate(index: number, inventoryA: boolean): Date {
  if (inventoryA && index === 1) return localDate(0, 0);
  if (inventoryA && index === 2) return localDate(23, 30);
  if (inventoryA && index === 3) return localDate(23, 59, 59, 999);
  if (inventoryA && index === 4) return localDate(0, 10, 0, 0, 11);
  return inventoryA ? localDate(12, index % 3 === 0 ? 30 : 0) : localDate(9, index);
}

function baselineLines(index: number, inventoryA: boolean): BatchLine[] {
  if (!inventoryA) {
    return [{ productId: PRODUCT_B, batchId: 'sales-batch-b-valid', quantity: index % 3 + 1, unitPrice: 4.25 }];
  }
  if (index === 30) return [];
  const primaryBatch = index % 4 === 0 ? 'sales-batch-a-expired'
    : index % 4 === 1 ? 'sales-batch-a-valid-1'
      : index % 4 === 2 ? 'sales-batch-a-valid-2' : 'sales-batch-a-no-expiry';
  const category = index % 6;
  if (category === 0) return [{ productId: PRODUCT_A, batchId: primaryBatch, quantity: 2, unitPrice: 5 }];
  if (category === 1) return [{ productId: PRODUCT_A, batchId: primaryBatch, quantity: 2, unitPrice: 5 }];
  if (category === 2) return [
    { productId: PRODUCT_A, batchId: primaryBatch, quantity: 2, unitPrice: 5 },
    { productId: PRODUCT_A2, batchId: 'sales-batch-a2-valid', quantity: 1, unitPrice: 5 },
  ];
  if (category === 3) return [{ productId: PRODUCT_A, batchId: primaryBatch, quantity: 3, unitPrice: 5 }];
  if (category === 4) return [{ productId: PRODUCT_A, batchId: primaryBatch, quantity: 4, unitPrice: 2.5 }];
  return [{ productId: PRODUCT_A, batchId: primaryBatch, quantity: 1, unitPrice: 7 }];
}

function paidAmount(index: number, inventoryA: boolean, gross: number, discount: number): number {
  if (inventoryA) {
    if (index % 6 === 1) return gross - discount;
    if (index % 6 === 2) return 1.25;
    if (index % 6 === 3) return gross - discount + 2;
    if (index % 6 === 4) return 0;
    return 1.25;
  }
  return index === 1 ? gross - discount : 0;
}

async function seedSales(prisma: InstanceType<typeof PrismaClient>) {
  const soldByBatch = new Map<string, number>();
  const grossBySale = new Map<string, number>();
  const records = [
    ...Array.from({ length: 30 }, (_, offset) => ({ index: offset + 1, inventoryA: true })),
    ...Array.from({ length: 5 }, (_, offset) => ({ index: offset + 1, inventoryA: false })),
  ];
  for (const { index, inventoryA } of records) {
    const id = `sales-${inventoryA ? 'a' : 'b'}-${String(index).padStart(3, '0')}`;
    const lines = baselineLines(index, inventoryA);
    const gross = lines.reduce((sum, line) => sum + line.quantity * line.unitPrice, 0);
    const discount = inventoryA && index % 6 === 0 ? 1 : 0;
    const paid = paidAmount(index, inventoryA, gross, discount);
    const customerId = inventoryA ? CUSTOMER_IDS_A[(index - 1) % CUSTOMER_IDS_A.length] : CUSTOMER_ID_B;
    await prisma.sale.create({ data: {
      id, userId: index % 2 === 0 ? USER_B : USER_A, customerId,
      inventoryId: inventoryA ? INVENTORY_A : INVENTORY_B,
      paidAmount: paid, discount, date: baselineDate(index, inventoryA),
      payDueDate: localDate(0, 0, 0, 0, 30), createdAt: FIXED_DATE, updatedAt: FIXED_DATE,
    } });
    for (let lineIndex = 0; lineIndex < lines.length; lineIndex += 1) {
      const line = lines[lineIndex];
      await prisma.saleItem.create({ data: {
        id: `sales-item-${inventoryA ? 'a' : 'b'}-${String(index).padStart(3, '0')}-${lineIndex + 1}`,
        saleId: id, ...line,
      } });
      soldByBatch.set(line.batchId, (soldByBatch.get(line.batchId) ?? 0) + line.quantity);
    }
    grossBySale.set(id, gross);
  }
  for (const [batchId, sold] of soldByBatch) {
    await prisma.productBatch.update({ where: { id: batchId }, data: { quantity: { decrement: sold } } });
  }
  return grossBySale;
}

function filterCases(): FilterCase[] {
  const from = localDate(0, 0).toISOString();
  const to = localDate(23, 59, 59, 999).toISOString();
  const empty = { date: null, customerName: null, paidAmount: null };
  const dateFilter = { from, to };
  const customerFilter = (name: string) => ({ customer: { is: { OR: [
    { firstname: { contains: name } }, { lastname: { contains: name } },
  ] } } });
  return [
    { name: 'all', params: empty, query: {} },
    { name: 'date', params: { ...empty, date: dateFilter }, query: { date: { gte: new Date(from), lte: new Date(to) } } },
    { name: 'customer-latin', params: { ...empty, customerName: 'fixture' }, query: customerFilter('fixture') },
    { name: 'customer-arabic', params: { ...empty, customerName: 'سع' }, query: customerFilter('سع') },
    { name: 'customer-percent', params: { ...empty, customerName: '%' }, query: customerFilter('%') },
    { name: 'customer-underscore', params: { ...empty, customerName: '_' }, query: customerFilter('_') },
    { name: 'paid-zero', params: { ...empty, paidAmount: 0 }, query: { paidAmount: 0 } },
    { name: 'paid-cent', params: { ...empty, paidAmount: 1.25 }, query: { paidAmount: 1.25 } },
    { name: 'date-and-customer', params: { ...empty, date: dateFilter, customerName: 'Fixture' }, query: { date: { gte: new Date(from), lte: new Date(to) }, ...customerFilter('Fixture') } },
  ];
}

function projectedListRow(row: AppListRow, gross: number) {
  const remainingCost = Number(row.remainingCost);
  return {
    id: row.id, date: iso(row.date), soldBy: row.soldBy, customerName: row.customerName,
    itemsCount: row.itemsCount, gross, totalCost: Number(row.totalCost),
    paidAmount: Number(row.paidAmount), discount: Number(row.discount), remainingCost,
    status: remainingCost < 0.005 ? 'paid' : 'partial',
  };
}

function projectedItem(row: AppItemRow) {
  return {
    id: row.id, saleId: row.saleId, productId: row.productId, batchId: row.batchId,
    quantity: row.quantity, unitPrice: row.unitPrice, name: row.name,
    description: row.description, isExpirable: row.isExpirable, inventoryId: row.inventoryId,
    productionDate: iso(row.productionDate), expirationDate: iso(row.expirationDate),
    createdAt: iso(row.createdAt), updatedAt: iso(row.updatedAt),
  };
}

async function collectList(prisma: InstanceType<typeof PrismaClient>, grossBySale: Map<string, number>) {
  const cases = [];
  const sortOptions: Array<{ sort?: string; direction?: 'asc' | 'desc' }> = [
    {}, ...SORTS.flatMap((sort) => [{ sort, direction: 'asc' as const }, { sort, direction: 'desc' as const }]),
  ];
  for (const inventoryId of [INVENTORY_A, INVENTORY_B]) {
    for (const filter of filterCases()) {
      const probe = await salesActions.getAllSalesPaginated(prisma, inventoryId, { page: 1, filter: filter.query });
      const pageCount = Math.max(1, Math.ceil(probe.total / 10));
      for (let page = 1; page <= pageCount; page += 1) {
        for (const { sort, direction } of sortOptions) {
          const result = await salesActions.getAllSalesPaginated(prisma, inventoryId, {
            page, orderProperty: sort, orderDirection: direction, filter: filter.query,
          });
          cases.push({
            inventoryId,
            params: { page, sort: sort ?? null, direction: direction ?? null, filter: filter.params },
            expectedRows: result.data.map((row: AppListRow) => projectedListRow(row, grossBySale.get(row.id) ?? 0)),
            total: result.total,
          });
        }
      }
    }
  }
  return cases;
}

async function collectItemsAndCustomerHistory(prisma: InstanceType<typeof PrismaClient>, grossBySale: Map<string, number>) {
  const sales = await prisma.sale.findMany({ orderBy: { id: 'asc' } });
  const itemCases = [];
  for (const sale of sales) {
    const rows = await salesActions.getAllSaleItems(prisma, sale.id);
    itemCases.push({ saleId: sale.id, expectedRows: rows.map((row: AppItemRow) => projectedItem(row)) });
  }

  const customers = await prisma.customer.findMany({ orderBy: { id: 'asc' } });
  const customerHistory = [];
  for (const customer of customers) {
    const rows = await salesActions.getSalesByCustomerId(prisma, customer.inventoryId, customer.id);
    customerHistory.push({
      inventoryId: customer.inventoryId, customerId: customer.id,
      sales: rows.map((row: { id: string; date: Date; payDueDate: Date; totalCost: number; paidAmount: number; remainingCost: number; items: Array<{ name: string; quantity: number }> }) => ({
        id: row.id, date: iso(row.date), payDueDate: iso(row.payDueDate),
        gross: grossBySale.get(row.id) ?? 0, totalCost: Number(row.totalCost),
        paidAmount: Number(row.paidAmount), remainingCost: Number(row.remainingCost),
        status: row.remainingCost < 0.005 ? 'paid' : 'partial',
        items: row.items.map((item) => ({ name: item.name, quantity: item.quantity })),
      })),
    });
  }
  return { itemCases, customerHistory };
}

async function operationSnapshot(
  sql: ReturnType<typeof createClient>, saleId: string, operation: Record<string, unknown>,
) {
  const [batchResult, itemResult] = await Promise.all([
    sql.execute('SELECT * FROM ProductBatch ORDER BY id'),
    sql.execute({ sql: 'SELECT productId, batchId, quantity, unitPrice FROM SaleItem WHERE saleId = ?', args: [saleId] }),
  ]);
  return {
    operation,
    productBatches: batchResult.rows.map((row) => ({ ...row })),
    saleItems: itemResult.rows.map((row) => ({
      productId: row.productId, batchId: row.batchId, quantity: row.quantity, unitPrice: row.unitPrice,
    })),
  };
}

async function runOperations(prisma: InstanceType<typeof PrismaClient>, sql: ReturnType<typeof createClient>) {
  const snapshots = [];
  const operationDate = localDate(12, 30).toISOString();
  const payDueDate = localDate(0, 0, 0, 0, 30).toISOString();
  const base = {
    userId: USER_A, paidAmount: 0, discount: 0, date: new Date(operationDate), payDueDate: new Date(payDueDate),
    customerFirstname: 'Operation', customerLastname: 'Customer', customerPhone: '', customerAddress: 'Fixture operation',
  };
  const createBody = (products: Array<{ id: string; quantity: number; unitPrice: number }>) => ({ ...base, products });
  const stableInput = (input: Record<string, unknown>) => ({
    ...Object.fromEntries(Object.entries(input).filter(([key]) => key !== 'customerId')),
    date: operationDate, payDueDate, customerRef: 'operation-customer',
  });
  const createInput = createBody([
    { id: PRODUCT_OPERATION, quantity: 3, unitPrice: 10 },
    { id: PRODUCT_OPERATION, quantity: 2, unitPrice: 10 },
  ]);
  const created = await salesActions.createSale(prisma, INVENTORY_A, createInput);
  const createdCustomerId = created.customerId;
  snapshots.push(await operationSnapshot(sql, created.id, {
    step: 'create-spanning-two-lines-inline-customer', saleRef: 'operation-sale',
    input: stableInput(createInput),
  }));

  const editBody = (products: Array<{ id: string; quantity: number; unitPrice: number }>) => ({
    ...base, customerId: createdCustomerId, products,
  });
  const raised = editBody([{ id: PRODUCT_OPERATION, quantity: 8, unitPrice: 10 }]);
  await salesActions.updateSaleWithItems(prisma, INVENTORY_A, created.id, raised);
  snapshots.push(await operationSnapshot(sql, created.id, {
    step: 'edit-raise', saleRef: 'operation-sale', input: stableInput(raised),
  }));

  const lowered = editBody([{ id: PRODUCT_OPERATION, quantity: 4, unitPrice: 9.5 }]);
  await salesActions.updateSaleWithItems(prisma, INVENTORY_A, created.id, lowered);
  snapshots.push(await operationSnapshot(sql, created.id, {
    step: 'edit-lower', saleRef: 'operation-sale', input: stableInput(lowered),
  }));

  const swapped = editBody([{ id: PRODUCT_OPERATION_ALT, quantity: 3, unitPrice: 7.75 }]);
  await salesActions.updateSaleWithItems(prisma, INVENTORY_A, created.id, swapped);
  snapshots.push(await operationSnapshot(sql, created.id, {
    step: 'edit-swap-product', saleRef: 'operation-sale', input: stableInput(swapped),
  }));

  await salesActions.deleteSale(prisma, created.id);
  snapshots.push(await operationSnapshot(sql, created.id, {
    step: 'delete', saleRef: 'operation-sale', input: { saleRef: 'operation-sale' },
  }));
  await prisma.customer.delete({ where: { id: createdCustomerId } });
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
      const grossBySale = await seedSales(prisma);
      await sql.execute({ sql: 'UPDATE ProductBatch SET createdAt = ? WHERE createdAt IS NOT NULL', args: ['2026-01-02T03:04:05.000+00:00'] });
      await sql.execute({ sql: 'UPDATE Sale SET createdAt = ?, updatedAt = ?', args: ['2026-01-02T03:04:05.000+00:00', '2026-01-02T03:04:05.000+00:00'] });
      const listCases = await collectList(prisma, grossBySale);
      const { itemCases, customerHistory } = await collectItemsAndCustomerHistory(prisma, grossBySale);
      const operations = await runOperations(prisma, sql);
      await sql.execute({ sql: 'UPDATE Product SET updatedAt = ? WHERE inventoryId IN (?, ?)', args: ['2026-01-02T03:04:05.000+00:00', INVENTORY_A, INVENTORY_B] });
      await sql.execute('VACUUM');
      const inventories = [
        { id: INVENTORY_A, name: 'Default inventory' },
        { id: INVENTORY_B, name: 'Sales Inventory B' },
      ];
      writeFileSync(goldenPath, `${JSON.stringify({ inventories, listCases, itemCases, customerHistory, operations }, null, 2)}\n`);
    } finally { sql.close(); }
  } finally { await prisma.$disconnect(); }
}

await main();
console.log(`Wrote ${dbPath} and ${goldenPath}`);
