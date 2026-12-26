import { backend } from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';
import type { CurrencyCode } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { hydrateDates } from '@/util/hydrate-dates.ts';
import { afterWrite } from '@/lib/local-writes.ts';

const currentUserId = () => useCurrentUserStore.getState().currentUser?.id ?? '';

export const inventoryKeys = {
  all: ['inventories'] as const,
};

export const getAllInventories = () =>
  backend.getAllInventories().then(unwrap).then(hydrateDates);

export const getInventoryById = (id: string) =>
  backend.getInventoryById(id).then(unwrap).then(hydrateDates);

export const getInventoriesCount = () =>
  backend.getInventoriesCount().then(unwrap);

export const createInventory = (name: string, currency: CurrencyCode | null = null) =>
  backend.createInventory(name, currency, currentUserId()).then(unwrap).then(afterWrite).then(hydrateDates);

export const updateInventory = (id: string, name: string) =>
  backend.updateInventory(id, name, null, currentUserId()).then(unwrap).then(afterWrite).then(hydrateDates);

export const updateInventoryCurrency = (id: string, currency: CurrencyCode) =>
  backend.updateInventory(id, null, currency, currentUserId()).then(unwrap).then(afterWrite).then(hydrateDates);

export const deleteInventory = (id: string) =>
  backend.deleteInventory(id, currentUserId()).then(unwrap).then(afterWrite);
