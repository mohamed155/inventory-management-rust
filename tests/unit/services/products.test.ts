import { afterEach, describe, expect, it, vi } from 'vitest';
import { BackendError } from '../../../src/lib/backend-errors.ts';
import { useCurrentUserStore } from '../../../src/store/user.store.ts';
import { useInventoryStore } from '../../../src/store/inventory.store.ts';
import { stubBackend } from '../../setup/backend.ts';

afterEach(() => {
  vi.unstubAllGlobals();
  useInventoryStore.setState({ activeInventoryId: null });
  useCurrentUserStore.setState({ currentUser: null });
});

describe('products service', () => {
  it('rejects product-only operations until the product API is implemented', async () => {
    const mock = stubBackend({
      getAllProductsPaginated: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
      getProductById: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
      createProduct: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
      updateProduct: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
      deleteProduct: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
    });
    const service = await import('../../../src/services/products.ts');

    await expect(service.getAllProductsPaginated({ page: 1 })).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
    await expect(service.getProductById('prod-1')).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
    await expect(service.createProduct({ name: 'New Product' } as any)).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
    await expect(service.updateProduct('prod-id', { name: 'Updated' } as any)).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
    await expect(service.deleteProduct('prod-del')).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
    expect(mock.getAllProductsPaginated).toHaveBeenCalledWith('', { page: 1 });
  });

  it('maps the legacy batch list filters into the closed IPC params and hydrates dates', async () => {
    const mock = stubBackend({
      getAllProductBatchesPaginated: vi.fn().mockResolvedValue({
        success: true,
        data: {
          data: [{ createdAt: '2026-01-01T00:00:00.000Z', updatedAt: '2026-01-02T00:00:00.000Z', productionDate: '2026-01-03T00:00:00.000Z', expirationDate: null }],
          total: 1,
        },
      }),
    });
    const { getAllProductBatchesPaginated } = await import('../../../src/services/products.ts');
    const from = new Date('2026-03-01T00:00:00.000Z');
    const to = new Date('2026-03-01T23:59:59.999Z');

    const result = await getAllProductBatchesPaginated({
      page: 2,
      orderProperty: 'name' as any,
      orderDirection: 'desc',
      filter: {
        product: { name: { contains: 'tea' }, description: { contains: 'green' } },
        quantity: { equals: 0 },
        productionDate: { gte: from, lte: to },
      } as any,
    });

    expect(mock.getAllProductBatchesPaginated).toHaveBeenCalledWith('', {
      page: 2,
      sort: 'name',
      direction: 'desc',
      filter: {
        name: 'tea',
        description: 'green',
        quantity: 0,
        productionDate: { from: from.toISOString(), to: to.toISOString() },
      },
    });
    expect(result.data[0].createdAt).toBeInstanceOf(Date);
    expect(result.data[0].updatedAt).toBeInstanceOf(Date);
    expect(result.data[0].productionDate).toBeInstanceOf(Date);
    expect(result.data[0].expirationDate).toBeNull();
  });

  it.each(['1.5', 'not-a-number'])(
    'returns an empty page for invalid non-empty quantity %s without calling backend',
    async (quantity) => {
      const mock = stubBackend();
      const { getAllProductBatchesPaginated } = await import('../../../src/services/products.ts');
      const result = await getAllProductBatchesPaginated({
        page: 1,
        filter: { quantity: { equals: Number(quantity) } } as any,
      });
      expect(result).toEqual({ data: [], total: 0 });
      expect(mock.getAllProductBatchesPaginated).not.toHaveBeenCalled();
    },
  );

  it('maps create and update to closed batch inputs and hydrates returned dates', async () => {
    const response = { id: 'batch-1', productId: 'prod-1', productionDate: '2026-02-01T00:00:00.000Z', expirationDate: null, createdAt: '2026-02-02T00:00:00.000Z', quantity: 5 };
    const mock = stubBackend({
      createProductBatch: vi.fn().mockResolvedValue({ success: true, data: response }),
      updateProductBatch: vi.fn().mockResolvedValue({ success: true, data: response }),
    });
    const { createProductBatch, updateProductBatch } = await import('../../../src/services/products.ts');
    const payload = {
      id: '', productId: '', name: 'Batch', description: 'tea', unitPrice: 3,
      isExpirable: true, quantity: 5, productionDate: new Date('2026-02-01T00:00:00.000Z'),
      expirationDate: undefined, inventoryId: 'ignore', totalQuantity: 8,
    } as any;

    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as any });

    const created = await createProductBatch(payload);
    await updateProductBatch('batch-1', { ...payload, id: 'batch-1', productId: 'prod-1', note: 'recount' });

    const expectedInput = {
      name: 'Batch', description: 'tea', unitPrice: 3, isExpirable: true, quantity: 5,
      productionDate: '2026-02-01T00:00:00.000Z', userId: 'user-1',
    };
    expect(mock.createProductBatch).toHaveBeenCalledWith('', { ...expectedInput, note: null });
    expect(mock.updateProductBatch).toHaveBeenCalledWith('batch-1', {
      ...expectedInput, id: 'batch-1', productId: 'prod-1', note: 'recount',
    });
    expect(created.productionDate).toBeInstanceOf(Date);
    expect(created.createdAt).toBeInstanceOf(Date);
  });

  it('loads picker options from the active inventory and hydrates batch and nested product dates', async () => {
    const mock = stubBackend({
      getAllProducts: vi.fn().mockResolvedValue({ success: true, data: [{ id: 'p', name: 'Tea', isExpirable: true }] }),
      getAllProductBatches: vi.fn().mockResolvedValue({ success: true, data: [{
        id: 'b', productId: 'p', productionDate: '2026-01-01T00:00:00.000Z', expirationDate: null,
        createdAt: '2026-01-02T00:00:00.000Z', quantity: 2,
        product: { id: 'p', name: 'Tea', description: null, unitPrice: 2, isExpirable: true, inventoryId: 'inv', createdAt: '2026-01-03T00:00:00.000Z', updatedAt: '2026-01-04T00:00:00.000Z' },
      }] }),
    });
    useInventoryStore.setState({ activeInventoryId: 'inventory-42' });
    const { getAllProducts, getAllProductBatches } = await import('../../../src/services/products.ts');

    await getAllProducts();
    const batches = await getAllProductBatches();

    expect(mock.getAllProducts).toHaveBeenCalledWith('inventory-42');
    expect(mock.getAllProductBatches).toHaveBeenCalledWith('inventory-42');
    expect(batches[0].productionDate).toBeInstanceOf(Date);
    expect(batches[0].createdAt).toBeInstanceOf(Date);
    expect(batches[0].expirationDate).toBeNull();
    expect(batches[0].product.createdAt).toBeInstanceOf(Date);
    expect(batches[0].product.updatedAt).toBeInstanceOf(Date);
  });
});

