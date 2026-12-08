import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('customers service', () => {
  it('getAllCustomersPaginated delegates to backend', async () => {
    const mock = stubBackend();
    const { getAllCustomersPaginated } = await import(
      '../../../src/services/customers.ts'
    );
    const params = { page: 1, filter: [] } as any;
    await getAllCustomersPaginated(params);
    expect(mock.getAllCustomersPaginated).toHaveBeenCalledWith('', params);
  });

  it('getAllCustomers delegates to backend', async () => {
    const mock = stubBackend();
    const { getAllCustomers } = await import(
      '../../../src/services/customers.ts'
    );
    await getAllCustomers();
    expect(mock.getAllCustomers).toHaveBeenCalledOnce();
  });

  it('getCustomerById delegates with correct id', async () => {
    const mock = stubBackend();
    const { getCustomerById } = await import(
      '../../../src/services/customers.ts'
    );
    await getCustomerById('cust-123');
    expect(mock.getCustomerById).toHaveBeenCalledWith('cust-123');
  });

  it('createCustomer delegates with the customer data', async () => {
    const mock = stubBackend();
    const { createCustomer } = await import(
      '../../../src/services/customers.ts'
    );
    const payload = { firstname: 'Test', phone: '010' } as any;
    await createCustomer(payload);
    expect(mock.createCustomer).toHaveBeenCalledWith('', payload);
  });

  it('updateCustomer delegates with id and customer data', async () => {
    const mock = stubBackend();
    const { updateCustomer } = await import(
      '../../../src/services/customers.ts'
    );
    const payload = { firstname: 'Updated' } as any;
    await updateCustomer('id-1', payload);
    expect(mock.updateCustomer).toHaveBeenCalledWith('id-1', payload);
  });

  it('deleteCustomer delegates with the id', async () => {
    const mock = stubBackend();
    const { deleteCustomer } = await import(
      '../../../src/services/customers.ts'
    );
    await deleteCustomer('id-del');
    expect(mock.deleteCustomer).toHaveBeenCalledWith('id-del');
  });
});
