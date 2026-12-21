import { describe, expect, it } from 'vitest';
import { hasOpenIssue, signedChange } from '../../../src/lib/ledger-labels.ts';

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
