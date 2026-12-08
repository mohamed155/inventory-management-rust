const PHONE_CONFLICT = 'PHONE_CONFLICT';

/**
 * Normalizes a phone value for storage: trims it, and collapses an empty
 * string to `null` so that multiple customers/providers without a phone do not
 * collide on the `(inventoryId, phone)` unique index (SQLite treats NULLs as
 * distinct while still enforcing uniqueness for real phone numbers).
 */
export const normalizePhone = (phone?: string | null): string | null => {
  const trimmed = phone?.trim();
  return trimmed ? trimmed : null;
};

/** Thrown by the actions when a non-empty phone already exists in the inventory. */
export const phoneConflictError = () => new Error(PHONE_CONFLICT);

/** True when the given error is the phone-uniqueness conflict thrown above. */
export const isPhoneConflictError = (error: unknown): boolean =>
  error instanceof Error && error.message === PHONE_CONFLICT;

/**
 * True when the error is a Prisma unique-constraint violation (P2002). Customer
 * and Provider each carry a single unique index — `(inventoryId, phone)` — so a
 * P2002 on those models is always the phone clash.
 */
const isUniqueConstraintError = (error: unknown): boolean =>
  typeof error === 'object' &&
  error !== null &&
  (error as { code?: unknown }).code === 'P2002';

/**
 * Runs a customer/provider write and translates a concurrent Prisma P2002
 * conflict into `phoneConflictError()`. The pre-write availability check is not
 * atomic with the write, so a second request racing the same phone can slip
 * past it and only fail at the database index; this maps that failure back to
 * the same PHONE_CONFLICT signal the pre-check produces.
 */
export const mapPhoneConflict = async <T>(
  write: () => Promise<T>,
): Promise<T> => {
  try {
    return await write();
  } catch (error) {
    if (isUniqueConstraintError(error)) {
      throw phoneConflictError();
    }
    throw error;
  }
};
