import { describe, expect, it } from 'vitest';
import {
  hasOpenIssue,
  movementTypeLabel,
  paymentKindLabel,
  signedChange,
} from '../../../src/lib/ledger-labels.ts';

describe('ledger labels', () => {
  it('signs a positive change with a plus and leaves a negative one as it is', () => {
    expect(signedChange(10)).toBe('+10');
    expect(signedChange(-4)).toBe('-4');
    expect(signedChange(0)).toBe('0');
  });

  it('flags only rows the backend marks with an open issue', () => {
    expect(hasOpenIssue({ id: 'a', hasIssue: true })).toBe(true);
    expect(hasOpenIssue({ id: 'b', hasIssue: false })).toBe(false);
    expect(hasOpenIssue({ id: 'c' })).toBe(false);
  });
});

describe('entries made by a conflict decision (spec 012)', () => {
  const t = ((key: string) => key) as never;

  it.each([
    ['handed_over', 'Handed over, shortage covered'],
    ['other_batch', 'Moved between batches'],
    ['recount', 'Stock recount'],
  ] as const)('names a %s stock movement', (purpose, name) => {
    expect(movementTypeLabel(t, 'stock_correction', purpose)).toBe(name);
  });

  it.each([
    ['removed', 'Removal of a payment'],
    ['returned', 'Money returned'],
  ] as const)('names a %s payment entry', (purpose, name) => {
    expect(paymentKindLabel(t, 'correction', purpose)).toBe(name);
  });

  it('keeps the normal name of an entry without a purpose', () => {
    expect(movementTypeLabel(t, 'stock_correction', null)).toBe('Stock correction');
    expect(paymentKindLabel(t, 'correction', null)).toBe('Correction');
  });
});
