import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { sideText } from '@/components/conflicts/history-entry.tsx';
import DatePicker from '@/components/date-picker.tsx';
import { Input } from '@/components/ui/input.tsx';
import {
  type ConflictData,
  listConflictCustomers,
  listConflictProviders,
} from '@/services/conflicts.ts';
import { CheckRow, NumberField, RadioRow, SelectField } from './fields.tsx';
import { type ChoiceFormProps, findSide, saleOrPurchase, sideName, useReport } from './types.ts';

const MONEY = ['unitPrice', 'discount'];
const DATES = ['date', 'payDueDate', 'productionDate', 'expirationDate'];
const OPTIONAL = ['description', 'phone', 'address', 'productionDate', 'expirationDate'];
const CURRENCIES = ['EGP', 'USD', 'EUR', 'SAR', 'AED', 'GBP'];
const OWN = 'own';

/** An inventory's name is saved without the spaces around it, and never blank. */
const isInventoryName = (conflict: ConflictData, field: string) =>
  field === 'name' && conflict.records.some((one) => one.recordType === 'Inventory');

/** The date a figure of a record holds now, stored as text or as milliseconds. */
function dateOf(record: ConflictData['records'][number] | undefined, field: string) {
  const value = record?.figures.find((one) => one.field === field)?.value;
  const stored = value?.kind === 'text' || value?.kind === 'number' ? value.value : null;
  return stored === null ? null : new Date(stored);
}

/**
 * The message the normal forms would show for this new value of `field`, as a translation key, or
 * null. `entered` is null for a field left empty.
 */
function refusalOf(conflict: ConflictData, field: string, entered: string | number | null) {
  if (field === 'password') {
    return String(entered).length < 8 ? 'Password must be at least 8 characters' : null;
  }
  if (isInventoryName(conflict, field)) return entered ? null : 'Inventory Name is required';
  if (field === 'discount') return Number(entered) < 0 ? 'Discount cannot be negative' : null;
  if (!DATES.includes(field)) return null;
  const date = entered === null ? null : new Date(entered);
  if (field === 'date' || field === 'payDueDate') {
    const record = saleOrPurchase(conflict);
    const made = field === 'date' ? date : dateOf(record, 'date');
    const due = field === 'payDueDate' ? date : dateOf(record, 'payDueDate');
    return made && due && due < made
      ? 'Payment due date cannot be before the transaction date'
      : null;
  }
  const batch = conflict.records.find((one) => one.recordType === 'ProductBatch');
  const stored = {
    productionDate: dateOf(batch, 'productionDate'),
    expirationDate: dateOf(batch, 'expirationDate'),
  };
  // Only a batch of a product that expires has dates.
  if (!stored.productionDate && !stored.expirationDate) return null;
  const production = field === 'productionDate';
  if (!date) return production ? 'Production Date is required' : 'Expiration Date is required';
  const productionDate = production ? date : stored.productionDate;
  const expirationDate = production ? stored.expirationDate : date;
  return productionDate && expirationDate && expirationDate <= productionDate
    ? 'Expiration date can not be before production date'
    : null;
}

/**
 * Why a side's value cannot be kept. Only its dates are judged: they must still be in order with the
 * other date as it is now.
 */
function keptRefusal(conflict: ConflictData, field: string, key: string) {
  const value = findSide(conflict, key)?.side.value;
  if (!DATES.includes(field) || (value?.kind !== 'text' && value?.kind !== 'number')) return null;
  return refusalOf(conflict, field, value.value);
}

