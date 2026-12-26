import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type {
  CustomerInput,
  CustomerListParams,
  CustomerPick,
} from '@/lib/backend.ts';
import type { DataParams } from '@/models/params.ts';
import { hydrateDates } from '@/util/hydrate-dates.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import type { Customer } from '../../generated/prisma/browser.ts';
import type { CustomerWhereInput } from '../../generated/prisma/models/Customer.ts';
import { afterWrite } from '@/lib/local-writes.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

const currentUserId = () => useCurrentUserStore.getState().currentUser?.id ?? '';

export const customerKeys = {
  all: (inventoryId: string) => ['customers', inventoryId] as const,
  paginated: (inventoryId: string, params: unknown) =>
    ['customers', inventoryId, params] as const,
};

const readContains = (filter: unknown): string | undefined => {
  if (typeof filter !== 'object' || filter === null || !('contains' in filter)) {
    return undefined;
  }
  const value = filter.contains;
  return typeof value === 'string' && value !== '' ? value : undefined;
};

const toListParams = (
  params: DataParams<Customer, CustomerWhereInput>,
): CustomerListParams => {
  const sortColumns: readonly NonNullable<CustomerListParams['sort']>[] = [
    'firstname',
    'lastname',
    'phone',
    'address',
  ];
  const sort = sortColumns.find(
    (column) => column === params.orderProperty,
  );
  const sourceFilter = params.filter;
  const filter: CustomerListParams['filter'] = {};
  const firstname = readContains(sourceFilter?.firstname);
  const lastname = readContains(sourceFilter?.lastname);
  const phone = readContains(sourceFilter?.phone);
  const address = readContains(sourceFilter?.address);
  if (firstname !== undefined) filter.firstname = firstname;
  if (lastname !== undefined) filter.lastname = lastname;
  if (phone !== undefined) filter.phone = phone;
  if (address !== undefined) filter.address = address;

  return {
    page: params.page,
    ...(sort ? { sort } : {}),
    ...(params.orderDirection ? { direction: params.orderDirection } : {}),
    filter,
  };
};

const toCustomerInput = (
  customer: Pick<Customer, 'firstname' | 'lastname'> &
    Partial<Pick<Customer, 'phone' | 'address'>>,
): CustomerInput => ({
  firstname: customer.firstname,
  lastname: customer.lastname,
  phone: customer.phone,
  address: customer.address,
});

export const getAllCustomersPaginated = (
  params: DataParams<Customer, CustomerWhereInput>,
) =>
  backend
    .getAllCustomersPaginated(getInventoryId(), toListParams(params))
    .then(unwrap)
    .then((page) => ({ ...page, data: hydrateDates(page.data) }));

export const getAllCustomers = (): Promise<CustomerPick[]> =>
  backend.getAllCustomers(getInventoryId()).then(unwrap);

export const getCustomerById = (id: string) =>
  backend.getCustomerById(id).then(unwrap).then(hydrateDates);

export const createCustomer = (customer: Customer) =>
  backend
    .createCustomer(getInventoryId(), toCustomerInput(customer), currentUserId())
    .then(unwrap)
    .then(afterWrite)
    .then(hydrateDates);

export const updateCustomer = (id: string, customer: Customer) =>
  backend
    .updateCustomer(id, toCustomerInput(customer), currentUserId())
    .then(unwrap)
    .then(afterWrite)
    .then(hydrateDates);

export const deleteCustomer = (id: string) =>
  backend.deleteCustomer(id, currentUserId()).then(unwrap).then(afterWrite).then(hydrateDates);
