// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({ error: vi.fn() }));
vi.mock('sonner', () => ({ toast }));
const purchaseApi = vi.hoisted(() => ({
  createPurchase: vi.fn(),
  deletePurchase: vi.fn(),
  getAllPurchaseItems: vi.fn(),
  getAllPurchasesPaginated: vi.fn(),
  updatePurchase: vi.fn(),
  updatePurchaseWithItems: vi.fn(),
}));
vi.mock('@/services/purchases.ts', () => purchaseApi);
vi.mock('@/components/dialogs/purchase-dialog.tsx', () => ({ default: () => null }));
vi.mock('@/components/dialogs/invoice-dialog.tsx', () => ({ default: () => null }));
const ledger = vi.hoisted(() => ({ getPurchasePayments: vi.fn() }));
vi.mock('@/services/ledger.ts', () => ledger);
vi.mock('@/components/dialogs/update-payment-dialog.tsx', () => ({
  default: ({ open, onClose }: { open: boolean; onClose: (data?: unknown) => void }) =>
    open ? <div role="dialog" aria-label="payment"><button onClick={() => onClose({
      amount: 10, payDueDate: new Date('2026-12-20T00:00:00.000Z'),
    })}>Submit payment</button></div> : null,
}));
vi.mock('@/components/table-column-filter.tsx', () => ({
  default: ({ column }: { column: { id: string; setFilterValue: (value: unknown) => void } }) =>
    column.id === 'status' ? <span>
      <button onClick={() => column.setFilterValue('Paid')}>Set paid filter</button>
      <button onClick={() => column.setFilterValue('Partial')}>Set partial filter</button>
    </span> : null,
}));

import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Purchases from '@/pages/purchases.tsx';
import { useCurrentSettings } from '@/store/settings.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const purchase = {
  id: 'purchase-1', userId: 'user-1', providerId: 'provider-1', inventoryId: 'inventory-1',
  paidAmount: 20, discount: 0, date: new Date('2026-12-01T00:00:00.000Z'),
  payDueDate: new Date('2026-12-10T00:00:00.000Z'), createdAt: new Date('2026-12-01T00:00:00.000Z'),
  updatedAt: new Date('2026-12-02T00:00:00.000Z'), purchasedBy: 'Ada Lovelace',
  providerName: 'Supplier', itemsCount: 1, totalCost: 30, remainingCost: 10, status: 'partial',
};

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  useCurrentSettings.setState({ purchaseSaleEditMode: 'paymentOnly' });
  await i18n.changeLanguage('en');
  purchaseApi.getAllPurchasesPaginated.mockResolvedValue({ data: [purchase], total: 1 });
});

function renderPurchases() {
  const queryClient = createAppQueryClient();
  render(<MemoryRouter><QueryClientProvider client={queryClient}><ConfirmProvider><Purchases /></ConfirmProvider></QueryClientProvider></MemoryRouter>);
  return queryClient;
}

async function openPaymentDialog() {
  const row = await screen.findByText('Supplier').then((name) => name.closest('tr'));
  if (!row) throw new Error('Expected purchase row');
  fireEvent.click(within(row).getAllByRole('button')[1]);
  await screen.findByRole('dialog', { name: 'payment' });
}

describe('Purchases payment handling', () => {
  it('closes the payment dialog and refetches after a successful payment', async () => {
    const queryClient = renderPurchases();
    purchaseApi.updatePurchase.mockResolvedValue({ id: purchase.id });
    await openPaymentDialog();
    fireEvent.click(screen.getByRole('button', { name: 'Submit payment' }));

    await waitFor(() => expect(purchaseApi.updatePurchase).toHaveBeenCalledWith(purchase.id, {
      amount: 10, payDueDate: expect.any(Date),
    }));
    await waitFor(() => expect(purchaseApi.getAllPurchasesPaginated).toHaveBeenCalledTimes(2));
    expect(screen.queryByRole('dialog', { name: 'payment' })).toBeNull();
    queryClient.clear();
  });

  it('shows a translated error and leaves the payment dialog open after rejection', async () => {
    const queryClient = renderPurchases();
    purchaseApi.updatePurchase.mockRejectedValue(new BackendError('NOT_FOUND'));
    await openPaymentDialog();
    fireEvent.click(screen.getByRole('button', { name: 'Submit payment' }));

    await waitFor(() => expect(toast.error).toHaveBeenCalledWith('Record not found'));
    expect(screen.getByRole('dialog', { name: 'payment' })).not.toBeNull();
    queryClient.clear();
  });
});