describe('product batch writes carry the acting user (story 1)', () => {
  it('sends an empty user id when nobody is signed in', async () => {
    const mock = stubBackend({
      createProductBatch: vi.fn().mockResolvedValue({ success: true, data: { id: 'b', productId: 'p', quantity: 1, createdAt: '2026-02-02T00:00:00.000Z' } }),
    });
    const { createProductBatch } = await import('../../../src/services/products.ts');

    await createProductBatch({ productId: 'p', quantity: 1 } as any);

    expect(mock.createProductBatch).toHaveBeenCalledWith('', expect.objectContaining({ userId: '' }));
  });

  it('deleteProductBatch sends the current user id with the batch id', async () => {
    useCurrentUserStore.setState({ currentUser: { id: 'user-2' } as any });
    const mock = stubBackend({
      deleteProductBatch: vi.fn().mockResolvedValue({ success: true, data: { id: 'batch-9', productId: 'p', quantity: 0, createdAt: '2026-02-02T00:00:00.000Z' } }),
    });
    const { deleteProductBatch } = await import('../../../src/services/products.ts');

    const deleted = await deleteProductBatch('batch-9');

    expect(mock.deleteProductBatch).toHaveBeenCalledWith('batch-9', 'user-2');
    expect(deleted.createdAt).toBeInstanceOf(Date);
  });
});
