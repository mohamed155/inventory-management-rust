// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import i18n from 'i18next';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { At } from '../../setup/marks.tsx';
import BatchHistoryDialog from '@/components/dialogs/batch-history-dialog.tsx';
import type { MovementRow } from '@/models/ledger.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import '@/i18n/i18n.ts';

afterEach(cleanup);
beforeEach(async () => {
  await i18n.changeLanguage('en');
});

const row = (overrides: Partial<MovementRow>): MovementRow => ({
  id: 'm', createdAt: new Date('2026-03-01T09:00:00.000Z'), type: 'stock_correction',
  change: 0, resultingQuantity: 0, userName: 'Ada', note: null, saleId: null,
  purchaseId: null, reference: null, beforeUpgrade: false, purpose: null, conflictEntryId: null, ...overrides,
});

const rows: MovementRow[] = [
  row({ id: 'm4', type: 'stock_correction', change: -4, resultingQuantity: 6, note: 'count' }),
  row({ id: 'm3', type: 'sale', change: -4, resultingQuantity: 10, saleId: 'sale-1', userName: null }),
  row({ id: 'm2', type: 'sale_deleted', change: 4, resultingQuantity: 14, reference: '2026-03-01 · Ada · #1234abcd' }),
  row({ id: 'm1', type: 'starting_quantity', change: 10, resultingQuantity: 10, beforeUpgrade: true }),
];

function renderDialog(movements: MovementRow[] = rows, onOpenRecord = vi.fn()) {
  render(<BatchHistoryDialog open batchName="Tea" movements={movements} onClose={vi.fn()} onOpenRecord={onOpenRecord} />);
  return onOpenRecord;
}

describe('BatchHistoryDialog', () => {
  it('lists the rows in the order given, with signed change and resulting quantity', () => {
    renderDialog();
    const items = screen.getAllByRole('listitem');
    expect(items).toHaveLength(4);
    expect(within(items[0]).getByText('-4')).toBeTruthy();
    expect(within(items[2]).getByText('+4')).toBeTruthy();
    expect(within(items[0]).getByText('Resulting quantity: 6')).toBeTruthy();
    expect(within(items[0]).getByText('count')).toBeTruthy();
    expect(within(items[0]).getByText('Ada')).toBeTruthy();
  });

  it.each([
    ['en', 'Stock correction', 'Sale', 'Sale deleted', 'Starting quantity'],
    ['ar', 'تصحيح المخزون', 'بيع', 'تم حذف البيع', 'الكمية الابتدائية'],
  ])('labels the movement types in %s', async (lang, correction, sale, saleDeleted, starting) => {
    await i18n.changeLanguage(lang);
    renderDialog();
    expect(screen.getByText(correction)).toBeTruthy();
    expect(screen.getByText(sale)).toBeTruthy();
    expect(screen.getByText(saleDeleted)).toBeTruthy();
    expect(screen.getByText(starting)).toBeTruthy();
  });

  it('offers a link only for a movement whose sale or purchase still exists', () => {
    const onOpenRecord = renderDialog();
    const links = screen.getAllByRole('button', { name: 'Open sale' });
    expect(links).toHaveLength(1);
    fireEvent.click(links[0]);
    expect(onOpenRecord).toHaveBeenCalledWith({ kind: 'sale', id: 'sale-1' });
  });

  it('shows the reference, and no link, once the sale is deleted', () => {
    renderDialog();
    expect(screen.getByText('2026-03-01 · Ada · #1234abcd')).toBeTruthy();
    expect(screen.queryAllByRole('button', { name: /Open (sale|purchase)/ })).toHaveLength(1);
  });

  it('says so when there is no history', () => {
    renderDialog([]);
    expect(screen.getByText('No history yet')).toBeTruthy();
  });

  it('lays rows out as a wrapping list with no horizontal scrolling', () => {
    renderDialog();
    const list = screen.getAllByRole('listitem')[0].parentElement as HTMLElement;
    expect(list.className).not.toMatch(/overflow-x|overflow-auto|overflow-scroll|min-w-/);
    expect(screen.getAllByRole('listitem')[0].className).toContain('flex-wrap');
  });
});

