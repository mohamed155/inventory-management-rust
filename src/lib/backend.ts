import type { IpcResponse } from './ipc.ts';
import { commands } from './bindings.ts';
import type {
  CustomerInput_Deserialize as CustomerInput,
  CustomerListParams_Deserialize as CustomerListParams,
  CustomerPick,
  Customer_Serialize as CustomerDto,
  BatchWithProduct_Serialize as BatchWithProductDto,
  Inventory as InventoryBinding,
  NewUser,
  Page as IpcPage,
  ProductBatchInput_Deserialize as ProductBatchInput,
  ProductBatchListParams_Deserialize as ProductBatchListParams,
  ProductBatch_Serialize as ProductBatchDto,
  ProductPick,
  PlatformValue,
  ProviderInput_Deserialize as ProviderInput,
  ProviderListParams_Deserialize as ProviderListParams,
  ProviderPick,
  Provider_Serialize as ProviderDto,
  SafeUser,
  StockRow_Serialize as StockRowDto,
  UserUpdate,
} from './bindings.ts';
export type {
  AppError,
  CustomerInput_Deserialize as CustomerInput,
  CustomerListParams_Deserialize as CustomerListParams,
  CustomerPick,
  Customer_Serialize as CustomerDto,
  BatchWithProduct_Serialize as BatchWithProductDto,
  ErrorCode,
  Inventory as InventoryDto,
  NewUser,
  Page as IpcPage,
  ProductBatchInput_Deserialize as ProductBatchInput,
  ProductBatchListParams_Deserialize as ProductBatchListParams,
  ProductBatch_Serialize as ProductBatchDto,
  ProductPick,
  PlatformValue,
  ProviderInput_Deserialize as ProviderInput,
  ProviderListParams_Deserialize as ProviderListParams,
  ProviderPick,
  Provider_Serialize as ProviderDto,
  SafeUser,
  StockRow_Serialize as StockRowDto,
  UserUpdate,
} from './bindings.ts';
export type Inventory = Omit<InventoryBinding, 'createdAt' | 'updatedAt'> & {
  createdAt: Date;
  updatedAt: Date;
};
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { BackendError, isBackendErrorCode } from './backend-errors.ts';
import type { DataParams } from '@/models/params.ts';
import type { PurchaseFormData } from '@/models/purchase-form.ts';
import type { PurchasesListResult } from '@/models/purchases-list-result.ts';
import type { SaleFormData } from '@/models/sales-form.ts';
import type { SalesListResult } from '@/models/sales-list-result.ts';
import type {
  Product,
  ProductBatch,
  Purchase,
  PurchaseItem,
  Sale,
  SaleItem,
} from '../../generated/prisma/browser.ts';
import type { ProductWhereInput } from '../../generated/prisma/models/Product.ts';
import type { PurchaseWhereInput } from '../../generated/prisma/models/Purchase.ts';
import type { SaleWhereInput } from '../../generated/prisma/models/Sale.ts';

export interface BackendApi {
  setWindowTitle: (title: string) => void;
  platform: () => Promise<PlatformValue>;

  // window properties
  isMaximized: () => Promise<boolean>;
  onWindowMaximized: (callback: (isMaximized: boolean) => void) => void;
  onUpdateAvailable: (callback: () => void) => void;
  onUpdateDownloaded: (callback: () => void) => void;
  downloadUpdate: () => void;
  installUpdate: () => void;

  // window actions
  closeWindow: () => void;
  maximizeWindow: () => void;
  minimizeWindow: () => void;
  restoreWindow: () => void;

  // inventory actions
  getAllInventories: () => Promise<IpcResponse<InventoryBinding[]>>;
  getInventoryById: (
    id: string,
  ) => Promise<IpcResponse<InventoryBinding | null>>;
  getInventoriesCount: () => Promise<IpcResponse<number>>;
  createInventory: (name: string) => Promise<IpcResponse<InventoryBinding>>;
  updateInventory: (
    id: string,
    name: string,
  ) => Promise<IpcResponse<InventoryBinding>>;
  deleteInventory: (id: string) => Promise<IpcResponse<void>>;

