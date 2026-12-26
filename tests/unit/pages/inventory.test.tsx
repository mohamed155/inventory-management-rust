// @vitest-environment jsdom
import { MemoryRouter } from 'react-router';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({ error: vi.fn() }));
vi.mock('sonner', () => ({ toast }));
const conflicts = vi.hoisted(() => ({ getConflictMarks: vi.fn() }));
vi.mock('@/services/conflicts.ts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/services/conflicts.ts')>()),
  getConflictMarks: conflicts.getConflictMarks,
}));
const products = vi.hoisted(() => ({
  getAllProductBatchesPaginated: vi.fn(),
  createProductBatch: vi.fn(),
  updateProductBatch: vi.fn(),
  deleteProductBatch: vi.fn(),
}));
vi.mock('@/services/products.ts', () => products);
const ledger = vi.hoisted(() => ({ getBatchHistory: vi.fn() }));
vi.mock('@/services/ledger.ts', () => ledger);
vi.mock('@/components/dialogs/inventory-dialog.tsx', () => ({
  default: ({ open, onClose }: { open: boolean; onClose: (value?: unknown) => void }) => open ? <div>
    <button onClick={() => onClose({ name: 'New batch', quantity: 3, isExpirable: false })}>Submit create</button>
    <button onClick={() => onClose({ id: 'batch-1', productId: 'product-1', quantity: 3, isExpirable: false })}>Submit update</button>
  </div> : null,
}));

const mobile = vi.hoisted(() => ({ value: true }));
vi.mock('@/lib/backend.ts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend.ts')>()),
  isMobilePlatform: () => mobile.value,
}));

import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Inventory from '@/pages/inventory.tsx';
import { At } from '../../setup/marks.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  conflicts.getConflictMarks.mockResolvedValue([]);
  await i18n.changeLanguage('en');
});

function renderInventory(overrides: Record<string, unknown> = {}) {
  products.getAllProductBatchesPaginated.mockResolvedValue({
    total: 1,
    data: [{ id: 'batch-1', productId: 'product-1', name: 'Tea', description: null, unitPrice: 2, isExpirable: false, inventoryId: 'inventory-1', updatedAt: new Date(), quantity: 2, productionDate: null, expirationDate: null, createdAt: new Date(), totalQuantity: 2 }],
  });
  Object.assign(products, overrides);
  const queryClient = createAppQueryClient();
  render(<MemoryRouter><QueryClientProvider client={queryClient}><ConfirmProvider><Inventory /><At /></ConfirmProvider></QueryClientProvider></MemoryRouter>);
  return { queryClient };
}

describe('Inventory batch error handling', () => {
  it('shows a create error and refetches without an unhandled rejection', async () => {
    const { queryClient } = renderInventory();
    products.createProductBatch.mockRejectedValue(new BackendError('NOT_FOUND'));
    fireEvent.click(screen.getByRole('button', { name: 'Add Product' }));
    fireEvent.click(screen.getByRole('button', { name: 'Submit create' }));
    await waitFor(() => expect(products.createProductBatch).toHaveBeenCalledOnce());
    await waitFor(() => expect(products.getAllProductBatchesPaginated).toHaveBeenCalledTimes(2));
    expect(toast.error).toHaveBeenCalledWith('Record not found');
    queryClient.clear();
  });

  it('shows an update error and refetches', async () => {
    const { queryClient } = renderInventory();
    products.updateProductBatch.mockRejectedValue(new BackendError('NOT_FOUND'));
    fireEvent.click(screen.getByRole('button', { name: 'Add Product' }));
    fireEvent.click(screen.getByRole('button', { name: 'Submit update' }));
    await waitFor(() => expect(products.updateProductBatch).toHaveBeenCalledWith('batch-1', expect.anything()));
    await waitFor(() => expect(products.getAllProductBatchesPaginated).toHaveBeenCalledTimes(2));
    expect(toast.error).toHaveBeenCalledWith('Record not found');
    queryClient.clear();
  });

  it('shows a delete error and refetches', async () => {
    const { queryClient } = renderInventory();
    products.deleteProductBatch.mockRejectedValue(new BackendError('BATCH_IN_USE'));
    const row = await screen.findByText('Tea').then((name) => name.closest('tr'));
    if (!row) throw new Error('Expected inventory batch row');
    fireEvent.click(within(row).getAllByRole('button')[1]);
    fireEvent.click(await screen.findByRole('button', { name: 'Confirm' }));
    await waitFor(() => expect(products.deleteProductBatch).toHaveBeenCalledWith('batch-1'));
    await waitFor(() => expect(products.getAllProductBatchesPaginated).toHaveBeenCalledTimes(2));
    expect(toast.error).toHaveBeenCalledWith(expect.any(String));
    queryClient.clear();
  });
});

