import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type {
  CustomerSaleDto,
  SaleInput,
  SaleListParams,
  SalePaymentInput,
  SaleSort,
  SaleStatus,
} from '@/lib/backend.ts';
import type { SaleFormData } from '@/models/sales-form.ts';
import type { SalesListResult } from '@/models/sales-list-result.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import type { SaleItemRow } from '@/util/sale-edit-data.ts';
import { afterWrite } from '@/lib/local-writes.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

const toIso = (value: unknown) => {
  if (value instanceof Date) {
    return Number.isNaN(value.getTime()) ? undefined : value.toISOString();
  }
  if (typeof value === 'string') {
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? undefined : date.toISOString();
  }
  return undefined;
};

type Hydrated<T extends { date: string; payDueDate: string }> = Omit<
  T,
  'date' | 'payDueDate' | 'createdAt' | 'updatedAt'
> & {
  date: Date;
  payDueDate: Date;
  createdAt?: Date;
  updatedAt?: Date;
};

type SalesListQuery = {
  page: number;
  orderProperty?: string;
  orderDirection?: 'asc' | 'desc';
  filter?: {
    date?: { from?: unknown; to?: unknown } | null;
    customerName?: unknown;
    itemsCount?: unknown;
    totalCost?: unknown;
    paidAmount?: unknown;
    remainingCost?: unknown;
    status?: SaleStatus | string | null;
  };
};

const toSaleInput = (sale: SaleFormData): SaleInput => ({
  userId: sale.userId,
  paidAmount: sale.paidAmount,
  ...(sale.discount !== undefined ? { discount: sale.discount } : {}),
  date: sale.date.toISOString(),
  payDueDate: sale.payDueDate.toISOString(),
  ...(sale.customerId ? { customerId: sale.customerId } : {}),
  ...(sale.customerFirstname !== undefined
    ? { customerFirstname: sale.customerFirstname }
    : {}),
  ...(sale.customerLastname !== undefined
    ? { customerLastname: sale.customerLastname }
    : {}),
  ...(sale.customerPhone !== undefined
    ? { customerPhone: sale.customerPhone }
    : {}),
  ...(sale.customerAddress !== undefined
    ? { customerAddress: sale.customerAddress }
    : {}),
  products: sale.products.map(({ id, quantity, unitPrice }) => ({
    id,
    quantity,
    unitPrice,
  })),
});

const hydrateDates = <T extends Record<string, unknown>>(value: T) => {
  const hydrated: Record<string, unknown> = { ...value };
  for (const key of ['date', 'payDueDate', 'createdAt', 'updatedAt', 'productionDate', 'expirationDate']) {
    const date = hydrated[key];
    if (typeof date === 'string') hydrated[key] = new Date(date);
  }
  return hydrated;
};

const saleSorts: readonly SaleSort[] = [
  'date', 'payDueDate', 'paidAmount', 'discount', 'createdAt', 'customerName',
  'soldBy', 'itemsCount', 'totalCost', 'remainingCost',
];

const numberFilter = (value: unknown, integer: boolean) => {
  if (value === undefined || value === null || (typeof value === 'string' && value.trim() === '')) {
    return { value: undefined, invalid: false };
  }
  const number = typeof value === 'number'
    ? value
    : typeof value === 'string'
      ? Number(value)
      : Number.NaN;
  const invalid = !Number.isFinite(number) || (integer && !Number.isInteger(number));
  return { value: invalid ? undefined : number, invalid };
};

