import { type ReactNode, useId, useRef } from 'react';
import { useTranslation } from 'react-i18next';
import { ArithmeticInput } from '@/components/ui/arithmetic-input.tsx';

const ROW = 'flex min-w-0 items-start gap-2 break-words [overflow-wrap:anywhere] pointer-coarse:min-h-11';

export function RadioRow({
  name,
  checked,
  disabled,
  describedBy,
  onSelect,
  children,
}: {
  name: string;
  checked: boolean;
  disabled?: boolean;
  describedBy?: string;
  onSelect: () => void;
  children: ReactNode;
}) {
  return (
    <label className={ROW}>
      <input
        type="radio"
        name={name}
        checked={checked}
        disabled={disabled}
        aria-describedby={describedBy}
        onChange={onSelect}
        className="mt-1 size-4 shrink-0"
      />
      <span className="min-w-0">{children}</span>
    </label>
  );
}

export function CheckRow({
  checked,
  onToggle,
  children,
}: {
  checked: boolean;
  onToggle: (checked: boolean) => void;
  children: ReactNode;
}) {
  return (
    <label className={ROW}>
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onToggle(event.target.checked)}
        className="mt-1 size-4 shrink-0"
      />
      <span className="min-w-0">{children}</span>
    </label>
  );
}

/** A number entered with the calculator input (FR-005). `NaN` while nothing valid is entered. */
export function NumberField({
  label,
  value,
  onChange,
}: {
  label: string;
  value: number;
  onChange: (value: number) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  // The calculator reads an empty field as 0, which here would be an answer nobody gave.
  const empty = useRef(false);
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <label htmlFor={id} className="text-sm">
        {label}
      </label>
      <ArithmeticInput
        id={id}
        value={value}
        onInput={(event) => {
          empty.current = event.currentTarget.value.trim() === '';
        }}
        onChange={(next) => {
          const cleared = empty.current;
          empty.current = false;
          onChange(cleared ? Number.NaN : next);
        }}
      />
      {/* The calculator leaves a zero blank once it loses focus. */}
      {value === 0 && <p className="text-sm">{t('conflicts.dialog.entered', { value: 0 })}</p>}
    </div>
  );
}

export function SelectField({
  label,
  value,
  placeholder,
  options,
  onChange,
}: {
  label: string;
  value: string;
  placeholder: string;
  options: [value: string, text: string][];
  onChange: (value: string) => void;
}) {
  return (
    <label className="flex min-w-0 flex-col gap-1 text-sm">
      {label}
      <select
        aria-label={label}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="border-input h-9 w-full min-w-0 rounded-md border bg-white px-3 pointer-coarse:min-h-11"
      >
        <option value="" disabled>
          {placeholder}
        </option>
        {options.map(([optionValue, text]) => (
          <option key={optionValue} value={optionValue}>
            {text}
          </option>
        ))}
      </select>
    </label>
  );
}
