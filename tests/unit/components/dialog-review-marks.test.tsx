// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import type { ReactNode } from 'react';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { At, marking } from '../../setup/marks.tsx';
import BatchHistoryDialog from '@/components/dialogs/batch-history-dialog.tsx';
import InventoryDialog from '@/components/dialogs/inventory-dialog.tsx';
import UserFormDialog from '@/components/settings/user-management/user-form-dialog.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';
import '@/i18n/i18n.ts';

const clients: QueryClient[] = [];

function show(dialog: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  clients.push(client);
  render(
    <MemoryRouter initialEntries={['/inventory']}>
      <QueryClientProvider client={client}>
        <ConfirmProvider>{dialog}</ConfirmProvider>
        <At />
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

// The dialog hides the rest of the page from the accessibility tree.
const at = () => screen.getByTestId('at').textContent;
const mark = () => screen.findByRole('button', { name: 'Needs review' });

beforeEach(async () => {
  useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
  await i18n.changeLanguage('en');
});
afterEach(() => {
  cleanup();
  for (const client of clients.splice(0)) client.clear();
  useCurrentUserStore.setState({ currentUser: null });
});

const batch = {
  id: 'batch-1',
  productId: 'product-1',
  name: 'Tea',
  description: '',
  unitPrice: 1,
  quantity: 2,
  isExpirable: false,
};
const user = {
  id: 'user-2',
  firstname: 'Mona',
  lastname: 'Ali',
  username: 'mona',
  role: 'assistant' as const,
};

describe('review marks in dialogs (spec 012, FR-013, US1/AC7)', () => {
  it('marks the batch of a stock history, for the batch or its product', async () => {
    stubBackend({ getConflictMarks: marking(['Product', 'product-1']) });
    show(
      <BatchHistoryDialog
        open
        batchName="Tea"
        movements={[]}
        onClose={vi.fn()}
        records={[
          { type: 'ProductBatch', id: 'batch-1' },
          { type: 'Product', id: 'product-1' },
        ]}
      />,
    );

    fireEvent.click(await mark());

    expect(at()).toBe('/conflicts?record=product-1');
  });

  it('marks a batch being edited, and closes the form before leaving', async () => {
    stubBackend({ getConflictMarks: marking(['ProductBatch', 'batch-1']) });
    const onClose = vi.fn();
    show(<InventoryDialog open product={batch} onClose={onClose} />);

    fireEvent.click(await mark());

    await waitFor(() => expect(at()).toBe('/conflicts?record=batch-1'));
    expect(onClose).toHaveBeenCalledExactlyOnceWith();
  });

  it('marks a user being edited, and closes the form before leaving', async () => {
    stubBackend({ getConflictMarks: marking(['User', 'user-2']) });
    const onClose = vi.fn();
    show(<UserFormDialog open user={user} onClose={onClose} onSuccess={vi.fn()} />);

    fireEvent.click(await mark());

    await waitFor(() => expect(at()).toBe('/conflicts?record=user-2'));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('marks nothing on an add form', async () => {
    const backend = stubBackend({ getConflictMarks: marking(['User', 'user-2']) });
    show(<UserFormDialog open onClose={vi.fn()} onSuccess={vi.fn()} />);

    expect(screen.queryByRole('button', { name: 'Needs review' })).toBeNull();
    expect(backend.getConflictMarks).not.toHaveBeenCalled();
  });
});
