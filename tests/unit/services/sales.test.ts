import { afterEach, describe, expect, it, vi } from 'vitest';
import { BackendError } from '@/lib/backend-errors.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { stubBackend } from '../../setup/backend.ts';

afterEach(() => {
  vi.unstubAllGlobals();
  useInventoryStore.setState({ activeInventoryId: null });
  useCurrentUserStore.setState({ currentUser: null });
});

const saleResponse = {
  id: 'sale-1', userId: 'user-1', customerId: 'customer-1', inventoryId: 'inventory-1',
  paidAmount: 4, discount: 1, date: '2026-01-01T00:00:00.000Z',
  payDueDate: '2026-02-01T00:00:00.000Z', createdAt: '2026-01-01T00:00:00.000Z',
  updatedAt: '2026-01-02T00:00:00.000Z',
};

describe('sales service', () => {
  it('builds a closed create input without batch ids and hydrates the sale', async () => {
    const mock = stubBackend({ createSale: vi.fn().mockResolvedValue({ success: true, data: saleResponse }) });
    const { createSale } = await import('@/services/sales.ts');
    const form = {
      userId: 'user-1', customerId: '', customerFirstname: 'Ada', customerLastname: 'Lovelace',
      customerPhone: '', customerAddress: 'London', paidAmount: 4, discount: 1,
      date: new Date('2026-01-01T00:00:00.000Z'), payDueDate: new Date('2026-02-01T00:00:00.000Z'),
      ignored: 'drop', products: [{ id: 'product-1', batchId: 'batch-1', quantity: 2,
        unitPrice: 2.5, extra: true }],
    } as any;

    const result = await createSale(form);

    expect(mock.createSale).toHaveBeenCalledWith('', {
      userId: 'user-1', paidAmount: 4, discount: 1,
      date: '2026-01-01T00:00:00.000Z', payDueDate: '2026-02-01T00:00:00.000Z',
      customerFirstname: 'Ada', customerLastname: 'Lovelace', customerPhone: '',
      customerAddress: 'London',
      products: [{ id: 'product-1', quantity: 2, unitPrice: 2.5 }],
    });
    expect(result.date).toBeInstanceOf(Date);
    expect(result.payDueDate).toBeInstanceOf(Date);
    expect(result.createdAt).toBeInstanceOf(Date);
    expect(result.updatedAt).toBeInstanceOf(Date);
  });

  it('builds a closed edit input and hydrates its sale', async () => {
    const mock = stubBackend({ updateSaleWithItems: vi.fn().mockResolvedValue({ success: true, data: saleResponse }) });
    const { updateSaleWithItems } = await import('@/services/sales.ts');
    await updateSaleWithItems('sale-1', {
      userId: 'user-1', customerId: 'customer-1', paidAmount: 4, discount: 1,
      date: new Date('2026-01-01T00:00:00.000Z'), payDueDate: new Date('2026-02-01T00:00:00.000Z'),
      products: [{ id: 'product-1', batchId: 'ignored-batch', quantity: 2, unitPrice: 2.5 }],
    } as any);

    expect(mock.updateSaleWithItems).toHaveBeenCalledWith('', 'sale-1', {
      userId: 'user-1', customerId: 'customer-1', paidAmount: 4, discount: 1,
      date: '2026-01-01T00:00:00.000Z', payDueDate: '2026-02-01T00:00:00.000Z',
      products: [{ id: 'product-1', quantity: 2, unitPrice: 2.5 }],
    });
  });

  it('sends payment amount and ISO due date then hydrates the result', async () => {
    const mock = stubBackend({ updateSale: vi.fn().mockResolvedValue({ success: true, data: saleResponse }) });
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as any });
    const { updateSale } = await import('@/services/sales.ts');
    const result = await updateSale('sale-1', {
      amount: 5, payDueDate: new Date('2026-02-01T00:00:00.000Z'), extra: 'drop',
    } as any);

    expect(mock.updateSale).toHaveBeenCalledWith('sale-1', {
      userId: 'user-1', amount: 5, payDueDate: '2026-02-01T00:00:00.000Z',
    });
    expect(result.payDueDate).toBeInstanceOf(Date);
  });

  it('maps list filters, drops unsupported sort, and hydrates row dates', async () => {
    const row = { ...saleResponse, soldBy: 'Ada Lovelace', customerName: 'Grace Hopper',
      itemsCount: 1, gross: 10, totalCost: 9, remainingCost: 0.001, status: 'paid' };
    const mock = stubBackend({ getAllSalesPaginated: vi.fn().mockResolvedValue({ success: true, data: { data: [row], total: 1 } }) });
    useInventoryStore.setState({ activeInventoryId: 'inventory-1' });
    const { getAllSalesPaginated } = await import('@/services/sales.ts');
    const from = new Date('2026-01-01T00:00:00.000Z');
    const to = new Date('2026-01-01T23:59:59.999Z');
    const result = await getAllSalesPaginated({ page: 2, orderProperty: 'remainingCost', orderDirection: 'desc',
      filter: { date: { from, to }, customerName: 'Grace', itemsCount: '0', totalCost: '9',
        paidAmount: '', remainingCost: '0', status: 'paid' } } as any);

    expect(mock.getAllSalesPaginated).toHaveBeenCalledWith('inventory-1', {
      page: 2, sort: 'remainingCost', direction: 'desc',
      filter: { date: { from: from.toISOString(), to: to.toISOString() }, customerName: 'Grace',
        itemsCount: 0, totalCost: 9, remainingCost: 0, status: 'paid' },
    });
    expect(result.data[0].date).toBeInstanceOf(Date);
    expect(result.data[0].createdAt).toBeInstanceOf(Date);
    expect(result.data[0].status).toBe('paid');
  });

  it.each([
    ['itemsCount', '1.5'], ['totalCost', 'money?'], ['paidAmount', 'money?'], ['remainingCost', 'money?'],
  ])('returns an empty result and skips IPC for invalid %s', async (key, value) => {
    const mock = stubBackend();
    const { getAllSalesPaginated } = await import('@/services/sales.ts');
    await expect(getAllSalesPaginated({ page: 1, filter: { [key]: value } } as any))
      .resolves.toEqual({ data: [], total: 0 });
    expect(mock.getAllSalesPaginated).not.toHaveBeenCalled();
  });

  it('drops status sorting and keeps unsupported list methods unimplemented', async () => {
    const mock = stubBackend({
      getAllSales: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
      getSaleById: vi.fn().mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
    });
    const { getAllSales, getSaleById, getAllSalesPaginated } = await import('@/services/sales.ts');
    await getAllSalesPaginated({ page: 1, orderProperty: 'status', orderDirection: 'asc', filter: {} } as any);
    expect(mock.getAllSalesPaginated).toHaveBeenCalledWith('', { page: 1, filter: {} });
    await expect(getAllSales()).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
    await expect(getSaleById('sale-1')).rejects.toMatchObject({ code: 'NOT_IMPLEMENTED' });
  });

  it('hydrates sale item dates and preserves nullable batch dates', async () => {
    const mock = stubBackend({ getAllSaleItems: vi.fn().mockResolvedValue({ success: true, data: [{
      id: 'item-1', saleId: 'sale-1', productId: 'product-1', batchId: 'batch-1', quantity: 2,
      unitPrice: 3, name: 'Tea', description: null, isExpirable: true, inventoryId: 'inventory-1',
      updatedAt: '2026-01-02T00:00:00.000Z', productionDate: null,
      expirationDate: '2027-01-01T00:00:00.000Z', createdAt: '2026-01-01T00:00:00.000Z',
    }] }) });
    const { getAllSaleItems } = await import('@/services/sales.ts');
    const [item] = await getAllSaleItems('sale-1');
    expect(mock.getAllSaleItems).toHaveBeenCalledWith('sale-1');
    expect(item.productionDate).toBeNull();
    expect(item.expirationDate).toBeInstanceOf(Date);
    expect(item.createdAt).toBeInstanceOf(Date);
    expect(item.updatedAt).toBeInstanceOf(Date);
  });

  it('hydrates customer history dates and retains returned status', async () => {
    const mock = stubBackend({ getSalesByCustomerId: vi.fn().mockResolvedValue({ success: true, data: [{
      id: 'sale-1', date: '2026-01-01T00:00:00.000Z', payDueDate: '2026-02-01T00:00:00.000Z',
      totalCost: 10, paidAmount: 9.999, remainingCost: 0.001, status: 'paid',
      items: [{ name: 'Tea', quantity: 2 }],
    }] }) });
    const { getSalesByCustomerId } = await import('@/services/sales.ts');
    const [sale] = await getSalesByCustomerId('customer-1');
    expect(mock.getSalesByCustomerId).toHaveBeenCalledWith('', 'customer-1');
    expect(sale.date).toBeInstanceOf(Date);
    expect(sale.payDueDate).toBeInstanceOf(Date);
    expect(sale.status).toBe('paid');
  });

  it('delegates deletion with the sale id', async () => {
    const mock = stubBackend();
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as any });
    const { deleteSale } = await import('@/services/sales.ts');
    await deleteSale('sale-1');
    expect(mock.deleteSale).toHaveBeenCalledWith('sale-1', 'user-1');
  });
});
