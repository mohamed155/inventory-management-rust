import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type {
  ProductBatchInput,
  ProductBatchListParams,
} from '@/lib/backend.ts';
import type { DataParams } from '@/models/params.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import type { Product, ProductBatch } from '../../generated/prisma/browser.ts';
import type { ProductWhereInput } from '../../generated/prisma/models/Product.ts';
import type { ProductBatchWhereInput } from '../../generated/prisma/models/ProductBatch.ts';
import { afterWrite } from '@/lib/local-writes.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

/** The signed-in user; an empty id is refused by the backend as an unknown user (research R10). */
const currentUserId = () => useCurrentUserStore.getState().currentUser?.id ?? '';

/** A batch as the Inventory dialog hands it over; `note` is the optional correction note (FR-014). */
type ProductBatchDraft = Partial<Product & ProductBatch> & { note?: string | null };

export const productKeys = {
  all: (inventoryId: string) => ['products', inventoryId] as const,
  paginated: (inventoryId: string, params: unknown) =>
    ['products', inventoryId, params] as const,
  batches: (inventoryId: string) => ['productBatches', inventoryId] as const,
  batchesPaginated: (inventoryId: string, params: unknown) =>
    ['productBatches', inventoryId, params] as const,
};

export const getAllProductsPaginated = (
  params: DataParams<Product, ProductWhereInput>,
) => backend.getAllProductsPaginated(getInventoryId(), params).then(unwrap);

export const getAllProducts = (inventoryId = getInventoryId()) =>
  backend.getAllProducts(inventoryId).then(unwrap);

export const getProductById = (id: string) =>
  backend.getProductById(id).then(unwrap);

export const createProduct = (product: Product) =>
  backend.createProduct(getInventoryId(), product).then(unwrap);

export const updateProduct = (id: string, product: Product) =>
  backend.updateProduct(id, product).then(unwrap);

export const deleteProduct = (id: string) =>
  backend.deleteProduct(id).then(unwrap);

const sortColumns: readonly NonNullable<ProductBatchListParams['sort']>[] = [
  'name',
  'description',
  'quantity',
  'productionDate',
  'expirationDate',
  'createdAt',
];

const readContains = (value: unknown): string | undefined => {
  if (typeof value !== 'object' || value === null || !('contains' in value)) {
    return undefined;
  }
  const text = value.contains;
  return typeof text === 'string' && text.length > 0 ? text : undefined;
};

const toIsoString = (value: unknown): string | undefined => {
  if (value instanceof Date) {
    return Number.isNaN(value.getTime()) ? undefined : value.toISOString();
  }
  if (typeof value === 'string') {
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? undefined : date.toISOString();
  }
  return undefined;
};

const readDayRange = (value: unknown) => {
  if (typeof value !== 'object' || value === null) return undefined;
  const range = value as { gte?: unknown; lte?: unknown };
  const from = toIsoString(range.gte);
  const to = toIsoString(range.lte);
  return from && to ? { from, to } : undefined;
};

const toListParams = (
  params: DataParams<
    Product & ProductBatch,
    ProductBatchWhereInput & { product: ProductWhereInput }
  >,
): ProductBatchListParams => {
  const sort = sortColumns.find((column) => column === params.orderProperty);
  const sourceFilter = params.filter;
  const filter: ProductBatchListParams['filter'] = {};
  const name = readContains(sourceFilter?.product?.name);
  const description = readContains(sourceFilter?.product?.description);
  if (name !== undefined) filter.name = name;
  if (description !== undefined) filter.description = description;

  const quantityFilter = sourceFilter?.quantity;
  if (typeof quantityFilter === 'object' && quantityFilter !== null && 'equals' in quantityFilter) {
    const quantity = quantityFilter.equals;
    if (typeof quantity === 'number' && Number.isInteger(quantity)) {
      filter.quantity = quantity;
    }
  } else if (typeof quantityFilter === 'number' && Number.isInteger(quantityFilter)) {
    filter.quantity = quantityFilter;
  }

  const productionDate = readDayRange(sourceFilter?.productionDate);
  const expirationDate = readDayRange(sourceFilter?.expirationDate);
  if (productionDate) filter.productionDate = productionDate;
  if (expirationDate) filter.expirationDate = expirationDate;

  return {
    page: params.page,
    ...(sort ? { sort } : {}),
    ...(params.orderDirection ? { direction: params.orderDirection } : {}),
    filter,
  };
};

