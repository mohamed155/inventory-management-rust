// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mockProviders = vi.hoisted(() => vi.fn());
const mockProducts = vi.hoisted(() => vi.fn());
vi.mock('@/services/providers.ts', () => ({ getAllProviders: mockProviders }));
vi.mock('@/services/products.ts', () => ({ getAllProducts: mockProducts }));

import PurchaseDialog from '@/components/dialogs/purchase-dialog.tsx';
import type { PurchaseEditData } from '@/models/purchase-form.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const initialData: PurchaseEditData = {
  id: 'purchase-1',
  providerId: 'provider-1',
  paidAmount: 9,
  discount: 0,
  date: new Date('2026-12-01T00:00:00.000Z'),
  payDueDate: new Date('2026-12-20T00:00:00.000Z'),
  products: [{ id: 'product-1', isExpirable: false, quantity: 5, unitPrice: 2 }],
};

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage('en');
  useCurrentUserStore.setState({ currentUser: {
    id: 'user-1', firstname: 'Ada', lastname: 'Lovelace', username: 'ada', role: 'admin',
  } as any });
  mockProviders.mockResolvedValue([{ id: 'provider-1', name: 'Supplier' }]);
  mockProducts.mockResolvedValue([{ id: 'product-1', name: 'Tea' }]);
});

describe('PurchaseDialog paid-over-total error from the backend', () => {
  it.each([
    ['en', 'Paid amount cannot exceed total'],
    ['ar', 'لا يمكن أن يتجاوز المبلغ المدفوع الإجمالي'],
  ])('shows the paid-over-total message in %s on the Paid Amount field and keeps the dialog open', async (lang, expected) => {
    await i18n.changeLanguage(lang);
    const onClose = vi.fn();
    const queryClient = createAppQueryClient();

    const { rerender } = render(<QueryClientProvider client={queryClient}>
      <PurchaseDialog open onClose={onClose} initialData={initialData} />
    </QueryClientProvider>);
    // The page sets the error after a failed save, so it arrives after the form has mounted.
    rerender(<QueryClientProvider client={queryClient}>
      <PurchaseDialog open onClose={onClose} paidError={{}} initialData={initialData} />
    </QueryClientProvider>);

    expect(await screen.findByText(expected)).toBeTruthy();
    expect(screen.getByRole('button', { name: i18n.t('Save') })).toBeTruthy();
    expect(screen.getByRole('button', { name: i18n.t('Cancel') })).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    queryClient.clear();
  });
});
