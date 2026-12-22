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
import { BackendError } from '@/lib/backend-errors.ts';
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

describe('PurchaseDialog paid amount error from the backend', () => {
  it.each([
    ['en', 'PAID_EXCEEDS_TOTAL', 'The paid amount cannot be more than the total'],
    ['en', 'PAID_BELOW_ZERO', 'The paid amount cannot be less than 0'],
    ['ar', 'PAID_EXCEEDS_TOTAL', undefined],
    ['ar', 'PAID_BELOW_ZERO', undefined],
  ] as const)('shows the %s %s message on the Paid Amount field and keeps the dialog open', async (lang, code, english) => {
    await i18n.changeLanguage(lang);
    const error = new BackendError(code);
    const expected = english ?? error.message;
    if (lang === 'ar') expect(expected).toMatch(/[\u0600-\u06FF]/);
    const onClose = vi.fn();
    const queryClient = createAppQueryClient();

    const { rerender } = render(<QueryClientProvider client={queryClient}>
      <PurchaseDialog open onClose={onClose} initialData={initialData} />
    </QueryClientProvider>);
    // The page sets the error after a failed save, so it arrives after the form has mounted.
    rerender(<QueryClientProvider client={queryClient}>
      <PurchaseDialog open onClose={onClose} paidError={error} initialData={initialData} />
    </QueryClientProvider>);

    expect(await screen.findByText(expected)).toBeTruthy();
    expect(screen.getByRole('button', { name: i18n.t('Save') })).toBeTruthy();
    expect(screen.getByRole('button', { name: i18n.t('Cancel') })).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    queryClient.clear();
  });
});
