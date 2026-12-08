const toDate = (value: unknown): Date =>
  value instanceof Date ? value : new Date(String(value));

/**
 * Turns the ISO-8601 `createdAt`/`updatedAt` strings that cross the backend
 * boundary back into `Date` objects (FR-029). Accepts a record, a list, or null.
 */
type HydratedDates<T> = T extends null
  ? null
  : T extends readonly (infer Item)[]
    ? HydratedDates<Item>[]
    : T extends { createdAt: string; updatedAt: string }
      ? Omit<T, 'createdAt' | 'updatedAt'> & {
          createdAt: Date;
          updatedAt: Date;
        }
      : T;

export const hydrateDates = <T>(value: T): HydratedDates<T> => {
  if (Array.isArray(value)) {
    return value.map(hydrateDates) as HydratedDates<T>;
  }
  if (value === null || typeof value !== 'object') {
    return value as HydratedDates<T>;
  }
  const record = value as Record<string, unknown>;
  if (!('createdAt' in record) || !('updatedAt' in record)) {
    return value as HydratedDates<T>;
  }
  return {
    ...record,
    createdAt: toDate(record.createdAt),
    updatedAt: toDate(record.updatedAt),
  } as HydratedDates<T>;
};
