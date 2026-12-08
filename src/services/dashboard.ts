import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

export const dashboardKeys = {
  totalSales: (inventoryId: string) =>
    ['dashboard', 'totalSales', inventoryId] as const,
  totalPurchases: (inventoryId: string) =>
    ['dashboard', 'totalPurchases', inventoryId] as const,
  totalProfit: (inventoryId: string) =>
    ['dashboard', 'totalProfit', inventoryId] as const,
  dueFromCustomers: (inventoryId: string) =>
    ['dashboard', 'dueFromCustomers', inventoryId] as const,
  dueToProviders: (inventoryId: string) =>
    ['dashboard', 'dueToProviders', inventoryId] as const,
  overduePayments: (inventoryId: string) =>
    ['dashboard', 'overduePayments', inventoryId] as const,
  expiringProducts: (inventoryId: string, days?: number) =>
    ['dashboard', 'expiringProducts', inventoryId, days] as const,
  lowStock: (inventoryId: string, threshold?: number) =>
    ['dashboard', 'lowStock', inventoryId, threshold] as const,
  topPayingCustomers: (inventoryId: string) =>
    ['dashboard', 'topPayingCustomers', inventoryId] as const,
  topPayingProviders: (inventoryId: string) =>
    ['dashboard', 'topPayingProviders', inventoryId] as const,
  monthlyChart: (inventoryId: string) =>
    ['dashboard', 'monthlyChart', inventoryId] as const,
};

export const getTotalSalesAmount = () =>
  backend.getTotalSalesAmount(getInventoryId()).then(unwrap);

export const getTotalPurchasesAmount = () =>
  backend.getTotalPurchasesAmount(getInventoryId()).then(unwrap);

export const getTotalProfit = () =>
  backend.getTotalProfit(getInventoryId()).then(unwrap);

export const getDueFromCustomers = () =>
  backend.getDueFromCustomers(getInventoryId()).then(unwrap);

export const getDueToProviders = () =>
  backend.getDueToProviders(getInventoryId()).then(unwrap);

export const getAllOverduePayments = () =>
  backend.getAllOverduePayments(getInventoryId()).then(unwrap);

export const getExpiringProducts = (days: number) =>
  backend.getExpiringProducts(getInventoryId(), days).then(unwrap);

export const getLowStockProducts = (threshold: number) =>
  backend.getLowStockProducts(getInventoryId(), threshold).then(unwrap);

export const getTopUpcomingPayingCustomers = () =>
  backend.getTopUpcomingPayingCustomers(getInventoryId()).then(unwrap);

export const getTopUpcomingPayingProviders = () =>
  backend.getTopUpcomingPayingProviders(getInventoryId()).then(unwrap);

export const getMonthlyChartData = () =>
  backend.getMonthlyChartData(getInventoryId()).then(unwrap);
