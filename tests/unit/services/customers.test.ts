import { useCurrentUserStore } from '@/store/user.store.ts';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import type { DataParams } from '@/models/params.ts';
import type { Customer } from '../../../generated/prisma/browser.ts';
import type { CustomerWhereInput } from '../../../generated/prisma/models/Customer.ts';

const wireCustomer = (id: string) => ({
  id,
  firstname: `First ${id}`,
  lastname: `Last ${id}`,
  phone: null,
  address: null,
  inventoryId: 'inventory-7',
  createdAt: '2026-01-01T00:00:00.000Z',
  updatedAt: '2026-01-02T00:00:00.000Z',
});

afterEach(() => {
  vi.unstubAllGlobals();
  useInventoryStore.setState({ activeInventoryId: null });
});

beforeEach(() => {
  useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
});

afterEach(() => {
  useCurrentUserStore.setState({ currentUser: null });
});

describe('customers service', () => {
  it('maps closed list params and hydrates every paged customer', async () => {
    useInventoryStore.setState({ activeInventoryId: 'inventory-7' });
    const mock = stubBackend({
      getAllCustomersPaginated: vi.fn().mockResolvedValue({
        success: true,
        data: { data: [wireCustomer('c1'), wireCustomer('c2')], total: 2 },
      }),
    });
    const { getAllCustomersPaginated } = await import(
      '../../../src/services/customers.ts'
    );
    const params = {
      page: 3,
      orderProperty: 'firstname',
      orderDirection: 'desc',
      filter: {
        firstname: { contains: 'Ada' },
        lastname: { contains: '' },
        phone: { contains: '  ' },
        address: { contains: 'Cairo' },
      },
    } as unknown as DataParams<Customer, CustomerWhereInput>;

    const result = await getAllCustomersPaginated(params);

    expect(mock.getAllCustomersPaginated).toHaveBeenCalledWith('inventory-7', {
      page: 3,
      sort: 'firstname',
      direction: 'desc',
      filter: { firstname: 'Ada', phone: '  ', address: 'Cairo' },
    });
    expect(result.data).toHaveLength(2);
    for (const row of result.data) {
      expect(row.createdAt).toBeInstanceOf(Date);
      expect(row.updatedAt).toBeInstanceOf(Date);
    }
  });

  it('drops unsupported sort columns', async () => {
    const mock = stubBackend();
    const { getAllCustomersPaginated } = await import(
      '../../../src/services/customers.ts'
    );

    await getAllCustomersPaginated({
      page: 1,
      orderProperty: 'createdAt',
      filter: {},
    } as DataParams<Customer, CustomerWhereInput>);

    expect(mock.getAllCustomersPaginated).toHaveBeenCalledWith('', {
      page: 1,
      filter: {},
    });
  });

  it('hydrates create and update results and sends only customer input fields', async () => {
    useInventoryStore.setState({ activeInventoryId: 'inventory-7' });
    const row = wireCustomer('c1');
    const mock = stubBackend({
      createCustomer: vi.fn().mockResolvedValue({ success: true, data: row }),
      updateCustomer: vi.fn().mockResolvedValue({ success: true, data: row }),
    });
    const { createCustomer, updateCustomer } = await import(
      '../../../src/services/customers.ts'
    );
    const input = {
      firstname: 'Ada',
      lastname: 'Lovelace',
      phone: '0100',
      address: 'London',
      id: 'c1',
      inventoryId: 'old-inventory',
      createdAt: new Date(),
      updatedAt: new Date(),
    } as Customer;

    const created = await createCustomer(input);
    const updated = await updateCustomer('c1', input);

    expect(mock.createCustomer).toHaveBeenCalledWith('inventory-7', {
      firstname: 'Ada',
      lastname: 'Lovelace',
      phone: '0100',
      address: 'London',
    }, 'user-1');
    expect(mock.updateCustomer).toHaveBeenCalledWith('c1', {
      firstname: 'Ada',
      lastname: 'Lovelace',
      phone: '0100',
      address: 'London',
    }, 'user-1');
    expect(created.createdAt).toBeInstanceOf(Date);
    expect(updated.updatedAt).toBeInstanceOf(Date);
  });

  it('loads picker contacts and hydrates lookups while preserving null', async () => {
    const mock = stubBackend({
      getAllCustomers: vi.fn().mockResolvedValue({
        success: true,
        data: [{ id: 'c1', firstname: 'Ada', lastname: 'Lovelace' }],
      }),
      getCustomerById: vi
        .fn()
        .mockResolvedValueOnce({ success: true, data: wireCustomer('c1') })
        .mockResolvedValueOnce({ success: true, data: null }),
    });
    const { getAllCustomers, getCustomerById } = await import(
      '../../../src/services/customers.ts'
    );

    await expect(getAllCustomers()).resolves.toEqual([
      { id: 'c1', firstname: 'Ada', lastname: 'Lovelace' },
    ]);
    const found = await getCustomerById('c1');
    const missing = await getCustomerById('missing');

    expect(mock.getAllCustomers).toHaveBeenCalledWith('');
    expect(mock.getCustomerById).toHaveBeenCalledWith('c1');
    expect(found?.createdAt).toBeInstanceOf(Date);
    expect(found?.updatedAt).toBeInstanceOf(Date);
    expect(missing).toBeNull();
  });

  it('hydrates the deleted customer returned by the adapter', async () => {
    const mock = stubBackend({
      deleteCustomer: vi.fn().mockResolvedValue({
        success: true,
        data: wireCustomer('c1'),
      }),
    });
    const { deleteCustomer } = await import('../../../src/services/customers.ts');

    const deleted = await deleteCustomer('c1');

    expect(mock.deleteCustomer).toHaveBeenCalledWith('c1', 'user-1');
    expect(deleted.createdAt).toBeInstanceOf(Date);
  });
});
