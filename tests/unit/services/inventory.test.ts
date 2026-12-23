import { useCurrentUserStore } from '@/store/user.store.ts';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';

const ok = <T>(data: T) => ({ success: true as const, data });

const createdAt = '2026-12-01T10:00:00.000Z';
const updatedAt = '2026-12-02T11:30:00.000Z';
const inventory = { id: 'inventory-1', name: 'Main', createdAt, updatedAt };

const expectDates = (value: { createdAt: unknown; updatedAt: unknown }) => {
  expect(value.createdAt).toBeInstanceOf(Date);
  expect(value.updatedAt).toBeInstanceOf(Date);
  expect(value.createdAt).toEqual(new Date(createdAt));
  expect(value.updatedAt).toEqual(new Date(updatedAt));
};

beforeEach(() => {
  useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
});

afterEach(() => {
  useCurrentUserStore.setState({ currentUser: null });
});

describe('inventory service', () => {
  it('delegates and converts dates for lists and single records', async () => {
    const mock = stubBackend({
      getAllInventories: vi.fn().mockResolvedValue(ok([inventory])),
      getInventoryById: vi.fn().mockResolvedValue(ok(inventory)),
    });
    const service = await import('../../../src/services/inventory.ts');

    const all = await service.getAllInventories();
    const byId = await service.getInventoryById('inventory-1');
    expect(mock.getAllInventories).toHaveBeenCalledOnce();
    expect(mock.getInventoryById).toHaveBeenCalledWith('inventory-1');
    expectDates(all[0]);
    expectDates(byId!);

    stubBackend({ getInventoryById: vi.fn().mockResolvedValue(ok(null)) });
    const absent = await service.getInventoryById('missing');
    expect(absent).toBeNull();
  });

  it('delegates count and delete operations with their unwrapped results', async () => {
    const mock = stubBackend({
      getInventoriesCount: vi.fn().mockResolvedValue(ok(3)),
      deleteInventory: vi.fn().mockResolvedValue(ok(undefined)),
    });
    const service = await import('../../../src/services/inventory.ts');
    await expect(service.getInventoriesCount()).resolves.toBe(3);
    await expect(
      service.deleteInventory('inventory-1'),
    ).resolves.toBeUndefined();
    expect(mock.getInventoriesCount).toHaveBeenCalledOnce();
    expect(mock.deleteInventory).toHaveBeenCalledWith('inventory-1', 'user-1');
  });

  it('converts dates returned by create and update', async () => {
    const mock = stubBackend({
      createInventory: vi.fn().mockResolvedValue(ok(inventory)),
      updateInventory: vi.fn().mockResolvedValue(ok(inventory)),
    });
    const service = await import('../../../src/services/inventory.ts');
    const created = await service.createInventory('Main');
    const updated = await service.updateInventory('inventory-1', 'Main');
    expect(mock.createInventory).toHaveBeenCalledWith('Main', null, 'user-1');
    expect(mock.updateInventory).toHaveBeenCalledWith('inventory-1', 'Main', null, 'user-1');
    expectDates(created);
    expectDates(updated);
  });
});
