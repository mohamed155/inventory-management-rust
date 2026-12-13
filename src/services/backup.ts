import { backend, type AdminCredentials } from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';

export const exportBackup = (admin: AdminCredentials, backupPassword: string) =>
  backend.exportBackup(admin, backupPassword).then(unwrap);

export const restoreBackup = (admin: AdminCredentials | null, backupPassword: string) =>
  backend.restoreBackup(admin, backupPassword).then(unwrap);

export const getSafetyCopy = () => backend.getSafetyCopy().then(unwrap);

export const restoreSafetyCopy = (admin: AdminCredentials) =>
  backend.restoreSafetyCopy(admin).then(unwrap);

export const deleteSafetyCopy = (admin: AdminCredentials) =>
  backend.deleteSafetyCopy(admin).then(unwrap);
