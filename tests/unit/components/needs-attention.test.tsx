// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import NeedsAttention from '@/components/settings/needs-attention.tsx';
import type { DataIssueRow } from '@/models/ledger.ts';
import '@/i18n/i18n.ts';

afterEach(cleanup);
beforeEach(async () => {
  await i18n.changeLanguage('en');
});

const issue = (overrides: Partial<DataIssueRow>): DataIssueRow => ({
  id: 'i1', kind: 'negative_stock', batchId: 'batch-1', saleId: null, purchaseId: null,
  label: 'Tea · 01/03/2026', detail: 'Stock is -2', detectedAt: new Date('2026-03-01T09:00:00.000Z'),
  resolvedAt: null, ...overrides,
});

const issues: DataIssueRow[] = [
  issue({ id: 'negative', kind: 'negative_stock' }),
  issue({ id: 'rounded', kind: 'rounded', batchId: null, saleId: 'sale-1', label: 'Sale SL-1', detail: '10.005' }),
  issue({ id: 'mismatch', kind: 'mismatch', batchId: null, purchaseId: 'purchase-1', label: 'Purchase PU-1', detail: '60.50|60.00' }),
  issue({ id: 'out-of-range', kind: 'paid_out_of_range', batchId: null, saleId: 'sale-2', label: 'Sale SL-2', detail: null }),
  issue({ id: 'fixed', kind: 'negative_stock', resolvedAt: new Date('2026-03-02T09:00:00.000Z') }),
];

describe('NeedsAttention', () => {
  it('is hidden from workers', () => {
    const { container } = render(<NeedsAttention issues={issues} isAdmin={false} onAcknowledge={vi.fn()} />);
    expect(container.textContent).toBe('');
    expect(screen.queryByText('Needs attention')).toBeNull();
  });

  it('lists the open items with kind, label, detail and detected date, and no resolved ones', () => {
    render(<NeedsAttention issues={issues} isAdmin onAcknowledge={vi.fn()} />);
    expect(screen.getByRole('heading', { name: 'Needs attention' })).toBeTruthy();
    const items = screen.getAllByRole('listitem');
    expect(items).toHaveLength(4);
    expect(within(items[0]).getByText('Negative stock')).toBeTruthy();
    expect(within(items[0]).getByText('Tea · 01/03/2026')).toBeTruthy();
    expect(within(items[0]).getByText('Stock is -2')).toBeTruthy();
    expect(within(items[0]).getByText('Detected: 01/03/2026')).toBeTruthy();
  });

  it('words the backend numbers in the current language', async () => {
    render(<NeedsAttention issues={issues} isAdmin onAcknowledge={vi.fn()} />);
    expect(screen.getByText('Stored paid amount 10.005')).toBeTruthy();
    expect(screen.getByText('Stored 60.50, records add up to 60.00')).toBeTruthy();
    cleanup();
    await i18n.changeLanguage('ar');
    render(<NeedsAttention issues={issues} isAdmin onAcknowledge={vi.fn()} />);
    expect(screen.getByText('المبلغ المدفوع المخزَّن 10.005')).toBeTruthy();
    expect(screen.getByText('المخزَّن 60.50، ومجموع السجلات 60.00')).toBeTruthy();
  });

  it('offers acknowledge only for rounded and mismatch items', () => {
    const onAcknowledge = vi.fn();
    render(<NeedsAttention issues={issues} isAdmin onAcknowledge={onAcknowledge} />);
    const items = screen.getAllByRole('listitem');
    expect(within(items[0]).queryByRole('button', { name: 'Acknowledge' })).toBeNull();
    expect(within(items[0]).getByText('Fix with a correction')).toBeTruthy();
    expect(within(items[3]).queryByRole('button', { name: 'Acknowledge' })).toBeNull();
    expect(within(items[3]).getByText('Fix with a correction')).toBeTruthy();

    fireEvent.click(within(items[1]).getByRole('button', { name: 'Acknowledge' }));
    expect(onAcknowledge).toHaveBeenCalledWith('rounded');
    fireEvent.click(within(items[2]).getByRole('button', { name: 'Acknowledge' }));
    expect(onAcknowledge).toHaveBeenCalledWith('mismatch');
  });

  it('links each item to its record', () => {
    const onOpenRecord = vi.fn();
    render(<NeedsAttention issues={issues} isAdmin onAcknowledge={vi.fn()} onOpenRecord={onOpenRecord} />);
    const items = screen.getAllByRole('listitem');
    fireEvent.click(within(items[0]).getByRole('button', { name: 'Open record' }));
    expect(onOpenRecord).toHaveBeenLastCalledWith({ kind: 'batch', id: 'batch-1' });
    fireEvent.click(within(items[2]).getByRole('button', { name: 'Open record' }));
    expect(onOpenRecord).toHaveBeenLastCalledWith({ kind: 'purchase', id: 'purchase-1' });
  });

  it('says so when nothing needs attention', () => {
    render(<NeedsAttention issues={[]} isAdmin onAcknowledge={vi.fn()} />);
    expect(screen.getByText('Nothing needs attention')).toBeTruthy();
  });

  it('shows the Arabic labels and uses logical side classes', async () => {
    await i18n.changeLanguage('ar');
    const { container } = render(<NeedsAttention issues={issues} isAdmin onAcknowledge={vi.fn()} />);
    expect(screen.getByRole('heading', { name: 'يحتاج إلى انتباه' })).toBeTruthy();
    expect(screen.getByText('مخزون سالب')).toBeTruthy();
    expect(screen.getAllByRole('button', { name: 'تأكيد الاطلاع' })).toHaveLength(2);
    const physical = [...container.querySelectorAll('*')]
      .flatMap((element) => [...element.classList])
      .filter((token) => /^-?(ml|mr|pl|pr|left|right|text-left|text-right)(-|$)/.test(token.split(':').pop() ?? ''));
    expect(physical).toEqual([]);
  });
});
