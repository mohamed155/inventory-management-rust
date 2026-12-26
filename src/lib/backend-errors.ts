import i18n from 'i18next';
import type { ErrorCode } from './backend.ts';

const errorKeys = {
  PHONE_CONFLICT: 'This phone number is already registered',
  CUSTOMER_HAS_SALES: 'Cannot delete a customer who has sales',
  CUSTOMER_NOT_IN_INVENTORY: 'Customer not found in this inventory',
  PROVIDER_HAS_PURCHASES: 'Cannot delete a provider who has purchases',
  PRODUCT_NOT_IN_INVENTORY: 'Product not found in this inventory',
  PROVIDER_NOT_IN_INVENTORY: 'Provider not found in this inventory',
  PURCHASE_NOT_IN_INVENTORY: 'Purchase not found in this inventory',
  PURCHASE_STOCK_SOLD: 'Cannot delete: some purchased stock has already been sold',
  SALE_NOT_IN_INVENTORY: 'Sale not found in this inventory',
  INSUFFICIENT_STOCK: 'Insufficient stock',
  BATCH_IN_USE: 'Cannot delete a batch used by purchases or sales',
  USERNAME_TAKEN: 'Username is already taken, please use another username',
  LAST_ADMIN_DEMOTE: 'Cannot remove the last admin',
  LAST_ADMIN_DELETE: 'Cannot delete the last admin',
  LAST_INVENTORY: 'Cannot delete the last inventory',
  USER_HAS_RECORDS: 'Cannot delete a user who has purchases or sales',
  NOT_FOUND: 'Record not found',
  NOT_IMPLEMENTED: 'This feature is not available yet',
  NOT_SUPPORTED: 'backup.error.NOT_SUPPORTED',
  NOT_ADMIN: 'backup.error.NOT_ADMIN',
  BACKUP_PASSWORD_TOO_SHORT: 'backup.error.BACKUP_PASSWORD_TOO_SHORT',
  BACKUP_WRONG_PASSWORD: 'backup.error.BACKUP_WRONG_PASSWORD',
  BACKUP_DAMAGED: 'backup.error.BACKUP_DAMAGED',
  BACKUP_TOO_NEW: 'backup.error.BACKUP_TOO_NEW',
  BACKUP_WRITE_FAILED: 'backup.error.BACKUP_WRITE_FAILED',
  RESTORE_FAILED: 'backup.error.RESTORE_FAILED',
  DB_BUSY: 'The database is busy, please try again',
  DATABASE: 'Something went wrong, please try again',
  INVALID_ROLE: 'Choose a role: admin or assistant',
  INTERNAL: 'Something went wrong, please try again',
  INVALID_DASHBOARD_SETTING:
    'Expiry warning and low stock threshold must be whole numbers of 0 or more',
  PRODUCT_IN_USE: 'Cannot delete a product that is used on a sale or purchase',
  PAID_EXCEEDS_TOTAL: 'The paid amount cannot be more than the total',
  PAID_BELOW_ZERO: 'The paid amount cannot be less than 0',
  PRICE_BELOW_ZERO: 'The price cannot be less than 0',
  INVALID_PAYMENT_AMOUNT:
    'Enter an amount above 0, no more than the amount remaining, with at most 2 decimal places',
  ISSUE_NOT_ACKNOWLEDGEABLE:
    'This issue must be fixed by a correction. It cannot be acknowledged',
  SIGN_IN_BLOCKED: "This account can't sign in right now. Ask an admin for help.",
  CHANGE_TOO_LARGE: 'This change is too large to save. Make it in smaller steps.',
  DATASET_MISMATCH: 'These changes belong to a different shop.',
  SET_TOO_LARGE: 'This set of changes is too large.',
  SET_MALFORMED: 'This set of changes is damaged or not supported.',
  CONFLICT_CHANGED: 'conflicts.error.CONFLICT_CHANGED',
  CONFLICT_CLOSED: 'conflicts.error.CONFLICT_CLOSED',
  RESOLUTION_NOT_ALLOWED: 'conflicts.error.RESOLUTION_NOT_ALLOWED',
  CHOICE_NOT_AVAILABLE: 'conflicts.error.CHOICE_NOT_AVAILABLE',
  CHOICE_INCOMPLETE: 'conflicts.error.CHOICE_INCOMPLETE',
  USERNAME_HELD: 'conflicts.error.USERNAME_HELD',
} satisfies Record<ErrorCode, string> & Record<string, string>;

export type BackendErrorCode = keyof typeof errorKeys;

/** `errorKeys` is typed against the generated codes, so it cannot fall behind. */
export const isBackendErrorCode = (code: string): code is BackendErrorCode =>
  Object.hasOwn(errorKeys, code);

export class BackendError extends Error {
  readonly code: BackendErrorCode;
  readonly detail?: string;

  constructor(code: BackendErrorCode, detail?: string | null) {
    super(i18n.t(errorKeys[code]));
    this.name = 'BackendError';
    this.code = code;
    if (typeof detail === 'string') this.detail = detail;
  }
}
