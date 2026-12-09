import i18n from 'i18next';
import type { ErrorCode } from './backend.ts';

export type BackendErrorCode = ErrorCode;

const errorKeys: Record<BackendErrorCode, string> = {
  PHONE_CONFLICT: 'This phone number is already registered',
  CUSTOMER_HAS_SALES: 'Cannot delete a customer who has sales',
  PROVIDER_HAS_PURCHASES: 'Cannot delete a provider who has purchases',
  PRODUCT_NOT_IN_INVENTORY: 'Product not found in this inventory',
  BATCH_IN_USE: 'Cannot delete a batch used by purchases or sales',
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

/** `errorKeys` is typed against the generated codes, so it cannot fall behind. */
export const isBackendErrorCode = (code: string): code is BackendErrorCode =>
  Object.hasOwn(errorKeys, code);

export class BackendError extends Error {
  readonly code: BackendErrorCode;

  constructor(code: BackendErrorCode) {
    super(i18n.t(errorKeys[code]));
    this.name = 'BackendError';
    this.code = code;
  }
}
