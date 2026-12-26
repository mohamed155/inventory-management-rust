import { CircleAlert } from 'lucide-react';
import { sideText, valueText } from '@/components/conflicts/history-entry.tsx';
import { recordTitle } from '@/components/conflicts/type-labels.ts';
import type { Texts } from '@/components/conflicts/texts.ts';
import { type ConflictData, shortageCause } from '@/services/conflicts.ts';
import type { ReactNode } from 'react';

/** A part of a side. One that differs has an icon, bold text and a spoken label. */
export function Part({ differs, texts, children }: { differs: boolean; texts: Texts; children: ReactNode }) {
  return (
    <div className={differs ? 'font-bold' : undefined}>
      {differs && (
        <>
          <CircleAlert aria-hidden="true" className="me-1 inline size-4" />
          <span className="sr-only">{`${texts.t('conflicts.history.different')}: `}</span>
        </>
      )}
      {children}
    </div>
  );
}

/** Every side, two columns from `md`. A side is named by its user, device and time (FR-004, FR-021). */
export function ConflictSides({ conflict, texts }: { conflict: ConflictData; texts: Texts }) {
  const { t } = texts;
  const noSale = shortageCause(conflict) !== null;
  return (
    <section aria-label={t('conflicts.history.originals')} className="flex min-w-0 flex-col gap-2">
      <h3 className="font-semibold">{t('conflicts.history.originals')}</h3>
      <ul className="grid gap-3 md:grid-cols-2">
        {conflict.sides.map((side, index) => {
          return (
            <li key={side.key} className="min-w-0 rounded-md border p-3">
              <h4 className="font-medium">{t('conflicts.history.side', { number: index + 1 })}</h4>
              <p className="text-sm text-muted-foreground">{texts.maker(side)}</p>
              {side.value && (
                <Part differs={side.differs.some((part) => part !== 'deleted')} texts={texts}>
                  {sideText(texts, conflict, side, noSale)}
                </Part>
              )}
              {side.deleted && (
                <div className="font-medium">
                  <Part differs={side.differs.includes('deleted')} texts={texts}>
                    {t('conflicts.history.deletedIt')}
                  </Part>
                </div>
              )}
              {side.applied && <p className="text-sm font-medium">{t('conflicts.dialog.appliesNow')}</p>}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** The records as they are now. */
export function CurrentRecords({ conflict, texts }: { conflict: ConflictData; texts: Texts }) {
  const { t } = texts;
  if (conflict.records.length === 0) return null;
  return (
    <section aria-label={t('conflicts.dialog.now')} className="flex min-w-0 flex-col gap-2">
      <h3 className="font-semibold">{t('conflicts.dialog.now')}</h3>
      <ul className="flex flex-col gap-2">
        {conflict.records.map((record) => (
          <li key={`${record.recordType}:${record.recordId}`}>
            <p className="text-sm text-muted-foreground">
              {`${texts.known(`conflicts.record.${record.recordType}`) ?? t('conflicts.record.other')}: ${recordTitle(record.recordType, record.recordId, record.title)}`}
            </p>
            {record.figures.map(({ field, value }) => (
              <p key={field}>{`${texts.field(field)}: ${valueText(texts, value, field)}`}</p>
            ))}
          </li>
        ))}
      </ul>
    </section>
  );
}