  // dashboard actions
  getDueFromCustomers: (inventoryId: string) => Promise<IpcResponse<number>>;
  getDueToProviders: (inventoryId: string) => Promise<IpcResponse<number>>;
  getTotalProfit: (inventoryId: string) => Promise<IpcResponse<number>>;
  getTotalPurchasesAmount: (
    inventoryId: string,
  ) => Promise<IpcResponse<number>>;
  getTotalSalesAmount: (inventoryId: string) => Promise<IpcResponse<number>>;
  getAllOverduePayments: (
    inventoryId: string,
  ) => Promise<IpcResponse<{ totalRemainingAmount: number; count: number }>>;
  getExpiringProducts: (
    inventoryId: string,
    days?: number,
  ) => Promise<
    IpcResponse<{ name: string; expirationDate: string; quantity: number }[]>
  >;
  getLowStockProducts: (
    inventoryId: string,
    threshold?: number,
  ) => Promise<IpcResponse<{ name: string; totalQuantity: number }[]>>;
  getTopUpcomingPayingCustomers: (inventoryId: string) => Promise<
    IpcResponse<
      {
        name: string;
        phone: string;
        payDueDate: string;
        amountDue: number;
      }[]
    >
  >;
  getTopUpcomingPayingProviders: (inventoryId: string) => Promise<
    IpcResponse<
      {
        name: string;
        phone: string;
        payDueDate: string;
        amountDue: number;
      }[]
    >
  >;
  getMonthlyChartData: (
    inventoryId: string,
  ) => Promise<
    IpcResponse<
      { month: string; sales: number; purchases: number; profit: number }[]
    >
  >;

  // users actions
  getUsers: () => Promise<IpcResponse<SafeUser[]>>;
  getUserById: (id: string) => Promise<IpcResponse<SafeUser | null>>;
  getUserByUsername: (
    username: string,
  ) => Promise<IpcResponse<SafeUser | null>>;
  getUsersCount: () => Promise<IpcResponse<number>>;
  createUser: (user: NewUser) => Promise<IpcResponse<SafeUser>>;
  updateUser: (id: string, data: UserUpdate) => Promise<IpcResponse<SafeUser>>;
  deleteUser: (id: string) => Promise<IpcResponse<SafeUser>>;
  signIn: (
    username: string,
    password: string,
  ) => Promise<IpcResponse<SafeUser | null>>;

  // products actions
  getAllProductsPaginated: (
    inventoryId: string,
    params: DataParams<Product, ProductWhereInput>,
  ) => Promise<IpcResponse<{ data: Product[]; total: number }>>;
  getAllProducts: (
    inventoryId: string,
  ) => Promise<IpcResponse<ProductPick[]>>;
  getProductById: (id: string) => Promise<IpcResponse<Product | null>>;
  createProduct: (
    inventoryId: string,
    product: Product,
  ) => Promise<IpcResponse<Product>>;
  updateProduct: (
    id: string,
    product: Product,
  ) => Promise<IpcResponse<Product>>;
  deleteProduct: (id: string) => Promise<IpcResponse<Product>>;

  // product batches actions
  getAllProductBatchesPaginated: (
    inventoryId: string,
    params: ProductBatchListParams,
  ) => Promise<IpcResponse<IpcPage<StockRowDto>>>;
  getAllProductBatches: (
    inventoryId: string,
  ) => Promise<IpcResponse<BatchWithProductDto[]>>;
  getProductBatchById: (
    id: string,
  ) => Promise<IpcResponse<(Product & ProductBatch) | null>>;
  createProductBatch: (
    inventoryId: string,
    input: ProductBatchInput,
  ) => Promise<IpcResponse<ProductBatchDto>>;
  updateProductBatch: (
    id: string,
    input: ProductBatchInput,
  ) => Promise<IpcResponse<ProductBatchDto>>;
  deleteProductBatch: (
    id: string,
  ) => Promise<IpcResponse<ProductBatchDto>>;

