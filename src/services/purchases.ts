import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type { DataParams } from '@/models/params.ts';
import type { PurchaseFormData } from '@/models/purchase-form.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import type { Purchase } from '../../generated/prisma/browser.ts';
import type { PurchaseWhereInput } from '../../generated/prisma/models/Purchase.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

export const purchaseKeys = {
  all: (inventoryId: string) => ['purchases', inventoryId] as const,
  paginated: (inventoryId: string, params: unknown) =>
    ['purchases', inventoryId, params] as const,
};

export const getAllPurchasesPaginated = (
  params: DataParams<
    Purchase,
    PurchaseWhereInput & {
      itemsCount?: number;
      totalCost?: number;
      remainingCost?: number;
    }
  >,
) => backend.getAllPurchasesPaginated(getInventoryId(), params).then(unwrap);

export const getAllPurchases = () =>
  backend.getAllPurchases(getInventoryId()).then(unwrap);

export const getPurchaseById = (id: string) =>
  backend.getPurchaseById(id).then(unwrap);

export const getAllPurchaseItems = (purchaseId: string) =>
  backend.getAllPurchaseItems(purchaseId).then(unwrap);

export const getPurchasesByProviderId = (providerId: string) =>
  backend.getPurchasesByProviderId(getInventoryId(), providerId).then(unwrap);

export const createPurchase = (purchase: PurchaseFormData) =>
  backend.createPurchase(getInventoryId(), purchase).then(unwrap);

export const updatePurchase = (id: string, purchase: Partial<Purchase>) =>
  backend.updatePurchase(id, purchase).then(unwrap);

export const updatePurchaseWithItems = (
  id: string,
  purchase: PurchaseFormData,
) =>
  backend.updatePurchaseWithItems(getInventoryId(), id, purchase).then(unwrap);

export const deletePurchase = (id: string) =>
  backend.deletePurchase(id).then(unwrap);