/** A field: one side's value, or a new one. A password is never shown (FR-024). */
export function ValueForm(props: ChoiceFormProps) {
  const { conflict, option, texts, onChange } = props;
  const { t } = texts;
  const name = useId();
  // A dispute has no field of its own; it is about the original's.
  const field =
    conflict.field ??
    conflict.previous?.field ??
    conflict.previous?.sides.find((side) => side.field)?.field ??
    '';
  const password = field === 'password';
  const [chosen, setChosen] = useState('');
  const [text, setText] = useState('');
  const [number, setNumber] = useState(Number.NaN);
  const [day, setDay] = useState<Date>();
  const [none, setNone] = useState(false);

  const party = field === 'customerId' ? 'customers' : field === 'providerId' ? 'providers' : null;
  const inventoryId = conflict.inventoryId ?? '';
  const { data: parties } = useQuery({
    queryKey: ['conflicts', 'parties', party, inventoryId],
    queryFn: () =>
      party === 'customers' ? listConflictCustomers(inventoryId) : listConflictProviders(inventoryId),
    enabled: chosen === OWN && party !== null,
  });

  const own = () => {
    if (password) return text ? { value: null, password: text } : null;
    if (none) return { value: null, password: null };
    if (MONEY.includes(field)) return Number.isFinite(number) ? { value: number, password: null } : null;
    if (field === 'isExpirable') return text ? { value: text === 'yes', password: null } : null;
    if (DATES.includes(field))
      return day ? { value: day.toISOString(), password: null } : null;
    if (!text) return null;
    return { value: isInventoryName(conflict, field) ? text.trim() : text, password: null };
  };
  const typed = chosen === OWN ? own() : null;
  const refusal = typed && refusalOf(
    conflict,
    field,
    // Only `isExpirable` is a yes or no, and it has no rule here.
    password ? typed.password : typeof typed.value === 'boolean' ? null : typed.value,
  );
  const entered = refusal ? null : typed;
  useReport(
    chosen === ''
      ? null
      : chosen === OWN
        ? entered && { kind: 'value', side: null, ...entered }
        : keptRefusal(conflict, field, chosen)
          ? null
          : { kind: 'value', side: chosen, value: null, password: null },
    onChange,
  );

  const label = t(password ? 'conflicts.dialog.newPassword' : 'conflicts.dialog.newValue');
  const select = (placeholderOptions: [string, string][]) => (
    <SelectField
      label={label}
      value={text}
      placeholder={t('conflicts.dialog.select')}
      options={placeholderOptions}
      onChange={setText}
    />
  );
  let input;
  if (MONEY.includes(field)) input = <NumberField label={label} value={number} onChange={setNumber} />;
  else if (field === 'isExpirable') {
    input = select([
      ['yes', t('conflicts.history.yes')],
      ['no', t('conflicts.history.no')],
    ]);
  } else if (field === 'role') {
    input = select(['admin', 'assistant'].map((role) => [role, t(`conflicts.role.${role}`)]));
  } else if (field === 'currency') input = select(CURRENCIES.map((code) => [code, code]));
  else if (party) input = select(parties ?? []);
  else if (DATES.includes(field)) {
    input = (
      // A label element would replace the button's name, which is the chosen date.
      <fieldset aria-label={label} className="flex min-w-0 flex-col gap-1 text-sm">
        <span aria-hidden="true">{label}</span>
        <DatePicker value={day} onChange={setDay} />
      </fieldset>
    );
  } else {
    input = (
      <label className="flex min-w-0 flex-col gap-1 text-sm">
        {label}
        <Input
          type={password ? 'password' : 'text'}
          autoComplete={password ? 'new-password' : 'off'}
          value={text}
          onChange={(event) => setText(event.target.value)}
        />
      </label>
    );
  }

  return (
    <div className="flex min-w-0 flex-col gap-2">
      {option.options.map(({ id }) => {
        const found = findSide(conflict, id);
        const refused = keptRefusal(conflict, field, id);
        const reasonId = `${name}-${id}`;
        return (
          <div key={id} className="flex min-w-0 flex-col">
            <RadioRow
              name={name}
              checked={chosen === id}
              disabled={!!refused}
              describedBy={refused ? reasonId : undefined}
              onSelect={() => setChosen(id)}
            >
              {password || !found?.side.value
                ? t('conflicts.dialog.keepFrom', { side: sideName(props, id) })
                : `${sideText(texts, found.about, found.side)} (${sideName(props, id)})`}
            </RadioRow>
            {refused && (
              <p id={reasonId} className="text-sm">
                {t(refused)}
              </p>
            )}
          </div>
        );
      })}
      <RadioRow name={name} checked={chosen === OWN} onSelect={() => setChosen(OWN)}>
        {t(password ? 'conflicts.dialog.setPassword' : 'conflicts.dialog.enterAnother')}
      </RadioRow>
      {chosen === OWN && (
        <>
          {!none && input}
          {OPTIONAL.includes(field) && (
            <CheckRow checked={none} onToggle={setNone}>
              {t('conflicts.dialog.leaveEmpty')}
            </CheckRow>
          )}
          {refusal && <p role="alert">{t(refusal)}</p>}
        </>
      )}
    </div>
  );
}
