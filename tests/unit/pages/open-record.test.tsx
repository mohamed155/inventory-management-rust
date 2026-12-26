// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import type { ReactNode } from 'react';
import { MemoryRouter, useLocation } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@/components/dialogs/sale-dialog.tsx', () => ({
  default: ({ open, initialData }: { open: boolean; initialData?: { id: string } }) =>
    open ? <output data-testid="editing">{initialData?.id}</output> : null,
}));
vi.mock('@/components/dialogs/purchase-dialog.tsx', () => ({
  default: ({ open, initialData }: { open: boolean; initialData?: { id: string } }) =>
    open ? <output data-testid="editing">{initialData?.id}</output> : null,
}));

import { stubBackend } from '../../setup/backend.ts';
import { CheckAgain } from '@/components/conflicts/choices/check-again.tsx';
import { useConflictTexts } from '@/components/conflicts/texts.ts';
import UserList from '@/components/settings/user-management/user-list.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import Layout from '@/layout.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Customers from '@/pages/customers.tsx';
import Inventory from '@/pages/inventory.tsx';
import Providers from '@/pages/providers.tsx';
import Purchases from '@/pages/purchases.tsx';
import Sales from '@/pages/sales.tsx';
import type { ConflictData } from '@/services/conflicts.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import '@/i18n/i18n.ts';

const clients: ReturnType<typeof createAppQueryClient>[] = [];
const ok = <T,>(data: T) => ({ success: true as const, data });
const at = '2026-01-01T00:00:00.000Z';

function Location() {
  const location = useLocation();
  return (
    <output data-testid="location">
      {JSON.stringify({ path: location.pathname, state: location.state })}
    </output>
  );
}
const location = () => JSON.parse(screen.getByTestId('location').textContent!);

