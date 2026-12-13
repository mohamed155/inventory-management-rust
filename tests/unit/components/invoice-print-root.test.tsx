// @vitest-environment jsdom
import { cleanup, render, within } from '@testing-library/react';
import { I18nextProvider } from 'react-i18next';
import { createInstance } from 'i18next';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { InvoicePrintRoot } from '@/components/invoice/invoice-print-root.tsx';
import type { InvoiceRecord } from '@/lib/invoice.ts';
import { buildInvoice, cssString } from '@/lib/invoice.ts';
import ar from '@/i18n/locales/ar.ts';
import en from '@/i18n/locales/en.ts';

const i18n = createInstance();
await i18n.init({
  resources: { en: { translation: en }, ar: { translation: ar } },
  lng: 'en',
  fallbackLng: 'en',
});

const makeInvoice = (customerName = 'Customer', language = i18n.language) => {
  const record = {
    type: 'sale', id: 'sale-1', customerName, soldBy: 'Sara',
    date: new Date('2026-03-15T00:00:00.000Z'),
    payDueDate: new Date('2026-03-20T00:00:00.000Z'),
    status: 'partial', gross: 100, discount: 5, totalCost: 95,
    paidAmount: 20, remainingCost: 75,
  } as unknown as InvoiceRecord;
  return buildInvoice(record, [
    { id: 'line-1', productId: 'product-1', name: 'Tea', quantity: 2, unitPrice: 10 },
  ], { dateFormat: 'dd/MM/yyyy', currency: 'EGP', language }, i18n.t);
};

const renderRoot = (invoice = makeInvoice()) => render(
  <I18nextProvider i18n={i18n}>
    <InvoicePrintRoot invoice={invoice} />
  </I18nextProvider>,
);

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
});

beforeEach(async () => {
  await i18n.changeLanguage('en');
});

describe('InvoicePrintRoot', () => {
  it('creates a body child with the invoice direction and current language', () => {
    const view = renderRoot(makeInvoice('Customer', 'en'));
    const root = document.body.querySelector('#invoice-print-root');
    expect(root?.parentElement).toBe(document.body);
    expect(root?.getAttribute('dir')).toBe('ltr');
    expect(root?.getAttribute('lang')).toBe('en');
    view.unmount();
  });

  it('uses Arabic direction and labels for Arabic invoices', async () => {
    await i18n.changeLanguage('ar');
    const view = renderRoot(makeInvoice('العميل', 'ar'));
    const root = document.body.querySelector('#invoice-print-root');
    expect(root?.getAttribute('dir')).toBe('rtl');
    expect(root?.getAttribute('lang')).toBe('ar');
    expect(within(root as HTMLElement).getByText('العميل')).toBeTruthy();
    expect(within(root as HTMLElement).getByText('منتج')).toBeTruthy();
    view.unmount();
  });

  it('renders title, invoice lines, totals, labels and user values as bdi text', () => {
    const view = renderRoot();
    const root = document.body.querySelector('#invoice-print-root') as HTMLElement;
    expect(within(root).getByRole('heading', { name: 'Sale Details' })).toBeTruthy();
    expect(root.querySelector('.invoice-document')).toBeTruthy();
    expect(root.querySelector('.invoice-info')).toBeTruthy();
    expect(root.querySelector('table.invoice-lines thead')).toBeTruthy();
    expect(root.querySelector('.invoice-totals')).toBeTruthy();
    expect(root.textContent).toContain('100.00 EGP');
    expect(root.textContent).toContain('20.00 EGP');
    expect(within(root).getByText('Total After Discount')).toBeTruthy();
    for (const value of ['Customer', 'Sara', 'Tea']) {
      expect(root.querySelector(`bdi.invoice-text`)).toBeTruthy();
      expect(Array.from(root.querySelectorAll('bdi.invoice-text')).some((node) => node.textContent === value)).toBe(true);
    }
    view.unmount();
  });

  it('renders user supplied markup as literal text', () => {
    const view = renderRoot(makeInvoice('<b>x</b>'));
    const root = document.body.querySelector('#invoice-print-root') as HTMLElement;
    expect(within(root).getByText('<b>x</b>')).toBeTruthy();
    expect(root.querySelector('b')).toBeNull();
    view.unmount();
  });

  it('writes escaped page margin strings and removes the root and style on unmount', () => {
    const invoice = makeInvoice('Customer');
    const view = renderRoot(invoice);
    const style = document.head.querySelector('style[data-invoice-page]') as HTMLStyleElement;
    expect(style.textContent).toContain('counter(page)');
    expect(style.textContent).toContain('counter(pages)');
    expect(style.textContent).toContain(cssString(invoice.runningHeader));
    expect(style.textContent).toContain('@page :first');
    view.unmount();
    expect(document.body.querySelector('#invoice-print-root')).toBeNull();
    expect(document.head.querySelector('style[data-invoice-page]')).toBeNull();
  });

  it('keeps quotes and a closing style tag inside the escaped running header', () => {
    const invoice = makeInvoice('A"</style><script>x</script>');
    const view = renderRoot(invoice);
    const style = document.head.querySelector('style[data-invoice-page]') as HTMLStyleElement;
    expect(style.textContent).toContain(cssString(invoice.runningHeader));
    expect(document.head.querySelectorAll('style[data-invoice-page]')).toHaveLength(1);
    expect(document.head.querySelector('script')).toBeNull();
    view.unmount();
  });
});
