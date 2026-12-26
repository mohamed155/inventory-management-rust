import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type {
  PurchaseInput,
  PurchaseListParams,
  PurchaseStatus,
  ProviderPurchaseDto,
} from '@/lib/backend.ts';
import type { PurchaseItem, Product, ProductBatch } from '../../generated/prisma/browser.ts';
import type { PurchaseFormData } from '@/models/purchase-form.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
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

type HydratedPurchase<T extends { date: string; payDueDate: string; createdAt: string; updatedAt: string }> =
  Omit<T, 'date' | 'payDueDate' | 'createdAt' | 'updatedAt'> & {
    date: Date;
    payDueDate: Date;
    createdAt: Date;
    updatedAt: Date;
  };

type PurchaseListQuery = {
  page: number;
  orderProperty?: string;
  orderDirection?: 'asc' | 'desc';
  filter?: {
    date?: { from?: unknown; to?: unknown } | null;
    providerName?: unknown;
    itemsCount?: unknown;
    totalCost?: unknown;
    paidAmount?: unknown;
    remainingCost?: unknown;
    status?: PurchaseStatus | string | null;
  };
};

const toPurchaseInput = (purchase: PurchaseFormData): PurchaseInput => ({
  userId: purchase.userId,
  paidAmount: purchase.paidAmount,
  ...(purchase.discount !== undefined ? { discount: purchase.discount } : {}),
  date: purchase.date.toISOString(),
  payDueDate: purchase.payDueDate.toISOString(),
  ...(purchase.providerId ? { providerId: purchase.providerId } : {}),
  ...(purchase.providerName !== undefined
    ? { providerName: purchase.providerName }
    : {}),
  ...(purchase.providerPhone !== undefined
    ? { providerPhone: purchase.providerPhone }
    : {}),
  ...(purchase.providerAddress !== undefined
    ? { providerAddress: purchase.providerAddress }
    : {}),
  products: purchase.products.map((product) => ({
    ...(product.id ? { id: product.id } : {}),
    ...(product.name !== undefined ? { name: product.name } : {}),
    ...(product.isExpirable !== undefined
      ? { isExpirable: product.isExpirable }
      : {}),
    quantity: product.quantity,
    unitPrice: product.unitPrice,
    ...(toIso(product.productionDate)
      ? { productionDate: toIso(product.productionDate) }
      : {}),
    ...(toIso(product.expirationDate)
      ? { expirationDate: toIso(product.expirationDate) }
      : {}),
  })),
});

const hydratePurchase = <T extends Record<string, unknown>>(purchase: T) => {
  const hydrated: Record<string, unknown> = { ...purchase };
  for (const key of ['date', 'payDueDate', 'createdAt', 'updatedAt']) {
    const value = hydrated[key];
    if (typeof value === 'string') hydrated[key] = new Date(value);
  }
  return hydrated;
};

const hydrateProviderPurchase = (purchase: ProviderPurchaseDto) => ({
  ...purchase,
  date: new Date(purchase.date),
  payDueDate: new Date(purchase.payDueDate),
});

const purchaseSorts: readonly NonNullable<PurchaseListParams['sort']>[] = [
  'date', 'payDueDate', 'paidAmount', 'discount', 'createdAt', 'providerName',
  'purchasedBy', 'itemsCount', 'totalCost', 'remainingCost',
];

const numberFilter = (value: unknown, wholeNumber: boolean) => {
  if (value === undefined || value === null || (typeof value === 'string' && value.trim() === '')) {
    return { value: undefined, invalid: false };
  }
  const number = typeof value === 'number'
    ? value
    : typeof value === 'string'
      ? Number(value)
      : Number.NaN;
  const invalid = !Number.isFinite(number) || (wholeNumber && !Number.isInteger(number));
  return { value: invalid ? undefined : number, invalid };
};

