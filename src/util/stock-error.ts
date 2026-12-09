import { BackendError } from '@/lib/backend-errors.ts';

const INSUFFICIENT_STOCK_PREFIX = 'INSUFFICIENT_STOCK';

const parseStockDetail = (detail: string) => {
  const match = detail.match(/^(.+):(\d+(?:\.\d+)?)$/);
  return match
    ? { productId: match[1], available: Number(match[2]) }
    : null;
};

export const insufficientStockError = (productId: string, available: number) =>
  new Error(`${INSUFFICIENT_STOCK_PREFIX}:${productId}:${available}`);

export const parseInsufficientStockError = (
  error: unknown,
): { productId: string; available: number } | null => {
  if (!(error instanceof Error)) return null;
  if (
    error instanceof BackendError &&
    error.code === INSUFFICIENT_STOCK_PREFIX &&
    error.detail
  ) {
    return parseStockDetail(error.detail);
  }
  const match = error.message.match(
    /^INSUFFICIENT_STOCK:(.+):(\d+(?:\.\d+)?)$/,
  );
  if (!match) return null;
  return { productId: match[1], available: Number(match[2]) };
};
