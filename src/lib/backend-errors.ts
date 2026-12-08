import '@/i18n/i18n.ts';
import i18n from 'i18next';

export type BackendErrorCode =
  | 'USERNAME_TAKEN'
  | 'LAST_ADMIN_DEMOTE'
  | 'LAST_ADMIN_DELETE'
  | 'LAST_INVENTORY'
  | 'USER_HAS_RECORDS'
  | 'NOT_FOUND'
  | 'NOT_IMPLEMENTED'
  | 'DB_BUSY'
  | 'DATABASE'
  | 'INTERNAL';

const errorKeys: Record<BackendErrorCode, string> = {
  USERNAME_TAKEN: 'Username is already taken, please use another username',
  LAST_ADMIN_DEMOTE: 'Cannot remove the last admin',
  LAST_ADMIN_DELETE: 'Cannot delete the last admin',
  LAST_INVENTORY: 'Cannot delete the last inventory',
  USER_HAS_RECORDS: 'Cannot delete a user who has purchases or sales',
  NOT_FOUND: 'Record not found',
  NOT_IMPLEMENTED: 'This feature is not available yet',
  DB_BUSY: 'The database is busy, please try again',
  DATABASE: 'Something went wrong, please try again',
  INTERNAL: 'Something went wrong, please try again',
};

export class BackendError extends Error {
  readonly code: BackendErrorCode;

  constructor(code: BackendErrorCode) {
    super(i18n.t(errorKeys[code]));
    this.name = 'BackendError';
    this.code = code;
  }
}
