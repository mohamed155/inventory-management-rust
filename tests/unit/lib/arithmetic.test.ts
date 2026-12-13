import { describe, expect, it } from 'vitest';
import { parseArithmetic } from '@/lib/arithmetic.ts';

describe('parseArithmetic', () => {
  it.each([
    ['12*5', 60],
    ['١٢٫٥', 12.5],
    ['۱۲', 12],
    ['١2', 12],
    ['3×4÷2', 6],
    ['−5+2', -3],
    ['-(2 + 3) * 4', -20],
    ['2 * (3 + 4)', 14],
    ['', 0],
  ])('parses %s', (input, expected) => {
    expect(parseArithmetic(input)).toEqual({ valid: true, value: expected });
  });

  it.each(['5/0', '12*', 'abc', '1..2'])('rejects %s', (input) => {
    expect(parseArithmetic(input)).toEqual({ valid: false });
  });
});
