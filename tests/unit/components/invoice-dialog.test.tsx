// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { inventoryKeys } from '@/services/inventory.ts';
import InvoiceDialog from '@/components/dialogs/invoice-dialog.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { MemoryRouter } from 'react-router';
import { stubBackend } from '../../setup/backend.ts';
import { At } from '../../setup/marks.tsx';
import i18n from 'i18next';
import '@/i18n/i18n.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

const toast = vi.hoisted(() => ({ error: vi.fn() }));
const printFailureReporter = vi.hoisted(() => vi.fn());
const getSaleItems = vi.hoisted(() => vi.fn());
const getPurchaseItems = vi.hoisted(() => vi.fn());
vi.mock('sonner', () => ({ toast }));
const conflicts = vi.hoisted(() => ({ getConflictMarks: vi.fn(), getRecordHistory: vi.fn() }));
vi.mock('@/services/conflicts.ts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/services/conflicts.ts')>()),
  getConflictMarks: conflicts.getConflictMarks,
  getRecordHistory: conflicts.getRecordHistory,
}));
vi.mock('@/lib/error-reporting.ts', () => ({ reportPrintFailure: printFailureReporter }));
vi.mock('@/services/sales.ts', () => ({ getAllSaleItems: getSaleItems }));
vi.mock('@/services/purchases.ts', () => ({ getAllPurchaseItems: getPurchaseItems }));
const ledger = vi.hoisted(() => ({ getSalePayments: vi.fn(), getPurchasePayments: vi.fn() }));
vi.mock('@/services/ledger.ts', () => ledger);

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  getSaleItems.mockResolvedValue([]);
  getPurchaseItems.mockResolvedValue([]);
  ledger.getSalePayments.mockResolvedValue([]);
  ledger.getPurchasePayments.mockResolvedValue([]);
  conflicts.getRecordHistory.mockResolvedValue([]);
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

describe('invoice review mark (FR-013)', () => {
  it.each([
    ['sale', 'Sale'],
    ['purchase', 'Purchase'],
  ] as const)('marks a %s in a conflict in the dialog and never on paper', async (type, recordType) => {
    conflicts.getConflictMarks.mockResolvedValue([
      { recordType, recordId: 'record-1', conflictIds: ['c1'] },
    ]);
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    const queryClient = createAppQueryClient();
    const data = { id: 'record-1', type, ...dates, paidAmount: 10, remainingCost: 0, discount: 0,
      gross: 10, totalCost: 10, netTotal: 10, customerName: 'Customer', soldBy: 'Sara',
      providerName: 'Supplier', purchasedBy: 'Sara', status: 'paid' } as any;
    render(<MemoryRouter><QueryClientProvider client={queryClient}>
      <InvoiceDialog open type={type} data={data} close={vi.fn()} />
    </QueryClientProvider></MemoryRouter>);

    const mark = await screen.findByRole('button', { name: 'Needs review' });
    expect(screen.getByRole('dialog').contains(mark)).toBe(true);
    const printRoot = document.querySelector('#invoice-print-root');
    expect(printRoot?.textContent).toContain('Sara');
    expect(printRoot?.textContent).not.toContain('Needs review');
    queryClient.clear();
    useCurrentUserStore.setState({ currentUser: null });
  });
});

describe('invoice decision links (spec 012, FR-052)', () => {
  const entry = (over: object) => ({ id: 'p', createdAt: dates.date, amount: 10, kind: 'payment',
    userName: 'Sara', purpose: null, conflictEntryId: null, removed: false, ...over });

  it.each([
    ['sale', 'getSalePayments'],
    ['purchase', 'getPurchasePayments'],
  ] as const)('shows the decision entries of a %s in the dialog and never on paper', async (type, load) => {
    ledger[load].mockResolvedValue([
      entry({ id: 'x1', amount: -50, kind: 'correction', purpose: 'removed', conflictEntryId: 'c1' }),
      entry({ id: 'p1', amount: 50, removed: true }),
    ]);
    const queryClient = createAppQueryClient();
    queryClient.setQueryData(inventoryKeys.all, []);
    const data = { id: 'record-1', type, ...dates, paidAmount: 10, remainingCost: 0, discount: 0,
      gross: 10, totalCost: 10, netTotal: 10, customerName: 'Customer', soldBy: 'Sara',
      providerName: 'Supplier', purchasedBy: 'Sara', status: 'paid' } as any;
    render(<MemoryRouter initialEntries={['/sales']}><QueryClientProvider client={queryClient}>
      <InvoiceDialog open type={type} data={data} close={vi.fn()} />
      <At />
    </QueryClientProvider></MemoryRouter>);

    const link = await screen.findByRole('button', { name: 'View decision' });
    expect(ledger[load]).toHaveBeenCalledWith('record-1');
    const dialog = screen.getByRole('dialog');
    expect(dialog.textContent).toContain('Changed by a conflict decision');
    expect(dialog.textContent).toContain('Removal of a payment');
    expect(dialog.textContent).toContain('-50');
    const printRoot = document.querySelector('#invoice-print-root');
    expect(printRoot?.textContent).toContain('Sara');
    expect(printRoot?.textContent).not.toContain('Removal of a payment');
    expect(printRoot?.textContent).not.toContain('View decision');

    fireEvent.click(link);
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?tab=history&entry=c1');
    queryClient.clear();
  });

  it('shows no section for a record no decision changed', async () => {
    ledger.getSalePayments.mockResolvedValue([entry({ id: 'p1' })]);
    const queryClient = createAppQueryClient();
    queryClient.setQueryData(inventoryKeys.all, []);
    const data = { id: 'record-1', type: 'sale', ...dates, paidAmount: 10, remainingCost: 0, discount: 0,
      gross: 10, totalCost: 10, customerName: 'Customer', soldBy: 'Sara', status: 'paid' } as any;
    render(<QueryClientProvider client={queryClient}>
      <InvoiceDialog open type="sale" data={data} close={vi.fn()} />
    </QueryClientProvider>);

    await waitForPrintEnabled();
    await waitFor(() => expect(queryClient.getQueryData(['sale-payments', 'record-1'])).toBeDefined());
    expect(ledger.getSalePayments).toHaveBeenCalledWith('record-1');
    expect(screen.queryByText('Changed by a conflict decision')).toBeNull();
    queryClient.clear();
  });
});

