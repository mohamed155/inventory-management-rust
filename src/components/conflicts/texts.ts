import { type Texts, useHistoryTexts } from '@/components/conflicts/history-entry.tsx';
import type { ConflictData, TargetData } from '@/services/conflicts.ts';
import { useDeviceCurrency } from '@/lib/currency-handover.ts';
import { formatDate } from '@/lib/format-date.ts';
import { formatAmount } from '@/lib/invoice.ts';

export type { Texts };

/** The history's texts, with amounts in the currency of the conflict's inventory (FR-005). */
export function useConflictTexts(currency: ConflictData['currency'] | undefined): Texts {
  const shared = useHistoryTexts();
  const deviceCurrency = useDeviceCurrency();
  return {
    ...shared,
    money: (value) => formatAmount(value, currency ?? deviceCurrency, shared.t),
  };
}

/** `label` with what tells its batch or sale apart from the others: its dates, or date and total. */
export function withDetails(
  texts: Texts,
  label: string,
  { date, total, productionDate, expirationDate }: TargetData,
): string {
  const detail = (field: string, value: string) =>
    value && `${texts.t(`conflicts.field.${field}`)}: ${value}`;
  const day = (value: Date | null) => formatDate(value, texts.dateFormat);
  return [
    label,
    detail('date', day(date)),
    detail('total', total === null || total === undefined ? '' : texts.money(total)),
    detail('productionDate', day(productionDate)),
    detail('expirationDate', day(expirationDate)),
  ]
    .filter(Boolean)
    .join(' · ');
}
