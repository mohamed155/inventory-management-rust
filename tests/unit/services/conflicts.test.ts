import { beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { BackendError } from '@/lib/backend-errors.ts';
import {
  conflictKeys,
  getConflictHistory,
  getConflictSummary,
  getRecordHistory,
  listConflictHistory,
  listConflicts,
} from '@/services/conflicts.ts';

const ok = <T>(data: T) => ({ success: true as const, data });

beforeEach(() => {
  stubBackend();
});

describe('conflict service', () => {
  it('turns the dates of a list item and of its makers into Date objects', async () => {
    const list = vi.fn().mockResolvedValue(
      ok([
        {
          id: 'c1',
          since: '2026-12-01T10:00:00.000Z',
          makers: [
            { device: { kind: 'this', number: null }, userName: 'Sara', at: '2026-12-02T11:00:00.000Z' },
          ],
        },
      ]),
    );
    stubBackend({ listConflicts: list });

    const [row] = await listConflicts('u1');

    expect(list).toHaveBeenCalledWith('u1', { type: null, inventoryId: null });
    expect(row.since).toEqual(new Date('2026-12-01T10:00:00.000Z'));
    expect(row.makers[0].at).toEqual(new Date('2026-12-02T11:00:00.000Z'));
    expect(row.makers[0].userName).toBe('Sara');
  });

  it('reads the summary of the given user', async () => {
    const summary = { unresolved: 2, resolvableIds: ['a'], updateNeeded: 0, everHad: true };
    const get = vi.fn().mockResolvedValue(ok(summary));
    stubBackend({ getConflictSummary: get });

    await expect(getConflictSummary('u1')).resolves.toEqual(summary);
    expect(get).toHaveBeenCalledWith('u1');
  });

  it('keeps the data of different users apart, under one prefix', () => {
    for (const key of [conflictKeys.summary, conflictKeys.marks, conflictKeys.list]) {
      expect(key('a')).not.toEqual(key('b'));
      expect(key('a')[0]).toBe(conflictKeys.all[0]);
    }
  });
});

describe('conflict history service', () => {
  const at = '2026-12-01T10:00:00.000Z';
  const date = new Date(at);

  it('asks for a page of 20 and turns its times into Date objects', async () => {
    const list = vi.fn().mockResolvedValue(ok({ items: [{ id: 'a:1', at }], total: 1 }));
    stubBackend({ listConflictHistory: list });
    const filter = { type: null, inventoryId: null };

    await expect(listConflictHistory('u1', 3, filter)).resolves.toEqual({
      total: 1,
      items: [{ id: 'a:1', at: date }],
    });
    expect(list).toHaveBeenCalledWith('u1', 3, 20, filter);
  });

  it('turns the times of an entry, its sides and the others into Date objects', async () => {
    stubBackend({
      getConflictHistory: vi.fn().mockResolvedValue(ok({ at, sides: [{ at }], alsoBy: [{ at }] })),
    });

    await expect(getConflictHistory('u1', 'a:1')).resolves.toEqual({
      at: date,
      sides: [{ at: date }],
      alsoBy: [{ at: date }],
    });
  });

  it('gives null for an entry that is not there, and passes other errors on', async () => {
    const get = vi
      .fn()
      .mockRejectedValueOnce(new BackendError('NOT_FOUND'))
      .mockRejectedValueOnce(new Error('boom'));
    stubBackend({ getConflictHistory: get });

    await expect(getConflictHistory('u1', 'gone')).resolves.toBeNull();
    await expect(getConflictHistory('u1', 'gone')).rejects.toThrow('boom');
  });

  it('reads the decisions about a record', async () => {
    const get = vi.fn().mockResolvedValue(ok([{ id: 'a:1', at }]));
    stubBackend({ getRecordHistory: get });

    await expect(getRecordHistory('u1', 'Sale', 's1')).resolves.toEqual([{ id: 'a:1', at: date }]);
    expect(get).toHaveBeenCalledWith('u1', 'Sale', 's1');
  });
});
