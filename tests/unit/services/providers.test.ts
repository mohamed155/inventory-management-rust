import { useCurrentUserStore } from '@/store/user.store.ts';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import type { DataParams } from '@/models/params.ts';
import type { Provider } from '../../../generated/prisma/browser.ts';
import type { ProviderWhereInput } from '../../../generated/prisma/models/Provider.ts';

const wireProvider = (id: string) => ({
  id,
  name: `Provider ${id}`,
  phone: null,
  address: null,
  inventoryId: 'inventory-7',
  createdAt: '2026-01-01T00:00:00.000Z',
  updatedAt: '2026-01-02T00:00:00.000Z',
});

afterEach(() => {
  vi.unstubAllGlobals();
  useInventoryStore.setState({ activeInventoryId: null });
});

beforeEach(() => {
  useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
});

afterEach(() => {
  useCurrentUserStore.setState({ currentUser: null });
});

describe('providers service', () => {
  it('maps closed list params and hydrates every paged provider', async () => {
    useInventoryStore.setState({ activeInventoryId: 'inventory-7' });
    const mock = stubBackend({
      getAllProvidersPaginated: vi.fn().mockResolvedValue({
        success: true,
        data: { data: [wireProvider('p1'), wireProvider('p2')], total: 2 },
      }),
    });
    const { getAllProvidersPaginated } = await import(
      '../../../src/services/providers.ts'
    );
    const params = {
      page: 2,
      orderProperty: 'phone',
      orderDirection: 'asc',
      filter: {
        name: { contains: '' },
        phone: { contains: '010' },
        address: { contains: ' ' },
      },
    } as unknown as DataParams<Provider, ProviderWhereInput>;

    const result = await getAllProvidersPaginated(params);

    expect(mock.getAllProvidersPaginated).toHaveBeenCalledWith('inventory-7', {
      page: 2,
      sort: 'phone',
      direction: 'asc',
      filter: { phone: '010', address: ' ' },
    });
    expect(result.data).toHaveLength(2);
    for (const row of result.data) {
      expect(row.createdAt).toBeInstanceOf(Date);
      expect(row.updatedAt).toBeInstanceOf(Date);
    }
  });

  it('drops unsupported sort columns', async () => {
    const mock = stubBackend();
    const { getAllProvidersPaginated } = await import(
      '../../../src/services/providers.ts'
    );

    await getAllProvidersPaginated({
      page: 1,
      orderProperty: 'createdAt',
      filter: {},
    } as DataParams<Provider, ProviderWhereInput>);

    expect(mock.getAllProvidersPaginated).toHaveBeenCalledWith('', {
      page: 1,
      filter: {},
    });
  });

  it('hydrates create and update results and sends only provider input fields', async () => {
    useInventoryStore.setState({ activeInventoryId: 'inventory-7' });
    const row = wireProvider('p1');
    const mock = stubBackend({
      createProvider: vi.fn().mockResolvedValue({ success: true, data: row }),
      updateProvider: vi.fn().mockResolvedValue({ success: true, data: row }),
    });
    const { createProvider, updateProvider } = await import(
      '../../../src/services/providers.ts'
    );
    const input = {
      name: 'Analytical Engines Ltd',
      phone: '0100',
      address: 'London',
      id: 'p1',
      inventoryId: 'old-inventory',
      createdAt: new Date(),
      updatedAt: new Date(),
    } as Provider;

    const created = await createProvider(input);
    const updated = await updateProvider('p1', input);

    expect(mock.createProvider).toHaveBeenCalledWith('inventory-7', {
      name: 'Analytical Engines Ltd',
      phone: '0100',
      address: 'London',
    }, 'user-1');
    expect(mock.updateProvider).toHaveBeenCalledWith('p1', {
      name: 'Analytical Engines Ltd',
      phone: '0100',
      address: 'London',
    }, 'user-1');
    expect(created.createdAt).toBeInstanceOf(Date);
    expect(updated.updatedAt).toBeInstanceOf(Date);
  });

  it('loads picker contacts and hydrates lookups while preserving null', async () => {
    const mock = stubBackend({
      getAllProviders: vi.fn().mockResolvedValue({
        success: true,
        data: [{ id: 'p1', name: 'Analytical Engines Ltd' }],
      }),
      getProviderById: vi
        .fn()
        .mockResolvedValueOnce({ success: true, data: wireProvider('p1') })
        .mockResolvedValueOnce({ success: true, data: null }),
    });
    const { getAllProviders, getProviderById } = await import(
      '../../../src/services/providers.ts'
    );

    await expect(getAllProviders()).resolves.toEqual([
      { id: 'p1', name: 'Analytical Engines Ltd' },
    ]);
    const found = await getProviderById('p1');
    const missing = await getProviderById('missing');

    expect(mock.getAllProviders).toHaveBeenCalledWith('');
    expect(mock.getProviderById).toHaveBeenCalledWith('p1');
    expect(found?.createdAt).toBeInstanceOf(Date);
    expect(found?.updatedAt).toBeInstanceOf(Date);
    expect(missing).toBeNull();
  });

  it('hydrates the deleted provider returned by the adapter', async () => {
    const mock = stubBackend({
      deleteProvider: vi.fn().mockResolvedValue({
        success: true,
        data: wireProvider('p1'),
      }),
    });
    const { deleteProvider } = await import('../../../src/services/providers.ts');

    const deleted = await deleteProvider('p1');

    expect(mock.deleteProvider).toHaveBeenCalledWith('p1', 'user-1');
    expect(deleted.createdAt).toBeInstanceOf(Date);
  });
});
