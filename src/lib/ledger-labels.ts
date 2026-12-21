import type { TFunction } from 'i18next';
import type { IssueKind, MovementType, PaymentKind } from '@/models/ledger.ts';

export function movementTypeLabel(t: TFunction, type: MovementType): string {
  switch (type) {
    case 'starting_quantity':
      return t('Starting quantity');
    case 'purchase_received':
      return t('Purchase received');
    case 'purchase_edited':
      return t('Purchase edited');
    case 'purchase_deleted':
      return t('Purchase deleted');
    case 'sale':
      return t('Sale');
    case 'sale_edited':
      return t('Sale edited');
    case 'sale_deleted':
      return t('Sale deleted');
    case 'stock_correction':
      return t('Stock correction');
    case 'opening_balance':
      return t('Opening balance');
  }
}

export function paymentKindLabel(t: TFunction, kind: PaymentKind): string {
  switch (kind) {
    case 'payment':
      return t('Payment');
    case 'correction':
      return t('Correction');
    case 'before_upgrade':
      return t('Before upgrade');
  }
}

/** A signed change: "+10" for stock in, "-4" for stock out. */
export function signedChange(change: number): string {
  return change > 0 ? `+${change}` : `${change}`;
}

export function issueKindLabel(t: TFunction, kind: IssueKind): string {
  switch (kind) {
    case 'negative_stock':
      return t('Negative stock');
    case 'paid_out_of_range':
      return t('Paid amount out of range');
    case 'rounded':
      return t('Rounded amount');
    case 'mismatch':
      return t('Payment history differs');
  }
}

/** Only rounding and mismatch notices can be acknowledged; the others close through a correction. */
export const isAcknowledgeable = (kind: IssueKind): boolean =>
  kind === 'rounded' || kind === 'mismatch';

/**
 * Whether a list row (product batch, sale or purchase) has an open needs-attention item. The
 * backend sends `hasIssue` on those rows (contracts/ipc-commands.md, List rows).
 */
export const hasOpenIssue = (row: object): boolean =>
  'hasIssue' in row && row.hasIssue === true;
