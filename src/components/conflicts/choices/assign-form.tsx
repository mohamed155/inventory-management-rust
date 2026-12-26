import { useId, useState } from 'react';
import { Input } from '@/components/ui/input.tsx';
import { RadioRow } from './fields.tsx';
import { type ChoiceFormProps, useReport } from './types.ts';

/** Who keeps a duplicate phone or username, and what the others get. */
export function AssignForm({ conflict, option, texts, onChange }: ChoiceFormProps) {
  const { t } = texts;
  const name = useId();
  // A dispute has the type of what was decided about.
  const type =
    conflict.type === 'resolution' ? conflict.previous?.type : conflict.type;
  const phone = type === 'duplicate_phone';
  const [keeper, setKeeper] = useState('');
  const [values, setValues] = useState<Record<string, string>>({});
  const others = option.options.filter((one) => one.id !== keeper);
  // A user must have a username; a phone may be left empty.
  const complete = keeper && (phone || others.every((one) => values[one.id]?.trim()));
  useReport(
    complete
      ? {
          kind: 'assign',
          keeper,
          others: Object.fromEntries(others.map((one) => [one.id, values[one.id]?.trim() || null])),
        }
      : null,
    onChange,
  );
  return (
    <div className="flex min-w-0 flex-col gap-2">
      {option.options.map((one) => (
        <RadioRow key={one.id} name={name} checked={keeper === one.id} onSelect={() => setKeeper(one.id)}>
          {t('conflicts.dialog.keeps', { title: one.title })}
        </RadioRow>
      ))}
      {keeper &&
        others.map((one) => (
          <label key={one.id} className="flex min-w-0 flex-col gap-1 text-sm">
            {t(phone ? 'conflicts.dialog.otherPhone' : 'conflicts.dialog.otherUsername', {
              title: one.title,
            })}
            <Input
              type="text"
              inputMode={phone ? 'tel' : 'text'}
              autoComplete="off"
              value={values[one.id] ?? ''}
              onChange={(event) => setValues({ ...values, [one.id]: event.target.value })}
            />
          </label>
        ))}
    </div>
  );
}
