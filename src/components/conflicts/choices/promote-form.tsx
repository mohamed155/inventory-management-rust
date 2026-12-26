import { useState } from 'react';
import { SelectField } from './fields.tsx';
import { type ChoiceFormProps, useReport } from './types.ts';

/** The new admin, and the admin whose held change then applies. */
export function PromoteForm({ option, texts, onChange }: ChoiceFormProps) {
  const { t } = texts;
  const [admin, setAdmin] = useState('');
  const [user, setUser] = useState('');
  useReport(admin && user ? { kind: 'promote', admin, user } : null, onChange);
  const of = (recordType: string): [string, string][] =>
    option.options.filter((one) => one.recordType === recordType).map((one) => [one.id, one.title]);
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <SelectField
        label={t('conflicts.field.admin')}
        value={admin}
        placeholder={t('conflicts.dialog.select')}
        options={of('User')}
        onChange={setAdmin}
      />
      <SelectField
        label={t('conflicts.dialog.heldUser')}
        value={user}
        placeholder={t('conflicts.dialog.select')}
        options={of('HeldUser')}
        onChange={setUser}
      />
    </div>
  );
}