const toListParams = (params: SalesListQuery): SaleListParams => {
  const sort = saleSorts.find((column) => column === params.orderProperty);
  const source = params.filter ?? {};
  const filter: SaleListParams['filter'] = {};
  const customerName = typeof source.customerName === 'string' && source.customerName !== ''
    ? source.customerName
    : undefined;
  if (customerName) filter.customerName = customerName;

  const itemsCount = numberFilter(source.itemsCount, true);
  const totalCost = numberFilter(source.totalCost, false);
  const paidAmount = numberFilter(source.paidAmount, false);
  const remainingCost = numberFilter(source.remainingCost, false);
  if (itemsCount.value !== undefined) filter.itemsCount = itemsCount.value;
  if (totalCost.value !== undefined) filter.totalCost = totalCost.value;
  if (paidAmount.value !== undefined) filter.paidAmount = paidAmount.value;
  if (remainingCost.value !== undefined) filter.remainingCost = remainingCost.value;
  if (source.status === 'paid' || source.status === 'partial') filter.status = source.status;

  const from = toIso(source.date?.from);
  const to = toIso(source.date?.to);
  if (from && to) filter.date = { from, to };

  return {
    page: params.page,
    ...(sort ? { sort } : {}),
    ...(sort && params.orderDirection ? { direction: params.orderDirection } : {}),
    filter,
  };
};

export const saleKeys = {
  all: (inventoryId: string) => ['sales', inventoryId] as const,
  paginated: (inventoryId: string, params: unknown) =>
    ['sales', inventoryId, params] as const,
};

export const getAllSalesPaginated = (params: SalesListQuery) => {
  const filter = params.filter;
  const invalid = filter && (
    numberFilter(filter.itemsCount, true).invalid ||
    numberFilter(filter.totalCost, false).invalid ||
    numberFilter(filter.paidAmount, false).invalid ||
    numberFilter(filter.remainingCost, false).invalid
  );
  if (invalid) return Promise.resolve({ data: [], total: 0 });

  return backend
    .getAllSalesPaginated(getInventoryId(), toListParams(params))
    .then(unwrap)
    .then((page) => ({
      ...page,
      data: page.data.map((row) => hydrateDates(row) as unknown as SalesListResult),
    }));
};

/**
 * The list row of one sale, wherever it is in the list. There is no command that reads one by its
 * ID, so this walks the pages. `undefined` when it is gone.
 */
export const findSale = async (id: string) => {
  let read = 0;
  for (let page = 1; ; page++) {
    const { data, total } = await getAllSalesPaginated({ page, filter: {} });
    const found = data.find((row) => row.id === id);
    read += data.length;
    if (found || !data.length || read >= total) return found;
  }
};

export const getAllSales = () =>
  backend.getAllSales(getInventoryId()).then(unwrap);

export const getSaleById = (id: string) => backend.getSaleById(id).then(unwrap);

export const getAllSaleItems = (saleId: string) =>
  backend
    .getAllSaleItems(saleId)
    .then(unwrap)
    .then((items) => items.map((item) => hydrateDates(item) as unknown as SaleItemRow));

const hydrateCustomerSale = (sale: CustomerSaleDto) => ({
  ...sale,
  date: new Date(sale.date),
  payDueDate: new Date(sale.payDueDate),
});

export const getSalesByCustomerId = (customerId: string) =>
  backend
    .getSalesByCustomerId(getInventoryId(), customerId)
    .then(unwrap)
    .then((sales) => sales.map(hydrateCustomerSale));

const hydrateSale = <T extends Record<string, unknown>>(sale: T) =>
  hydrateDates(sale) as unknown as Hydrated<T & { date: string; payDueDate: string }>;

export const createSale = (sale: SaleFormData) =>
  backend
    .createSale(getInventoryId(), toSaleInput(sale))
    .then(unwrap)
    .then(afterWrite)
    .then(hydrateSale);

export const updateSale = (
  id: string,
  payment: { amount: number; payDueDate: Date },
) => {
  const input: SalePaymentInput = {
    userId: useCurrentUserStore.getState().currentUser?.id ?? '',
    amount: payment.amount,
    payDueDate: payment.payDueDate.toISOString(),
  };
  return backend.updateSale(id, input).then(unwrap).then(afterWrite).then(hydrateSale);
};

export const updateSaleWithItems = (id: string, sale: SaleFormData) =>
  backend
    .updateSaleWithItems(getInventoryId(), id, toSaleInput(sale))
    .then(unwrap)
    .then(afterWrite)
    .then(hydrateSale);

export const deleteSale = (id: string) =>
  backend
    .deleteSale(id, useCurrentUserStore.getState().currentUser?.id ?? '')
    .then(unwrap)
    .then(afterWrite);