describe('invoice decisions from the record history (spec 012, FR-052)', () => {
  const decision = (over: object) => ({ id: 'aa:4', type: 'shortage', title: 'Customer', inventoryName: null,
    choice: 'cover', userName: 'Omar', device: { kind: 'this', number: null },
    at: new Date('2026-03-04T09:00:00.000Z'), source: 'decision', used: true, ...over });
  const payment = { id: 'x1', createdAt: dates.date, amount: -50, kind: 'correction', userName: 'Sara',
    purpose: 'removed', conflictEntryId: 'c1', removed: false };

  const show = (type: 'sale' | 'purchase') => {
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    conflicts.getConflictMarks.mockResolvedValue([]);
    const queryClient = createAppQueryClient();
    queryClient.setDefaultOptions({ queries: { retry: false } });
    queryClient.setQueryData(inventoryKeys.all, []);
    const data = { id: 'record-1', type, ...dates, paidAmount: 10, remainingCost: 0, discount: 0,
      gross: 10, totalCost: 10, netTotal: 10, customerName: 'Customer', soldBy: 'Sara',
      providerName: 'Supplier', purchasedBy: 'Sara', status: 'paid' } as any;
    render(<MemoryRouter initialEntries={['/sales']}><QueryClientProvider client={queryClient}>
      <InvoiceDialog open type={type} data={data} close={vi.fn()} />
      <At />
    </QueryClientProvider></MemoryRouter>);
    return queryClient;
  };
  afterEach(() => useCurrentUserStore.setState({ currentUser: null }));

  it.each([
    ['sale', 'Sale'],
    ['purchase', 'Purchase'],
  ] as const)('links a %s a decision changed without a payment, never on paper', async (type, recordType) => {
    conflicts.getRecordHistory.mockResolvedValue([decision({})]);
    const queryClient = show(type);

    const link = await screen.findByRole('button', { name: 'View decision' });
    expect(conflicts.getRecordHistory).toHaveBeenCalledWith('user-1', recordType, 'record-1');
    const dialog = screen.getByRole('dialog');
    expect(dialog.textContent).toContain('Changed by a conflict decision');
    expect(dialog.textContent).toContain('Missing units covered');
    const paper = document.querySelector('#invoice-print-root')?.textContent;
    expect(paper).not.toContain('View decision');
    expect(paper).not.toContain('Missing units covered');

    fireEvent.click(link);
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?tab=history&entry=aa%3A4');
    queryClient.clear();
  });

  it('leaves out a decision that was not used', async () => {
    conflicts.getRecordHistory.mockResolvedValue([decision({ used: false })]);
    const queryClient = show('sale');

    await waitFor(() => expect(
      queryClient.getQueryData(['conflicts', 'record', 'user-1', 'Sale', 'record-1']),
    ).toBeDefined());
    await waitForPrintEnabled();
    expect(screen.queryByText('Changed by a conflict decision')).toBeNull();
    queryClient.clear();
  });

  it('keeps the payment entries when the record history can not be read', async () => {
    conflicts.getRecordHistory.mockRejectedValue(new Error('failed'));
    ledger.getSalePayments.mockResolvedValue([payment]);
    const queryClient = show('sale');

    expect(await screen.findByText('Removal of a payment')).toBeTruthy();
    queryClient.clear();
  });

  it('keeps the decisions when the payments can not be read', async () => {
    conflicts.getRecordHistory.mockResolvedValue([decision({})]);
    ledger.getSalePayments.mockRejectedValue(new Error('failed'));
    const queryClient = show('sale');

    expect(await screen.findByText('Missing units covered')).toBeTruthy();
    queryClient.clear();
  });
});
