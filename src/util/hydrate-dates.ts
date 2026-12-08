const toDate = (value: unknown): Date =>
  value instanceof Date ? value : new Date(String(value));

/**
 * Turns the ISO-8601 `createdAt`/`updatedAt` strings that cross the backend
 * boundary back into `Date` objects (FR-029). Accepts a record, a list, or null.
 */
export const hydrateDates = <T>(value: T): T => {
  if (Array.isArray(value)) {
    return value.map(hydrateDates) as T;
  }
  if (value === null || typeof value !== 'object') {
    return value;
  }
  const record = value as Record<string, unknown>;
  if (!('createdAt' in record) || !('updatedAt' in record)) {
    return value;
  }
  return {
    ...record,
    createdAt: toDate(record.createdAt),
    updatedAt: toDate(record.updatedAt),
  } as T;
};
