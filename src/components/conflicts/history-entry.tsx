import { useQuery } from '@tanstack/react-query';
import type { TFunction } from 'i18next';
import { CircleAlert } from 'lucide-react';
import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { conflictTypeKey, recordTitle } from '@/components/conflicts/type-labels.ts';
import type { Figure, FigureChange, SideValue } from '@/lib/backend.ts';
import { useDeviceCurrency } from '@/lib/currency-handover.ts';
import { formatDate } from '@/lib/format-date.ts';
import { formatAmount } from '@/lib/invoice.ts';
import {
  conflictKeys,
  getConflictHistory,
  type HistoryEntryData,
  type HistoryRow,
} from '@/services/conflicts.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

const DATE_FIELDS = ['date', 'payDueDate', 'productionDate', 'expirationDate'];
const MONEY_FIELDS = ['unitPrice', 'discount', 'total', 'paidAmount', 'removed', 'returned'];
// Every record ID is a UUID.
const ID_TEXT = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const DATE_TEXT = /^\d{4}-\d{2}-\d{2}T/;

/** The texts of a history entry that the list and the details share. */
export function useHistoryTexts() {
  const { t, i18n } = useTranslation();
  const dateFormat = useCurrentSettings((state) => state.dateFormat);
  const maker = ({ userName, device, at }: Pick<HistoryRow, 'userName' | 'device' | 'at'>) => {
    let name = t('conflicts.device.this');
    if (device.kind !== 'this') {
      name =
        device.number === null
          ? t('conflicts.device.other')
          : t('conflicts.device.numbered', { number: device.number });
    }
    return [userName, name, formatDate(at, `${dateFormat} HH:mm`)].filter(Boolean).join(' · ');
  };
  /** `null` when this app version has no text for `key`. */
  const known = (key: string) => (i18n.exists(key) ? t(key) : null);
  return {
    t,
    dateFormat,
    maker,
    known,
    // An old entry has no type. That is not a type from a newer version.
    type: (type: string | null) =>
      type === null ? t('conflicts.history.settled') : t(conflictTypeKey(type)),
    choice: (choice: string | null) =>
      choice === null ? null : known(`conflicts.choice.${choice}`),
    field: (field: string) => known(`conflicts.field.${field}`) ?? t('conflicts.field.unknown'),
  };
}

/** `money` writes an amount in the currency of the entry's inventory. */
export type Texts = ReturnType<typeof useHistoryTexts> & {
  money: (value: number) => string;
};

const amount = (value: number) => String(Number(value.toFixed(2)));
const signed = (value: number, write: (value: number) => string) =>
  value > 0 ? `+${write(value)}` : write(value);

/** A value as words. `field`, when it is known, says how to read it. An ID is never shown. */
export function valueText(texts: Texts, value: SideValue | null, field?: string): string {
  const t: TFunction = texts.t;
  if (!value) return '—';
  // The backend puts a record's name in place of its ID where it knows one.
  if (value.kind === 'text' && ID_TEXT.test(value.value ?? ''))
    return t('conflicts.history.otherRecord');
  switch (value.kind) {
    case 'hidden':
      return t('conflicts.history.hidden');
    case 'number':
      if (value.value === null) return '—';
      if (field && DATE_FIELDS.includes(field)) {
        return formatDate(new Date(value.value), texts.dateFormat);
      }
      if (field === 'isExpirable') {
        return t(value.value ? 'conflicts.history.yes' : 'conflicts.history.no');
      }
      return field && MONEY_FIELDS.includes(field)
        ? texts.money(value.value)
        : amount(value.value);
    case 'text':
      if (!value.value) return t('conflicts.history.none');
      if ((field && DATE_FIELDS.includes(field)) || (!field && DATE_TEXT.test(value.value))) {
        return formatDate(value.value, texts.dateFormat);
      }
      if (field === 'role') return texts.known(`conflicts.role.${value.value}`) ?? value.value;
      return value.value;
    case 'lines': {
      const lines = value.lines.map(
        (line) =>
          `${line.productName} × ${line.quantity} @ ${texts.money(line.unitPrice ?? 0)}`,
      );
      if (value.discount) {
        lines.push(
          t('conflicts.history.discount', {
            value: texts.money(value.discount),
          }),
        );
      }
      return lines.join(', ') || t('conflicts.history.none');
    }
  }
}

