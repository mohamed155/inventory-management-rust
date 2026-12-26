import { useState } from 'react';
import { withDetails } from '@/components/conflicts/texts.ts';
import { NumberField } from './fields.tsx';
import { type ChoiceFormProps, useReport } from './types.ts';

/** The real count of a batch, or the paid amount there is to be. */
export function NumberForm({ option, texts, onChange, kind }: ChoiceFormProps & { kind: 'count' | 'amount' }) {
  const { t } = texts;
  const [number, setNumber] = useState(Number.NaN);
  const valid = Number.isFinite(number) && number >= 0 && (kind === 'amount' || Number.isInteger(number));
  useReport(
    !valid ? null : kind === 'count' ? { kind, count: number } : { kind, amount: number },
    onChange,
  );
  const now = option.options[0]?.amount;
  return (
    <div className="flex min-w-0 flex-col gap-2">
      {now !== null && now !== undefined && (
        <p>{t('conflicts.dialog.currently', { value: kind === 'amount' ? texts.money(now) : String(now) })}</p>
      )}
      <NumberField
        label={t(kind === 'count' ? 'conflicts.dialog.realCount' : 'conflicts.dialog.paidAmount')}
        value={number}
        onChange={setNumber}
      />
      {Number.isFinite(number) && !valid && <p role="alert">{t('conflicts.dialog.invalidNumber')}</p>}
    </div>
  );
}

/** Checking a decision again; for a shortage, the real count of each batch it touched (FR-047a). */
export function ConfirmForm({ option, texts, onChange }: ChoiceFormProps) {
  const { t } = texts;
  const [counts, setCounts] = useState<Record<string, number>>({});
  const complete = option.options.every(({ id }) => {
    const count = counts[id];
    return count !== undefined && Number.isInteger(count) && count >= 0;
  });
  useReport(complete ? { kind: 'confirm', counts } : null, onChange);
  if (option.options.length === 0) return null;
  return (
    <div className="flex min-w-0 flex-col gap-2">
      {option.options.map((batch, index) => (
        <NumberField
          key={batch.id}
          label={withDetails(
            texts,
            t('conflicts.dialog.countOf', {
              number: index + 1,
              title: batch.title,
              stock: batch.amount ?? 0,
            }),
            batch,
          )}
          value={counts[batch.id] ?? Number.NaN}
          onChange={(count) => setCounts((all) => ({ ...all, [batch.id]: count }))}
        />
      ))}
    </div>
  );
}
