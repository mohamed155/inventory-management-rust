import { createRequire } from 'node:module';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

/*
 * Run only on purpose. This writes only electron-contacts.db and contacts-golden.json.
 * contacts-golden.json schema: inventoryA/inventoryB; customers/providers each contain `cases`
 * (inventoryId + closed params {page, sort, direction, filter} + expectedIds in query order +
 * total), `pickers` (inventoryId + ordered ids), and `lookups` (existing/missing id + expected id
 * or null). All params and expected values are plain strings, numbers, arrays and nulls so Rust
 * tests can deserialize them without depending on the domain command types.
 */
const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = join(repoRoot, 'src-tauri/tests/fixtures');
const contactsDbPath = join(fixtureDir, 'electron-contacts.db');
const goldenPath = join(fixtureDir, 'contacts-golden.json');
const currentApp = '/Volumes/external/inventory-management';
const migrationDir = join(currentApp, 'prisma/migrations');
const currentAppRequire = createRequire(join(currentApp, 'package.json'));
const { createClient } = currentAppRequire('@libsql/client') as typeof import('@libsql/client');
const { PrismaLibSql } = currentAppRequire('@prisma/adapter-libsql') as typeof import('@prisma/adapter-libsql');
const { PrismaClient } = await import(pathToFileURL(join(currentApp, 'generated/prisma/client.ts')).href);
const customers = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/customer.actions.ts')).href);
const providers = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/provider.actions.ts')).href);
const purchases = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/purchases.action.ts')).href);
const sales = await import(pathToFileURL(join(currentApp, 'src/prisma-actions/sales.action.ts')).href);

const INVENTORY_A = 'default';
const INVENTORY_B = 'contacts-inventory-b';
const FIXED_DATE = new Date('2026-01-02T03:04:05.000Z');
const CUSTOMER_FIELDS = ['firstname', 'lastname', 'phone', 'address'] as const;
const PROVIDER_FIELDS = ['name', 'phone', 'address'] as const;

type ContactFilter = Record<string, string | null>;
type ContactParams = {
  page: number;
  sort: string | null;
  direction: 'asc' | 'desc' | null;
  filter: ContactFilter;
};
type GoldenCase = {
  inventoryId: string;
  params: ContactParams;
  expectedIds: string[];
  total: number;
};
type GoldenPicker = { inventoryId: string; expectedIds: string[] };
type GoldenLookup = { id: string; expectedId: string | null };
type GoldenDomain = { cases: GoldenCase[]; pickers: GoldenPicker[]; lookups: GoldenLookup[] };

const customerFilters: ContactFilter[] = [
  { firstname: null, lastname: null, phone: null, address: null },
  { firstname: 'ahmed', lastname: null, phone: null, address: null },
  { firstname: null, lastname: 'علي', phone: null, address: null },
  { firstname: null, lastname: null, phone: '010', address: null },
  { firstname: null, lastname: null, phone: null, address: 'Cairo' },
  { firstname: '%', lastname: null, phone: null, address: null },
  { firstname: null, lastname: null, phone: null, address: '_' },
  { firstname: 'ahmed', lastname: null, phone: null, address: 'Cairo' },
];
const providerFilters: ContactFilter[] = [
  { name: null, phone: null, address: null },
  { name: 'ahmed', phone: null, address: null },
  { name: 'شر', phone: null, address: null },
  { name: null, phone: '020', address: null },
  { name: null, phone: null, address: 'Cairo' },
  { name: '%', phone: null, address: null },
  { name: null, phone: null, address: '_' },
  { name: 'ahmed', phone: null, address: 'Cairo' },
];

// This mirrors scripts/make-fixtures.ts: migrations come from the current app and each legacy
// statement is applied separately through libsql before Prisma opens the migrated database.
async function ensureDatabase(dbUrl: string): Promise<void> {
  const client = createClient({ url: dbUrl });
  try {
    await client.execute(
      'CREATE TABLE IF NOT EXISTS "_applied_migrations" ("name" TEXT NOT NULL PRIMARY KEY)',
    );
    const migrations = readdirSync(migrationDir)
      .sort()
      .filter((name) => existsSync(join(migrationDir, name, 'migration.sql')))
      .map((name) => ({ name, file: join(migrationDir, name, 'migration.sql') }));
    for (const { name, file } of migrations) {
      const { rows } = await client.execute({
        sql: 'SELECT 1 FROM "_applied_migrations" WHERE name = ?',
        args: [name],
      });
      if (rows.length > 0) continue;
      const sql = readFileSync(file, 'utf8');
      const statements = sql
        .split('\n')
        .filter((line) => !line.trim().startsWith('--'))
        .join('\n')
        .split(';')
        .map((statement) => statement.trim())
        .filter(Boolean);
      for (const statement of statements) await client.execute(statement);
      await client.execute({
        sql: 'INSERT OR IGNORE INTO "_applied_migrations" ("name") VALUES (?)',
        args: [name],
      });
    }
  } finally {
    client.close();
  }
}