  // customer actions
  getAllCustomersPaginated: (
    inventoryId: string,
    params: CustomerListParams,
  ) => Promise<IpcResponse<IpcPage<CustomerDto>>>;
  getAllCustomers: (inventoryId: string) => Promise<IpcResponse<CustomerPick[]>>;
  getCustomerById: (id: string) => Promise<IpcResponse<CustomerDto | null>>;
  createCustomer: (
    inventoryId: string,
    customer: CustomerInput,
  ) => Promise<IpcResponse<CustomerDto>>;
  updateCustomer: (
    id: string,
    customer: CustomerInput,
  ) => Promise<IpcResponse<CustomerDto>>;
  deleteCustomer: (id: string) => Promise<IpcResponse<CustomerDto>>;

  // provider actions
  getAllProvidersPaginated: (
    inventoryId: string,
    params: ProviderListParams,
  ) => Promise<IpcResponse<IpcPage<ProviderDto>>>;
  getAllProviders: (inventoryId: string) => Promise<IpcResponse<ProviderPick[]>>;
  getProviderById: (id: string) => Promise<IpcResponse<ProviderDto | null>>;
  createProvider: (
    inventoryId: string,
    provider: ProviderInput,
  ) => Promise<IpcResponse<ProviderDto>>;
  updateProvider: (
    id: string,
    provider: ProviderInput,
  ) => Promise<IpcResponse<ProviderDto>>;
  deleteProvider: (id: string) => Promise<IpcResponse<ProviderDto>>;

  // purchase actions
  getAllPurchasesPaginated: (
    inventoryId: string,
    params: DataParams<
      Purchase,
      PurchaseWhereInput & {
        itemsCount?: number;
        totalCost?: number;
        remainingCost?: number;
      }
    >,
  ) => Promise<IpcResponse<{ data: PurchasesListResult[]; total: number }>>;
  getAllPurchases: (
    inventoryId: string,
  ) => Promise<IpcResponse<Pick<Purchase, 'id' | 'name'>[]>>;
  getPurchaseById: (id: string) => Promise<IpcResponse<Purchase | null>>;
  createPurchase: (
    inventoryId: string,
    purchase: PurchaseFormData,
  ) => Promise<IpcResponse<Purchase>>;
  updatePurchase: (
    id: string,
    purchase: Partial<Purchase>,
  ) => Promise<IpcResponse<Purchase>>;
  updatePurchaseWithItems: (
    inventoryId: string,
    id: string,
    purchase: PurchaseFormData,
  ) => Promise<IpcResponse<Purchase>>;
  deletePurchase: (id: string) => Promise<IpcResponse<Purchase>>;
  getAllPurchaseItems: (
    purchaseId: string,
  ) => Promise<IpcResponse<(PurchaseItem & Product & ProductBatch)[]>>;
  getPurchasesByProviderId: (
    inventoryId: string,
    providerId: string,
  ) => Promise<
    IpcResponse<
      {
        id: string;
        date: Date;
        payDueDate: Date;
        totalCost: number;
        paidAmount: number;
        remainingCost: number;
        items: { name: string; quantity: number }[];
      }[]
    >
  >;

  // sales actions
  getAllSalesPaginated: (
    inventoryId: string,
    params: DataParams<
      Sale,
      SaleWhereInput & {
        itemsCount?: number;
        totalCost?: number;
        remainingCost?: number;
      }
    >,
  ) => Promise<IpcResponse<{ data: SalesListResult[]; total: number }>>;
  getAllSales: (
    inventoryId: string,
  ) => Promise<IpcResponse<Pick<Sale, 'id' | 'name'>[]>>;
  getSaleById: (id: string) => Promise<IpcResponse<Sale | null>>;
  createSale: (
    inventoryId: string,
    sale: SaleFormData,
  ) => Promise<IpcResponse<Sale>>;
  updateSale: (id: string, sale: Partial<Sale>) => Promise<IpcResponse<Sale>>;
  updateSaleWithItems: (
    inventoryId: string,
    id: string,
    sale: SaleFormData,
  ) => Promise<IpcResponse<Sale>>;
  deleteSale: (id: string) => Promise<IpcResponse<Sale>>;
  getAllSaleItems: (
    saleId: string,
  ) => Promise<IpcResponse<(SaleItem & Product & ProductBatch)[]>>;
  getSalesByCustomerId: (
    inventoryId: string,
    customerId: string,
  ) => Promise<
    IpcResponse<
      {
        id: string;
        date: Date;
        payDueDate: Date;
        totalCost: number;
        paidAmount: number;
        remainingCost: number;
        items: { name: string; quantity: number }[];
      }[]
    >
  >;
}

