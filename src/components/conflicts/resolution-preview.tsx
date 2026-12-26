import { type Ref } from 'react';
import { changeText } from '@/components/conflicts/history-entry.tsx';
import { recordTitle } from '@/components/conflicts/type-labels.ts';
import type { Texts } from '@/components/conflicts/texts.ts';
import type { PreviewData } from '@/services/conflicts.ts';

/** The records deleted and the paid amount that goes with them, also used by the confirmation. */
export function losses(texts: Texts, preview: PreviewData): string[] {
  const lines = preview.deletes.map(({ recordType, count }) => {
    const key = `conflicts.history.deleted.${recordType}`;
    return texts.t(texts.known(key) === null ? 'conflicts.history.deleted.other' : key, { number: count });
  });
  if (preview.removedPayments) {
    lines.push(texts.t('conflicts.dialog.removedPayments', { amount: texts.money(preview.removedPayments) }));
  }
  return lines;
}

/** What saving would change (FR-023). Focused and announced when it appears. */
export function ResolutionPreviewSection({
  preview,
  texts,
  ref,
}: {
  preview: PreviewData;
  texts: Texts;
  ref?: Ref<HTMLElement>;
}) {
  const { t } = texts;
  const gone = losses(texts, preview);
  return (
    <section
      ref={ref}
      tabIndex={-1}
      aria-live="polite"
      aria-label={t('conflicts.dialog.preview')}
      className="flex min-w-0 flex-col gap-2 rounded-md border-2 p-3"
    >
      <h3 className="font-semibold">{t('conflicts.dialog.preview')}</h3>
      {preview.changes.length === 0 && gone.length === 0 && preview.problems.length === 0 && (
        <p>{t('conflicts.dialog.noChanges')}</p>
      )}
      <ul className="flex flex-col gap-2">
        {preview.changes.map((change, index) => (
          <li key={index}>
            <p className="text-sm text-muted-foreground">
              {`${texts.known(`conflicts.record.${change.recordType}`) ?? t('conflicts.record.other')}: ${recordTitle(change.recordType, change.recordId, change.title)}`}
            </p>
            <p>{changeText(texts, change)}</p>
          </li>
        ))}
      </ul>
      {gone.map((line) => (
        <p key={line} className="font-medium">
          {line}
        </p>
      ))}
      {preview.problems.map((problem) => (
        <p key={`${problem.code}:${problem.recordId}`} className="font-medium">
          {t(`conflicts.dialog.problem.${problem.code}`, {
            title: problem.title,
            amount:
              problem.code === 'EXTRA_MONEY' ? texts.money(problem.amount ?? 0) : String(problem.amount ?? 0),
          })}
        </p>
      ))}
    </section>
  );
}
