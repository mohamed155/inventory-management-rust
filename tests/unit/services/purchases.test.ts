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

describe('purchases service', () => {
  it('maps the closed purchase list filters and hydrates returned rows', async () => {
    const mock = stubBackend({ getAllPurchasesPaginated: vi.fn().mockResolvedValue({
      success: true,
      data: { total: 1, data: [{
        id: 'pur-1', userId: 'u1', providerId: 'p1', inventoryId: 'inv1',
        paidAmount: 5, discount: 0, date: '2026-01-01T00:00:00.000Z',
        payDueDate: '2026-02-01T00:00:00.000Z', createdAt: '2026-01-01T00:00:00.000Z',
        updatedAt: '2026-01-02T00:00:00.000Z', purchasedBy: 'Ada Lovelace', providerName: 'Tea',
        itemsCount: 0, totalCost: 5, remainingCost: 0, status: 'paid',
      }] },
    }) });
    const { getAllPurchasesPaginated } = await import(
      '../../../src/services/purchases.ts'
    );
    useInventoryStore.setState({ activeInventoryId: 'inventory-1' });
    const from = new Date('2026-01-01T00:00:00.000Z');
    const to = new Date('2026-01-01T23:59:59.999Z');
    const result = await getAllPurchasesPaginated({
      page: 2, orderProperty: 'remainingCost' as any, orderDirection: 'desc',
      filter: { date: { from, to }, providerName: 'Tea', itemsCount: '0',
        totalCost: '5', paidAmount: '', remainingCost: '0', status: 'paid' } as any,
    });
    expect(mock.getAllPurchasesPaginated).toHaveBeenCalledWith('inventory-1', {
      page: 2, sort: 'remainingCost', direction: 'desc',
      filter: { date: { from: from.toISOString(), to: to.toISOString() },
        providerName: 'Tea', itemsCount: 0, totalCost: 5, remainingCost: 0, status: 'paid' },
    });
    expect(result.data[0].date).toBeInstanceOf(Date);
    expect(result.data[0].payDueDate).toBeInstanceOf(Date);
    expect(result.data[0].createdAt).toBeInstanceOf(Date);
    expect(result.data[0].updatedAt).toBeInstanceOf(Date);
  });

  it.each([
    ['itemsCount', '2.5'],
    ['totalCost', 'not-money'],
    ['paidAmount', 'not-money'],
    ['remainingCost', 'not-money'],
  ])('returns an empty page without IPC for invalid %s filter', async (field, value) => {
    const mock = stubBackend();
    const { getAllPurchasesPaginated } = await import('../../../src/services/purchases.ts');
    const result = await getAllPurchasesPaginated({ page: 1, filter: { [field]: value } } as any);
    expect(result).toEqual({ data: [], total: 0 });
    expect(mock.getAllPurchasesPaginated).not.toHaveBeenCalled();
  });

  it('drops unsupported status sorting', async () => {
    const mock = stubBackend();
    const { getAllPurchasesPaginated } = await import('../../../src/services/purchases.ts');
    await getAllPurchasesPaginated({ page: 1, orderProperty: 'status', orderDirection: 'desc', filter: {} } as any);
    expect(mock.getAllPurchasesPaginated).toHaveBeenCalledWith('', { page: 1, filter: {} });
  });

  it('keeps unported purchase list methods not implemented', async () => {
    const mock = stubBackend({
      getAllPurchases: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
      getPurchaseById: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
    });
    const { getAllPurchases, getPurchaseById } = await import('../../../src/services/purchases.ts');
    await expect(getAllPurchases()).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
    await expect(getPurchaseById('pur-1')).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
    expect(mock.getAllPurchases).toHaveBeenCalledOnce();
    expect(mock.getPurchaseById).toHaveBeenCalledWith('pur-1');
  });

  it('builds a closed create input, serializes dates, and hydrates the response', async () => {
    const createdPurchase = {
      id: 'purchase-1', userId: 'user-1', providerId: 'provider-1', inventoryId: 'inventory-1',
      paidAmount: 15, discount: 2, date: '2026-12-01T00:00:00.000Z',
      payDueDate: '2026-12-10T00:00:00.000Z', createdAt: '2026-12-01T00:00:00.000Z',
      updatedAt: '2026-12-02T00:00:00.000Z',
    };
    const mock = stubBackend({
      createPurchase: vi.fn().mockResolvedValue({ success: true, data: createdPurchase }),
    });
    const { createPurchase } = await import(
      '../../../src/services/purchases.ts'
    );
    const formData = {
      userId: 'user-1', providerId: '', providerName: 'Supplier', providerPhone: '',
      providerAddress: 'Cairo', paidAmount: 15, discount: 2,
      date: new Date('2026-12-01T00:00:00.000Z'),
      payDueDate: new Date('2026-12-10T00:00:00.000Z'), unexpected: 'drop',
      products: [{ id: '', name: 'Tea', quantity: 2, unitPrice: 7.5, isExpirable: false,
        productionDate: new Date('2026-11-01T00:00:00.000Z'), expirationDate: undefined,
        extra: 'drop' }],
    } as any;
    const result = await createPurchase(formData);
    expect(mock.createPurchase).toHaveBeenCalledWith('', {
      userId: 'user-1', paidAmount: 15, discount: 2,
      date: '2026-12-01T00:00:00.000Z', payDueDate: '2026-12-10T00:00:00.000Z',
      providerName: 'Supplier', providerPhone: '', providerAddress: 'Cairo',
      products: [{ name: 'Tea', isExpirable: false, quantity: 2, unitPrice: 7.5,
        productionDate: '2026-11-01T00:00:00.000Z' }],
    });
    expect(result.date).toBeInstanceOf(Date);
    expect(result.payDueDate).toBeInstanceOf(Date);
    expect(result.createdAt).toBeInstanceOf(Date);
    expect(result.updatedAt).toBeInstanceOf(Date);
  });

  it('sends the payment amount, the acting user and an ISO due date, then hydrates the purchase', async () => {
    const purchase = {
      id: 'pur-1', userId: 'u1', providerId: 'p1', inventoryId: 'inv1',
      paidAmount: 20, discount: 0, date: '2026-01-01T00:00:00.000Z',
      payDueDate: '2026-02-01T00:00:00.000Z', createdAt: '2026-01-01T00:00:00.000Z',
      updatedAt: '2026-01-02T00:00:00.000Z',
    };
    const mock = stubBackend({
      updatePurchase: vi.fn().mockResolvedValue({ success: true, data: purchase }),
    });
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as any });
    const { updatePurchase } = await import('../../../src/services/purchases.ts');

    const result = await updatePurchase('pur-1', {
      amount: 5,
      payDueDate: new Date('2026-02-01T00:00:00.000Z'),
      ignored: 'drop',
    } as any);

    expect(mock.updatePurchase).toHaveBeenCalledWith('pur-1', {
      userId: 'user-1',
      amount: 5,
      payDueDate: '2026-02-01T00:00:00.000Z',
    });
    expect(result.payDueDate).toBeInstanceOf(Date);
  });

  it('updatePurchaseWithItems delegates with inventory id, id and form data', async () => {
    const mock = stubBackend();
    const { updatePurchaseWithItems } = await import(
      '../../../src/services/purchases.ts'
    );
    const formData = {
      userId: 'u1',
      providerId: 'p1',
      paidAmount: 100,
      date: new Date('2026-01-01T00:00:00.000Z'),
      payDueDate: new Date('2026-01-02T00:00:00.000Z'),
      products: [],
    } as any;
    await updatePurchaseWithItems('pur-id', formData);
    expect(mock.updatePurchaseWithItems).toHaveBeenCalledWith(
      '',
      'pur-id',
      {
        userId: 'u1',
        paidAmount: 100,
        providerId: 'p1',
        date: '2026-01-01T00:00:00.000Z',
        payDueDate: '2026-01-02T00:00:00.000Z',
        products: [],
      },
    );
  });

  it('builds the closed edit input and hydrates its purchase result', async () => {
    const updatedPurchase = {
      id: 'pur-id', userId: 'user-1', providerId: 'provider-1', inventoryId: 'inventory-1',
      paidAmount: 4, discount: 1, date: '2026-12-01T00:00:00.000Z',
      payDueDate: '2026-12-10T00:00:00.000Z', createdAt: '2026-12-01T00:00:00.000Z',
      updatedAt: '2026-12-02T00:00:00.000Z',
    };
    const mock = stubBackend({
      updatePurchaseWithItems: vi.fn().mockResolvedValue({ success: true, data: updatedPurchase }),
    });
    const { updatePurchaseWithItems } = await import('../../../src/services/purchases.ts');
    const formData = {
      userId: 'user-1', providerId: '', paidAmount: 4, discount: undefined,
      date: new Date('2026-12-01T00:00:00.000Z'), payDueDate: new Date('2026-12-10T00:00:00.000Z'),
      products: [{ id: '', quantity: 2, unitPrice: 2, productionDate: undefined,
        expirationDate: new Date('2027-01-01T00:00:00.000Z') }], ignored: true,
    } as any;

    const result = await updatePurchaseWithItems('pur-id', formData);

    expect(mock.updatePurchaseWithItems).toHaveBeenCalledWith('', 'pur-id', {
      userId: 'user-1', paidAmount: 4,
      date: '2026-12-01T00:00:00.000Z', payDueDate: '2026-12-10T00:00:00.000Z',
      products: [{ quantity: 2, unitPrice: 2, expirationDate: '2027-01-01T00:00:00.000Z' }],
    });
    expect(result.updatedAt).toBeInstanceOf(Date);
  });

  it('deletePurchase delegates with the id', async () => {
    const mock = stubBackend();
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as any });
    const { deletePurchase } = await import(
      '../../../src/services/purchases.ts'
    );
    await deletePurchase('pur-del');
    expect(mock.deletePurchase).toHaveBeenCalledWith('pur-del', 'user-1');
  });

  it('getAllPurchaseItems delegates with purchaseId', async () => {
    const mock = stubBackend({ getAllPurchaseItems: vi.fn().mockResolvedValue({
      success: true,
      data: [{ id: 'item-1', purchaseId: 'pur-items', productId: 'prod-1', batchId: 'batch-1',
        quantity: 2, unitPrice: 5, name: 'Tea', description: null, isExpirable: true,
        inventoryId: 'inv-1', updatedAt: '2026-01-02T00:00:00.000Z',
        productionDate: null, expirationDate: '2027-01-02T00:00:00.000Z',
        createdAt: '2026-01-01T00:00:00.000Z' }],
    }) });
    const { getAllPurchaseItems } = await import(
      '../../../src/services/purchases.ts'
    );
    const result = await getAllPurchaseItems('pur-items');
    expect(mock.getAllPurchaseItems).toHaveBeenCalledWith('pur-items');
    expect(result[0].productionDate).toBeNull();
    expect(result[0].expirationDate).toBeInstanceOf(Date);
    expect(result[0].createdAt).toBeInstanceOf(Date);
    expect(result[0].updatedAt).toBeInstanceOf(Date);
  });

  it('hydrates provider purchase history dates', async () => {
    const mock = stubBackend({ getPurchasesByProviderId: vi.fn().mockResolvedValue({
      success: true,
      data: [{ id: 'pur-1', date: '2026-01-01T00:00:00.000Z',
        payDueDate: '2026-02-01T00:00:00.000Z', totalCost: 10, paidAmount: 9.999,
        remainingCost: 0.001, status: 'paid', items: [{ name: 'Tea', quantity: 2 }] }],
    }) });
    const { getPurchasesByProviderId } = await import('../../../src/services/purchases.ts');
    const result = await getPurchasesByProviderId('provider-1');
    expect(mock.getPurchasesByProviderId).toHaveBeenCalledWith('', 'provider-1');
    expect(result[0].date).toBeInstanceOf(Date);
    expect(result[0].payDueDate).toBeInstanceOf(Date);
    expect(result[0].status).toBe('paid');
  });

  it('hydrates the deleted purchase dates', async () => {
    const mock = stubBackend({ deletePurchase: vi.fn().mockResolvedValue({
      success: true,
      data: { id: 'pur-1', date: '2026-01-01T00:00:00.000Z',
        payDueDate: '2026-02-01T00:00:00.000Z', createdAt: '2026-01-01T00:00:00.000Z',
        updatedAt: '2026-01-02T00:00:00.000Z' },
    }) });
    const { deletePurchase } = await import('../../../src/services/purchases.ts');
    const result = await deletePurchase('pur-1');
    expect(mock.deletePurchase).toHaveBeenCalledWith('pur-1', '');
    expect(result.date).toBeInstanceOf(Date);
    expect(result.payDueDate).toBeInstanceOf(Date);
  });
});