describe('Inventory expiry labels on resume', () => {
  afterEach(() => {
    vi.useRealTimers();
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' });
  });

  it('recomputes the days-left label when the phone resumes on a new day', async () => {
    mobile.value = true;
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date(2026, 0, 10, 12));
    products.getAllProductBatchesPaginated.mockResolvedValue({
      total: 1,
      data: [{ id: 'batch-1', productId: 'product-1', name: 'Milk', description: null, unitPrice: 2, isExpirable: true, inventoryId: 'inventory-1', updatedAt: new Date(), quantity: 2, productionDate: null, expirationDate: new Date(2026, 0, 13), createdAt: new Date(), totalQuantity: 2 }],
    });
    const queryClient = createAppQueryClient();
    render(<MemoryRouter><QueryClientProvider client={queryClient}><ConfirmProvider><Inventory /></ConfirmProvider></QueryClientProvider></MemoryRouter>);
    expect(await screen.findByText(/\(2 days\)/)).toBeTruthy();

    vi.setSystemTime(new Date(2026, 0, 11, 12));
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' });
    act(() => { document.dispatchEvent(new Event('visibilitychange')); });

    expect(await screen.findByText(/\(1 days\)/)).toBeTruthy();
    expect(screen.queryByText(/\(2 days\)/)).toBeNull();
    expect(products.getAllProductBatchesPaginated).toHaveBeenCalledTimes(1);
    queryClient.clear();
  });
});

const batchRow = (overrides: Record<string, unknown>) => ({
  id: 'batch-1', productId: 'product-1', name: 'Tea', description: null, unitPrice: 2, isExpirable: false,
  inventoryId: 'inventory-1', updatedAt: new Date(), quantity: 2, productionDate: null, expirationDate: null,
  createdAt: new Date(), totalQuantity: 2, ...overrides,
});

function renderInventoryRows(rows: ReturnType<typeof batchRow>[]) {
  products.getAllProductBatchesPaginated.mockResolvedValue({ total: rows.length, data: rows });
  const queryClient = createAppQueryClient();
  render(<MemoryRouter><QueryClientProvider client={queryClient}><ConfirmProvider><Inventory /></ConfirmProvider></QueryClientProvider></MemoryRouter>);
  return queryClient;
}

async function rowContaining(text: string) {
  await waitFor(() => expect(screen.getAllByRole('row').some((row) => row.textContent?.includes(text))).toBe(true));
  return screen.getAllByRole('row').find((row) => row.textContent?.includes(text)) as HTMLElement;
}

describe('Inventory needs-attention badge', () => {
  it.each([
    ['en', 'Needs attention'],
    ['ar', 'يحتاج إلى انتباه'],
  ])('shows the badge in %s only on the batch row with an open issue', async (lang, badge) => {
    await i18n.changeLanguage(lang);
    const queryClient = renderInventoryRows([
      batchRow({ id: 'batch-1', name: 'Tea', hasIssue: true }),
      batchRow({ id: 'batch-2', name: 'Milk', hasIssue: false }),
    ]);

    expect(within(await rowContaining('Tea')).getByText(badge)).toBeTruthy();
    expect(within(await rowContaining('Milk')).queryByText(badge)).toBeNull();
    queryClient.clear();
  });
});

describe('Inventory batch history action', () => {
  beforeEach(() => {
    ledger.getBatchHistory.mockReset();
  });

  it.each([
    ['en', 'History', 'Batch History', 'Resulting quantity: 6', 'Stock correction'],
    ['ar', 'السجل', 'سجل الدفعة', 'الكمية الناتجة: 6', 'تصحيح المخزون'],
  ])('opens the batch history in %s from the row action', async (lang, historyLabel, title, resulting, movementType) => {
    await i18n.changeLanguage(lang);
    ledger.getBatchHistory.mockResolvedValue([{
      id: 'm1', createdAt: new Date('2026-03-01T09:00:00.000Z'), type: 'stock_correction', change: -4,
      resultingQuantity: 6, userName: 'Ada', note: null, saleId: null, purchaseId: null, reference: null,
      beforeUpgrade: false,
    }]);
    const queryClient = renderInventoryRows([batchRow({ id: 'batch-1', name: 'Tea' })]);

    fireEvent.click(within(await rowContaining('Tea')).getByRole('button', { name: historyLabel }));
    const dialog = await screen.findByRole('dialog', { name: title });
    expect(ledger.getBatchHistory).toHaveBeenCalledWith('batch-1');
    expect(await within(dialog).findByText(resulting)).toBeTruthy();
    expect(within(dialog).getByText(movementType)).toBeTruthy();
    queryClient.clear();
  });
});

describe('Inventory review mark (FR-013)', () => {
  afterEach(() => useCurrentUserStore.setState({ currentUser: null }));

  it('marks the row in a conflict and opens its list', async () => {
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    conflicts.getConflictMarks.mockResolvedValue([{ recordType: 'Product', recordId: 'product-1', conflictIds: ['c1'] }]);
    const { queryClient: client } = renderInventory();

    const mark = await screen.findByRole('button', { name: 'Needs review' });
    expect(mark.closest('tr')?.textContent).toContain('Tea');
    fireEvent.click(mark);
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?record=product-1');
    expect(conflicts.getConflictMarks).toHaveBeenCalledWith('user-1');
    client.clear();
  });

  it('marks a row whose batch is in a conflict', async () => {
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    conflicts.getConflictMarks.mockResolvedValue([{ recordType: 'ProductBatch', recordId: 'batch-1', conflictIds: ['c1'] }]);
    const { queryClient: client } = renderInventory();

    fireEvent.click(await screen.findByRole('button', { name: 'Needs review' }));
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?record=batch-1');
    client.clear();
  });
});
