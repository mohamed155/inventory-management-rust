import type { QueryClient } from '@tanstack/react-query';

/**
 * Reads the lists again and returns the row with this ID. Sales and purchases cannot be read one at a
 * time, so their headers come from the list behind the dialog. Undefined when no loaded page has it.
 */
export async function findListedRow<T extends { id: string }>(
  queries: QueryClient | undefined,
  key: 'sales' | 'purchases',
  id: string,
): Promise<T | undefined> {
  if (!queries) return undefined;
  // A failed read must not pass an old row off as fresh.
  await queries.refetchQueries({ queryKey: [key] }, { throwOnError: true });
  // A page on screen is preferred to one that is only cached.
  const cached = queries
    .getQueryCache()
    .findAll({ queryKey: [key] })
    .sort((a, b) => b.getObserversCount() - a.getObserversCount());
  for (const query of cached) {
    const row = (query.state.data as { data?: T[] } | undefined)?.data?.find((one) => one.id === id);
    if (row) return row;
  }
  return undefined;
}
