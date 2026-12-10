// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import InvoiceDialog from '@/components/dialogs/invoice-dialog.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { stubBackend } from '../../setup/backend.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage('en');
});

const dates = {
  date: new Date('2026-01-01T00:00:00.000Z'),
  payDueDate: new Date('2026-02-01T00:00:00.000Z'),
};

describe('invoice status', () => {
  it('shows purchase totals and uses the returned paid status', async () => {
    stubBackend({ getAllPurchaseItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    const queryClient = createAppQueryClient();
    const data = {
      id: 'purchase-1', type: 'purchase', ...dates, userId: 'user-1', providerId: 'provider-1',
      inventoryId: 'inventory-1', createdAt: dates.date, updatedAt: dates.date,
      providerName: 'Supplier', purchasedBy: 'Ada Lovelace', itemsCount: 1,
      totalCost: 100, discount: 5, paidAmount: 94.999, remainingCost: 0.001,
      status: 'paid',
    } as any;

    render(<QueryClientProvider client={queryClient}>
      <InvoiceDialog open type="purchase" data={data} close={vi.fn()} />
    </QueryClientProvider>);

    expect(await screen.findByText('Paid')).toBeTruthy();
    expect(screen.getByText('100')).toBeTruthy();
    expect(screen.getByText('5')).toBeTruthy();
    expect(screen.getByText('94.999')).toBeTruthy();
    expect(screen.getByText('0.001')).toBeTruthy();
    queryClient.clear();
  });

  it('shows sales totals and follows the returned status', async () => {
    stubBackend({ getAllSaleItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    const queryClient = createAppQueryClient();
    const data = {
      id: 'sale-1', type: 'sale', ...dates, paidAmount: 9.999, remainingCost: 0.001,
      discount: 5, gross: 100, totalCost: 95, customerName: 'Customer',
      soldBy: 'Ada Lovelace', status: 'paid',
    } as any;

    render(<QueryClientProvider client={queryClient}>
      <InvoiceDialog open type="sale" data={data} close={vi.fn()} />
    </QueryClientProvider>);

    expect(await screen.findByText('Paid')).toBeTruthy();
    expect(screen.getByText('100')).toBeTruthy();
    expect(screen.getByText('5')).toBeTruthy();
    expect(screen.getByText('9.999')).toBeTruthy();
    expect(screen.getByText('0.001')).toBeTruthy();
    queryClient.clear();
  });
});