function customerSeed(index: number) {
  const names = new Map<number, [string, string]>([
    [15, ['ahmed', 'Cairo']],
    [16, ['Ahmed', 'Cairo']],
    [17, ['شريف', 'القاهرة']],
    [18, ['100% Club', 'Percent% street']],
    [19, ['Under_score', 'Zone_1']],
    [20, ['Nour', '']],
    [21, ['Layla', 'Cairo']],
  ]);
  const [firstname, lastname] = names.get(index) ?? [
    index <= 14 ? 'Repeated first' : `Customer ${String(index).padStart(2, '0')}`,
    index <= 14 ? 'Repeated last' : index % 2 === 0 ? 'علي' : `Family ${index}`,
  ];
  const phone = index <= 12 ? null : index === 13 ? '' : `01${index % 2 === 0 ? '0' : '1'}${String(200 - index).padStart(3, '0')}`;
  const address = index === 1 ? null : index === 2 ? '' : index <= 14 ? 'Repeated address' :
    names.get(index)?.[1] ?? (index % 2 === 0 ? 'Cairo' : `Address ${index}`);
  return { id: `contacts-customer-a-${String(index).padStart(3, '0')}`, firstname, lastname, phone, address };
}

function providerSeed(index: number) {
  const specialNames = new Map<number, string>([
    [15, 'ahmed'], [16, 'Ahmed'], [17, 'شركة النور'], [18, 'Percent% Market'], [19, 'Under_score Supply'],
  ]);
  const name = specialNames.get(index) ?? (index <= 14 ? 'Repeated provider' : `Provider ${String(index).padStart(2, '0')}`);
  const phone = index <= 12 ? null : index === 13 ? '' : `02${index % 2 === 0 ? '0' : '1'}${String(200 - index).padStart(3, '0')}`;
  const address = index === 1 ? null : index === 2 ? '' : index <= 14 ? 'Repeated warehouse' :
    index === 17 ? 'القاهرة' : index === 18 ? 'Percent% market' : index === 19 ? 'Zone_1' : index % 2 === 0 ? 'Cairo' : `Warehouse ${index}`;
  return { id: `contacts-provider-a-${String(index).padStart(3, '0')}`, name, phone, address };
}

async function seedContacts(prisma: InstanceType<typeof PrismaClient>): Promise<void> {
  const inventoryA = await prisma.inventory.findUnique({ where: { id: INVENTORY_A } });
  if (!inventoryA) throw new Error('Current-app migrations did not seed the default inventory');
  await prisma.inventory.create({
    data: { id: INVENTORY_B, name: 'Contacts Inventory B', createdAt: FIXED_DATE },
  });

  for (let index = 1; index <= 34; index += 1) {
    const customer = customerSeed(index);
    await prisma.customer.create({
      data: { ...customer, inventory: { connect: { id: INVENTORY_A } }, createdAt: FIXED_DATE },
    });
    const provider = providerSeed(index);
    await prisma.provider.create({
      data: { ...provider, inventory: { connect: { id: INVENTORY_A } }, createdAt: FIXED_DATE },
    });
  }
  for (let index = 1; index <= 5; index += 1) {
    const customer = { ...customerSeed(index + 34), id: `contacts-customer-b-${index}` };
    const provider = { ...providerSeed(index + 34), id: `contacts-provider-b-${index}` };
    await prisma.customer.create({
      data: { ...customer, inventory: { connect: { id: INVENTORY_B } }, createdAt: FIXED_DATE },
    });
    await prisma.provider.create({
      data: { ...provider, inventory: { connect: { id: INVENTORY_B } }, createdAt: FIXED_DATE },
    });
  }

  const userId = 'contacts-fixture-user';
  await prisma.user.create({
    data: {
      id: userId,
      firstname: 'Fixture',
      lastname: 'User',
      username: 'contacts.fixture',
      password: 'fixture-only-password',
      role: 'admin',
      createdAt: FIXED_DATE,
    },
  });
  await sales.createSale(prisma, INVENTORY_A, {
    userId,
    customerId: 'contacts-customer-a-001',
    paidAmount: 0,
    date: FIXED_DATE,
    payDueDate: FIXED_DATE,
    products: [],
  });
  await purchases.createPurchase(prisma, INVENTORY_A, {
    userId,
    providerId: 'contacts-provider-a-001',
    paidAmount: 0,
    date: FIXED_DATE,
    payDueDate: FIXED_DATE,
    products: [],
  });
}

