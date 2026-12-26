import { useState } from 'react';
import { withDetails } from '@/components/conflicts/texts.ts';
import { CheckRow } from './fields.tsx';
import { type ChoiceFormProps, useReport } from './types.ts';

/** The payments or corrections to remove. */
export function PaymentsForm({ option, texts, onChange }: ChoiceFormProps) {
  const [payments, setPayments] = useState<string[]>([]);
  useReport(payments.length ? { kind: 'remove', payments } : null, onChange);
  return (
    <div className="flex min-w-0 flex-col gap-2">
      {option.options.map((one) => (
        <CheckRow
          key={one.id}
          checked={payments.includes(one.id)}
          onToggle={(on) =>
            setPayments(on ? [...payments, one.id] : payments.filter((id) => id !== one.id))
          }
        >
          {withDetails(
            texts,
            [texts.money(one.amount ?? 0), one.title]
              .filter(Boolean)
              .join(' · '),
            one,
          )}
        </CheckRow>
      ))}
    </div>
  );
}
