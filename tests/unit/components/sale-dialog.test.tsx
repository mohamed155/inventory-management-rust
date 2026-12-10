// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mockCustomers = vi.hoisted(() => vi.fn());
const mockProducts = vi.hoisted(() => vi.fn());
const mockBatches = vi.hoisted(() => vi.fn());
vi.mock('@/services/customers.ts', () => ({ getAllCustomers: mockCustomers }));
vi.mock('@/services/products.ts', () => ({
  getAllProducts: mockProducts,
  getAllProductBatches: mockBatches,
}));

import SaleDialog from '@/components/dialogs/sale-dialog.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

afterEach(() => cleanup());
beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage('en');
  useCurrentUserStore.setState({ currentUser: {
    id: 'user-1', firstname: 'Ada', lastname: 'Lovelace', username: 'ada', role: 'admin',
  } as any });
  mockCustomers.mockResolvedValue([{ id: 'customer-1', firstname: 'Grace', lastname: 'Hopper' }]);
  mockProducts.mockResolvedValue([{ id: 'product-1', name: 'Tea' }]);
  mockBatches.mockResolvedValue([
    { id: 'expired', productId: 'product-1', quantity: 2, expirationDate: new Date('2026-12-09T00:00:00.000Z') },
    { id: 'valid', productId: 'product-1', quantity: 3, expirationDate: new Date('2029-01-01T00:00:00.000Z') },
  ]);
});

describe('SaleDialog expired-stock warning', () => {
  it('shows the expired quantity without blocking saving', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-12-10T12:00:00.000Z'));
    const onClose = vi.fn();
    const queryClient = createAppQueryClient();

    render(<QueryClientProvider client={queryClient}>
      <SaleDialog open onClose={onClose} initialData={{
        id: 'sale-1', customerId: 'customer-1', paidAmount: 0, discount: 0,
        date: new Date('2026-12-01T00:00:00.000Z'),
        payDueDate: new Date('2026-12-20T00:00:00.000Z'),
        products: [{ id: 'product-1', quantity: 5, unitPrice: 2 }],
      }} />
    </QueryClientProvider>);

    expect(await screen.findByText('Expired units to be sold: 2')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledWith(expect.objectContaining({
      products: [expect.objectContaining({ id: 'product-1', quantity: 5 })],
    })));
    queryClient.clear();
    vi.useRealTimers();
  });
});
