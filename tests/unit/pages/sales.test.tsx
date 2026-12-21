// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({ error: vi.fn() }));
vi.mock('sonner', () => ({ toast }));
const api = vi.hoisted(() => ({
  createSale: vi.fn(), deleteSale: vi.fn(), getAllSaleItems: vi.fn(),
  getAllSalesPaginated: vi.fn(), updateSale: vi.fn(), updateSaleWithItems: vi.fn(),
}));
vi.mock('@/services/sales.ts', () => api);
vi.mock('@/components/dialogs/invoice-dialog.tsx', () => ({ default: () => null }));
const ledger = vi.hoisted(() => ({ getSalePayments: vi.fn() }));
vi.mock('@/services/ledger.ts', () => ledger);
vi.mock('@/components/dialogs/sale-dialog.tsx', () => ({
  default: ({ open, onClose, stockError, phoneError }: {
    open: boolean;
    onClose: (sale?: unknown) => void;
    stockError?: unknown;
    phoneError?: unknown;
  }) => open ? <div role="dialog" aria-label="sale">
    <output data-testid="stock-error">{JSON.stringify(stockError ?? null)}</output>
    <output data-testid="phone-error">{JSON.stringify(phoneError ?? null)}</output>
    <button onClick={() => onClose({ userId: 'user-1' })}>Try create</button>
  </div> : null,
}));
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
import Sales from '@/pages/sales.tsx';
import { useCurrentSettings } from '@/store/settings.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const sale = {
  id: 'sale-1', userId: 'user-1', customerId: 'customer-1', inventoryId: 'inventory-1',
  paidAmount: 9.999, discount: 0, date: new Date('2026-12-01T00:00:00.000Z'),
  payDueDate: new Date('2026-12-10T00:00:00.000Z'), createdAt: new Date('2026-12-01T00:00:00.000Z'),
  updatedAt: new Date('2026-12-02T00:00:00.000Z'), soldBy: 'Ada Lovelace', customerName: 'Grace Hopper',
  itemsCount: 1, gross: 10, totalCost: 10, remainingCost: 0.001, status: 'paid',
};

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  useCurrentSettings.setState({ purchaseSaleEditMode: 'paymentOnly' });
  await i18n.changeLanguage('en');
  api.getAllSalesPaginated.mockResolvedValue({ data: [sale], total: 1 });
});

function renderSales() {
  const queryClient = createAppQueryClient();
  render(<MemoryRouter><QueryClientProvider client={queryClient}><ConfirmProvider><Sales /></ConfirmProvider></QueryClientProvider></MemoryRouter>);
  return queryClient;
}

async function getSaleRow() {
  const row = await screen.findByText('Grace Hopper').then((name) => name.closest('tr'));
  if (!row) throw new Error('Expected sale row');
  return row;
}

describe('Sales page status and filters', () => {
  it('shows the returned paid status within cent tolerance', async () => {
    const client = renderSales();
    expect(within(await getSaleRow()).getByText('Paid')).toBeTruthy();
    client.clear();
  });

  it.each([['Paid', 'paid'], ['Partial', 'partial']])('maps the %s filter to %s', async (label, status) => {
    const client = renderSales();
    fireEvent.click(screen.getAllByRole('button')[0]);
    fireEvent.click(await screen.findByRole('button', { name: label === 'Paid' ? 'Set paid filter' : 'Set partial filter' }));
    await waitFor(() => expect(api.getAllSalesPaginated).toHaveBeenCalledTimes(2));
    expect(api.getAllSalesPaginated.mock.calls.at(-1)?.[0].filter.status).toBe(status);
    client.clear();
  });
});

