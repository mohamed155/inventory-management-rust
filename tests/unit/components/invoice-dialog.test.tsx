// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { inventoryKeys } from '@/services/inventory.ts';
import InvoiceDialog from '@/components/dialogs/invoice-dialog.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { stubBackend } from '../../setup/backend.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

const toast = vi.hoisted(() => ({ error: vi.fn() }));
const printFailureReporter = vi.hoisted(() => vi.fn());
const getSaleItems = vi.hoisted(() => vi.fn());
const getPurchaseItems = vi.hoisted(() => vi.fn());
vi.mock('sonner', () => ({ toast }));
vi.mock('@/lib/error-reporting.ts', () => ({ reportPrintFailure: printFailureReporter }));
vi.mock('@/services/sales.ts', () => ({ getAllSaleItems: getSaleItems }));
vi.mock('@/services/purchases.ts', () => ({ getAllPurchaseItems: getPurchaseItems }));

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  getSaleItems.mockResolvedValue([]);
  getPurchaseItems.mockResolvedValue([]);
  useCurrentSettings.getState().resetSettings();
  localStorage.removeItem('user');
  await i18n.changeLanguage('en');
});

const dates = {
  date: new Date('2026-01-01T00:00:00.000Z'),
  payDueDate: new Date('2026-02-01T00:00:00.000Z'),
};

const waitForPrintEnabled = async () =>
  waitFor(() => expect(screen.getByRole('button', { name: 'Print' }).hasAttribute('disabled')).toBe(false));