/** The log keeps only the change of a count or a correction, so a side of one is a difference. */
export function sideText(
  texts: Texts,
  entry: Pick<HistoryEntryData, 'type' | 'field'>,
  { value, field, deleted }: HistoryEntryData['sides'][number],
  /** A shortage with no linked sale: its units were not sold. A side that deleted never sold them. */
  noSale = false,
): string {
  const { type } = entry;
  if (value?.kind === 'number' && value.value !== null) {
    switch (type) {
      case 'count_correction':
        return texts.t('conflicts.history.stockChange', {
          value: signed(value.value, amount),
        });
      case 'paid_correction':
        return texts.t('conflicts.history.paidChange', {
          value: signed(value.value, texts.money),
        });
      case 'shortage':
        return texts.t(
          noSale || deleted ? 'conflicts.history.unitsTaken' : 'conflicts.history.unitsSold',
          { value: amount(value.value) },
        );
      case 'payment_range':
        return texts.t('conflicts.history.amountPaid', {
          value: texts.money(value.value),
        });
    }
  }
  // An edit of a deleted record may have changed a date, which is stored as a number too.
  const date =
    !field && type === 'edit_delete' && value?.kind === 'number' && (value.value ?? 0) > 1e11;
  const words = valueText(texts, value, date ? 'date' : (field ?? undefined));
  // The header names the entry's field. A side of another one says which it is.
  return field && field !== entry.field ? `${texts.field(field)}: ${words}` : words;
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex min-w-0 flex-col gap-2">
      <h3 className="font-semibold">{title}</h3>
      {children}
    </section>
  );
}

function Sides({ entry, texts }: { entry: HistoryEntryData; texts: Texts }) {
  const { t } = texts;
  return (
    <ul className="grid gap-3 md:grid-cols-2">
      {entry.sides.map((side, index) => {
        const differs = side.differs.some((part) => part !== 'deleted');
        const mark = (
          <>
            <CircleAlert aria-hidden="true" className="me-1 inline size-4" />
            <span className="sr-only">{`${t('conflicts.history.different')}: `}</span>
          </>
        );
        return (
          <li key={side.key} className="min-w-0 rounded-md border p-3">
            <h4 className="font-medium">
              {t('conflicts.history.side', { number: index + 1 })}
            </h4>
            <p className="text-sm text-muted-foreground">{texts.maker(side)}</p>
            {side.value && (
              <p className={differs ? 'font-bold' : undefined}>
                {differs && mark}
                {sideText(texts, entry, side)}
              </p>
            )}
            {side.deleted && (
              <p className={side.differs.includes('deleted') ? 'font-bold' : 'font-medium'}>
                {side.differs.includes('deleted') && mark}
                {t('conflicts.history.deletedIt')}
              </p>
            )}
            {side.applied && <p className="text-sm">{t('conflicts.history.wasApplied')}</p>}
          </li>
        );
      })}
    </ul>
  );
}

export function figureText(texts: Texts, entry: HistoryEntryData, { field, value }: Figure): string {
  // A chosen side is named by its key, which means nothing to a person.
  if (field === 'side') {
    const side =
      value.kind === 'text' ? entry.sides.find((one) => one.key === value.value) : undefined;
    if (!side) return '—';
    const shown = side.deleted
      ? texts.t('conflicts.history.deletedIt')
      : sideText(texts, entry, side);
    return `${shown} (${texts.maker(side)})`;
  }
  return valueText(texts, value, field);
}

export function changeText(texts: Texts, { field, before, after }: FigureChange): string {
  const label = texts.field(field);
  // A password, and a record that nothing names, say only that they changed.
  const unnamed = [before, after].some(
    (value) => value?.kind === 'text' && ID_TEXT.test(value.value ?? ''),
  );
  if (unnamed || field === 'password') {
    return texts.t('conflicts.history.fieldChanged', { field: label });
  }
  // The lines read the same, so only the batch of some units changed.
  if (field === 'items' && before && JSON.stringify(before) === JSON.stringify(after)) {
    return texts.t('conflicts.history.batchMoved');
  }
  // In words, because an arrow points the wrong way in right-to-left text.
  return texts.t('conflicts.history.fromTo', {
    field: label,
    before: valueText(texts, before, field),
    after: valueText(texts, after, field),
    interpolation: { escapeValue: false },
  });
}