const toBackendError = (error: unknown): BackendError => {
  const code =
    typeof error === 'object' &&
    error !== null &&
    'code' in error &&
    typeof error.code === 'string' &&
    isBackendErrorCode(error.code)
      ? error.code
      : 'INTERNAL';
  return new BackendError(code);
};

const runCommand = async <T>(command: Promise<T>): Promise<T> => {
  try {
    return await command;
  } catch (error) {
    throw toBackendError(error);
  }
};

export async function wrapCommandResult<T>(
  command: Promise<T>,
): Promise<IpcResponse<T>> {
  return { success: true, data: await runCommand(command) };
}

const rejectNotImplemented = (..._args: unknown[]): Promise<never> =>
  Promise.reject(new BackendError('NOT_IMPLEMENTED'));

const noop = (): void => undefined;

const safelyInvoke = (operation: () => Promise<unknown> | unknown): void => {
  try {
    const result = operation();
    if (result instanceof Promise) {
      void result.catch(() => undefined);
    }
  } catch {
    // Native window APIs are unavailable outside a Tauri webview.
  }
};

const onWindowMaximized: BackendApi['onWindowMaximized'] = (callback) => {
  safelyInvoke(() =>
    listen<boolean>('window-maximized', (event) => callback(event.payload)),
  );
};

const minimizeWindow: BackendApi['minimizeWindow'] = () =>
  safelyInvoke(() => getCurrentWindow().minimize());
const maximizeWindow: BackendApi['maximizeWindow'] = () =>
  safelyInvoke(() => getCurrentWindow().maximize());
const closeWindow: BackendApi['closeWindow'] = () =>
  safelyInvoke(() => getCurrentWindow().close());
const setWindowTitle: BackendApi['setWindowTitle'] = (title) =>
  safelyInvoke(() => getCurrentWindow().setTitle(title));

