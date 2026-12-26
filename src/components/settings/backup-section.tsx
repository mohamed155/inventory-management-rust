import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { useNavigate } from 'react-router';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { useConfirm } from '@/context/confirm-context.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import { handOverCurrency, rememberCurrency } from '@/lib/currency-handover.ts';
import { queryClient as appQueryClient } from '@/lib/query-client.ts';
import {
  deleteSafetyCopy,
  exportBackup,
  getSafetyCopy,
  restoreBackup,
  restoreSafetyCopy,
} from '@/services/backup.ts';
import { useHoldNotices } from '@/store/dialogs.store.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

type SafetyAction = 'restore' | 'delete';

function BackupSection() {
  const { t, i18n } = useTranslation();
  const currentUser = useCurrentUserStore((state) => state.currentUser);
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const confirm = useConfirm().confirm;
  const [backupPassword, setBackupPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [exportAdminPassword, setExportAdminPassword] = useState('');
  const [restoreOpen, setRestoreOpen] = useState(false);
  const [restorePassword, setRestorePassword] = useState('');
  const [restoreAdminPassword, setRestoreAdminPassword] = useState('');
  const [safetyAction, setSafetyAction] = useState<SafetyAction | null>(null);
  const [safetyAdminPassword, setSafetyAdminPassword] = useState('');
  const [errorMessage, setErrorMessage] = useState('');
  const [busy, setBusy] = useState(false);
  const safetyCopy = useQuery({ queryKey: ['safetyCopy'], queryFn: getSafetyCopy });
  // The export fields keep their text after a saved backup, which is then no longer unsaved.
  const [exportSaved, setExportSaved] = useState(false);
  // A cancelled form keeps its text but no longer shows it.
  useHoldNotices(
    currentUser?.role === 'admin' &&
      Boolean(
        (!exportSaved && (backupPassword || confirmPassword || exportAdminPassword)) ||
          (restoreOpen && (restorePassword || restoreAdminPassword)) ||
          (safetyAction && safetyAdminPassword),
      ),
  );

  if (currentUser?.role !== 'admin') return null;

  const admin = (password: string) => ({ username: currentUser.username, password });
  const translatedError = (error: unknown) => {
    setErrorMessage(
      error instanceof BackendError
        ? error.message
        : t('backup.error.GENERIC'),
    );
  };

  const clearAfterRestore = async () => {
    // A restore can bring in a database from before the upgrade.
    await handOverCurrency();
    useCurrentUserStore.setState({ currentUser: null });
    localStorage.removeItem('user');
    useInventoryStore.getState().clear();
    appQueryClient.clear();
    if (queryClient !== appQueryClient) queryClient.clear();
    navigate('/login');
  };

  const handleExport = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setErrorMessage('');
    if (backupPassword.length < 8) {
      setErrorMessage(t('backup.passwordTooShort'));
      return;
    }
    if (new TextEncoder().encode(backupPassword).length > 1024) {
      setErrorMessage(t('backup.passwordTooLong'));
      return;
    }
    if (backupPassword !== confirmPassword) {
      setErrorMessage(t('backup.passwordMismatch'));
      return;
    }
    setBusy(true);
    try {
      const result = await exportBackup(admin(exportAdminPassword), backupPassword);
      if (result.status === 'saved') {
        setExportSaved(true);
        toast.success(t('backup.saved'));
      }
    } catch (error) {
      translatedError(error);
    } finally {
      setBusy(false);
    }
  };

  const handleRestore = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!await confirm({ title: t('backup.confirmRestoreTitle'), message: t('backup.restoreWarning'), variant: 'destructive' })) return;
    setErrorMessage('');
    setBusy(true);
    try {
      await rememberCurrency();
      const result = await restoreBackup(admin(restoreAdminPassword), restorePassword);
      if (result.status === 'restored') await clearAfterRestore();
    } catch (error) {
      translatedError(error);
    } finally {
      setBusy(false);
    }
  };

  const handleSafetyAction = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!safetyAction) return;
    const deleting = safetyAction === 'delete';
    const accepted = await confirm({
      title: t(deleting ? 'backup.confirmDeleteTitle' : 'backup.confirmRestoreSafetyTitle'),
      message: t(deleting ? 'backup.confirmDeleteBody' : 'backup.confirmRestoreSafetyBody'),
      variant: 'destructive',
    });
    if (!accepted) return;
    setErrorMessage('');
    setBusy(true);
    try {
      if (deleting) {
        await deleteSafetyCopy(admin(safetyAdminPassword));
        setSafetyAction(null);
        setSafetyAdminPassword('');
        await safetyCopy.refetch();
      } else {
        await rememberCurrency();
        const result = await restoreSafetyCopy(admin(safetyAdminPassword));
        if (result.status === 'restored') await clearAfterRestore();
      }
    } catch (error) {
      translatedError(error);
    } finally {
      setBusy(false);
    }
  };

  const labelClass = 'flex min-w-0 flex-col gap-1 text-sm';
  const inputClass = 'w-full min-w-0 rounded-md border px-3 py-2 pointer-coarse:min-h-11';

  return (
    <section className="flex min-w-0 flex-col gap-4 rounded-lg border bg-white p-4" aria-labelledby="backup-section-title">
      <div>
        <h3 id="backup-section-title" className="text-lg font-semibold">{t('backup.title')}</h3>
        <p className="text-sm text-muted-foreground">{t('backup.exportPasswordWarning')}</p>
      </div>

      <form className="grid min-w-0 grid-cols-1 gap-3 md:grid-cols-2" onSubmit={handleExport}>
        <label className={labelClass}>{t('backup.password')}
          <input className={inputClass} type="password" autoComplete="new-password" maxLength={1024} required value={backupPassword} onChange={(event) => { setBackupPassword(event.target.value); setExportSaved(false); }} />
        </label>
        <label className={labelClass}>{t('backup.confirmPassword')}
          <input className={inputClass} type="password" autoComplete="new-password" maxLength={1024} required value={confirmPassword} onChange={(event) => { setConfirmPassword(event.target.value); setExportSaved(false); }} />
        </label>
        <label className={labelClass}>{t('backup.adminPassword')}
          <input className={inputClass} type="password" autoComplete="current-password" required value={exportAdminPassword} onChange={(event) => { setExportAdminPassword(event.target.value); setExportSaved(false); }} />
        </label>
        <button className="min-h-11 rounded-md bg-primary px-4 text-primary-foreground" type="submit" disabled={busy}>{t('backup.export')}</button>
      </form>

      <div className="flex min-w-0 flex-col gap-3 border-t pt-4">
        <div>
          <h4 className="font-medium">{t('backup.restoreTitle')}</h4>
          <p className="text-sm text-muted-foreground">{t('backup.restoreWarning')}</p>
        </div>
        {!restoreOpen ? (
          <button className="min-h-11 self-start rounded-md border px-4" type="button" onClick={() => { setRestoreOpen(true); setErrorMessage(''); }}>{t('backup.openRestore')}</button>
        ) : (
          <form className="grid min-w-0 grid-cols-1 gap-3 md:grid-cols-2" onSubmit={handleRestore}>
            <label className={labelClass}>{t('backup.adminPassword')}
              <input className={inputClass} type="password" autoComplete="current-password" required value={restoreAdminPassword} onChange={(event) => setRestoreAdminPassword(event.target.value)} />
            </label>
            <label className={labelClass}>{t('backup.password')}
              <input className={inputClass} type="password" autoComplete="current-password" required value={restorePassword} onChange={(event) => setRestorePassword(event.target.value)} />
            </label>
            <button className="min-h-11 rounded-md bg-destructive px-4 text-destructive-foreground" type="submit" disabled={busy}>{t('backup.restore')}</button>
            <button className="min-h-11 rounded-md border px-4" type="button" onClick={() => setRestoreOpen(false)}>{t('Cancel')}</button>
          </form>
        )}
      </div>

      <div className="flex min-w-0 flex-col gap-3 border-t pt-4">
        <h4 className="font-medium">{t('backup.safetyCopy')}</h4>
        {safetyCopy.data ? (
          <>
            <p>{new Date(safetyCopy.data.createdAt).toLocaleDateString(i18n.language)}</p>
            <div className="flex flex-wrap gap-2">
              <button className="min-h-11 rounded-md border px-4" type="button" onClick={() => { setSafetyAction('restore'); setErrorMessage(''); }}>{t('backup.restoreSafetyCopy')}</button>
              <button className="min-h-11 rounded-md border px-4" type="button" onClick={() => { setSafetyAction('delete'); setErrorMessage(''); }}>{t('backup.deleteSafetyCopy')}</button>
            </div>
            {safetyAction && (
              <form className="grid min-w-0 grid-cols-1 gap-3 md:grid-cols-2" onSubmit={handleSafetyAction}>
                <label className={labelClass}>{t('backup.adminPassword')}
                  <input className={inputClass} type="password" autoComplete="current-password" required value={safetyAdminPassword} onChange={(event) => setSafetyAdminPassword(event.target.value)} />
                </label>
                <button className="min-h-11 rounded-md bg-primary px-4 text-primary-foreground" type="submit" disabled={busy}>{t(safetyAction === 'delete' ? 'backup.confirmDeleteTitle' : 'backup.restoreSafetyCopy')}</button>
                <button className="min-h-11 rounded-md border px-4" type="button" onClick={() => setSafetyAction(null)}>{t('Cancel')}</button>
              </form>
            )}
          </>
        ) : (
          <p className="text-sm text-muted-foreground">{safetyCopy.isLoading ? t('Loading...') : t('backup.noSafetyCopy')}</p>
        )}
      </div>
      {errorMessage && <p className="text-sm text-destructive" role="alert">{errorMessage}</p>}
    </section>
  );
}

export default BackupSection;
