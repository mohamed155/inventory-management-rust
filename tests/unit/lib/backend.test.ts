import { describe, expect, it, vi } from 'vitest';
import { backend } from '@/lib/backend.ts';
import { BackendError } from '@/lib/backend-errors.ts';

const bridgeMethods = [
  'isMaximized',
  'platform',
  'onWindowMaximized',
  'onUpdateAvailable',
  'onUpdateDownloaded',
  'downloadUpdate',
  'installUpdate',
  'closeWindow',
  'maximizeWindow',
  'minimizeWindow',
  'restoreWindow',
  'getAllInventories',
  'getInventoryById',
  'getInventoriesCount',
  'createInventory',
  'updateInventory',
  'deleteInventory',
  'createUser',
  'getUsers',
  'getUserById',
  'getUserByUsername',
  'getUsersCount',
  'signIn',
  'updateUser',
  'deleteUser',
  'getAllProductsPaginated',
  'getAllProducts',
  'getProductById',
  'createProduct',
  'updateProduct',
  'deleteProduct',
  'getAllProductBatchesPaginated',
  'getAllProductBatches',
  'getProductBatchById',
  'createProductBatch',
  'updateProductBatch',
  'deleteProductBatch',
  'getAllCustomersPaginated',
  'getAllCustomers',
  'getCustomerById',
  'createCustomer',
  'updateCustomer',
  'deleteCustomer',
  'getAllProvidersPaginated',
  'getAllProviders',
  'getProviderById',
  'createProvider',
  'updateProvider',
  'deleteProvider',
  'getAllPurchasesPaginated',
  'getAllPurchases',
  'getPurchaseById',
  'createPurchase',
  'updatePurchase',
  'updatePurchaseWithItems',
  'deletePurchase',
  'getAllPurchaseItems',
  'getPurchasesByProviderId',
  'getAllSalesPaginated',
  'getAllSales',
  'getSaleById',
  'createSale',
  'updateSale',
  'updateSaleWithItems',
  'deleteSale',
  'getAllSaleItems',
  'getSalesByCustomerId',
  'getDueFromCustomers',
  'getDueToProviders',
  'getTotalProfit',
  'getTotalPurchasesAmount',
  'getTotalSalesAmount',
  'getAllOverduePayments',
  'getExpiringProducts',
  'getLowStockProducts',
  'getTopUpcomingPayingCustomers',
  'getTopUpcomingPayingProviders',
  'getMonthlyChartData',
  'setWindowTitle',
] as const;

const outOfScopeMethods = [
  'getDueFromCustomers',
  'getDueToProviders',
  'getTotalProfit',
  'getTotalPurchasesAmount',
  'getTotalSalesAmount',
  'getAllOverduePayments',
  'getExpiringProducts',
  'getLowStockProducts',
  'getTopUpcomingPayingCustomers',
  'getTopUpcomingPayingProviders',
  'getMonthlyChartData',
  'getAllProductsPaginated',
  'getAllProducts',
  'getProductById',
  'createProduct',
  'updateProduct',
  'deleteProduct',
  'getAllProductBatchesPaginated',
  'getAllProductBatches',
  'getProductBatchById',
  'createProductBatch',
  'updateProductBatch',
  'deleteProductBatch',
  'getAllCustomersPaginated',
  'getAllCustomers',
  'getCustomerById',
  'createCustomer',
  'updateCustomer',
  'deleteCustomer',
  'getAllProvidersPaginated',
  'getAllProviders',
  'getProviderById',
  'createProvider',
  'updateProvider',
  'deleteProvider',
  'getAllPurchasesPaginated',
  'getAllPurchases',
  'getPurchaseById',
  'createPurchase',
  'updatePurchase',
  'updatePurchaseWithItems',
  'deletePurchase',
  'getAllPurchaseItems',
  'getPurchasesByProviderId',
  'getAllSalesPaginated',
  'getAllSales',
  'getSaleById',
  'createSale',
  'updateSale',
  'updateSaleWithItems',
  'deleteSale',
  'getAllSaleItems',
  'getSalesByCustomerId',
] as const;

describe('backend adapter', () => {
  it('owns exactly the legacy bridge methods and the translated window title method', () => {
    expect(Object.keys(backend).sort()).toEqual([...bridgeMethods].sort());
  });

  it('rejects every out-of-scope data method with a translated NOT_IMPLEMENTED error', async () => {
    for (const method of outOfScopeMethods) {
      const invoke = backend[method] as () => Promise<unknown>;
      await expect(invoke()).rejects.toMatchObject({
        code: 'NOT_IMPLEMENTED',
        message: 'هذه الميزة غير متاحة بعد',
      });
    }
  });

  it('does not call update subscribers', () => {
    const callback = vi.fn();
    backend.onUpdateAvailable(callback);
    backend.onUpdateDownloaded(callback);
    expect(callback).not.toHaveBeenCalled();
  });

  it('creates typed backend errors', () => {
    expect(new BackendError('NOT_IMPLEMENTED')).toBeInstanceOf(Error);
  });
});
