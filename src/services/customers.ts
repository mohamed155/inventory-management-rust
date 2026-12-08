import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type { DataParams } from '@/models/params.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import type { Customer } from '../../generated/prisma/browser.ts';
import type { CustomerWhereInput } from '../../generated/prisma/models/Customer.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

export const customerKeys = {
  all: (inventoryId: string) => ['customers', inventoryId] as const,
  paginated: (inventoryId: string, params: unknown) =>
    ['customers', inventoryId, params] as const,
};

export const getAllCustomersPaginated = (
  params: DataParams<Customer, CustomerWhereInput>,
) => backend.getAllCustomersPaginated(getInventoryId(), params).then(unwrap);

export const getAllCustomers = () =>
  backend.getAllCustomers(getInventoryId()).then(unwrap);

export const getCustomerById = (id: string) =>
  backend.getCustomerById(id).then(unwrap);

export const createCustomer = (customer: Customer) =>
  backend.createCustomer(getInventoryId(), customer).then(unwrap);

export const updateCustomer = (id: string, customer: Customer) =>
  backend.updateCustomer(id, customer).then(unwrap);

export const deleteCustomer = (id: string) =>
  backend.deleteCustomer(id).then(unwrap);