describe('Sales page create error handling', () => {
  it('passes insufficient-stock detail to the sale dialog and leaves it open', async () => {
    const client = renderSales();
    api.createSale.mockRejectedValue(new BackendError('INSUFFICIENT_STOCK', 'p1:4'));
    fireEvent.click(screen.getByRole('button', { name: 'Add Sale' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Try create' }));
    await waitFor(() => expect(screen.getByTestId('stock-error').textContent).toBe('{"productId":"p1","available":4}'));
    expect(screen.getByRole('dialog', { name: 'sale' })).toBeTruthy();
    client.clear();
  });

  it('passes phone conflict to the sale dialog and leaves it open', async () => {
    const client = renderSales();
    api.createSale.mockRejectedValue(new BackendError('PHONE_CONFLICT'));
    fireEvent.click(screen.getByRole('button', { name: 'Add Sale' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Try create' }));
    await waitFor(() => expect(screen.getByTestId('phone-error').textContent).toBe('{}'));
    expect(screen.getByRole('dialog', { name: 'sale' })).toBeTruthy();
    client.clear();
  });
});

describe('Sales page payment and delete handling', () => {
  it('closes and refetches on successful payment; sends the added amount', async () => {
    const client = renderSales();
    const row = await getSaleRow();
    fireEvent.click(within(row).getAllByRole('button')[1]);
    fireEvent.click(await screen.findByRole('button', { name: 'Submit payment' }));
    await waitFor(() => expect(api.updateSale).toHaveBeenCalledWith('sale-1', {
      amount: 10, payDueDate: expect.any(Date),
    }));
    await waitFor(() => expect(api.getAllSalesPaginated).toHaveBeenCalledTimes(2));
    expect(screen.queryByRole('dialog', { name: 'payment' })).toBeNull();
    client.clear();
  });

  it('toasts a rejected payment and keeps the dialog open without an unhandled rejection', async () => {
    const client = renderSales();
    api.updateSale.mockRejectedValue(new BackendError('NOT_FOUND'));
    const row = await getSaleRow();
    fireEvent.click(within(row).getAllByRole('button')[1]);
    fireEvent.click(await screen.findByRole('button', { name: 'Submit payment' }));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith('Record not found'));
    expect(screen.getByRole('dialog', { name: 'payment' })).toBeTruthy();
    client.clear();
  });

  it('toasts a rejected delete and refetches after confirmation', async () => {
    const client = renderSales();
    api.deleteSale.mockRejectedValue(new BackendError('NOT_FOUND'));
    fireEvent.click(within(await getSaleRow()).getAllByRole('button')[2]);
    fireEvent.click(await screen.findByRole('button', { name: 'Confirm' }));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith('Record not found'));
    await waitFor(() => expect(api.getAllSalesPaginated).toHaveBeenCalledTimes(2));
    client.clear();
  });
});

describe('Sales needs-attention badge', () => {
  it.each([
    ['en', 'Needs attention'],
    ['ar', 'يحتاج إلى انتباه'],
  ])('shows the badge in %s only on the sale with an open issue', async (lang, badge) => {
    await i18n.changeLanguage(lang);
    api.getAllSalesPaginated.mockResolvedValue({
      data: [
        { ...sale, hasIssue: true },
        { ...sale, id: 'sale-2', customerName: 'Alan Turing', hasIssue: false },
      ],
      total: 2,
    });
    const client = renderSales();

    expect(within(await getSaleRow()).getByText(badge)).toBeTruthy();
    const clean = await screen.findByText('Alan Turing').then((name) => name.closest('tr'));
    if (!clean) throw new Error('Expected sale row');
    expect(within(clean).queryByText(badge)).toBeNull();
    client.clear();
  });
});

describe('Sales payment history action', () => {
  it.each([
    ['en', 'Payments', 'Payment History', 'Payment'],
    ['ar', 'الدفعات', 'سجل الدفعات', 'دفعة'],
  ])('opens the payment history in %s from the row action', async (lang, label, title, kind) => {
    await i18n.changeLanguage(lang);
    ledger.getSalePayments.mockResolvedValue([{
      id: 'p1', createdAt: new Date('2026-03-02T10:00:00.000Z'), amount: 600, kind: 'payment', userName: 'Grace',
    }]);
    const client = renderSales();

    fireEvent.click(within(await getSaleRow()).getByRole('button', { name: label }));
    const dialog = await screen.findByRole('dialog', { name: title });
    expect(ledger.getSalePayments).toHaveBeenCalledWith('sale-1');
    expect(await within(dialog).findByText('600')).toBeTruthy();
    expect(within(dialog).getByText(kind)).toBeTruthy();
    expect(within(dialog).getByText('Grace')).toBeTruthy();
    client.clear();
  });
});
