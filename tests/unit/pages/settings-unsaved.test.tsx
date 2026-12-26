// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import BackupSection from '@/components/settings/backup-section.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import '@/i18n/i18n.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Settings from '@/pages/settings.tsx';
import { useDialogsStore } from '@/store/dialogs.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

vi.mock('@/components/settings/user-management/user-management.tsx', () => ({ default: () => null }));

const count = () => useDialogsStore.getState().count;

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useCurrentSettings.setState({ expiryWarningDays: 30, lowStockThreshold: 10 });
});
afterEach(cleanup);

function show(element: React.ReactElement, role: 'admin' | 'assistant') {
  useCurrentUserStore.setState({ currentUser: { id: 'u1', username: 'owner', role } as never });
  stubBackend({
    getAllInventories: vi.fn().mockResolvedValue({ success: true, data: [] }),
    getSafetyCopy: vi.fn().mockResolvedValue({ success: true, data: { createdAt: '2026-01-01T00:00:00.000Z' } }),
    exportBackup: vi.fn().mockResolvedValue({ success: true, data: { status: 'saved' } }),
  });
  return render(
    <MemoryRouter>
      <QueryClientProvider client={createAppQueryClient()}>
        <ConfirmProvider>{element}</ConfirmProvider>
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(i18n.t(label)), { target: { value } });

describe('unsaved Settings text (R11)', () => {
  it('holds while a limit has text that is not saved', () => {
    const view = show(<Settings />, 'assistant');
    const limit = view.container.querySelector<HTMLInputElement>('input[inputmode="decimal"]')!;
    expect(count()).toBe(0);

    fireEvent.change(limit, { target: { value: '5+' } });
    expect(count()).toBe(1);

    fireEvent.change(limit, { target: { value: '5+1' } });
    expect(count()).toBe(0);
  });

  it('holds while a backup password is typed, until the backup is saved', async () => {
    show(<BackupSection />, 'admin');
    expect(count()).toBe(0);

    type('backup.password', 'long enough');
    expect(count()).toBe(1);
    type('backup.confirmPassword', 'long enough');
    type('backup.adminPassword', 'admin');
    expect(count()).toBe(1);

    fireEvent.click(screen.getByRole('button', { name: i18n.t('backup.export') }));

    await waitFor(() => expect(count()).toBe(0));
    type('backup.password', 'long enough 2');
    expect(count()).toBe(1);
  });

  it('forgets restore text when that form is cancelled', () => {
    show(<BackupSection />, 'admin');
    fireEvent.click(screen.getByRole('button', { name: i18n.t('backup.openRestore') }));
    fireEvent.change(screen.getAllByLabelText(i18n.t('backup.password'))[1], { target: { value: 'x' } });
    expect(count()).toBe(1);

    fireEvent.click(screen.getByRole('button', { name: i18n.t('Cancel') }));
    expect(count()).toBe(0);
  });

  it('holds for the safety copy password only while its form is shown', async () => {
    show(<BackupSection />, 'admin');
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('backup.restoreSafetyCopy') }));
    fireEvent.change(screen.getAllByLabelText(i18n.t('backup.adminPassword'))[1], { target: { value: 'x' } });
    expect(count()).toBe(1);

    fireEvent.click(screen.getByRole('button', { name: i18n.t('Cancel') }));
    expect(count()).toBe(0);
  });
});
