import { copyFileSync, existsSync, mkdirSync, realpathSync, rmSync } from 'node:fs';
import { basename, dirname, resolve } from 'node:path';
import { Database } from 'bun:sqlite';

const repositoryRoot = resolve(import.meta.dir, '..');
const limits = {
  products: 2_000,
  sales: 20_000,
  purchases: 5_000,
} as const;
type TableName = keyof typeof limits;

function parseArguments(args: string[]): { input: string; output: string; requested: Record<TableName, number> } {
  const [inputArg, ...rest] = args;
  if (!inputArg) {
    throw new Error('usage: bun run scripts/pad-db.ts <input.db> --output <scratch.db> [--products n] [--sales n] [--purchases n]');
  }

  let output: string | undefined;
  const requested: Record<TableName, number> = { ...limits };
  for (let index = 0; index < rest.length; index += 2) {
    const option = rest[index];
    const value = rest[index + 1];
    if (!option || !value) throw new Error(`missing value for ${option ?? 'option'}`);
    if (option === '--output') {
      output = value;
      continue;
    }
    const name = option.slice(2) as TableName;
    if (!(name in limits)) throw new Error(`unknown option ${option}`);
    const count = Number(value);
    if (!Number.isSafeInteger(count) || count < 0 || count > 1_000_000) {
      throw new Error(`${option} must be an integer from 0 to 1000000`);
    }
    requested[name] = count;
  }
  if (!output) throw new Error('--output <scratch.db> is required');
  return { input: resolve(inputArg), output: resolve(output), requested };
}

function rejectProtectedPath(path: string): void {
  const protectedPath = resolve(repositoryRoot, basename(path));
  if (
    (protectedPath === resolve(repositoryRoot, 'dev.db') || protectedPath === resolve(repositoryRoot, 'app.db')) &&
    resolve(path) === protectedPath
  ) {
    throw new Error('refusing the repository root dev.db or app.db');
  }
}

function countRows(database: Database, table: TableName): number {
  const tableName = table === 'products' ? 'Product' : table === 'sales' ? 'Sale' : 'Purchase';
  return database.query(`SELECT count(*) AS count FROM "${tableName}"`).get() as { count: number }['count'];
}

function padTable(database: Database, table: TableName, minimum: number): void {
  const tableName = table === 'products' ? 'Product' : table === 'sales' ? 'Sale' : 'Purchase';
  const count = countRows(database, table);
  if (count >= minimum) return;

  const columns = database.query(`PRAGMA table_info("${tableName}")`).all() as Array<{ name: string }>;
  const copyColumns = columns.map(({ name }) => name).filter((name) => name !== 'id');
  if (!copyColumns.length) throw new Error(`${tableName} has no copyable columns`);
  const exemplar = database.query(`SELECT id FROM "${tableName}" ORDER BY rowid LIMIT 1`).get() as
    | { id: string }
    | null;
  if (!exemplar) throw new Error(`${tableName} needs at least one source row to pad`);

  const quotedColumns = copyColumns.map((column) => `"${column}"`).join(', ');
  const statement = database.query(
    `INSERT INTO "${tableName}" ("id", ${quotedColumns}) SELECT ?1, ${quotedColumns} FROM "${tableName}" WHERE id = ?2`,
  );
  for (let index = count; index < minimum; index += 1) {
    statement.run(crypto.randomUUID(), exemplar.id);
  }
}

function padDatabase(inputPath: string, outputPath: string, requested: Record<TableName, number>): void {
  const input = resolve(inputPath);
  const output = resolve(outputPath);
  if (!existsSync(input)) throw new Error('input database does not exist');
  rejectProtectedPath(input);
  rejectProtectedPath(output);
  if (realpathSync(input) === output) throw new Error('output path must differ from the input');
  if (existsSync(output)) throw new Error('scratch output already exists');

  mkdirSync(dirname(output), { recursive: true });
  copyFileSync(input, output);
  let database: Database | undefined;
  try {
    database = new Database(output);
    const scratchDatabase = database;
    const pad = database.transaction(() => {
      for (const table of Object.keys(limits) as TableName[]) {
        padTable(scratchDatabase, table, requested[table]);
      }
    });
    pad();
    database.close();
    database = undefined;
    console.log(`Scratch copy: ${output}`);
    console.log(`Products: ${countFile(output, 'products')}`);
    console.log(`Sales: ${countFile(output, 'sales')}`);
    console.log(`Purchases: ${countFile(output, 'purchases')}`);
  } catch (error) {
    database?.close();
    rmSync(output, { force: true });
    throw error;
  }
}

function countFile(path: string, table: TableName): number {
  const database = new Database(path, { readonly: true });
  try {
    return countRows(database, table);
  } finally {
    database.close();
  }
}

if (import.meta.main) {
  try {
    const parsed = parseArguments(Bun.argv.slice(2));
    padDatabase(parsed.input, parsed.output, parsed.requested);
  } catch (error) {
    console.error(error instanceof Error ? error.message : 'database padding failed');
    process.exitCode = 1;
  }
}
