// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({ error: vi.fn() }));
vi.mock('sonner', () => ({ toast }));
const products = vi.hoisted(() => ({
  getAllProductBatchesPaginated: vi.fn(),
  createProductBatch: vi.fn(),
  updateProductBatch: vi.fn(),
  deleteProductBatch: vi.fn(),
}));
vi.mock('@/services/products.ts', () => products);
vi.mock('@/components/dialogs/inventory-dialog.tsx', () => ({
  default: ({ open, onClose }: { open: boolean; onClose: (value?: unknown) => void }) => open ? <div>
    <button onClick={() => onClose({ name: 'New batch', quantity: 3, isExpirable: false })}>Submit create</button>
    <button onClick={() => onClose({ id: 'batch-1', productId: 'product-1', quantity: 3, isExpirable: false })}>Submit update</button>
  </div> : null,
}));

import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Inventory from '@/pages/inventory.tsx';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage('en');
});

function renderInventory(overrides: Record<string, unknown> = {}) {
  products.getAllProductBatchesPaginated.mockResolvedValue({
    total: 1,
    data: [{ id: 'batch-1', productId: 'product-1', name: 'Tea', description: null, unitPrice: 2, isExpirable: false, inventoryId: 'inventory-1', updatedAt: new Date(), quantity: 2, productionDate: null, expirationDate: null, createdAt: new Date(), totalQuantity: 2 }],
  });
  Object.assign(products, overrides);
  const queryClient = createAppQueryClient();
  render(<QueryClientProvider client={queryClient}><ConfirmProvider><Inventory /></ConfirmProvider></QueryClientProvider>);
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
