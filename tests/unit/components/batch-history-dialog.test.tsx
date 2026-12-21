// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import BatchHistoryDialog from '@/components/dialogs/batch-history-dialog.tsx';
import type { MovementRow } from '@/models/ledger.ts';
import '@/i18n/i18n.ts';

afterEach(cleanup);
beforeEach(async () => {
  await i18n.changeLanguage('en');
});

const row = (overrides: Partial<MovementRow>): MovementRow => ({
  id: 'm', createdAt: new Date('2026-03-01T09:00:00.000Z'), type: 'stock_correction',
  change: 0, resultingQuantity: 0, userName: 'Ada', note: null, saleId: null,
  purchaseId: null, reference: null, beforeUpgrade: false, ...overrides,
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
