import type { SaleEditData } from '@/models/sales-form.ts';

export type SaleEditSource = {
  id: string;
  customerId: string;
  paidAmount: number;
  discount: number;
  payDueDate: Date | string;
  date: Date | string;
};

export type SaleItemRow = {
  id?: string;
  productId: string;
  quantity: number;
  unitPrice: number;
  productionDate?: Date | string | null;
  expirationDate?: Date | string | null;
  createdAt?: Date | string;
  updatedAt?: Date | string;
};

const toDate = (value: Date | string) =>
  value instanceof Date ? value : new Date(value);

export const toSaleEditData = (
  sale: SaleEditSource,
  items: SaleItemRow[],
): SaleEditData => {
  const grouped = new Map<string, SaleEditData['products'][number]>();
  const held: NonNullable<SaleEditData['held']> = [];

  for (const item of items) {
    held.push({
      productId: item.productId,
      expirationDate: item.expirationDate ? toDate(item.expirationDate) : null,
      quantity: item.quantity,
    });
    const groupedKey = `${item.productId}|${item.unitPrice}`;
    const existing = grouped.get(groupedKey);
    if (existing) {
      existing.quantity += item.quantity;
    } else {
      grouped.set(groupedKey, {
        id: item.productId,
        quantity: item.quantity,
        unitPrice: item.unitPrice,
      });
    }
  }

  return {
    id: sale.id,
    customerId: sale.customerId,
    paidAmount: sale.paidAmount,
    discount: sale.discount,
    payDueDate: toDate(sale.payDueDate),
    date: toDate(sale.date),
    products: [...grouped.values()],
    held,
  };
};
