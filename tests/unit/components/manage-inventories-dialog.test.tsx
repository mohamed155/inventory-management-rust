// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MemoryRouter } from 'react-router';
import { stubBackend } from '../../setup/backend.ts';
import { At, marking } from '../../setup/marks.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import ManageInventoriesDialog from '@/components/dialogs/manage-inventories-dialog.tsx';
import { useInvalidateOnInventorySwitch } from '@/hooks/use-invalidate-on-inventory-switch.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import '@/i18n/i18n.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';

function InventorySwitchInvalidator() {
  useInvalidateOnInventorySwitch();
  return null;
}

afterEach(() => {
  cleanup();
  useCurrentUserStore.setState({ currentUser: null });
  useInventoryStore.setState({ activeInventoryId: null });
});

describe('ManageInventoriesDialog active inventory deletion', () => {
  it('selects a remaining inventory and invalidates cached queries after an active inventory is deleted', async () => {
    await i18n.changeLanguage('en');
    useInventoryStore.setState({ activeInventoryId: 'active' });
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    const mock = stubBackend({
      deleteInventory: vi
        .fn()
        .mockResolvedValue({ success: true, data: undefined }),
    });
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const invalidateQueries = vi.spyOn(queryClient, 'invalidateQueries');

    render(
      <QueryClientProvider client={queryClient}>
        <ConfirmProvider>
          <InventorySwitchInvalidator />
          <ManageInventoriesDialog
            open
            onClose={vi.fn()}
            inventories={[
              {
                id: 'active',
                name: 'Active',
                createdAt: new Date(),
                updatedAt: new Date(),
              },
              {
                id: 'remaining',
                name: 'Remaining',
                createdAt: new Date(),
                updatedAt: new Date(),
              },
            ]}
          />
        </ConfirmProvider>
      </QueryClientProvider>,
    );

    fireEvent.click(screen.getAllByTitle(i18n.t('Delete Inventory'))[0]);
    fireEvent.click(screen.getByRole('button', { name: i18n.t('Confirm') }));

    await waitFor(() =>
      expect(mock.deleteInventory).toHaveBeenCalledWith('active', 'user-1'),
    );
    await waitFor(() =>
      expect(useInventoryStore.getState().activeInventoryId).toBe('remaining'),
    );
    await waitFor(() => expect(invalidateQueries).toHaveBeenCalledWith());
    expect(invalidateQueries).toHaveBeenCalledWith({
      queryKey: ['inventories'],
    });
  });
});

// Spec 011 FR-072: a new inventory takes the currency of the one in use.
describe('ManageInventoriesDialog new inventory', () => {
  it("is created with the active inventory's currency", async () => {
    await i18n.changeLanguage('en');
    useInventoryStore.setState({ activeInventoryId: 'active' });
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    const active = {
      id: 'active',
      name: 'Active',
      currency: 'SAR' as const,
      createdAt: new Date(),
      updatedAt: new Date(),
    };
    const mock = stubBackend({
      createInventory: vi.fn().mockResolvedValue({ success: true, data: active }),
    });
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false, staleTime: Infinity } },
    });
    queryClient.setQueryData(['inventories'], [active]);

    render(
      <QueryClientProvider client={queryClient}>
        <ConfirmProvider>
          <ManageInventoriesDialog open onClose={vi.fn()} inventories={[active]} />
        </ConfirmProvider>
      </QueryClientProvider>,
    );

    fireEvent.change(screen.getByPlaceholderText(i18n.t('New Inventory Name')), {
      target: { value: 'Branch' },
    });
    fireEvent.click(screen.getByRole('button', { name: i18n.t('Add Inventory') }));

    await waitFor(() =>
      expect(mock.createInventory).toHaveBeenCalledWith('Branch', 'SAR', 'user-1'),
    );
  });
});

describe('ManageInventoriesDialog review mark (FR-013)', () => {
  const inventory = (id: string, name: string) => ({ id, name, createdAt: new Date(), updatedAt: new Date() });

  it('marks the inventory in a conflict, and closes to open its list', async () => {
    await i18n.changeLanguage('en');
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    stubBackend({ getConflictMarks: marking(['Inventory', 'second']) });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const onClose = vi.fn();
    render(
      <MemoryRouter>
        <QueryClientProvider client={queryClient}>
          <ConfirmProvider>
            <ManageInventoriesDialog open onClose={onClose}
              inventories={[inventory('first', 'First'), inventory('second', 'Second')]} />
            <At />
          </ConfirmProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );

    const mark = await screen.findByRole('button', { name: 'Needs review' });
    expect(mark.parentElement?.textContent).toContain('Second');
    fireEvent.click(mark);
    expect(onClose).toHaveBeenCalledOnce();
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?record=second');
  });
});
