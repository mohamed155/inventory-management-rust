import { useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import type { Texts } from '@/components/conflicts/texts.ts';
import type { ConflictChoice } from '@/lib/backend.ts';
import { formatDate } from '@/lib/format-date.ts';
import type { ProblemData } from '@/services/conflicts.ts';
import { getPurchasePayments, getSalePayments } from '@/services/ledger.ts';
import { MissingUnits } from './cover-form.tsx';
import { CheckRow, RadioRow } from './fields.tsx';

export type Also = Required<
  NonNullable<Extract<ConflictChoice, { kind: 'cover' }>['also']>
>;
export const noAnswers: Also = { money: {}, cover: [] };

function Money({
  problem,
  texts,
  also,
  onChange,
}: {
  problem: ProblemData;
  texts: Texts;
  also: Also;
  onChange: (also: Also) => void;
}) {
  const { t } = texts;
  const name = useId();
  const id = problem.recordId;
  const answer = also.money[id];
  const { data: payments } = useQuery({
    queryKey: ['conflicts', 'payments', problem.recordType, id],
    queryFn: () =>
      problem.recordType === 'Sale'
        ? getSalePayments(id)
        : getPurchasePayments(id),
  });
  const set = (value: 'returned' | string[] | undefined) => {
    const { [id]: _, ...money } = also.money;
    onChange({
      ...also,
      money: value === undefined ? money : { ...money, [id]: value },
    });
  };
  const removed = Array.isArray(answer) ? answer : [];
  const removable =
    payments?.filter((one) => one.amount > 0 && !one.removed) ?? [];
  return (
    <fieldset className="flex min-w-0 flex-col gap-2">
      <legend className="font-medium">
        {t('conflicts.dialog.extraMoney', {
          title: problem.title,
          amount: texts.money(problem.amount ?? 0),
        })}
      </legend>
      <RadioRow
        name={name}
        checked={answer === 'returned'}
        onSelect={() => set('returned')}
      >
        {t('conflicts.dialog.moneyReturned')}
      </RadioRow>
      {removable.length > 0 && (
        <RadioRow
          name={name}
          checked={Array.isArray(answer)}
          onSelect={() => set([])}
        >
          {t('conflicts.dialog.moneyRemoved')}
        </RadioRow>
      )}
      {Array.isArray(answer) &&
        removable.map((payment) => (
          <CheckRow
            key={payment.id}
            checked={removed.includes(payment.id)}
            onToggle={(on) =>
              set(
                on
                  ? [...removed, payment.id]
                  : removed.filter((one) => one !== payment.id),
              )
            }
          >
            {[
              texts.money(payment.amount),
              payment.userName,
              formatDate(payment.createdAt, texts.dateFormat),
            ]
              .filter(Boolean)
              .join(' · ')}
          </CheckRow>
        ))}
    </fieldset>
  );
}

/**
 * Answers to the problems a choice causes (FR-026).
 */
export function AlsoForm({
  problems,
  also,
  texts,
  onChange,
}: {
  problems: ProblemData[];
  also: Also;
  texts: Texts;
  onChange: (also: Also) => void;
}) {
  return problems.map((problem) =>
    problem.code === 'EXTRA_MONEY' ? (
      <Money
        key={`money:${problem.recordId}`}
        {...{ problem, also, texts, onChange }}
      />
    ) : (
      <MissingUnits
        key={`units:${problem.recordId}`}
        {...{ problem, texts }}
        cover={also.cover}
        onChange={(cover) => onChange({ ...also, cover })}
      />
    ),
  );
}