function show(page: ReactNode, type: string, id: string) {
  const client = createAppQueryClient();
  clients.push(client);
  render(
    <MemoryRouter initialEntries={[{ pathname: '/page', state: { open: { type, id } } }]}>
      <QueryClientProvider client={client}>
        <ConfirmProvider>{page}</ConfirmProvider>
        <Location />
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

const field = (name: string) =>
  waitFor(() => {
    const input = document.querySelector<HTMLInputElement>(`input[name="${name}"]`);
    expect(input?.value).toBeTruthy();
    return input!.value;
  });

beforeEach(async () => {
  useCurrentUserStore.setState({ currentUser: { id: 'user-1', role: 'admin' } as never });
  useInventoryStore.setState({ activeInventoryId: 'i1' });
  useCurrentSettings.setState({ purchaseSaleEditMode: 'full' } as never);
  vi.stubGlobal(
    'matchMedia',
    vi.fn((query: string) => ({
      matches: false,
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  );
  await i18n.changeLanguage('en');
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  for (const client of clients.splice(0)) client.clear();
  useCurrentUserStore.setState({ currentUser: null });
  useInventoryStore.setState({ activeInventoryId: null });
});

const person = { firstname: 'Mona', lastname: 'Ali', phone: '01001234567', address: 'Cairo' };
const sale = (id: string) => ({
  id, inventoryId: 'i1', customerId: 'c1', customerName: 'Mona', date: at, payDueDate: at,
  createdAt: at, updatedAt: at, paidAmount: 0, discount: 0, totalCost: 0, remainingCost: 0,
  itemsCount: 0, status: 'paid', customer: { id: 'c1', ...person }, providerId: 'p1',
  providerName: 'Nile', provider: { id: 'p1', name: 'Nile', phone: '', address: '' },
});

describe('"Open {record}" opens the record itself (spec 012, FR-047a)', () => {
  it('a customer, once', async () => {
    const backend = stubBackend({
      getCustomerById: vi.fn().mockResolvedValue(ok({ id: 'c1', ...person })),
    });
    show(<Customers />, 'Customer', 'c1');

    expect(await field('firstname')).toBe('Mona');
    expect(backend.getCustomerById).toHaveBeenCalledWith('c1');
    // Coming back to the page later must not open it again.
    expect(location().state).toBeNull();
  });

  it('a provider', async () => {
    stubBackend({
      getProviderById: vi.fn().mockResolvedValue(ok({ id: 'p1', name: 'Nile', phone: '', address: '' })),
    });
    show(<Providers />, 'Provider', 'p1');

    expect(await field('name')).toBe('Nile');
  });

  it('a customer that is gone leaves the list', async () => {
    const getCustomerById = vi.fn().mockResolvedValue(ok(null));
    stubBackend({ getCustomerById });
    show(<Customers />, 'Customer', 'gone');

    await waitFor(() => expect(getCustomerById).toHaveBeenCalledWith('gone'));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(location().state).toBeNull();
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it.each([
    ['sale', 'Sale', <Sales key="s" />, 'getAllSalesPaginated'],
    ['purchase', 'Purchase', <Purchases key="p" />, 'getAllPurchasesPaginated'],
  ])('a %s, on whichever page of the list it is', async (_, type, page, list) => {
    stubBackend({
      [list]: vi.fn((_inventory: string, params: { page: number }) =>
        Promise.resolve(ok({ data: [sale(params.page === 1 ? 'r1' : 'r2')], total: 2 })),
      ),
    });
    show(page, type, 'r2');

    expect((await screen.findByTestId('editing')).textContent).toBe('r2');
  });

  it('a sale that is gone leaves the list', async () => {
    const list = vi.fn().mockResolvedValue(ok({ data: [], total: 0 }));
    stubBackend({ getAllSalesPaginated: list });
    show(<Sales />, 'Sale', 'gone');

    await waitFor(() => expect(location().state).toBeNull());
    expect(screen.queryByTestId('editing')).toBeNull();
  });

  it.each([
    ['ProductBatch', 'b2'],
    ['Product', 'p2'],
  ])('a %s', async (type, id) => {
    const batch = (batchId: string, productId: string, name: string) => ({
      id: batchId, productId, quantity: 3, isExpirable: false, productionDate: null,
      expirationDate: null, createdAt: at, updatedAt: at,
      product: { id: productId, name, description: '', unitPrice: 2, isExpirable: false },
    });
    stubBackend({
      getAllProductBatches: vi.fn().mockResolvedValue(ok([batch('b1', 'p1', 'Rice'), batch('b2', 'p2', 'Tea')])),
    });
    show(<Inventory />, type, id);

    expect(await field('name')).toBe('Tea');
  });

  it('a user', async () => {
    stubBackend({
      getUsers: vi.fn().mockResolvedValue(ok([{ id: 'u2', firstname: 'Sami', lastname: 'N', username: 'sami', role: 'assistant' }])),
    });
    show(<UserList />, 'User', 'u2');

    expect(await field('username')).toBe('sami');
  });

  it('an inventory, ready to be renamed', async () => {
    stubBackend({
      getAllInventories: vi.fn().mockResolvedValue(ok([
        { id: 'i1', name: 'Main', createdAt: at, updatedAt: at },
        { id: 'i2', name: 'Branch', createdAt: at, updatedAt: at },
      ])),
      onUpdateAvailable: vi.fn(),
      onUpdateDownloaded: vi.fn(),
      onUpdateError: vi.fn(),
    });
    show(<Layout />, 'Inventory', 'i2');

    expect(await screen.findByDisplayValue('Branch')).toBeTruthy();
    expect(screen.getAllByRole('dialog')).toHaveLength(1);
  });
});

function Check({ record }: { record: { recordType: string; recordId: string; title: string } }) {
  const conflict = {
    type: 'field', inventoryId: 'i1', records: [record], choices: [{ kind: 'confirm' }], previous: null,
  } as unknown as ConflictData;
  return <CheckAgain conflict={conflict} texts={useConflictTexts(null)} onLeave={() => {}} />;
}

describe('the link names the record to open', () => {
  it.each([
    ['Customer', '/customers'],
    ['Sale', '/sales'],
    ['ProductBatch', '/inventory'],
    ['User', '/settings'],
    ['Inventory', '/dashboard'],
  ])('%s', (recordType, path) => {
    show(<Check record={{ recordType, recordId: 'r9', title: 'Title' }} />, 'none', 'none');

    fireEvent.click(screen.getByRole('button'));

    expect(location()).toEqual({ path, state: { open: { type: recordType, id: 'r9' } } });
  });
});
