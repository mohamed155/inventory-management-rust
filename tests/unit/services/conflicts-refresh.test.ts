// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { queryClient } from '@/lib/query-client.ts';
import { createUser, deleteUser, updateUser } from '@/services/auth.ts';
import { conflictKeys } from '@/services/conflicts.ts';
import { createCustomer, deleteCustomer, updateCustomer } from '@/services/customers.ts';
import {
  createInventory,
  deleteInventory,
  updateInventory,
  updateInventoryCurrency,
} from '@/services/inventory.ts';
import {
  createProductBatch,
  deleteProductBatch,
  updateProductBatch,
} from '@/services/products.ts';
import { createProvider, deleteProvider, updateProvider } from '@/services/providers.ts';
import {
  createPurchase,
  deletePurchase,
  updatePurchase,
  updatePurchaseWithItems,
} from '@/services/purchases.ts';
import { createSale, deleteSale, updateSale, updateSaleWithItems } from '@/services/sales.ts';

const answer = () => vi.fn().mockResolvedValue({ success: true, data: {} });

const day = new Date('2026-03-01T00:00:00.000Z');
const line = { id: 'p', productId: 'p', name: 'Tea', quantity: 1, unitPrice: 1, isExpirable: false };
const invoice = {
  date: day,
  payDueDate: day,
  paidAmount: 0,
  customerId: 'c',
  providerId: 'r',
  products: [line],
  items: [line],
  discount: 0,
} as never;
const payment = { amount: 1, payDueDate: day };
const any = {} as never;

const WRITES: [string, string, () => Promise<unknown>][] = [
  ['createCustomer', 'createCustomer', () => createCustomer(any)],
  ['updateCustomer', 'updateCustomer', () => updateCustomer('1', any)],
  ['deleteCustomer', 'deleteCustomer', () => deleteCustomer('1')],
  ['createProvider', 'createProvider', () => createProvider(any)],
  ['updateProvider', 'updateProvider', () => updateProvider('1', any)],
  ['deleteProvider', 'deleteProvider', () => deleteProvider('1')],
  ['createProductBatch', 'createProductBatch', () => createProductBatch(any)],
  ['updateProductBatch', 'updateProductBatch', () => updateProductBatch('1', any)],
  ['deleteProductBatch', 'deleteProductBatch', () => deleteProductBatch('1')],
  ['createSale', 'createSale', () => createSale(invoice)],
  ['updateSale', 'updateSale', () => updateSale('1', payment)],
  ['updateSaleWithItems', 'updateSaleWithItems', () => updateSaleWithItems('1', invoice)],
  ['deleteSale', 'deleteSale', () => deleteSale('1')],
  ['createPurchase', 'createPurchase', () => createPurchase(invoice)],
  ['updatePurchase', 'updatePurchase', () => updatePurchase('1', payment)],
  ['updatePurchaseWithItems', 'updatePurchaseWithItems', () => updatePurchaseWithItems('1', invoice)],
  ['deletePurchase', 'deletePurchase', () => deletePurchase('1')],
  ['createUser', 'createUser', () => createUser(any)],
  ['updateUser', 'updateUser', () => updateUser('1', {})],
  ['deleteUser', 'deleteUser', () => deleteUser('1')],
  ['createInventory', 'createInventory', () => createInventory('A')],
  ['updateInventory', 'updateInventory', () => updateInventory('1', 'B')],
  ['updateInventoryCurrency', 'updateInventory', () => updateInventoryCurrency('1', 'USD')],
  ['deleteInventory', 'deleteInventory', () => deleteInventory('1')],
];

const KEYS = [conflictKeys.summary('u'), conflictKeys.marks('u'), conflictKeys.list('u')];

const seed = () => {
  for (const key of KEYS) queryClient.setQueryData(key, []);
};
const stale = () => KEYS.map((key) => queryClient.getQueryState(key)?.isInvalidated);

afterEach(() => queryClient.clear());

describe('normal writes refresh the conflict count and marks (spec 012, FR-012, FR-013)', () => {
  it.each(WRITES)('%s', async (_, command, write) => {
    stubBackend({ [command]: answer() });
    seed();

    await write();

    expect(stale()).toEqual([true, true, true]);
  });

  it('leaves them when the write is refused', async () => {
    stubBackend({ deleteCustomer: vi.fn().mockRejectedValue(new Error('refused')) });
    seed();

    await expect(deleteCustomer('1')).rejects.toThrow('refused');

    expect(stale()).toEqual([false, false, false]);
  });
});
