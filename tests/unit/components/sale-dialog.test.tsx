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
import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});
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

    const saveButton = await screen.findByRole('button', { name: 'Save' });
    expect(saveButton.closest('[data-slot="dialog-footer"]')).not.toBeNull();
    expect(screen.getByRole('button', { name: 'Cancel' }).closest('[data-slot="dialog-footer"]')).not.toBeNull();
    expect(await screen.findByText('Expired units to be sold: 2')).toBeTruthy();
    fireEvent.click(saveButton);
    await waitFor(() => expect(onClose).toHaveBeenCalledWith(expect.objectContaining({
      products: [expect.objectContaining({ id: 'product-1', quantity: 5 })],
    })));
    queryClient.clear();
  });

  it('updates the expired quantity when an edit line quantity changes', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-12-10T12:00:00.000Z'));
    const queryClient = createAppQueryClient();

    render(<QueryClientProvider client={queryClient}>
      <SaleDialog open onClose={vi.fn()} initialData={{
        id: 'sale-1', customerId: 'customer-1', paidAmount: 0, discount: 0,
        date: new Date('2026-12-01T00:00:00.000Z'),
        payDueDate: new Date('2026-12-20T00:00:00.000Z'),
        products: [{ id: 'product-1', quantity: 1, unitPrice: 2 }],
      }} />
    </QueryClientProvider>);

    expect(await screen.findByText('Expired units to be sold: 1')).toBeTruthy();
    const input = document.querySelector('input[name="products.0.quantity"]') as HTMLInputElement;
    fireEvent.change(input, { target: { value: '5' } });
    fireEvent.blur(input);
    expect(await screen.findByText('Expired units to be sold: 2')).toBeTruthy();
    queryClient.clear();
  });

  it('shows the expired quantity for a product chosen in a new sale', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-12-10T12:00:00.000Z'));
    Element.prototype.scrollIntoView = () => {};
    globalThis.ResizeObserver ??= class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as never;
    const queryClient = createAppQueryClient();

    render(<QueryClientProvider client={queryClient}>
      <SaleDialog open onClose={vi.fn()} />
    </QueryClientProvider>);

    await waitFor(() => {
      expect(mockBatches).toHaveBeenCalled();
      expect(mockProducts).toHaveBeenCalled();
      expect(mockCustomers).toHaveBeenCalled();
    });
    await waitFor(() => expect(screen.getAllByRole('combobox').length).toBeGreaterThan(0));
    const boxes = screen.getAllByRole('combobox');
    fireEvent.click(boxes[boxes.length - 1]!);
    fireEvent.click(await screen.findByText('Tea'));
    expect(await screen.findByText('Expired units to be sold: 1')).toBeTruthy();
    queryClient.clear();
  });
});

describe('SaleDialog paid amount limit', () => {
  const saveSaleOfThreeAtSeventy = async (paidAmount: number) => {
    const onClose = vi.fn();
    render(<QueryClientProvider client={createAppQueryClient()}>
      <SaleDialog open onClose={onClose} initialData={{
        id: 'sale-1', customerId: 'customer-1', paidAmount, discount: 0,
        date: new Date('2026-12-01T00:00:00.000Z'),
        payDueDate: new Date('2026-12-20T00:00:00.000Z'),
        products: [{ id: 'product-1', quantity: 3, unitPrice: 0.7 }],
      }} />
    </QueryClientProvider>);
    await screen.findByText('Available Stock: 8');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    return onClose;
  };

  it('accepts payment in full when the float total is just under it', async () => {
    const onClose = await saveSaleOfThreeAtSeventy(2.1);
    await waitFor(() => expect(onClose).toHaveBeenCalledWith(expect.objectContaining({ paidAmount: 2.1 })));
  });

  it('still rejects one cent more than the total', async () => {
    const onClose = await saveSaleOfThreeAtSeventy(2.11);
    expect(await screen.findByText('Paid amount cannot exceed total')).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe('SaleDialog paid amount error from the backend', () => {
  it.each([
    ['PAID_EXCEEDS_TOTAL', 'The paid amount cannot be more than the total'],
    ['PAID_BELOW_ZERO', 'The paid amount cannot be less than 0'],
  ] as const)('shows the %s message on the Paid Amount field and keeps the dialog open', async (code, expected) => {
    const onClose = vi.fn();
    const queryClient = createAppQueryClient();
    const initialData = {
      id: 'sale-1', customerId: 'customer-1', paidAmount: 9, discount: 0,
      date: new Date('2026-12-01T00:00:00.000Z'),
      payDueDate: new Date('2026-12-20T00:00:00.000Z'),
      products: [{ id: 'product-1', quantity: 5, unitPrice: 2 }],
    };
    const { rerender } = render(<QueryClientProvider client={queryClient}>
      <SaleDialog open onClose={onClose} initialData={initialData} />
    </QueryClientProvider>);
    // The page sets the error after a failed save, so it arrives after the form has mounted.
    rerender(<QueryClientProvider client={queryClient}>
      <SaleDialog open onClose={onClose} paidError={new BackendError(code)} initialData={initialData} />
    </QueryClientProvider>);

    expect(await screen.findByText(expected)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Save' })).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
  });
});

