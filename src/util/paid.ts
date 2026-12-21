import { BackendError } from '@/lib/backend-errors.ts';

/** The backend refused a paid amount above the total or below 0 (spec 010). */
export const isPaidAmountError = (error: unknown): boolean =>
  error instanceof BackendError &&
  (error.code === 'PAID_EXCEEDS_TOTAL' || error.code === 'PAID_BELOW_ZERO');
