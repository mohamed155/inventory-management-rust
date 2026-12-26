// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({
  error: vi.fn(),
  info: vi.fn(),
}));
vi.mock('sonner', () => ({ toast }));

import { MemoryRouter } from 'react-router';
import { fireEvent } from '@testing-library/react';
import { stubBackend } from '../../setup/backend.ts';
import { At, marking } from '../../setup/marks.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';
import CustomerDetailsDialog from '@/components/dialogs/customer-details-dialog.tsx';
import ProviderDetailsDialog from '@/components/dialogs/provider-details-dialog.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import type { Customer, Provider } from '../../../generated/prisma/browser.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const customer = {
  id: 'customer-1',
  firstname: 'Ada',
  lastname: 'Lovelace',
  phone: '01001234567',
  address: 'London',
  inventoryId: 'inventory-1',
  createdAt: new Date('2026-01-01T00:00:00.000Z'),
  updatedAt: new Date('2026-01-02T00:00:00.000Z'),
} as Customer;

const provider = {
  id: 'provider-1',
  name: 'Analytical Engines Ltd',
  phone: '01007654321',
  address: 'London',
  inventoryId: 'inventory-1',
  createdAt: new Date('2026-01-01T00:00:00.000Z'),
  updatedAt: new Date('2026-01-02T00:00:00.000Z'),
} as Provider;

const clients: ReturnType<typeof createAppQueryClient>[] = [];
const createClient = () => {
  const client = createAppQueryClient();
  clients.push(client);
  return client;
};

afterEach(() => {
  cleanup();
  for (const client of clients.splice(0)) client.clear();
});

beforeEach(() => {
  vi.clearAllMocks();
});

describe('customer and provider details dialogs', () => {
  it.each([
    ['en', 'This feature is not available yet'],
    ['ar', 'هذه الميزة غير متاحة بعد'],
  ])('shows customer details and unavailable sales history in %s', async (language, message) => {
    await i18n.changeLanguage(language);
    stubBackend({
      getSalesByCustomerId: vi
        .fn()
        .mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
    });
    const queryClient = createClient();

    render(
      <QueryClientProvider client={queryClient}>
        <CustomerDetailsDialog open customer={customer} close={vi.fn()} />
      </QueryClientProvider>,
    );

    expect(screen.getByText('Ada')).toBeTruthy();
    expect(screen.getByText('Lovelace')).toBeTruthy();
    expect(screen.getByText('01001234567')).toBeTruthy();
    expect(screen.getByText('London')).toBeTruthy();
    expect(await screen.findByText(message)).toBeTruthy();
    expect(screen.queryByText('No sales history')).toBeNull();
    expect(screen.queryByText('لا يوجد سجل مبيعات')).toBeNull();
    expect(toast.error).not.toHaveBeenCalled();
    expect(toast.info).not.toHaveBeenCalled();
  });

  it.each([
    ['en', 'This feature is not available yet'],
    ['ar', 'هذه الميزة غير متاحة بعد'],
  ])('shows provider details and unavailable purchase history in %s', async (language, message) => {
    await i18n.changeLanguage(language);
    stubBackend({
      getPurchasesByProviderId: vi
        .fn()
        .mockRejectedValue(new BackendError('NOT_IMPLEMENTED')),
    });
    const queryClient = createClient();

    render(
      <QueryClientProvider client={queryClient}>
        <ProviderDetailsDialog open provider={provider} close={vi.fn()} />
      </QueryClientProvider>,
    );

    expect(screen.getByText('Analytical Engines Ltd')).toBeTruthy();
    expect(screen.getByText('01007654321')).toBeTruthy();
    expect(screen.getByText('London')).toBeTruthy();
    expect(await screen.findByText(message)).toBeTruthy();
    expect(screen.queryByText('No purchase history')).toBeNull();
    expect(screen.queryByText('لا يوجد سجل مشتريات')).toBeNull();
    expect(toast.error).not.toHaveBeenCalled();
    expect(toast.info).not.toHaveBeenCalled();
  });

  it('uses the returned status for provider purchase history', async () => {
    await i18n.changeLanguage('en');
    stubBackend({
      getPurchasesByProviderId: vi.fn().mockResolvedValue({ success: true, data: [{
        id: 'purchase-1', date: new Date('2026-01-01T00:00:00.000Z'),
        payDueDate: new Date('2026-02-01T00:00:00.000Z'), totalCost: 100,
        paidAmount: 94.999, remainingCost: 0.001, status: 'paid',
        items: [{ name: 'Tea', quantity: 2 }],
      }] }),
    });
    const queryClient = createClient();

    render(
      <QueryClientProvider client={queryClient}>
        <ProviderDetailsDialog open provider={provider} close={vi.fn()} />
      </QueryClientProvider>,
    );

    expect(await screen.findByText('Tea (×2)')).toBeTruthy();
    expect(screen.getByText('Paid')).toBeTruthy();
  });

  it('uses the returned status for customer sale history', async () => {
    await i18n.changeLanguage('en');
    stubBackend({
      getSalesByCustomerId: vi.fn().mockResolvedValue({ success: true, data: [{
        id: 'sale-1', date: new Date('2026-01-01T00:00:00.000Z'),
        payDueDate: new Date('2026-02-01T00:00:00.000Z'), totalCost: 100,
        paidAmount: 99.999, remainingCost: 0.001, status: 'paid',
        items: [{ name: 'Tea', quantity: 2 }],
      }] }),
    });
    const queryClient = createClient();

    render(
      <QueryClientProvider client={queryClient}>
        <CustomerDetailsDialog open customer={customer} close={vi.fn()} />
      </QueryClientProvider>,
    );

    expect(await screen.findByText('Tea (×2)')).toBeTruthy();
    expect(screen.getByText('Paid')).toBeTruthy();
  });
});

