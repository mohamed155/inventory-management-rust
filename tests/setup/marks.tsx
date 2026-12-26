import { useLocation } from 'react-router';
import { vi } from 'vitest';

/** A `getConflictMarks` that marks these records, each given as `[type, id]`. */
export const marking = (...records: [type: string, id: string][]) =>
  vi.fn().mockResolvedValue({
    success: true,
    data: records.map(([recordType, recordId]) => ({
      recordType,
      recordId,
      conflictIds: [`conflict-of-${recordId}`],
    })),
  });

/** Shows where the router is, as `data-testid="at"`. */
export function At() {
  const location = useLocation();
  return <output data-testid="at">{location.pathname + location.search}</output>;
}