const invalidQuantity = (filter: ProductBatchWhereInput | undefined) => {
  const quantity = filter?.quantity;
  if (typeof quantity === 'object' && quantity !== null && 'equals' in quantity) {
    const value = quantity.equals;
    return value !== undefined && value !== null &&
      !(typeof value === 'number' && Number.isInteger(value));
  }
  return typeof quantity === 'number' && !Number.isInteger(quantity);
};

const hydrateDateFields = <T extends Record<string, unknown>>(value: T): T => {
  const hydrated: Record<string, unknown> = { ...value };
  for (const key of ['createdAt', 'updatedAt', 'productionDate', 'expirationDate']) {
    const date = hydrated[key];
    if (typeof date === 'string') hydrated[key] = new Date(date);
  }
  return hydrated as T;
};

export const getAllProductBatchesPaginated = (
  params: DataParams<
    Product & ProductBatch,
    ProductBatchWhereInput & { product: ProductWhereInput }
  >,
) => {
  if (invalidQuantity(params.filter)) return Promise.resolve({ data: [], total: 0 });
  return backend
    .getAllProductBatchesPaginated(getInventoryId(), toListParams(params))
    .then(unwrap)
    .then((page) => ({
      ...page,
      data: page.data.map((row) => hydrateDateFields(row)) as (Product & ProductBatch)[],
    }));
};

export const getAllProductBatches = () =>
  backend
    .getAllProductBatches(getInventoryId())
    .then(unwrap)
    .then((batches) =>
      batches.map((batch) => ({
        ...hydrateDateFields(batch),
        product: hydrateDateFields(batch.product),
      })) as (Product & ProductBatch)[],
    );

export const getProductBatchById = (id: string) =>
  backend.getProductBatchById(id).then(unwrap);

const toProductBatchInput = (
  productBatch: ProductBatchDraft,
): ProductBatchInput => {
  const input: ProductBatchInput = {
    quantity: productBatch.quantity ?? 0,
    userId: currentUserId(),
    note: productBatch.note ?? null,
  };
  if (productBatch.id) input.id = productBatch.id;
  if (productBatch.productId) input.productId = productBatch.productId;
  if (productBatch.name !== undefined) input.name = productBatch.name;
  if (productBatch.description !== undefined) input.description = productBatch.description;
  if (productBatch.unitPrice !== undefined) input.unitPrice = productBatch.unitPrice;
  if (productBatch.isExpirable !== undefined) input.isExpirable = productBatch.isExpirable;
  if (productBatch.productionDate !== undefined) {
    input.productionDate = productBatch.productionDate === null
      ? null
      : toIsoString(productBatch.productionDate) ?? null;
  }
  if (productBatch.expirationDate !== undefined) {
    input.expirationDate = productBatch.expirationDate === null
      ? null
      : toIsoString(productBatch.expirationDate) ?? null;
  }
  return input;
};

export const createProductBatch = (productBatch: ProductBatchDraft) =>
  backend
    .createProductBatch(getInventoryId(), toProductBatchInput(productBatch))
    .then(unwrap)
    .then(afterWrite)
    .then((batch) => hydrateDateFields(batch));

export const updateProductBatch = (
  id: string,
  productBatch: ProductBatchDraft,
) =>
  backend
    .updateProductBatch(id, toProductBatchInput(productBatch))
    .then(unwrap)
    .then(afterWrite)
    .then((batch) => hydrateDateFields(batch));

export const deleteProductBatch = (id: string) =>
  backend
    .deleteProductBatch(id, currentUserId())
    .then(unwrap)
    .then(afterWrite)
    .then((batch) => hydrateDateFields(batch));
