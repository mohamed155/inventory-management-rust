import type { SaleRowDto, SaleStatus } from '@/lib/backend.ts';

export type SalesListResult = Omit<
  SaleRowDto,
  | 'date'
  | 'payDueDate'
  | 'createdAt'
  | 'updatedAt'
  | 'paidAmount'
  | 'discount'
  | 'gross'
  | 'totalCost'
  | 'remainingCost'
> & {
  date: Date;
  payDueDate: Date;
  createdAt: Date;
  updatedAt: Date;
  paidAmount: number;
  discount: number;
  gross: number;
  customerName: string;
  totalCost: number;
  remainingCost: number;
  status: SaleStatus;
};