describe('details dialogs review mark (FR-013)', () => {
  afterEach(() => useCurrentUserStore.setState({ currentUser: null }));

  const history = (id: string) => ({
    id, date: new Date('2026-01-01T00:00:00.000Z'), payDueDate: new Date('2026-02-01T00:00:00.000Z'),
    totalCost: 100, paidAmount: 100, remainingCost: 0, status: 'paid', items: [{ name: id, quantity: 1 }],
  });

  it.each([
    ['Customer', 'customer-1', 'Sale', 'getSalesByCustomerId', 'Customer Details',
      <CustomerDetailsDialog key="c" open customer={customer} close={vi.fn()} />],
    ['Provider', 'provider-1', 'Purchase', 'getPurchasesByProviderId', 'Provider Details',
      <ProviderDetailsDialog key="p" open provider={provider} close={vi.fn()} />],
  ])('marks the %s and the records of its history that are in a conflict', async (type, id, recordType, load, title, dialog) => {
    await i18n.changeLanguage('en');
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    stubBackend({
      [load]: vi.fn().mockResolvedValue({ success: true, data: [history('record-1'), history('record-2')] }),
      getConflictMarks: marking([type, id], [recordType, 'record-2']),
    });
    const queryClient = createClient();
    render(
      <MemoryRouter>
        <QueryClientProvider client={queryClient}>{dialog}<At /></QueryClientProvider>
      </MemoryRouter>,
    );

    await screen.findByText('record-1 (×1)');
    await screen.findAllByRole('button', { name: 'Needs review' });
    const marks = screen.getAllByRole('button', { name: 'Needs review' });
    expect(marks).toHaveLength(2);
    expect(marks[1].closest('tr')?.textContent).toContain('record-2');
    // Beside the title, not part of the dialog's name.
    expect(screen.getByRole('dialog', { name: title })).toBeTruthy();

    fireEvent.click(marks[0]);
    expect(screen.getByTestId('at').textContent).toBe(`/conflicts?record=${id}`);
  });
});