describe('Purchases status', () => {
  it('shows the returned paid status when remaining cost is within tolerance', async () => {
    const discountedPaidPurchase = {
      ...purchase, discount: 5, totalCost: 100, paidAmount: 94.999,
      remainingCost: 0.001, status: 'paid' as const,
    };
    purchaseApi.getAllPurchasesPaginated.mockResolvedValue({
      data: [discountedPaidPurchase], total: 1,
    });
    const queryClient = renderPurchases();
    const row = await screen.findByText('Supplier').then((name) => name.closest('tr'));
    if (!row) throw new Error('Expected purchase row');
    expect(within(row).getByText('Paid')).toBeTruthy();
    queryClient.clear();
  });

  it.each([
    ['Paid', 'paid'],
    ['Partial', 'partial'],
  ])('maps the %s status filter to %s', async (label, status) => {
    const queryClient = renderPurchases();
    fireEvent.click(screen.getAllByRole('button')[0]);
    fireEvent.click(screen.getByRole('button', {
      name: label === 'Paid' ? 'Set paid filter' : 'Set partial filter',
    }));

    await waitFor(() => expect(purchaseApi.getAllPurchasesPaginated).toHaveBeenCalledTimes(2));
    const lastParams = purchaseApi.getAllPurchasesPaginated.mock.calls.at(-1)?.[0];
    expect(lastParams.filter.status).toBe(status);
    queryClient.clear();
  });
});

describe('Purchases delete handling', () => {
  it('shows the translated error and refetches after a rejected delete', async () => {
    const queryClient = renderPurchases();
    purchaseApi.deletePurchase.mockRejectedValue(new BackendError('NOT_FOUND'));
    const row = await screen.findByText('Supplier').then((name) => name.closest('tr'));
    if (!row) throw new Error('Expected purchase row');
    fireEvent.click(within(row).getAllByRole('button')[2]);
    fireEvent.click(await screen.findByRole('button', { name: 'Confirm' }));

    await waitFor(() => expect(toast.error).toHaveBeenCalledWith('Record not found'));
    await waitFor(() => expect(purchaseApi.getAllPurchasesPaginated).toHaveBeenCalledTimes(2));
    queryClient.clear();
  });
});

describe('Purchases needs-attention badge', () => {
  it.each([
    ['en', 'Needs attention'],
    ['ar', 'يحتاج إلى انتباه'],
  ])('shows the badge in %s only on the purchase with an open issue', async (lang, badge) => {
    await i18n.changeLanguage(lang);
    purchaseApi.getAllPurchasesPaginated.mockResolvedValue({
      data: [
        { ...purchase, hasIssue: true },
        { ...purchase, id: 'purchase-2', providerName: 'Other Supplier', hasIssue: false },
      ],
      total: 2,
    });
    const queryClient = renderPurchases();

    const flagged = await screen.findByText('Supplier').then((name) => name.closest('tr'));
    if (!flagged) throw new Error('Expected purchase row');
    expect(within(flagged).getByText(badge)).toBeTruthy();
    const clean = await screen.findByText('Other Supplier').then((name) => name.closest('tr'));
    if (!clean) throw new Error('Expected purchase row');
    expect(within(clean).queryByText(badge)).toBeNull();
    queryClient.clear();
  });
});

describe('Purchases payment history action', () => {
  it.each([
    ['en', 'Payments', 'Payment History', 'Payment'],
    ['ar', 'الدفعات', 'سجل الدفعات', 'دفعة'],
  ])('opens the payment history in %s from the row action', async (lang, label, title, kind) => {
    await i18n.changeLanguage(lang);
    ledger.getPurchasePayments.mockResolvedValue([{
      id: 'p1', createdAt: new Date('2026-03-02T10:00:00.000Z'), amount: 20, kind: 'payment', userName: 'Grace',
    }]);
    const queryClient = renderPurchases();

    const row = await screen.findByText('Supplier').then((name) => name.closest('tr'));
    if (!row) throw new Error('Expected purchase row');
    fireEvent.click(within(row).getByRole('button', { name: label }));
    const dialog = await screen.findByRole('dialog', { name: title });
    expect(ledger.getPurchasePayments).toHaveBeenCalledWith('purchase-1');
    expect(await within(dialog).findByText('20')).toBeTruthy();
    expect(within(dialog).getByText(kind)).toBeTruthy();
    expect(within(dialog).getByText('Grace')).toBeTruthy();
    queryClient.clear();
  });
});
