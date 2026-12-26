import { afterEach, describe, expect, it, vi } from 'vitest';
import { BackendError } from '../../../src/lib/backend-errors.ts';
import { useCurrentUserStore } from '../../../src/store/user.store.ts';
import { useInventoryStore } from '../../../src/store/inventory.store.ts';
import { stubBackend } from '../../setup/backend.ts';

afterEach(() => {
  vi.unstubAllGlobals();
  useInventoryStore.setState({ activeInventoryId: null });
  useCurrentUserStore.setState({ currentUser: null });
});

const issueDto = (overrides: Record<string, unknown> = {}) => ({
  id: 'issue-1', kind: 'rounded', batchId: null, saleId: 'sale-1', purchaseId: null,
  label: 'Sale SL-1', detail: 'Paid 10.005', detectedAt: '2026-03-01T09:00:00.000Z',
  resolvedAt: null, ...overrides,
});

describe('ledger service', () => {
  it('lists the issues of the active inventory for the signed-in admin and hydrates the dates', async () => {
    useInventoryStore.setState({ activeInventoryId: 'inv-1' });
    useCurrentUserStore.setState({ currentUser: { id: 'admin-1' } as any });
    const mock = stubBackend({
      listDataIssues: vi.fn().mockResolvedValue({
        success: true,
        data: [issueDto(), issueDto({ id: 'issue-2', resolvedAt: '2026-03-02T09:00:00.000Z' })],
      }),
    });
    const { listDataIssues } = await import('../../../src/services/ledger.ts');

    const issues = await listDataIssues();

    expect(mock.listDataIssues).toHaveBeenCalledWith('inv-1', 'admin-1');
    expect(issues[0].detectedAt).toBeInstanceOf(Date);
    expect(issues[0].resolvedAt).toBeNull();
    expect(issues[1].resolvedAt).toBeInstanceOf(Date);
  });

  it('acknowledges an issue as the signed-in user and hydrates the result', async () => {
    useCurrentUserStore.setState({ currentUser: { id: 'admin-1' } as any });
    const mock = stubBackend({
      acknowledgeDataIssue: vi.fn().mockResolvedValue({
        success: true,
        data: issueDto({ resolvedAt: '2026-03-02T09:00:00.000Z' }),
      }),
    });
    const { acknowledgeDataIssue } = await import('../../../src/services/ledger.ts');

    const issue = await acknowledgeDataIssue('issue-1');

    expect(mock.acknowledgeDataIssue).toHaveBeenCalledWith('issue-1', 'admin-1');
    expect(issue.resolvedAt).toBeInstanceOf(Date);
  });

  it('passes an admin refusal through as a BackendError', async () => {
    stubBackend({
      listDataIssues: vi.fn().mockRejectedValue(new BackendError('NOT_ADMIN')),
    });
    const { listDataIssues } = await import('../../../src/services/ledger.ts');

    await expect(listDataIssues()).rejects.toBeInstanceOf(BackendError);
  });

  it('keeps the newest-first order of the batch history and hydrates each row', async () => {
    const mock = stubBackend({
      getBatchHistory: vi.fn().mockResolvedValue({
        success: true,
        data: [
          { id: 'm2', createdAt: '2026-03-02T09:00:00.000Z', type: 'stock_correction', change: -4,
            resultingQuantity: 6, userName: 'Ada', note: 'count', saleId: null, purchaseId: null,
            reference: null, beforeUpgrade: false },
          { id: 'm1', createdAt: '2026-03-01T09:00:00.000Z', type: 'starting_quantity', change: 10,
            resultingQuantity: 10, userName: null, note: null, saleId: null, purchaseId: null,
            reference: null, beforeUpgrade: true },
        ],
      }),
    });
    const { getBatchHistory } = await import('../../../src/services/ledger.ts');

    const rows = await getBatchHistory('batch-1');

    expect(mock.getBatchHistory).toHaveBeenCalledWith('batch-1');
    expect(rows.map((row) => row.id)).toEqual(['m2', 'm1']);
    expect(rows[0].createdAt).toBeInstanceOf(Date);
    expect(rows[1].resultingQuantity).toBe(10);
  });

  it.each([
    ['getSalePayments', 'getSalePayments', 'sale-1'],
    ['getPurchasePayments', 'getPurchasePayments', 'purchase-1'],
  ] as const)('%s hydrates each payment and keeps negative corrections', async (name, backendName, id) => {
    const mock = stubBackend({
      [backendName]: vi.fn().mockResolvedValue({
        success: true,
        data: [
          { id: 'p2', createdAt: '2026-03-02T09:00:00.000Z', amount: -50, kind: 'correction', userName: 'Ada' },
          { id: 'p1', createdAt: '2026-03-01T09:00:00.000Z', amount: 600, kind: 'before_upgrade', userName: null },
        ],
      }),
    });
    const service = await import('../../../src/services/ledger.ts');

    const rows = await service[name](id);

    expect(mock[backendName]).toHaveBeenCalledWith(id);
    expect(rows[0].amount).toBe(-50);
    expect(rows[0].createdAt).toBeInstanceOf(Date);
    expect(rows[1].kind).toBe('before_upgrade');
  });
});

describe('ledger service, entries of a conflict decision (spec 012)', () => {
  it('keeps the purpose and the history entry of a stock movement', async () => {
    stubBackend({
      getBatchHistory: vi.fn().mockResolvedValue({
        success: true,
        data: [{ id: 'm1', createdAt: '2026-03-02T09:00:00.000Z', type: 'stock_correction', change: 2,
          resultingQuantity: 2, userName: 'Ada', note: null, saleId: null, purchaseId: null,
          reference: null, beforeUpgrade: false, purpose: 'handed_over', conflictEntryId: 'c1' }],
      }),
    });
    const { getBatchHistory } = await import('../../../src/services/ledger.ts');

    const [row] = await getBatchHistory('batch-1');

    expect(row).toMatchObject({ purpose: 'handed_over', conflictEntryId: 'c1' });
  });

  it('keeps the purpose, the history entry and the removed flag of a payment', async () => {
    stubBackend({
      getSalePayments: vi.fn().mockResolvedValue({
        success: true,
        data: [
          { id: 'p2', createdAt: '2026-03-02T09:00:00.000Z', amount: -50, kind: 'correction',
            userName: 'Ada', purpose: 'removed', conflictEntryId: 'c1', removed: false },
          { id: 'p1', createdAt: '2026-03-01T09:00:00.000Z', amount: 50, kind: 'payment',
            userName: 'Ada', purpose: null, conflictEntryId: null, removed: true },
        ],
      }),
    });
    const { getSalePayments } = await import('../../../src/services/ledger.ts');

    const rows = await getSalePayments('sale-1');

    expect(rows[0]).toMatchObject({ purpose: 'removed', conflictEntryId: 'c1', removed: false });
    expect(rows[1]).toMatchObject({ purpose: null, conflictEntryId: null, removed: true });
  });
});
