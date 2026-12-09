import { BackendError } from '@/lib/backend-errors.ts';

export const isPhoneConflictError = (error: unknown): boolean =>
  error instanceof BackendError && error.code === 'PHONE_CONFLICT';
