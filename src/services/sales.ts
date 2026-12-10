import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type { DataParams } from '@/models/params.ts';
import type { SaleFormData } from '@/models/sales-form.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import type { Sale } from '../../generated/prisma/browser.ts';
import type { SalesListResult } from '@/models/sales-list-result.ts';
import type { SaleItemRow } from '@/util/sale-edit-data.ts';
import type { SaleWhereInput } from '../../generated/prisma/models/Sale.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

export const saleKeys = {
  all: (inventoryId: string) => ['sales', inventoryId] as const,
  paginated: (inventoryId: string, params: unknown) =>
    ['sales', inventoryId, params] as const,
};

export const getAllSalesPaginated = (
  params: DataParams<
    Sale,
    SaleWhereInput & {
      itemsCount?: number;
      totalCost?: number;
      remainingCost?: number;
    }
  >,
) =>
  // Temporary cast until US4 (T024) builds the closed SaleListParams.
  backend
    .getAllSalesPaginated(getInventoryId(), params as never)
    .then(unwrap) as unknown as Promise<{ data: SalesListResult[]; total: number }>;

export const getAllSales = () =>
  backend.getAllSales(getInventoryId()).then(unwrap);

export const getSaleById = (id: string) => backend.getSaleById(id).then(unwrap);

// Temporary cast until US5 (T028) hydrates the item rows.
export const getAllSaleItems = (saleId: string) =>
  backend.getAllSaleItems(saleId).then(unwrap) as unknown as Promise<SaleItemRow[]>;

// Temporary cast until US7 (T036) hydrates the history rows.
export const getSalesByCustomerId = (customerId: string) =>
  backend
    .getSalesByCustomerId(getInventoryId(), customerId)
    .then(unwrap) as unknown as Promise<never[]>;

export const createSale = (sale: SaleFormData) =>
  // Temporary cast until US1 (T012) builds the closed SaleInput.
  backend.createSale(getInventoryId(), sale as never).then(unwrap);

// Temporary cast until US3 (T020) sends { amount, payDueDate }.
export const updateSale = (id: string, sale: Partial<Sale>) =>
  backend.updateSale(id, sale as never).then(unwrap);

export const updateSaleWithItems = (id: string, sale: SaleFormData) =>
  // Temporary cast until US2 (T016) builds the closed SaleInput.
  backend.updateSaleWithItems(getInventoryId(), id, sale as never).then(unwrap);

export const deleteSale = (id: string) => backend.deleteSale(id).then(unwrap);
