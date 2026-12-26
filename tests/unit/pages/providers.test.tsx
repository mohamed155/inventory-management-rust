// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({ error: vi.fn(), info: vi.fn() }));
vi.mock('sonner', () => ({ toast }));

import { MemoryRouter } from 'react-router';
import { stubBackend } from '../../setup/backend.ts';
import { At, marking } from '../../setup/marks.tsx';
import Providers from '@/pages/providers.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { BackendError, type BackendErrorCode } from '@/lib/backend-errors.ts';
import type { Provider } from '../../../generated/prisma/browser.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const provider = {
  id: 'provider-1',
  name: 'Analytical Engines Ltd',
  phone: '01007654321',
  address: 'London',
  inventoryId: 'inventory-1',
  createdAt: new Date('2026-01-01T00:00:00.000Z'),
  updatedAt: new Date('2026-01-02T00:00:00.000Z'),
} as Provider;

afterEach(cleanup);
afterEach(() => {
  useCurrentUserStore.setState({ currentUser: null });
});
beforeEach(async () => {
  vi.clearAllMocks();
  useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
  await i18n.changeLanguage('en');
});

async function openDeleteConfirmation(deleteResult: () => Promise<unknown>) {
  const backend = stubBackend({
    getAllProvidersPaginated: vi.fn().mockResolvedValue({
      success: true,
      data: { data: [provider], total: 1 },
    }),
    deleteProvider: vi.fn(deleteResult),
  });
  const queryClient = createAppQueryClient();
  render(
    <MemoryRouter>
      <QueryClientProvider client={queryClient}>
        <ConfirmProvider>
          <Providers />
        </ConfirmProvider>
      </QueryClientProvider>
    </MemoryRouter>,
  );
  const row = await screen
    .findByText('Analytical Engines Ltd')
    .then((name) => name.closest('tr'));
  if (!row) throw new Error('Expected provider row');
  fireEvent.click(within(row).getAllByRole('button')[2]);
  fireEvent.click(await screen.findByRole('button', { name: 'Confirm' }));
  return { backend, queryClient };
}

describe('Providers delete handling', () => {
  it.each([
    ['PROVIDER_HAS_PURCHASES' as BackendErrorCode, 'Cannot delete a provider who has purchases'],
    ['NOT_FOUND' as BackendErrorCode, 'Record not found'],
  ])('shows the %s message and refetches the page', async (code, message) => {
    const { backend, queryClient } = await openDeleteConfirmation(
      () => Promise.reject(new BackendError(code)),
    );

    await waitFor(() => expect(backend.deleteProvider).toHaveBeenCalledWith(provider.id, 'user-1'));
    await waitFor(() => expect(backend.getAllProvidersPaginated).toHaveBeenCalledTimes(2));
    expect(toast.error).toHaveBeenCalledWith(message);
    queryClient.clear();
  });

  it('refetches after a successful delete without showing a toast', async () => {
    const { backend, queryClient } = await openDeleteConfirmation(
      () => Promise.resolve({ success: true, data: provider }),
    );

    await waitFor(() => expect(backend.deleteProvider).toHaveBeenCalledWith(provider.id, 'user-1'));
    await waitFor(() => expect(backend.getAllProvidersPaginated).toHaveBeenCalledTimes(2));
    expect(toast.error).not.toHaveBeenCalled();
    queryClient.clear();
  });
});

describe('Providers review mark (FR-013)', () => {
  it('marks the record in a conflict and opens its list', async () => {
    stubBackend({
      getAllProvidersPaginated: vi.fn().mockResolvedValue({
        success: true,
        data: { data: [provider, { ...provider, id: 'other', phone: '01000000000' }], total: 2 },
      }),
      getConflictMarks: marking(['Provider', 'provider-1']),
    });
    const queryClient = createAppQueryClient();
    render(
      <MemoryRouter>
        <QueryClientProvider client={queryClient}>
          <ConfirmProvider>
            <Providers />
            <At />
          </ConfirmProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );

    const mark = await screen.findByRole('button', { name: 'Needs review' });
    expect(mark.closest('tr')?.textContent).toContain(provider.phone);
    fireEvent.click(mark);
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?record=provider-1');
    queryClient.clear();
  });
});
