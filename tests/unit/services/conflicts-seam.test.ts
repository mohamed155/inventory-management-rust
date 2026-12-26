// @vitest-environment node
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import {
  listConflictBatches,
  listConflictCustomers,
  listConflictProviders,
} from '@/services/conflicts.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

const ok = <T>(data: T) => ({ success: true as const, data });

describe('one seam to the backend (constitution III)', () => {
  it('no conflict screen calls the backend itself', () => {
    const root = join(process.cwd(), 'src/components/conflicts');
    const direct = readdirSync(root, { recursive: true, encoding: 'utf8' })
      .filter((file) => /\.tsx?$/.test(file))
      .filter((file) =>
        /import\s*\{[^}]*(?<!type )\bbackend\b[^}]*\}\s*from\s*'@\/lib\/backend\.ts'/.test(
          readFileSync(join(root, file), 'utf8'),
        ),
      );

    expect(direct).toEqual([]);
  });

  it('reads the choices of the conflict’s own inventory, not the active one', async () => {
    useInventoryStore.setState({ activeInventoryId: 'active' });
    const batch = { id: 'b1', productId: 'p1', quantity: 1, product: { name: 'Tea' } };
    const backend = stubBackend({
      getAllProductBatches: vi.fn().mockResolvedValue(ok([batch])),
      getAllCustomers: vi.fn().mockResolvedValue(ok([{ id: 'c1', firstname: 'Mona', lastname: 'Ali' }])),
      getAllProviders: vi.fn().mockResolvedValue(ok([{ id: 'r1', name: 'Nile' }])),
    });

    expect(await listConflictBatches('other')).toEqual([batch]);
    expect(await listConflictCustomers('other')).toEqual([['c1', 'Mona Ali']]);
    expect(await listConflictProviders('other')).toEqual([['r1', 'Nile']]);
    for (const read of [backend.getAllProductBatches, backend.getAllCustomers, backend.getAllProviders]) {
      expect(read).toHaveBeenCalledWith('other');
    }
  });
});
