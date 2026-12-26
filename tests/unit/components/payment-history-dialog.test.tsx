// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, render, screen, within } from '@testing-library/react';
import i18n from 'i18next';
import type { ReactNode } from 'react';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { fireEvent } from '@testing-library/react';
import { At } from '../../setup/marks.tsx';
import PaymentHistoryDialog from '@/components/dialogs/payment-history-dialog.tsx';
import type { PaymentRow } from '@/models/ledger.ts';
import '@/i18n/i18n.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { inventoryKeys } from '@/services/inventory.ts';

// The dialog reads the currency from the inventories, which the router has loaded by now.
function WithQueries({ children }: { children: ReactNode }) {
  const queryClient = createAppQueryClient();
  queryClient.setQueryData(inventoryKeys.all, []);
  return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
}

afterEach(cleanup);
beforeEach(async () => {
  await i18n.changeLanguage('en');
});

const plain = { purpose: null, conflictEntryId: null, removed: false };
const payments: PaymentRow[] = [
  { id: 'p3', createdAt: new Date('2026-03-03T10:00:00.000Z'), amount: -50, kind: 'correction', userName: 'Ada', ...plain },
  { id: 'p2', createdAt: new Date('2026-03-02T10:00:00.000Z'), amount: 600, kind: 'payment', userName: null, ...plain },
  { id: 'p1', createdAt: new Date('2026-03-01T10:00:00.000Z'), amount: 400, kind: 'before_upgrade', userName: 'Grace', ...plain },
];

describe('PaymentHistoryDialog', () => {
  it('lists each payment with amount, user and kind, newest first', () => {
    render(<PaymentHistoryDialog open payments={payments} onClose={() => {}} />, { wrapper: WithQueries });
    const items = screen.getAllByRole('listitem');
    expect(items).toHaveLength(3);
    expect(within(items[0]).getByText('-50')).toBeTruthy();
    expect(within(items[0]).getByText('Correction')).toBeTruthy();
    expect(within(items[0]).getByText('Ada')).toBeTruthy();
    expect(within(items[1]).getByText('600')).toBeTruthy();
    expect(within(items[1]).getByText('Payment')).toBeTruthy();
    expect(within(items[2]).getByText('Before upgrade')).toBeTruthy();
  });

  it.each([
    ['en', 'Correction', 'Before upgrade', 'Payment'],
    ['ar', 'تصحيح', 'قبل الترقية', 'دفعة'],
  ])('labels the payment kinds in %s', async (lang, correction, beforeUpgrade, payment) => {
    await i18n.changeLanguage(lang);
    render(<PaymentHistoryDialog open payments={payments} onClose={() => {}} />, { wrapper: WithQueries });
    expect(screen.getByText(correction)).toBeTruthy();
    expect(screen.getByText(beforeUpgrade)).toBeTruthy();
    expect(screen.getByText(payment)).toBeTruthy();
  });

  it('says so when there are no payments', () => {
    render(<PaymentHistoryDialog open payments={[]} onClose={() => {}} />, { wrapper: WithQueries });
    expect(screen.getByText('No payments yet')).toBeTruthy();
  });

  it('lays rows out as a wrapping list with no horizontal scrolling', () => {
    render(<PaymentHistoryDialog open payments={payments} onClose={() => {}} />, { wrapper: WithQueries });
    const list = screen.getAllByRole('listitem')[0].parentElement as HTMLElement;
    expect(list.className).not.toMatch(/overflow-x|overflow-auto|overflow-scroll|min-w-/);
    expect(screen.getAllByRole('listitem')[0].className).toContain('flex-wrap');
  });
});

describe('PaymentHistoryDialog, entries of a conflict decision (spec 012, FR-043, FR-044)', () => {
  const at = new Date('2026-03-04T10:00:00.000Z');
  const decided: PaymentRow[] = [
    { ...plain, id: 'r1', createdAt: at, amount: -20, kind: 'correction', userName: 'Ada', purpose: 'returned', conflictEntryId: 'c2' },
    { ...plain, id: 'x1', createdAt: at, amount: -50, kind: 'correction', userName: 'Ada', purpose: 'removed', conflictEntryId: 'c1' },
    { ...plain, id: 'p1', createdAt: at, amount: 50, kind: 'payment', userName: 'Ada', removed: true },
  ];
  const renderRouted = () =>
    render(
      <MemoryRouter initialEntries={['/sales']}>
        <PaymentHistoryDialog open payments={decided} onClose={() => {}} />
        <At />
      </MemoryRouter>,
      { wrapper: WithQueries },
    );

  it('names returned money and a removal, and marks the removed payment', () => {
    renderRouted();
    const items = screen.getAllByRole('listitem');
    expect(within(items[0]).getByText('Money returned')).toBeTruthy();
    expect(within(items[1]).getByText('Removal of a payment')).toBeTruthy();
    expect(within(items[1]).queryByText('Removed')).toBeNull();
    expect(within(items[2]).getByText('Payment')).toBeTruthy();
    expect(within(items[2]).getByText('Removed')).toBeTruthy();
    expect(within(items[2]).queryByRole('button', { name: 'View decision' })).toBeNull();
  });

  it('opens the history entry of the decision', () => {
    renderRouted();
    fireEvent.click(screen.getAllByRole('button', { name: 'View decision' })[1]);
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?tab=history&entry=c1');
  });
});