describe('invoice status', () => {
  it('shows purchase totals and uses the returned paid status', async () => {
    stubBackend({ getAllPurchaseItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    const queryClient = createAppQueryClient();
    queryClient.setQueryData(inventoryKeys.all, []);
    const data = {
      id: 'purchase-1', type: 'purchase', ...dates, userId: 'user-1', providerId: 'provider-1',
      inventoryId: 'inventory-1', createdAt: dates.date, updatedAt: dates.date,
      providerName: 'Supplier', purchasedBy: 'Ada Lovelace', itemsCount: 1,
      totalCost: 100, discount: 5, netTotal: 95, paidAmount: 94.999, remainingCost: 0.001,
      status: 'paid',
    } as any;

    render(<QueryClientProvider client={queryClient}>
      <InvoiceDialog open type="purchase" data={data} close={vi.fn()} />
    </QueryClientProvider>);

    expect((await screen.findAllByText('Paid')).length).toBeGreaterThan(0);
    expect(screen.getAllByText('100.00 EGP').length).toBeGreaterThan(0);
    expect(screen.getAllByText('5.00 EGP').length).toBeGreaterThan(0);
    expect(screen.getAllByText('95.00 EGP').length).toBeGreaterThan(0);
    expect(screen.getAllByText('0.00 EGP').length).toBeGreaterThan(0);
    queryClient.clear();
  });

  it('shows sales totals and follows the returned status', async () => {
    stubBackend({ getAllSaleItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    const queryClient = createAppQueryClient();
    queryClient.setQueryData(inventoryKeys.all, []);
    const data = {
      id: 'sale-1', type: 'sale', ...dates, paidAmount: 9.999, remainingCost: 0.001,
      discount: 5, gross: 100, totalCost: 90, customerName: 'Customer',
      soldBy: 'Ada Lovelace', status: 'paid',
    } as any;

    render(<QueryClientProvider client={queryClient}>
      <InvoiceDialog open type="sale" data={data} close={vi.fn()} />
    </QueryClientProvider>);

    expect((await screen.findAllByText('Paid')).length).toBeGreaterThan(0);
    expect(screen.getAllByText('100.00 EGP').length).toBeGreaterThan(0);
    expect(screen.getAllByText('5.00 EGP').length).toBeGreaterThan(0);
    expect(screen.getAllByText('90.00 EGP').length).toBeGreaterThan(0);
    expect(screen.getAllByText('0.00 EGP').length).toBeGreaterThan(0);
    queryClient.clear();
  });

  it('renders the invoice document and mirrors the saved creator in the print root', async () => {
    stubBackend({ getAllSaleItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    useCurrentUserStore.getState().setCurrentUser({ id: 'u1', firstname: 'Ahmed', lastname: 'Owner' } as any);
    const queryClient = createAppQueryClient();
    const data = { id: 'sale-sara', type: 'sale', ...dates, paidAmount: 10, remainingCost: 0,
      discount: 0, gross: 10, totalCost: 10, customerName: 'Customer', soldBy: 'Sara', status: 'paid' } as any;
    const view = render(<QueryClientProvider client={queryClient}>
      <InvoiceDialog open type="sale" data={data} close={vi.fn()} />
    </QueryClientProvider>);

    await screen.findAllByText('Sara');
    const printRoot = document.querySelector('#invoice-print-root');
    expect(printRoot?.textContent).toContain('Sara');
    expect(printRoot?.textContent).not.toContain('Ahmed');
    const dialogDocument = document.querySelector('[role="dialog"] .invoice-document');
    const printDocument = printRoot?.querySelector('.invoice-document');
    expect(dialogDocument?.textContent).toBe(printDocument?.textContent);
    expect(document.querySelector('.invoice-title')?.textContent).toBe('Sale Details');
    view.rerender(<QueryClientProvider client={queryClient}>
      <InvoiceDialog open={false} type="sale" data={data} close={vi.fn()} />
    </QueryClientProvider>);
    await waitFor(() => expect(document.querySelector('#invoice-print-root')).toBeNull());
    queryClient.clear();
  });

  it('disables Print while invoice items are pending', () => {
    getSaleItems.mockImplementation(() => new Promise(() => {}));
    const queryClient = createAppQueryClient();
    const data = { id: 'sale-pending', type: 'sale', ...dates, paidAmount: 10, remainingCost: 0,
      discount: 0, gross: 10, totalCost: 10, customerName: 'Customer', soldBy: 'Sara', status: 'paid' } as any;
    render(<QueryClientProvider client={queryClient}><InvoiceDialog open type="sale" data={data} close={vi.fn()} /></QueryClientProvider>);
    expect(screen.getByRole('button', { name: 'Print' }).hasAttribute('disabled')).toBe(true);
    queryClient.clear();
  });

  it('shows item load error and Retry refetches while Print stays disabled', async () => {
    getSaleItems.mockRejectedValueOnce(new Error('load failed')).mockResolvedValue([]);
    const queryClient = createAppQueryClient();
    queryClient.setDefaultOptions({ queries: { retry: false } });
    const data = { id: 'sale-error', type: 'sale', ...dates, paidAmount: 10, remainingCost: 0,
      discount: 0, gross: 10, totalCost: 10, customerName: 'Customer', soldBy: 'Sara', status: 'paid' } as any;
    render(<QueryClientProvider client={queryClient}><InvoiceDialog open type="sale" data={data} close={vi.fn()} /></QueryClientProvider>);
    expect(await screen.findByText('Could not load invoice items.')).toBeTruthy();
    const retry = screen.getByRole('button', { name: 'Retry' });
    expect(screen.getByRole('button', { name: 'Print' }).hasAttribute('disabled')).toBe(true);
    fireEvent.click(retry);
    await waitFor(() => expect(getSaleItems).toHaveBeenCalledTimes(2));
    await waitForPrintEnabled();
    queryClient.clear();
  });

  it('shows print failure feedback and reports the failure', async () => {
    stubBackend({ getAllSaleItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    const queryClient = createAppQueryClient();
    const data = { id: 'sale-print-failed', type: 'sale', ...dates, paidAmount: 10, remainingCost: 0,
      discount: 0, gross: 10, totalCost: 10, customerName: 'Customer', soldBy: 'Sara', status: 'paid' } as any;
    render(<QueryClientProvider client={queryClient}><InvoiceDialog open type="sale" data={data} close={vi.fn()} /></QueryClientProvider>);
    await screen.findAllByText('Sara');
    await waitForPrintEnabled();
    const print = vi.spyOn(window, 'print').mockImplementation(() => { throw new Error('blocked'); });
    const frameCallbacks: FrameRequestCallback[] = [];
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
      frameCallbacks.push(callback);
      return frameCallbacks.length;
    });
    fireEvent.click(screen.getByRole('button', { name: 'Print' }));
    act(() => frameCallbacks.shift()?.(0));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith('Printing failed. Please try again.'));
    expect(printFailureReporter).toHaveBeenCalledTimes(1);
    expect(print).toHaveBeenCalledTimes(1);
    queryClient.clear();
  });

  it('waits one frame, prevents duplicate printing and does not write data or open a window', async () => {
    const backend = stubBackend({ getAllSaleItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    const queryClient = createAppQueryClient();
    const data = { id: 'sale-print', type: 'sale', ...dates, paidAmount: 10, remainingCost: 0,
      discount: 0, gross: 10, totalCost: 10, customerName: 'Customer', soldBy: 'Sara', status: 'paid' } as any;
    render(<QueryClientProvider client={queryClient}><InvoiceDialog open type="sale" data={data} close={vi.fn()} /></QueryClientProvider>);
    await screen.findAllByText('Sara');
    await waitForPrintEnabled();
    const print = vi.spyOn(window, 'print').mockImplementation(() => undefined);
    const openWindow = vi.spyOn(window, 'open').mockImplementation(() => null);
    const frameCallbacks: FrameRequestCallback[] = [];
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
      frameCallbacks.push(callback);
      return frameCallbacks.length;
    });
    const button = screen.getByRole('button', { name: 'Print' });
    for (let i = 0; i < 5; i += 1) fireEvent.click(button);
    expect(print).not.toHaveBeenCalled();
    expect(button.hasAttribute('disabled')).toBe(true);
    act(() => frameCallbacks.shift()?.(0));
    await waitFor(() => expect(print).toHaveBeenCalledTimes(1));
    expect(openWindow).not.toHaveBeenCalled();
    for (const command of ['createSale', 'updateSale', 'updateSaleWithItems', 'deleteSale', 'createPurchase', 'updatePurchase', 'updatePurchaseWithItems', 'deletePurchase']) {
      expect(backend[command]).not.toHaveBeenCalled();
    }
    queryClient.clear();
  });

  it('does not print if the dialog closes during the animation-frame wait', async () => {
    stubBackend({ getAllSaleItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    const queryClient = createAppQueryClient();
    const data = { id: 'sale-close', type: 'sale', ...dates, paidAmount: 10, remainingCost: 0,
      discount: 0, gross: 10, totalCost: 10, customerName: 'Customer', soldBy: 'Sara', status: 'paid' } as any;
    const view = render(<QueryClientProvider client={queryClient}><InvoiceDialog open type="sale" data={data} close={vi.fn()} /></QueryClientProvider>);
    await screen.findAllByText('Sara');
    await waitForPrintEnabled();
    const print = vi.spyOn(window, 'print').mockImplementation(() => undefined);
    const frameCallbacks: FrameRequestCallback[] = [];
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
      frameCallbacks.push(callback);
      return frameCallbacks.length;
    });
    fireEvent.click(screen.getByRole('button', { name: 'Print' }));
    view.rerender(<QueryClientProvider client={queryClient}><InvoiceDialog open={false} type="sale" data={data} close={vi.fn()} /></QueryClientProvider>);
    act(() => frameCallbacks.shift()?.(0));
    await waitFor(() => expect(document.querySelector('#invoice-print-root')).toBeNull());
    expect(print).not.toHaveBeenCalled();
    queryClient.clear();
  });

  it('sets Arabic print direction and labels', async () => {
    await i18n.changeLanguage('ar');
    stubBackend({ getAllSaleItems: vi.fn().mockResolvedValue({ success: true, data: [] }) });
    const queryClient = createAppQueryClient();
    const data = { id: 'sale-ar', type: 'sale', ...dates, paidAmount: 10, remainingCost: 0,
      discount: 0, gross: 10, totalCost: 10, customerName: 'عميل', soldBy: 'سارة', status: 'paid' } as any;
    render(<QueryClientProvider client={queryClient}><InvoiceDialog open type="sale" data={data} close={vi.fn()} /></QueryClientProvider>);
    await screen.findAllByText('سارة');
    const root = document.querySelector('#invoice-print-root');
    expect(root?.getAttribute('dir')).toBe('rtl');
    expect(root?.textContent).toContain('عميل');
    expect(root?.textContent).toContain('التاريخ');
    queryClient.clear();
  });
});