export const backend: BackendApi = {
  setWindowTitle,
  isMaximized: () => runCommand(commands.isMaximized()),
  platform: () => runCommand(commands.platform()),
  onWindowMaximized,
  onUpdateAvailable: noop,
  onUpdateDownloaded: noop,
  downloadUpdate: noop,
  installUpdate: noop,
  closeWindow,
  maximizeWindow,
  minimizeWindow,
  restoreWindow: () => safelyInvoke(() => runCommand(commands.restoreWindow())),
  getAllInventories: () => wrapCommandResult(commands.getAllInventories()),
  getInventoryById: (id) => wrapCommandResult(commands.getInventoryById(id)),
  getInventoriesCount: () => wrapCommandResult(commands.getInventoriesCount()),
  createInventory: (name) => wrapCommandResult(commands.createInventory(name)),
  updateInventory: (id, name) =>
    wrapCommandResult(commands.updateInventory(id, name)),
  deleteInventory: async (id) => {
    await runCommand(commands.deleteInventory(id));
    return { success: true, data: undefined };
  },
  createUser: (user) => wrapCommandResult(commands.createUser(user)),
  getUsers: () => wrapCommandResult(commands.getUsers()),
  getUserById: (id) => wrapCommandResult(commands.getUserById(id)),
  getUserByUsername: (username) =>
    wrapCommandResult(commands.getUserByUsername(username)),
  getUsersCount: () => wrapCommandResult(commands.getUsersCount()),
  signIn: (username, password) =>
    wrapCommandResult(commands.signIn(username, password)),
  updateUser: (id, data) => wrapCommandResult(commands.updateUser(id, data)),
  deleteUser: (id) => wrapCommandResult(commands.deleteUser(id)),
  getAllProductsPaginated: rejectNotImplemented,
  getAllProducts: (inventoryId) =>
    wrapCommandResult(commands.getProducts(inventoryId)),
  getProductById: rejectNotImplemented,
  createProduct: rejectNotImplemented,
  updateProduct: rejectNotImplemented,
  deleteProduct: rejectNotImplemented,
  getAllProductBatchesPaginated: (inventoryId, params) =>
    wrapCommandResult(commands.getProductBatchesPaginated(inventoryId, params)),
  getAllProductBatches: (inventoryId) =>
    wrapCommandResult(commands.getProductBatches(inventoryId)),
  getProductBatchById: rejectNotImplemented,
  createProductBatch: (inventoryId, input) =>
    wrapCommandResult(commands.createProductBatch(inventoryId, input)),
  updateProductBatch: (id, input) =>
    wrapCommandResult(commands.updateProductBatch(id, input)),
  deleteProductBatch: (id) =>
    wrapCommandResult(commands.deleteProductBatch(id)),
  getAllCustomersPaginated: (inventoryId, params) =>
    wrapCommandResult(commands.getCustomersPaginated(inventoryId, params)),
  getAllCustomers: (inventoryId) =>
    wrapCommandResult(commands.getCustomers(inventoryId)),
  getCustomerById: (id) =>
    wrapCommandResult(commands.getCustomerById(id)),
  createCustomer: (inventoryId, customer) =>
    wrapCommandResult(commands.createCustomer(inventoryId, customer)),
  updateCustomer: (id, customer) =>
    wrapCommandResult(commands.updateCustomer(id, customer)),
  deleteCustomer: (id) => wrapCommandResult(commands.deleteCustomer(id)),
  getAllProvidersPaginated: (inventoryId, params) =>
    wrapCommandResult(commands.getProvidersPaginated(inventoryId, params)),
  getAllProviders: (inventoryId) =>
    wrapCommandResult(commands.getProviders(inventoryId)),
  getProviderById: (id) => wrapCommandResult(commands.getProviderById(id)),
  createProvider: (inventoryId, provider) =>
    wrapCommandResult(commands.createProvider(inventoryId, provider)),
  updateProvider: (id, provider) =>
    wrapCommandResult(commands.updateProvider(id, provider)),
  deleteProvider: (id) => wrapCommandResult(commands.deleteProvider(id)),
  // Temporary casts: the purchase adapter types still use Prisma shapes until each
  // story (specs/004-purchases T011, T015, T019, T023, T027, T031, T035) moves them.
  getAllPurchasesPaginated: (inventoryId, params) =>
    wrapCommandResult(
      commands.getPurchasesPaginated(inventoryId, params as never),
    ) as never,
  getAllPurchases: rejectNotImplemented,
  getPurchaseById: rejectNotImplemented,
  createPurchase: (inventoryId, purchase) =>
    wrapCommandResult(
      commands.createPurchase(inventoryId, purchase as never),
    ) as never,
  updatePurchase: (id, payment) =>
    wrapCommandResult(commands.updatePurchase(id, payment)),
  updatePurchaseWithItems: (inventoryId, id, purchase) =>
    wrapCommandResult(
      commands.updatePurchaseWithItems(inventoryId, id, purchase as never),
    ) as never,
  deletePurchase: (id) => wrapCommandResult(commands.deletePurchase(id)),
  getAllPurchaseItems: (purchaseId) =>
    wrapCommandResult(commands.getPurchaseItems(purchaseId)),
  getPurchasesByProviderId: (inventoryId, providerId) =>
    wrapCommandResult(
      commands.getProviderPurchases(inventoryId, providerId),
    ) as never,
  getAllSalesPaginated: rejectNotImplemented,
  getAllSales: rejectNotImplemented,
  getSaleById: rejectNotImplemented,
  createSale: rejectNotImplemented,
  updateSale: rejectNotImplemented,
  updateSaleWithItems: rejectNotImplemented,
  deleteSale: rejectNotImplemented,
  getAllSaleItems: rejectNotImplemented,
  getSalesByCustomerId: rejectNotImplemented,
  getDueFromCustomers: rejectNotImplemented,
  getDueToProviders: rejectNotImplemented,
  getTotalProfit: rejectNotImplemented,
  getTotalPurchasesAmount: rejectNotImplemented,
  getTotalSalesAmount: rejectNotImplemented,
  getAllOverduePayments: rejectNotImplemented,
  getExpiringProducts: rejectNotImplemented,
  getLowStockProducts: rejectNotImplemented,
  getTopUpcomingPayingCustomers: rejectNotImplemented,
  getTopUpcomingPayingProviders: rejectNotImplemented,
  getMonthlyChartData: rejectNotImplemented,
};
