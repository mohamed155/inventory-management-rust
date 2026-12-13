import { describe, expect, it } from 'vitest';
import type { TFunction } from 'i18next';
import type { InvoiceItem, InvoiceRecord } from '@/lib/invoice.ts';
import { buildInvoice, cssString, formatAmount, ISOLATE_END, ISOLATE_START } from '@/lib/invoice.ts';

const t = ((key: string) => key === 'EGP' ? 'EGP' : key) as unknown as TFunction;
const settings = { dateFormat: 'dd/MM/yyyy', currency: 'EGP', language: 'en' };
const sale = (overrides: Record<string, unknown> = {}) => ({
  type: 'sale', id: 'sale-1', customerName: 'Customer', soldBy: 'Sara',
  date: new Date('2026-03-15T00:00:00Z'), payDueDate: new Date('2026-03-20T00:00:00Z'),
  status: 'partial', gross: 100, discount: 5, totalCost: 95, paidAmount: 20,
  remainingCost: 75, ...overrides,
}) as InvoiceRecord;
const purchase = (overrides: Record<string, unknown> = {}) => ({
  type: 'purchase', id: 'purchase-1', providerName: 'Provider', purchasedBy: 'Omar',
  date: new Date('2026-03-15T00:00:00Z'), payDueDate: null, status: 'paid',
  totalCost: 100, discount: 5, netTotal: 90, paidAmount: 100, remainingCost: 0,
  ...overrides,
}) as InvoiceRecord;
const item = (overrides: Partial<InvoiceItem> = {}): InvoiceItem => ({
  id: 'item-1', productId: 'product-1', name: 'Tea', quantity: 2, unitPrice: 10, ...overrides,
});

describe('buildInvoice basics', () => {
  it('maps sale values and formats every amount to two decimals', () => {
    const invoice = buildInvoice(sale(), [item()], settings, t);
    expect(invoice).toMatchObject({
      kind: 'sale', title: 'Sale Details', counterpartLabel: 'Customer',
      counterpartName: 'Customer', statusLabel: 'Partial', total: '100.00 EGP',
      discount: '5.00 EGP', totalAfterDiscount: '95.00 EGP', paid: '20.00 EGP',
      remaining: '75.00 EGP',
    });
    expect(invoice.lines[0]?.name).toBe('Tea');
  });

  it('maps purchase totals from backend fields and hides zero discount', () => {
    const invoice = buildInvoice(purchase({ discount: 0, netTotal: 0.1 + 0.2 }), [], settings, t);
    expect(invoice).toMatchObject({
      kind: 'purchase', title: 'Purchase Details', counterpartLabel: 'Provider',
      counterpartName: 'Provider', statusLabel: 'Paid', total: '100.00 EGP',
      discount: null, totalAfterDiscount: null,
    });
    expect(formatAmount(0.1 + 0.2, 'EGP', t)).toBe('0.30 EGP');
  });

  it('keeps backend totals for an invoice without items', () => {
    const invoice = buildInvoice(sale(), [], settings, t);
    expect(invoice.lines).toEqual([]);
    expect(invoice.total).toBe('100.00 EGP');
  });
});

describe('invoice details', () => {
  it('uses the recording user, configured date format and currency', () => {
    const usdTranslator = ((key: string) => key === 'USD' ? '$' : key) as unknown as TFunction;
    const invoice = buildInvoice(sale(), [], { ...settings, currency: 'USD' }, usdTranslator);
    expect(invoice.createdBy).toBe('Sara');
    expect(invoice.date).toBe('15/03/2026');
    expect(invoice.payDueDate).toBe('20/03/2026');
    expect(invoice.total).toBe('100.00 $');
  });

  it('groups sale items by product and price in first appearance order', () => {
    const invoice = buildInvoice(sale(), [
      item({ id: 'first', productId: 'p1', name: 'Tea', quantity: 2 }),
      item({ id: 'other', productId: 'p2', name: 'Coffee', quantity: 1 }),
      item({ id: 'second', productId: 'p1', name: 'Tea', quantity: 4 }),
      item({ id: 'new-price', productId: 'p1', name: 'Tea', quantity: 1, unitPrice: 12 }),
    ], settings, t);
    expect(invoice.lines.map(({ key, name, quantity, unitPrice, lineTotal }) => ({ key, name, quantity, unitPrice, lineTotal }))).toEqual([
      { key: 'first', name: 'Tea', quantity: 6, unitPrice: '10.00 EGP', lineTotal: '60.00 EGP' },
      { key: 'other', name: 'Coffee', quantity: 1, unitPrice: '10.00 EGP', lineTotal: '10.00 EGP' },
      { key: 'new-price', name: 'Tea', quantity: 1, unitPrice: '12.00 EGP', lineTotal: '12.00 EGP' },
    ]);
  });

  it('does not merge purchase lines and treats null prices as zero', () => {
    const invoice = buildInvoice(purchase(), [item({ unitPrice: null }), item({ id: 'second', unitPrice: null })], settings, t);
    expect(invoice.lines.map(({ key, unitPrice, lineTotal }) => ({ key, unitPrice, lineTotal }))).toEqual([
      { key: 'item-1', unitPrice: '0.00 EGP', lineTotal: '0.00 EGP' },
      { key: 'second', unitPrice: '0.00 EGP', lineTotal: '0.00 EGP' },
    ]);
  });

  it('sets direction from the language', () => {
    expect(buildInvoice(sale(), [], { ...settings, language: 'ar-EG' }, t).dir).toBe('rtl');
    expect(buildInvoice(sale(), [], settings, t).dir).toBe('ltr');
  });

  it('escapes CSS strings and isolates user values in the running header', () => {
    expect(cssString('a\\b"c\nd\r\n</style>')).toBe('"a\\\\b\\"c\\a d\\a </style>"');
    // CSS treats form feed as a line break, and other control characters must not reach the parser raw.
    expect(cssString('a\fb')).toBe('"a\\a b"');
    expect(cssString('a\u0000b\u001bc\u007fd\te')).toBe('"a\\0 b\\1b c\\7f d\\9 e"');
    const invoice = buildInvoice(sale({ customerName: 'اسم A', date: new Date('2026-03-15T00:00:00Z') }), [], settings, t);
    expect(invoice.runningHeader).toBe(`Sale Details · ${ISOLATE_START}اسم A${ISOLATE_END} · ${ISOLATE_START}15/03/2026${ISOLATE_END}`);
  });
});
