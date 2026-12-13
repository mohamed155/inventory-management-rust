import type * as React from 'react';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button.tsx';
import { Input } from './input.tsx';
import { parseArithmetic } from '@/lib/arithmetic.ts';

interface ArithmeticInputProps
  extends Omit<React.ComponentProps<'input'>, 'value' | 'onChange' | 'type'> {
  value: number;
  onChange: (value: number) => void;
}

const displayValue = (value: number) =>
  !Number.isFinite(value) || value === 0 ? '' : String(value);

const isCoarsePointer = () =>
  typeof window.matchMedia === 'function' &&
  window.matchMedia('(pointer: coarse)').matches;

const operators = [
  { text: '+', label: 'number.operators.add' },
  { text: '−', label: 'number.operators.subtract' },
  { text: '×', label: 'number.operators.multiply' },
  { text: '÷', label: 'number.operators.divide' },
  { text: '(', label: 'number.operators.openParenthesis' },
  { text: ')', label: 'number.operators.closeParenthesis' },
] as const;

function ArithmeticInput({ value, onChange, onBlur, ...props }: ArithmeticInputProps) {
  const { t } = useTranslation();
  const inputRef = useRef<HTMLInputElement>(null);
  const focused = useRef(false);
  const lastReportedValue = useRef(value);
  const pendingCursor = useRef<number | null>(null);
  const [display, setDisplay] = useState(() => displayValue(value));
  const [coarsePointer, setCoarsePointer] = useState(isCoarsePointer);

  useEffect(() => {
    const query = window.matchMedia?.('(pointer: coarse)');
    if (!query) return;
    const update = () => setCoarsePointer(query.matches);
    query.addEventListener?.('change', update);
    query.addListener?.(update);
    return () => {
      query.removeEventListener?.('change', update);
      query.removeListener?.(update);
    };
  }, []);

  useEffect(() => {
    if (focused.current || Object.is(value, lastReportedValue.current)) return;
    lastReportedValue.current = value;
    setDisplay(displayValue(value));
  }, [value]);

  useLayoutEffect(() => {
    if (pendingCursor.current === null) return;
    inputRef.current?.setSelectionRange(pendingCursor.current, pendingCursor.current);
    pendingCursor.current = null;
  }, [display]);

  const report = (text: string) => {
    const parsed = parseArithmetic(text);
    const nextValue = parsed.valid ? parsed.value : Number.NaN;
    lastReportedValue.current = nextValue;
    onChange(nextValue);
  };

  const handleChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    const text = event.target.value;
    setDisplay(text);
    report(text);
  };

  const handleBlur = (event: React.FocusEvent<HTMLInputElement>) => {
    focused.current = false;
    const parsed = parseArithmetic(display);
    if (parsed.valid) {
      setDisplay(display === '' ? '' : displayValue(parsed.value));
    }
    onBlur?.(event);
  };

  const insertOperator = (operator: string) => {
    const input = inputRef.current;
    if (!input) return;
    const start = input.selectionStart ?? display.length;
    const end = input.selectionEnd ?? start;
    const next = `${display.slice(0, start)}${operator}${display.slice(end)}`;
    pendingCursor.current = start + operator.length;
    setDisplay(next);
    report(next);
    input.focus();
  };

  return (
    <div className="w-full">
      {coarsePointer && (
        <div className="mb-1 flex flex-wrap gap-1" aria-label={t('number.operators.label')}>
          {operators.map(({ text, label }) => (
            <Button
              key={label}
              type="button"
              variant="outline"
              aria-label={t(label)}
              className="h-11 min-h-11 min-w-11 px-0"
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => insertOperator(text)}
            >
              {text}
            </Button>
          ))}
        </div>
      )}
      <Input
        {...props}
        ref={inputRef}
        type="text"
        inputMode="decimal"
        value={display}
        onFocus={() => { focused.current = true; }}
        onChange={handleChange}
        onBlur={handleBlur}
      />
    </div>
  );
}

export { ArithmeticInput };
