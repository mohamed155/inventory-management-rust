// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import BackupSection from '@/components/settings/backup-section.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import { queryClient } from '@/lib/query-client.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import '@/i18n/i18n.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import i18n from 'i18next';

const toast = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }));
vi.mock('sonner', async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  toast,
}));

const admin = { id: 'u1', username: 'owner', firstname: 'Ada', lastname: 'Lovelace', role: 'admin' } as any;
const renderSection = (role = 'admin') => {
  useCurrentUserStore.setState({ currentUser: { ...admin, role } });
  return render(
    <MemoryRouter><QueryClientProvider client={queryClient}><ConfirmProvider><BackupSection /><Routes><Route path="/login" element={<div>login-screen</div>} /><Route path="*" element={null} /></Routes></ConfirmProvider></QueryClientProvider></MemoryRouter>,
  );
};

afterEach(() => { cleanup(); vi.clearAllMocks(); });
beforeEach(async () => {
  await i18n.changeLanguage('en');
  useInventoryStore.setState({ activeInventoryId: 'inventory-1' });
  useCurrentUserStore.setState({ currentUser: admin });
  queryClient.clear();
});

describe('BackupSection', () => {
  it('is available only to admins', () => {
    const { container } = renderSection('user');
    expect(container.querySelector('section')).toBeNull();
  });

  it('password inputs get the 44 px coarse-pointer minimum (T128)', async () => {
    stubBackend({
      getSafetyCopy: vi.fn().mockResolvedValue({ success: true, data: null }),
    });
    const { container } = renderSection();
    expect(await screen.findByText(i18n.t('backup.exportPasswordWarning'))).toBeTruthy();
    const passwordInputs = container.querySelectorAll('input[type="password"]');
    expect(passwordInputs.length).toBeGreaterThan(0);
    passwordInputs.forEach((input) => {
      expect(input.className).toContain('pointer-coarse:min-h-11');
    });
  });

  it('requires matching backup passwords of at least 8 characters and explains recovery limits', async () => {
    const backend = stubBackend({
      exportBackup: vi.fn().mockResolvedValue({ success: true, data: { status: 'saved' } }),
      getSafetyCopy: vi.fn().mockResolvedValue({ success: true, data: null }),
    });
    renderSection();
    expect(await screen.findByText(i18n.t('backup.exportPasswordWarning'))).toBeTruthy();
    fireEvent.change(screen.getByLabelText(i18n.t('backup.password')), { target: { value: 'short' } });
    fireEvent.change(screen.getByLabelText(i18n.t('backup.confirmPassword')), { target: { value: 'short' } });
    fireEvent.change(screen.getByLabelText(i18n.t('backup.adminPassword')), { target: { value: 'admin-pass' } });
    fireEvent.click(screen.getByRole('button', { name: i18n.t('backup.export') }));
    expect(backend.exportBackup).not.toHaveBeenCalled();

    fireEvent.change(screen.getByLabelText(i18n.t('backup.password')), { target: { value: 'backup-pass' } });
    fireEvent.change(screen.getByLabelText(i18n.t('backup.confirmPassword')), { target: { value: 'backup-pass' } });
    fireEvent.click(screen.getByRole('button', { name: i18n.t('backup.export') }));
    await waitFor(() => expect(backend.exportBackup).toHaveBeenCalledWith({ username: 'owner', password: 'admin-pass' }, 'backup-pass'));
    expect(toast.success).toHaveBeenCalledWith(i18n.t('backup.saved'));
  });

  it('restores with both passwords and clears user data and caches only after a restore', async () => {
    const backend = stubBackend({
      restoreBackup: vi.fn().mockResolvedValue({ success: true, data: { status: 'restored', counts: {} } }),
      getSafetyCopy: vi.fn().mockResolvedValue({ success: true, data: null }),
    });
    const querySpy = vi.spyOn(queryClient, 'clear');
    renderSection();
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('backup.openRestore') }));
    expect(screen.getByText(i18n.t('backup.restoreWarning'))).toBeTruthy();
    fireEvent.change(screen.getAllByLabelText(i18n.t('backup.adminPassword'))[1], { target: { value: 'admin-pass' } });
    fireEvent.change(screen.getAllByLabelText(i18n.t('backup.password'))[1], { target: { value: 'backup-pass' } });
    fireEvent.click(screen.getByRole('button', { name: i18n.t('backup.restore') }));
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('Confirm') }));
    await waitFor(() => expect(backend.restoreBackup).toHaveBeenCalledWith({ username: 'owner', password: 'admin-pass' }, 'backup-pass'));
    expect(useCurrentUserStore.getState().currentUser).toBeNull();
    expect(useInventoryStore.getState().activeInventoryId).toBeNull();
    expect(querySpy).toHaveBeenCalled();
    expect(await screen.findByText('login-screen')).toBeTruthy();
  });

  it('renders safety copy date and offers restore and delete actions', async () => {
    stubBackend({ getSafetyCopy: vi.fn().mockResolvedValue({ success: true, data: { createdAt: '2026-12-01T00:00:00Z', appVersion: '1', counts: {} } }) });
    renderSection();
    const restoreButton = await screen.findByRole('button', { name: i18n.t('backup.restoreSafetyCopy') });
    const section = restoreButton.closest('section')!;
    expect(within(section).getByText(/2026/)).toBeTruthy();
    expect(within(section).getByRole('button', { name: i18n.t('backup.restoreSafetyCopy') })).toBeTruthy();
    expect(within(section).getByRole('button', { name: i18n.t('backup.deleteSafetyCopy') })).toBeTruthy();
  });

  it.each(['NOT_SUPPORTED', 'NOT_ADMIN', 'BACKUP_PASSWORD_TOO_SHORT', 'BACKUP_WRONG_PASSWORD', 'BACKUP_DAMAGED', 'BACKUP_TOO_NEW', 'BACKUP_WRITE_FAILED', 'RESTORE_FAILED'] as const)('shows translated backend errors: %s', async (code) => {
    stubBackend({ getSafetyCopy: vi.fn().mockResolvedValue({ success: true, data: null }), exportBackup: vi.fn().mockRejectedValue(new BackendError(code)) });
    renderSection();
    fireEvent.change(await screen.findByLabelText(i18n.t('backup.password')), { target: { value: 'backup-pass' } });
    fireEvent.change(screen.getByLabelText(i18n.t('backup.confirmPassword')), { target: { value: 'backup-pass' } });
    fireEvent.change(screen.getByLabelText(i18n.t('backup.adminPassword')), { target: { value: 'admin-pass' } });
    fireEvent.click(screen.getByRole('button', { name: i18n.t('backup.export') }));
    expect(await screen.findByText(i18n.t(`backup.error.${code}`))).toBeTruthy();
    expect(document.body.textContent?.toLowerCase()).not.toMatch(/sync|link|other device/);
  });

  it('hands the device currency to a restored database', async () => {
    const backend = stubBackend({
      restoreBackup: vi.fn().mockResolvedValue({ success: true, data: { status: 'restored', counts: {} } }),
      getSafetyCopy: vi.fn().mockResolvedValue({ success: true, data: null }),
    });
    useCurrentSettings.setState({ currency: 'SAR' });
    renderSection();
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('backup.openRestore') }));
    const form = screen.getByRole('button', { name: i18n.t('backup.restore') }).closest('form')!;
    fireEvent.change(within(form).getByLabelText(i18n.t('backup.adminPassword')), { target: { value: 'admin-pass' } });
    fireEvent.change(within(form).getByLabelText(i18n.t('backup.password')), { target: { value: 'backup-pass' } });
    fireEvent.submit(form);
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('Confirm') }));
    await waitFor(() => expect(backend.adoptDeviceCurrency).toHaveBeenCalledWith('SAR'));
  });

  // A backup from before the upgrade has no currency: the handover must give it the one in use now.
  it("takes the active inventory's current currency along into a restored database", async () => {
    const backend = stubBackend({
      restoreBackup: vi.fn().mockResolvedValue({ success: true, data: { status: 'restored', counts: {} } }),
      getSafetyCopy: vi.fn().mockResolvedValue({ success: true, data: null }),
      getAllInventories: vi.fn().mockResolvedValue({
        success: true,
        data: [{ id: 'inventory-1', name: 'Main', currency: 'USD', createdAt: '', updatedAt: '' }],
      }),
    });
    useCurrentSettings.setState({ currency: 'SAR' });
    renderSection();
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('backup.openRestore') }));
    const form = screen.getByRole('button', { name: i18n.t('backup.restore') }).closest('form')!;
    fireEvent.change(within(form).getByLabelText(i18n.t('backup.adminPassword')), { target: { value: 'admin-pass' } });
    fireEvent.change(within(form).getByLabelText(i18n.t('backup.password')), { target: { value: 'backup-pass' } });
    fireEvent.submit(form);
    fireEvent.click(await screen.findByRole('button', { name: i18n.t('Confirm') }));
    await waitFor(() => expect(backend.adoptDeviceCurrency).toHaveBeenCalledWith('USD'));
  });
});
