import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type { DataParams } from '@/models/params.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import type { Product, ProductBatch } from '../../generated/prisma/browser.ts';
import type { ProductWhereInput } from '../../generated/prisma/models/Product.ts';
import type { ProductBatchWhereInput } from '../../generated/prisma/models/ProductBatch.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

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

export const getAllProducts = () =>
  backend.getAllProducts(getInventoryId()).then(unwrap);

export const getProductById = (id: string) =>
  backend.getProductById(id).then(unwrap);

export const createProduct = (product: Product) =>
  backend.createProduct(getInventoryId(), product).then(unwrap);

export const updateProduct = (id: string, product: Product) =>
  backend.updateProduct(id, product).then(unwrap);

export const deleteProduct = (id: string) =>
  backend.deleteProduct(id).then(unwrap);

export const getAllProductBatchesPaginated = (
  params: DataParams<
    Product & ProductBatch,
    ProductBatchWhereInput & { product: ProductWhereInput }
  >,
) =>
  backend.getAllProductBatchesPaginated(getInventoryId(), params).then(unwrap);

export const getAllProductBatches = () =>
  backend.getAllProductBatches(getInventoryId()).then(unwrap);

export const getProductBatchById = (id: string) =>
  backend.getProductBatchById(id).then(unwrap);

export const createProductBatch = (productBatch: Product & ProductBatch) =>
  backend.createProductBatch(getInventoryId(), productBatch).then(unwrap);

export const updateProductBatch = (
  id: string,
  productBatch: Product & ProductBatch,
) => backend.updateProductBatch(id, productBatch).then(unwrap);

export const deleteProductBatch = (id: string) =>
  backend.deleteProductBatch(id).then(unwrap);
