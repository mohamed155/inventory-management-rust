import { unwrap } from '@/lib/ipc.ts';
import { backend } from '@/lib/backend.ts';
import type {
  ProviderInput,
  ProviderListParams,
  ProviderPick,
} from '@/lib/backend.ts';
import type { DataParams } from '@/models/params.ts';
import { hydrateDates } from '@/util/hydrate-dates.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import type { Provider as PrismaProvider } from '../../generated/prisma/browser.ts';
import type { ProviderWhereInput } from '../../generated/prisma/models/Provider.ts';
import { afterWrite } from '@/lib/local-writes.ts';

const getInventoryId = () =>
  useInventoryStore.getState().activeInventoryId ?? '';

const currentUserId = () => useCurrentUserStore.getState().currentUser?.id ?? '';

export const providerKeys = {
  all: (inventoryId: string) => ['providers', inventoryId] as const,
  paginated: (inventoryId: string, params: unknown) =>
    ['providers', inventoryId, params] as const,
};

const readContains = (filter: unknown): string | undefined => {
  if (typeof filter !== 'object' || filter === null || !('contains' in filter)) {
    return undefined;
  }
  const value = filter.contains;
  return typeof value === 'string' && value !== '' ? value : undefined;
};

const toListParams = (
  params: DataParams<PrismaProvider, ProviderWhereInput>,
): ProviderListParams => {
  const sortColumns: readonly NonNullable<ProviderListParams['sort']>[] = [
    'name',
    'phone',
    'address',
  ];
  const sort = sortColumns.find(
    (column) => column === params.orderProperty,
  );
  const sourceFilter = params.filter;
  const filter: ProviderListParams['filter'] = {};
  const name = readContains(sourceFilter?.name);
  const phone = readContains(sourceFilter?.phone);
  const address = readContains(sourceFilter?.address);
  if (name !== undefined) filter.name = name;
  if (phone !== undefined) filter.phone = phone;
  if (address !== undefined) filter.address = address;

  return {
    page: params.page,
    ...(sort ? { sort } : {}),
    ...(params.orderDirection ? { direction: params.orderDirection } : {}),
    filter,
  };
};

const toProviderInput = (
  provider: Pick<PrismaProvider, 'name'> &
    Partial<Pick<PrismaProvider, 'phone' | 'address'>>,
): ProviderInput => ({
  name: provider.name,
  phone: provider.phone,
  address: provider.address,
});

export const getAllProvidersPaginated = (
  params: DataParams<PrismaProvider, ProviderWhereInput>,
) =>
  backend
    .getAllProvidersPaginated(getInventoryId(), toListParams(params))
    .then(unwrap)
    .then((page) => ({ ...page, data: hydrateDates(page.data) }));

export const getAllProviders = (): Promise<ProviderPick[]> =>
  backend.getAllProviders(getInventoryId()).then(unwrap);

export const getProviderById = (id: string) =>
  backend.getProviderById(id).then(unwrap).then(hydrateDates);

export const createProvider = (provider: PrismaProvider) =>
  backend
    .createProvider(getInventoryId(), toProviderInput(provider), currentUserId())
    .then(unwrap)
    .then(afterWrite)
    .then(hydrateDates);

export const updateProvider = (id: string, provider: PrismaProvider) =>
  backend
    .updateProvider(id, toProviderInput(provider), currentUserId())
    .then(unwrap)
    .then(afterWrite)
    .then(hydrateDates);

export const deleteProvider = (id: string) =>
  backend.deleteProvider(id, currentUserId()).then(unwrap).then(afterWrite).then(hydrateDates);
