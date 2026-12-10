import { isBefore, startOfDay } from 'date-fns';

type SaleLine = { id: string; quantity: number };
type ExpiringBatch = {
  productId: string;
  quantity: number;
  expirationDate: Date | string | null;
};
type HeldSaleItem = {
  productId: string;
  quantity: number;
  expirationDate: Date | string | null;
};

export const getExpiredUnitsToBeSold = (
  lines: SaleLine[],
  batches: ExpiringBatch[],
  heldItems: HeldSaleItem[] = [],
  today: Date = new Date(),
): number[] => {
  const todayStart = startOfDay(today);
  const expiredByProduct = new Map<string, number>();
  const addExpired = (
    productId: string,
    quantity: number,
    expirationDate: Date | string | null,
  ) => {
    if (!expirationDate || quantity <= 0) return;
    const date = expirationDate instanceof Date
      ? expirationDate
      : new Date(expirationDate);
    if (Number.isNaN(date.getTime()) || !isBefore(date, todayStart)) return;
    expiredByProduct.set(
      productId,
      (expiredByProduct.get(productId) ?? 0) + quantity,
    );
  };

  for (const batch of batches) {
    addExpired(batch.productId, batch.quantity, batch.expirationDate);
  }
  for (const item of heldItems) {
    addExpired(item.productId, item.quantity, item.expirationDate);
  }

  const soldBefore = new Map<string, number>();
  return lines.map((line) => {
    const expired = expiredByProduct.get(line.id) ?? 0;
    const consumed = soldBefore.get(line.id) ?? 0;
    const units = Math.min(line.quantity, Math.max(expired - consumed, 0));
    soldBefore.set(line.id, consumed + line.quantity);
    return units;
  });
};
