import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { getExpiredUnitsToBeSold } from '@/util/expired-stock.ts';

afterEach(() => vi.useRealTimers());
beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(today);
});

const today = new Date('2026-12-10T12:00:00.000Z');
const expiredBatch = (productId: string, quantity: number, expirationDate: Date | null) => ({
  productId, quantity, expirationDate,
});

describe('getExpiredUnitsToBeSold', () => {
  it('returns zero for products with no expired batches', () => {
    expect(getExpiredUnitsToBeSold(
      [{ id: 'p1', quantity: 4 }],
      [expiredBatch('p1', 5, new Date('2026-12-10T00:00:00.000Z'))],
    )).toEqual([0]);
  });

  it('counts expired stock for a line within and across the expired quantity', () => {
    const batches = [expiredBatch('p1', 2, new Date('2026-12-09T00:00:00.000Z'))];
    expect(getExpiredUnitsToBeSold([{ id: 'p1', quantity: 1 }], batches)).toEqual([1]);
    expect(getExpiredUnitsToBeSold([{ id: 'p1', quantity: 5 }], batches)).toEqual([2]);
  });

  it('shares expired quantities across repeated product lines in order', () => {
    const batches = [expiredBatch('p1', 3, new Date('2026-12-09T00:00:00.000Z'))];
    expect(getExpiredUnitsToBeSold([
      { id: 'p1', quantity: 2 }, { id: 'p1', quantity: 3 },
    ], batches)).toEqual([2, 1]);
  });

  it('ignores batches expiring today, batches without a date, and zero-stock batches', () => {
    expect(getExpiredUnitsToBeSold([{ id: 'p1', quantity: 8 }], [
      expiredBatch('p1', 2, new Date('2026-12-10T01:00:00.000Z')),
      expiredBatch('p1', 7, null),
      expiredBatch('p1', 0, new Date('2026-12-01T00:00:00.000Z')),
    ])).toEqual([0]);
  });

  it('adds the edited sale units held in expired batches back to available expired stock', () => {
    expect(getExpiredUnitsToBeSold(
      [{ id: 'p1', quantity: 4 }],
      [expiredBatch('p1', 2, new Date('2026-12-09T00:00:00.000Z'))],
      [{ productId: 'p1', expirationDate: new Date('2026-12-08T00:00:00.000Z'), quantity: 2 }],
    )).toEqual([4]);
  });
});
