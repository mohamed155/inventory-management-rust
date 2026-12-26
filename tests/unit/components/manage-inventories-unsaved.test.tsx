// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MemoryRouter } from 'react-router';
import { At } from '../../setup/marks.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';

const conflicts = vi.hoisted(() => ({ getConflictMarks: vi.fn() }));
vi.mock('@/services/conflicts.ts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/services/conflicts.ts')>()),
  getConflictMarks: conflicts.getConflictMarks,
}));

const platform = vi.hoisted(() => ({ mobile: true }));
vi.mock('@/lib/backend.ts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend.ts')>()),
  isMobilePlatform: () => platform.mobile,
}));

import ManageInventoriesDialog from '@/components/dialogs/manage-inventories-dialog.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import '@/i18n/i18n.ts';

const inventories = [
  { id: 'main', name: 'Main', createdAt: new Date(), updatedAt: new Date() },
  { id: 'spare', name: 'Spare', createdAt: new Date(), updatedAt: new Date() },
];

function renderDialog(onClose = vi.fn()) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <ConfirmProvider>
        <ManageInventoriesDialog open onClose={onClose} inventories={inventories} />
      </ConfirmProvider>
    </QueryClientProvider>,
  );
  return { onClose };
}

const pressEscape = () => fireEvent.keyDown(document.activeElement ?? document.body, { key: 'Escape' });
const dialogEl = () => document.querySelector('[role="dialog"]') as HTMLElement;

beforeEach(async () => {
  platform.mobile = true;
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
});

describe('ManageInventoriesDialog unsaved input (T138)', () => {
  it('is marked as a form dialog so the lock screen reports an unfinished form', () => {
    renderDialog();
    expect(dialogEl().hasAttribute('data-form-dialog')).toBe(true);
  });

  it('asks before closing on mobile when a new inventory name is typed, and keeps it on Keep editing', async () => {
    const { onClose } = renderDialog();
    const input = screen.getByPlaceholderText(i18n.t('New Inventory Name')) as HTMLInputElement;
    fireEvent.change(input, { target: { value: 'Warehouse B' } });

    pressEscape();

    expect(await screen.findByRole('button', { name: i18n.t('unsaved.discard') })).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: i18n.t('unsaved.keep') }));
    await waitFor(() => expect(screen.queryByRole('button', { name: i18n.t('unsaved.discard') })).toBeNull());
    expect(onClose).not.toHaveBeenCalled();
    expect(input.value).toBe('Warehouse B');
  });

  it('closes and clears the typed name when the user discards on mobile', async () => {
    const { onClose } = renderDialog();
    const input = screen.getByPlaceholderText(i18n.t('New Inventory Name')) as HTMLInputElement;
    fireEvent.change(input, { target: { value: 'Warehouse B' } });

    pressEscape();
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('unsaved.discard') }));

    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(input.value).toBe('');
  });

  it('asks before closing on mobile while a rename holds a changed name', async () => {
    const { onClose } = renderDialog();
    fireEvent.click(screen.getAllByTitle(i18n.t('Edit Inventory Name'))[0]);
    const renameInput = screen.getByDisplayValue('Main') as HTMLInputElement;
    fireEvent.change(renameInput, { target: { value: 'Main Store' } });

    pressEscape();

    expect(await screen.findByRole('button', { name: i18n.t('unsaved.discard') })).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: i18n.t('unsaved.keep') }));
    await waitFor(() => expect(screen.queryByRole('button', { name: i18n.t('unsaved.discard') })).toBeNull());
    expect((screen.getByDisplayValue('Main Store') as HTMLInputElement).value).toBe('Main Store');
  });

  it('closes without asking on mobile when nothing is typed or the rename is unchanged', async () => {
    const { onClose } = renderDialog();
    fireEvent.click(screen.getAllByTitle(i18n.t('Edit Inventory Name'))[0]);

    pressEscape();

    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole('button', { name: i18n.t('unsaved.discard') })).toBeNull();
  });

  it('keeps desktop closing unchanged: a typed name closes at once without a prompt', async () => {
    platform.mobile = false;
    const { onClose } = renderDialog();
    fireEvent.change(screen.getByPlaceholderText(i18n.t('New Inventory Name')), {
      target: { value: 'Warehouse B' },
    });

    pressEscape();

    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole('button', { name: i18n.t('unsaved.discard') })).toBeNull();
  });
});

describe('ManageInventoriesDialog review mark over typed input', () => {
  afterEach(() => useCurrentUserStore.setState({ currentUser: null }));

  const open = async () => {
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    conflicts.getConflictMarks.mockResolvedValue([
      { recordType: 'Inventory', recordId: 'spare', conflictIds: ['c1'] },
    ]);
    const onClose = vi.fn();
    render(
      <MemoryRouter>
        <QueryClientProvider client={new QueryClient()}>
          <ConfirmProvider>
            <ManageInventoriesDialog open onClose={onClose} inventories={inventories} />
            <At />
          </ConfirmProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );
    fireEvent.change(screen.getByPlaceholderText(i18n.t('New Inventory Name')), {
      target: { value: 'Warehouse B' },
    });
    fireEvent.click(await screen.findByRole('button', { name: 'Needs review' }));
    return { onClose, at: () => screen.getByTestId('at').textContent };
  };

  it('asks first on mobile, and stays when the user keeps editing', async () => {
    const { onClose, at } = await open();

    fireEvent.click(await screen.findByRole('button', { name: i18n.t('unsaved.keep') }));

    await waitFor(() => expect(screen.queryByRole('button', { name: i18n.t('unsaved.discard') })).toBeNull());
    expect(onClose).not.toHaveBeenCalled();
    expect(at()).toBe('/');
    // A later, ordinary close does not follow the abandoned mark.
    pressEscape();
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('unsaved.discard') }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(at()).toBe('/');
  });

  it('leaves once the user discards on mobile', async () => {
    const { onClose, at } = await open();

    fireEvent.click(await screen.findByRole('button', { name: i18n.t('unsaved.discard') }));

    await waitFor(() => expect(at()).toBe('/conflicts?record=spare'));
    expect(onClose).toHaveBeenCalledOnce();
  });
});
