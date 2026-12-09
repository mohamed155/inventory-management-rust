import { readFileSync } from 'node:fs';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const tauri = vi.hoisted(() => ({
  listen: vi.fn(),
  invoke: vi.fn(),
  minimize: vi.fn(),
  maximize: vi.fn(),
  close: vi.fn(),
  setTitle: vi.fn(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: tauri.invoke }));
vi.mock('@tauri-apps/api/event', () => ({ listen: tauri.listen }));
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    minimize: tauri.minimize,
    maximize: tauri.maximize,
    close: tauri.close,
    setTitle: tauri.setTitle,
  }),
}));

import { backend } from '@/lib/backend.ts';
import '@/i18n/i18n.ts';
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
  beforeEach(() => vi.clearAllMocks());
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

  it('wraps successful generated command results in the legacy response shape', async () => {
    const user = {
      id: 'u1',
      firstname: 'Ada',
      createdAt: '2026-01-01T00:00:00.000Z',
    };
    tauri.invoke.mockResolvedValueOnce(user);

    await expect(backend.signIn('ada', 'secret')).resolves.toEqual({
      success: true,
      data: user,
    });
    expect(tauri.invoke).toHaveBeenCalledWith(
      'sign_in',
      { username: 'ada', password: 'secret' },
      undefined,
    );
  });

  it('maps rejected AppErrors and unknown command failures to translated BackendErrors', async () => {
    tauri.invoke.mockRejectedValueOnce({
      code: 'USERNAME_TAKEN',
      detail: null,
    });
    await expect(
      backend.createUser({
        firstname: 'A',
        lastname: 'B',
        username: 'ada',
        password: 'secret',
      }),
    ).rejects.toMatchObject({
      code: 'USERNAME_TAKEN',
      message: new BackendError('USERNAME_TAKEN').message,
    });

    tauri.invoke.mockRejectedValueOnce('missing permission');
    await expect(backend.getUsersCount()).rejects.toMatchObject({
      code: 'INTERNAL',
      message: new BackendError('INTERNAL').message,
    });
  });

  it('routes every generated command through the backend adapter', async () => {
    const source = readFileSync(
      new URL('../../../src/lib/bindings.ts', import.meta.url),
      'utf8',
    );
    const commandsBlock =
      source.split('export const commands = {')[1]?.split('\n};')[0] ?? '';
    const methodNames = [
      ...commandsBlock.matchAll(/^\s*([A-Za-z][A-Za-z0-9]*):/gm),
    ].map((match) => match[1]);
    expect(methodNames.length).toBeGreaterThan(0);
    for (const name of methodNames) {
      tauri.invoke.mockResolvedValueOnce(null);
      const method = backend[name as keyof typeof backend] as (
        ...args: never[]
      ) => unknown;
      const result = method();
      await Promise.resolve(result);
      expect(tauri.invoke).toHaveBeenCalled();
      tauri.invoke.mockClear();
    }
  });

  it.each([
    ['platform', 'platform'],
    ['isMaximized', 'is_maximized'],
    ['restoreWindow', 'restore_window'],
  ] as const)(
    '%s invokes the %s generated command',
    async (method, command) => {
      tauri.invoke.mockResolvedValueOnce(
        method === 'platform' ? 'linux' : false,
      );
      const result = backend[method]();
      await Promise.resolve(result);
      expect(tauri.invoke).toHaveBeenCalledWith(command, undefined, undefined);
    },
  );

  it('does not call update subscribers', () => {
    const callback = vi.fn();
    backend.onUpdateAvailable(callback);
    backend.onUpdateDownloaded(callback);
    expect(callback).not.toHaveBeenCalled();
  });

  it('subscribes to window-maximized events and forwards the boolean payload', async () => {
    let handler: ((event: { payload: boolean }) => void) | undefined;
    tauri.listen.mockImplementation(
      async (_event: string, callback: typeof handler) => {
        handler = callback as typeof handler;
        return vi.fn();
      },
    );
    const callback = vi.fn();

    backend.onWindowMaximized(callback);
    await Promise.resolve();
    handler?.({ payload: true });

    expect(tauri.listen).toHaveBeenCalledWith(
      'window-maximized',
      expect.any(Function),
    );
    expect(callback).toHaveBeenCalledWith(true);
  });

  it.each([
    ['minimizeWindow', 'minimize'],
    ['maximizeWindow', 'maximize'],
    ['closeWindow', 'close'],
    ['setWindowTitle', 'setTitle'],
  ] as const)('%s calls the Tauri %s API', async (method, apiMethod) => {
    const result =
      method === 'setWindowTitle'
        ? backend.setWindowTitle('Window title')
        : backend[method]();
    await Promise.resolve(result);
    expect(tauri[apiMethod]).toHaveBeenCalledOnce();
  });

  it('declares every used Tauri window and event permission', () => {
    const capability = JSON.parse(
      readFileSync(
        new URL('../../../src-tauri/capabilities/main.json', import.meta.url),
        'utf8',
      ),
    ) as { permissions: string[] };
    expect(capability.permissions).toEqual(
      expect.arrayContaining([
        'core:window:allow-start-dragging',
        'core:window:allow-internal-toggle-maximize',
        'core:window:allow-minimize',
        'core:window:allow-maximize',
        'core:window:allow-close',
        'core:window:allow-set-title',
        'core:event:allow-listen',
        'core:event:allow-unlisten',
      ]),
    );
  });

  it('swallows Tauri API failures outside a Tauri webview', async () => {
    tauri.minimize.mockRejectedValueOnce(new Error('not in Tauri'));
    tauri.listen.mockRejectedValueOnce(new Error('not in Tauri'));
    tauri.close.mockImplementationOnce(() => {
      throw new Error('not in Tauri');
    });
    expect(() => backend.minimizeWindow()).not.toThrow();
    expect(() => backend.closeWindow()).not.toThrow();
    backend.onWindowMaximized(vi.fn());
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

  it('creates typed backend errors', () => {
    expect(new BackendError('NOT_IMPLEMENTED')).toBeInstanceOf(Error);
  });
});
