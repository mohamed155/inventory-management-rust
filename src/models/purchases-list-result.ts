import type { Purchase } from '../../generated/prisma/client.ts';
import type { PurchaseStatus } from '@/lib/backend.ts';

export type PurchasesListResult = Purchase & {
  purchasedBy: string;
  providerName: string;
  itemsCount: number;
  totalCost: number;
  remainingCost: number;
  status: PurchaseStatus;
};