function queryFilter(filter: ContactFilter): Record<string, { contains: string }> | undefined {
  const clauses = Object.fromEntries(
    Object.entries(filter)
      .filter(([, value]) => value !== null)
      .map(([field, value]) => [field, { contains: value as string }]),
  );
  return Object.keys(clauses).length > 0 ? clauses : undefined;
}

async function listDomain(
  model: 'customers' | 'providers',
  fields: readonly string[],
  filters: ContactFilter[],
  prisma: InstanceType<typeof PrismaClient>,
): Promise<GoldenDomain> {
  const paginated = model === 'customers'
    ? customers.getAllCustomersPaginated
    : providers.getAllProvidersPaginated;
  const pickList = model === 'customers' ? customers.getAllCustomers : providers.getAllProviders;
  const lookup = model === 'customers' ? customers.getCustomerById : providers.getProviderById;
  const cases: GoldenCase[] = [];
  const pickers: GoldenPicker[] = [];

  for (const inventoryId of [INVENTORY_A, INVENTORY_B]) {
    const pickerRows = await pickList(prisma, inventoryId);
    pickers.push({ inventoryId, expectedIds: pickerRows.map((row: { id: string }) => row.id) });

    for (const filter of filters) {
      const currentFilter = queryFilter(filter);
      const probe = await paginated(prisma, inventoryId, {
        page: 1,
        orderProperty: undefined,
        orderDirection: undefined,
        filter: currentFilter,
      });
      const pageCount = Math.max(1, Math.ceil(probe.total / 10));
      const sorts: Array<{ sort: string | null; direction: 'asc' | 'desc' | null }> = [
        { sort: null, direction: null },
        ...fields.flatMap((sort) => [
          { sort, direction: 'asc' as const },
          { sort, direction: 'desc' as const },
        ]),
      ];

      for (const page of Array.from({ length: pageCount }, (_, index) => index + 1)) {
        for (const { sort, direction } of sorts) {
          const result = await paginated(prisma, inventoryId, {
            page,
            orderProperty: sort ?? undefined,
            orderDirection: direction ?? undefined,
            filter: currentFilter,
          });
          cases.push({
            inventoryId,
            params: { page, sort, direction, filter },
            expectedIds: result.data.map((row: { id: string }) => row.id),
            total: result.total,
          });
        }
      }
    }
  }

  const existingId = model === 'customers' ? 'contacts-customer-a-001' : 'contacts-provider-a-001';
  const missingId = `missing-${model}-id`;
  const existing = await lookup(prisma, existingId);
  const missing = await lookup(prisma, missingId);
  if (!existing || existing.id !== existingId || missing !== null) {
    throw new Error(`${model} lookup action returned unexpected fixture data`);
  }
  const lookups = [
    { id: existingId, expectedId: existing.id as string },
    { id: missingId, expectedId: null },
  ];
  return { cases, pickers, lookups };
}

async function main(): Promise<void> {
  mkdirSync(fixtureDir, { recursive: true });
  for (const file of [contactsDbPath, goldenPath]) {
    if (existsSync(file)) rmSync(file);
  }
  const dbUrl = `file:${contactsDbPath}`;
  await ensureDatabase(dbUrl);
  const adapter = new PrismaLibSql({ url: dbUrl });
  const prisma = new PrismaClient({ adapter });
  try {
    await seedContacts(prisma);
    const [customerGolden, providerGolden] = await Promise.all([
      listDomain('customers', CUSTOMER_FIELDS, customerFilters, prisma),
      listDomain('providers', PROVIDER_FIELDS, providerFilters, prisma),
    ]);
    const golden = {
      inventoryA: INVENTORY_A,
      inventoryB: INVENTORY_B,
      customers: customerGolden,
      providers: providerGolden,
    };
    writeFileSync(goldenPath, `${JSON.stringify(golden, null, 2)}\n`);
  } finally {
    await prisma.$disconnect();
  }
}

await main();
console.log(`Wrote ${contactsDbPath} and ${goldenPath}`);