const toListParams = (params: PurchaseListQuery): PurchaseListParams => {
  const sort = purchaseSorts.find((column) => column === params.orderProperty);
  const source = params.filter ?? {};
  const filter: PurchaseListParams['filter'] = {};
  const providerName = typeof source.providerName === 'string' && source.providerName !== ''
    ? source.providerName
    : undefined;
  if (providerName) filter.providerName = providerName;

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

export const purchaseKeys = {
  all: (inventoryId: string) => ['purchases', inventoryId] as const,
  paginated: (inventoryId: string, params: unknown) =>
    ['purchases', inventoryId, params] as const,
};

export const getAllPurchasesPaginated = (
  params: PurchaseListQuery,
) => {
  const filter = params.filter;
  const invalid = filter && (
    numberFilter(filter.itemsCount, true).invalid ||
    numberFilter(filter.totalCost, false).invalid ||
    numberFilter(filter.paidAmount, false).invalid ||
    numberFilter(filter.remainingCost, false).invalid
  );
  if (invalid) return Promise.resolve({ data: [], total: 0 });
  return backend
    .getAllPurchasesPaginated(getInventoryId(), toListParams(params))
    .then(unwrap)
    .then((page) => ({
      ...page,
      data: page.data.map((row) => hydratePurchase(row)) as unknown as HydratedPurchase<typeof page.data[number]>[],
    }));
};

/**
 * The list row of one purchase, wherever it is in the list. There is no command that reads one by its
 * ID, so this walks the pages. `undefined` when it is gone.
 */
export const findPurchase = async (id: string) => {
  let read = 0;
  for (let page = 1; ; page++) {
    const { data, total } = await getAllPurchasesPaginated({ page, filter: {} });
    const found = data.find((row) => row.id === id);
    read += data.length;
    if (found || !data.length || read >= total) return found;
  }
};

export const getAllPurchases = () =>
  backend.getAllPurchases(getInventoryId()).then(unwrap);

export const getPurchaseById = (id: string) =>
  backend.getPurchaseById(id).then(unwrap);

const hydratePurchaseItem = <T extends Record<string, unknown>>(item: T) => {
  const hydrated: Record<string, unknown> = { ...item };
  for (const key of ['productionDate', 'expirationDate', 'createdAt', 'updatedAt']) {
    const value = hydrated[key];
    if (typeof value === 'string') hydrated[key] = new Date(value);
  }
  return hydrated;
};

export const getAllPurchaseItems = (purchaseId: string) =>
  backend
    .getAllPurchaseItems(purchaseId)
    .then(unwrap)
    .then((items) =>
      items.map(hydratePurchaseItem) as unknown as (PurchaseItem & Product & ProductBatch)[],
    );

export const getPurchasesByProviderId = (providerId: string) =>
  backend
    .getPurchasesByProviderId(getInventoryId(), providerId)
    .then(unwrap)
    .then((purchases) => purchases.map(hydrateProviderPurchase));

export const createPurchase = (purchase: PurchaseFormData) =>
  backend
    .createPurchase(getInventoryId(), toPurchaseInput(purchase))
    .then(unwrap)
    .then(afterWrite)
    .then(hydratePurchase);

export const updatePurchase = (
  id: string,
  payment: { amount: number; payDueDate: Date },
) =>
  backend
    .updatePurchase(id, {
      userId: useCurrentUserStore.getState().currentUser?.id ?? '',
      amount: payment.amount,
      payDueDate: payment.payDueDate.toISOString(),
    })
    .then(unwrap)
    .then(afterWrite)
    .then(hydratePurchase);

export const updatePurchaseWithItems = (
  id: string,
  purchase: PurchaseFormData,
) =>
  backend
    .updatePurchaseWithItems(getInventoryId(), id, toPurchaseInput(purchase))
    .then(unwrap)
    .then(afterWrite)
    .then(hydratePurchase);

export const deletePurchase = (id: string) =>
  backend
    .deletePurchase(id, useCurrentUserStore.getState().currentUser?.id ?? '')
    .then(unwrap)
    .then(afterWrite)
    .then(hydratePurchase);