describe('BatchHistoryDialog, entries of a conflict decision (spec 012, FR-052)', () => {
  const decided = [
    row({ id: 'd2', purpose: 'handed_over', conflictEntryId: 'conflict 1&2', change: 2 }),
    row({ id: 'd1', type: 'sale_edited', saleId: 'sale-1', conflictEntryId: 'c2', change: 1 }),
    row({ id: 'n1', type: 'stock_correction' }),
  ];
  const renderRouted = () =>
    render(
      <MemoryRouter initialEntries={['/inventory']}>
        <BatchHistoryDialog open batchName="Tea" movements={decided} onClose={vi.fn()} onOpenRecord={vi.fn()} />
        <At />
      </MemoryRouter>,
    );

  it('names the entry by its purpose and links only the entries a decision made', () => {
    renderRouted();
    const items = screen.getAllByRole('listitem');
    expect(within(items[0]).getByText('Handed over, shortage covered')).toBeTruthy();
    expect(within(items[0]).queryByText('Stock correction')).toBeNull();
    expect(within(items[1]).getByRole('button', { name: 'Open sale' })).toBeTruthy();
    expect(within(items[1]).getByRole('button', { name: 'View decision' })).toBeTruthy();
    expect(within(items[2]).queryByRole('button', { name: 'View decision' })).toBeNull();
  });

  it('opens the history entry of the decision', () => {
    renderRouted();
    fireEvent.click(screen.getAllByRole('button', { name: 'View decision' })[0]);
    // The dialog hides the rest of the page from the accessibility tree.
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?tab=history&entry=conflict+1%262');
  });

  it('names the purpose in Arabic', async () => {
    await i18n.changeLanguage('ar');
    renderRouted();
    expect(screen.getByText('تم التسليم، وتغطية النقص')).toBeTruthy();
    expect(screen.getAllByRole('button', { name: 'عرض القرار' })).toHaveLength(2);
  });
});

describe('BatchHistoryDialog, the decisions that changed the batch (spec 012, FR-052)', () => {
  const ok = <T,>(data: T) => ({ success: true as const, data });
  const decision = (id: string, more: Record<string, unknown> = {}) => ({
    id, type: 'count_correction', title: 'Tea', inventoryName: 'Main', choice: 'keep_side',
    userName: 'Huda', device: { kind: 'this', number: null }, at: '2026-12-02T10:00:00.000Z',
    source: 'decision', used: true, ...more,
  });

  const renderDecided = (entries: unknown[], movements: MovementRow[] = rows) => {
    const getRecordHistory = vi.fn(async () => ok(entries));
    stubBackend({ getRecordHistory });
    useCurrentUserStore.setState({ currentUser: { id: 'u1' } as never });
    render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter initialEntries={['/inventory']}>
          <BatchHistoryDialog open batchId="batch-1" batchName="Tea" movements={movements} onClose={vi.fn()} />
          <At />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    return getRecordHistory;
  };

  it('links a decision that wrote no entry of its own, such as keeping a count', async () => {
    const getRecordHistory = renderDecided([decision('e 1')]);

    expect(await screen.findByText('Changed by a conflict decision')).toBeTruthy();
    expect(getRecordHistory).toHaveBeenCalledWith('u1', 'ProductBatch', 'batch-1');
    fireEvent.click(screen.getByRole('button', { name: 'View decision' }));
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?tab=history&entry=e+1');
  });

  it('leaves out a decision that was not used', async () => {
    renderDecided([decision('e1'), decision('e2', { used: false })]);

    await screen.findByText('Changed by a conflict decision');
    expect(screen.getAllByRole('button', { name: 'View decision' })).toHaveLength(1);
  });

  it('shows the decisions of a batch with no entries', async () => {
    renderDecided([decision('e1')], []);

    expect(await screen.findByRole('button', { name: 'View decision' })).toBeTruthy();
  });
});
