import { describe, expect, it } from 'vitest';
import { BackendError } from '../../../src/lib/backend-errors.ts';
import { parseInsufficientStockError } from '../../../src/util/stock-error.ts';

describe('parseInsufficientStockError', () => {
  it('reads product and available stock from BackendError detail', () => {
    const error = new BackendError('INSUFFICIENT_STOCK', 'p1:7');

    expect(parseInsufficientStockError(error)).toEqual({ productId: 'p1', available: 7 });
  });

  it('continues to parse the legacy message format', () => {
    expect(parseInsufficientStockError(new Error('INSUFFICIENT_STOCK:p1:7'))).toEqual({
      productId: 'p1', available: 7,
    });
  });
});
