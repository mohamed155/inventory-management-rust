import { useState } from 'react';
import { SelectField } from './fields.tsx';
import { type ChoiceFormProps, useReport } from './types.ts';
import { recordTitle } from '@/components/conflicts/type-labels.ts';

/** The inventory that comes back (`swap`), or who takes the records (`move`). */
export function TargetForm({ option, texts, onChange, kind }: ChoiceFormProps & { kind: 'swap' | 'move' }) {
  const { t } = texts;
  const [id, setId] = useState('');
  useReport(
    !id ? null : kind === 'swap' ? { kind, inventory: id } : { kind, to: id },
    onChange,
  );
  return (
    <SelectField
      label={t(kind === 'swap' ? 'conflicts.field.inventory' : 'conflicts.field.to')}
      value={id}
      placeholder={t('conflicts.dialog.select')}
      // An inventory that no change named has no name to show.
      options={option.options.map((one) => [one.id, recordTitle(one.recordType, one.id, one.title) || t('conflicts.page.deletedInventory')])}
      onChange={setId}
    />
  );
}