function Changes({ entry, texts }: { entry: HistoryEntryData; texts: Texts }) {
  const { t } = texts;
  // A deleted record's links went with it; that is not a changed link.
  const shown = entry.changes.filter(
    (change) => !change.field.endsWith('Id') || (change.before && change.after),
  );
  return (
    <>
      <ul className="flex flex-col gap-2">
        {shown.map((change, index) => (
          <li key={index}>
            <p className="text-sm text-muted-foreground">
              {`${texts.known(`conflicts.record.${change.recordType}`) ?? t('conflicts.record.other')}: ${recordTitle(change.recordType, change.recordId, change.title)}`}
            </p>
            <p>{changeText(texts, change)}</p>
          </li>
        ))}
      </ul>
      {entry.deletes.map((one) => (
        <p key={one.recordType}>
          {t(
            texts.known(`conflicts.history.deleted.${one.recordType}`) === null
              ? 'conflicts.history.deleted.other'
              : `conflicts.history.deleted.${one.recordType}`,
            { number: one.count },
          )}
        </p>
      ))}
      {entry.cut > 0 && <p>{t('conflicts.history.cut', { count: entry.cut })}</p>}
    </>
  );
}

export function Entry({ entry }: { entry: HistoryEntryData }) {
  const shared = useHistoryTexts();
  const { t } = shared;
  const deviceCurrency = useDeviceCurrency();
  const currency = entry.currency ?? deviceCurrency;
  const texts: Texts = {
    ...shared,
    money: (value) => formatAmount(value, currency, t),
  };
  const closed = entry.source === 'closed_by_itself';
  const choice = texts.choice(entry.choice);

  return (
    <article className="flex min-w-0 flex-col gap-4 rounded-lg border bg-white p-4 break-words [overflow-wrap:anywhere]">
      <header>
        <h2 className="text-lg font-semibold">{texts.type(entry.type)}</h2>
        {entry.title && <p>{entry.title}</p>}
        {entry.field && (
          <p>
            {t('conflicts.history.concerns', {
              field: texts.field(entry.field),
            })}
          </p>
        )}
        {entry.inventoryName && (
          <p className="text-sm text-muted-foreground">{entry.inventoryName}</p>
        )}
        {closed ? (
          <>
            <p className="font-medium">{t('conflicts.history.closedByItself')}</p>
            {entry.reason && <p>{t(`conflicts.history.reason.${entry.reason}`)}</p>}
            <p className="text-sm">{texts.maker(entry)}</p>
          </>
        ) : (
          <p className="text-sm">{`${t('conflicts.history.decidedBy')}: ${texts.maker(entry)}`}</p>
        )}
        {!entry.used && <p className="font-medium">{t('conflicts.history.notUsed')}</p>}
        {entry.alsoBy.length > 0 && (
          <div className="text-sm">
            <p>{t('conflicts.history.alsoBy')}</p>
            {entry.alsoBy.map((other, index) => (
              <p key={index}>{texts.maker(other)}</p>
            ))}
          </div>
        )}
      </header>
      {entry.sides.length > 0 && (
        <Section title={t('conflicts.history.originals')}>
          <Sides entry={entry} texts={texts} />
        </Section>
      )}
      {!closed && (
        <Section title={t('conflicts.history.decided')}>
          {choice && <p className="font-medium">{choice}</p>}
          {entry.values.map((figure, index) => (
            <p
              key={index}
            >{`${texts.field(figure.field)}: ${figureText(texts, entry, figure)}`}</p>
          ))}
        </Section>
      )}
      {(entry.changes.length > 0 || entry.deletes.length > 0 || entry.cut > 0) && (
        <Section title={t('conflicts.history.changed')}>
          <Changes entry={entry} texts={texts} />
        </Section>
      )}
    </article>
  );
}

/** One history entry, read only (spec 012, FR-050 and FR-051). `entryId` may be a conflict's ID. */
export function HistoryEntry({ userId, entryId }: { userId: string; entryId: string }) {
  const { t } = useTranslation();
  const { data: entry } = useQuery({
    queryKey: conflictKeys.entry(userId, entryId),
    queryFn: () => getConflictHistory(userId, entryId),
  });
  if (entry === undefined) return null;
  if (entry === null) return <p>{t('conflicts.history.notFound')}</p>;
  return <Entry entry={entry} />;
}
