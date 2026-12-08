import { backend } from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';
import { hydrateDates } from '@/util/hydrate-dates.ts';

export const inventoryKeys = {
  all: ['inventories'] as const,
};

export const getAllInventories = () =>
  backend.getAllInventories().then(unwrap).then(hydrateDates);

export const getInventoryById = (id: string) =>
  backend.getInventoryById(id).then(unwrap).then(hydrateDates);

export const getInventoriesCount = () =>
  backend.getInventoriesCount().then(unwrap);

export const createInventory = (name: string) =>
  backend.createInventory(name).then(unwrap).then(hydrateDates);

export const updateInventory = (id: string, name: string) =>
  backend.updateInventory(id, name).then(unwrap).then(hydrateDates);

export const deleteInventory = (id: string) =>
  backend.deleteInventory(id).then(unwrap);
