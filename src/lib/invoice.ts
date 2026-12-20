import type { TFunction } from 'i18next';
import type { PurchasesListResult } from '@/models/purchases-list-result.ts';
import type { SalesListResult } from '@/models/sales-list-result.ts';
import { formatDate } from '@/lib/format-date.ts';

export type InvoiceRecord = (PurchasesListResult & { type: 'purchase' }) | (SalesListResult & { type: 'sale' });
export type InvoiceItem = { id: string; productId: string; name: string; quantity: number; unitPrice: number | null };
export type InvoiceSettings = { dateFormat: string; currency: string; language: string };
export type InvoiceLine = { key: string; name: string; quantity: number; unitPrice: string; lineTotal: string };
export type Invoice = {
  kind: 'sale' | 'purchase';
  title: string;
  counterpartLabel: string;
  counterpartName: string;
  date: string;
  payDueDate: string;
  statusLabel: string;
  createdBy: string;
  lines: InvoiceLine[];
  total: string;
  discount: string | null;
  totalAfterDiscount: string | null;
  paid: string;
  remaining: string;
  dir: 'ltr' | 'rtl';
  runningHeader: string;
};

export const ISOLATE_START = '⁨';
export const ISOLATE_END = '⁩';

export function formatAmount(value: number | null | undefined, currency: string, t: TFunction): string {
  return (value ?? 0).toFixed(2) + ' ' + t(currency);
}

export function cssString(value: string): string {
  const escaped = value
    .replace(/\\/g, '\\\\')
    .replace(/"/g, '\\"')
    // CSS ends a string at any of CR, LF or FF, so all three become an escaped line break.
    .replace(/\r\n|[\r\n\f]/g, '\\a ')
    // Every other control character becomes a hex escape, so none reaches the CSS parser raw.
    // eslint-disable-next-line no-control-regex
    .replace(/[\u0000-\u001f\u007f]/g, (char) => `\\${char.charCodeAt(0).toString(16)} `);
  return `"${escaped}"`;
}

export function buildInvoice(record: InvoiceRecord, items: InvoiceItem[], settings: InvoiceSettings, t: TFunction): Invoice {
  const isSale = record.type === 'sale';
  const kind = isSale ? 'sale' : 'purchase';
  const title = t(isSale ? 'Sale Details' : 'Purchase Details');
  const counterpartName = isSale ? record.customerName : record.providerName;
  const date = formatDate(record.date, settings.dateFormat);
  const dueDate = formatDate(record.payDueDate, settings.dateFormat);
  const discountValue = record.discount;
  const positiveDiscount = (discountValue ?? 0) > 0;
  const mappedItems = isSale
    ? items.reduce<InvoiceItem[]>((groups, item) => {
        const found = groups.find((group) => group.productId === item.productId && group.unitPrice === item.unitPrice);
        if (found) found.quantity += item.quantity;
        else groups.push({ ...item });
        return groups;
      }, [])
    : items;
  const lines = mappedItems.map((item) => {
    const unitPrice = item.unitPrice ?? 0;
    return {
      key: item.id,
      name: item.name,
      quantity: item.quantity,
      unitPrice: formatAmount(unitPrice, settings.currency, t),
      lineTotal: formatAmount(item.quantity * unitPrice, settings.currency, t),
    };
  });
  const invoice: Invoice = {
    kind,
    title,
    counterpartLabel: t(isSale ? 'Customer' : 'Provider'),
    counterpartName,
    date,
    payDueDate: dueDate,
    statusLabel: t(record.status === 'paid' ? 'Paid' : 'Partial'),
    createdBy: isSale ? record.soldBy : record.purchasedBy,
    lines,
    total: formatAmount(isSale ? record.gross : record.totalCost, settings.currency, t),
    discount: positiveDiscount ? formatAmount(discountValue, settings.currency, t) : null,
    totalAfterDiscount: positiveDiscount
      ? formatAmount(isSale ? record.totalCost : record.netTotal, settings.currency, t)
      : null,
    paid: formatAmount(record.paidAmount, settings.currency, t),
    remaining: formatAmount(record.remainingCost, settings.currency, t),
    dir: settings.language.startsWith('ar') ? 'rtl' : 'ltr',
    runningHeader: `${title} · ${ISOLATE_START}${counterpartName}${ISOLATE_END} · ${ISOLATE_START}${date}${ISOLATE_END}`,
  };
  return invoice;
}
