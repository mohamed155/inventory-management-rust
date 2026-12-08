import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';

export const inventoryKeys = {
  all: ['inventories'] as const,
};

export const getAllInventories = () => backend.getAllInventories().then(unwrap);

export const getInventoryById = (id: string) =>
  backend.getInventoryById(id).then(unwrap);

export const getInventoriesCount = () =>
  backend.getInventoriesCount().then(unwrap);

export const createInventory = (name: string) =>
  backend.createInventory(name).then(unwrap);

export const updateInventory = (id: string, name: string) =>
  backend.updateInventory(id, name).then(unwrap);

export const deleteInventory = (id: string) =>
  backend.deleteInventory(id).then(unwrap);
