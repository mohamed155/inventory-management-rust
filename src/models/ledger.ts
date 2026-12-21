// Stock and payment history rows (spec 010, contracts/ipc-commands.md). Dates are hydrated to Date
// objects by the services; the dialogs take these rows as props.

export type MovementType =
  | 'starting_quantity'
  | 'purchase_received'
  | 'purchase_edited'
  | 'purchase_deleted'
  | 'sale'
  | 'sale_edited'
  | 'sale_deleted'
  | 'stock_correction'
  | 'opening_balance';

export type PaymentKind = 'payment' | 'correction' | 'before_upgrade';

export type MovementRow = {
  id: string;
  createdAt: Date;
  type: MovementType;
  change: number;
  resultingQuantity: number;
  userName: string | null;
  note: string | null;
  saleId: string | null;
  purchaseId: string | null;
  reference: string | null;
  beforeUpgrade: boolean;
};

export type PaymentRow = {
  id: string;
  createdAt: Date;
  amount: number;
  kind: PaymentKind;
  userName: string | null;
};

/** The sale or purchase a history row points to, while it still exists. */
export type HistoryLink = { kind: 'sale' | 'purchase'; id: string };

export type IssueKind = 'negative_stock' | 'paid_out_of_range' | 'rounded' | 'mismatch';

/** A "needs attention" item (contracts/ipc-commands.md `DataIssue`), with dates hydrated. */
export type DataIssueRow = {
  id: string;
  kind: IssueKind;
  batchId: string | null;
  saleId: string | null;
  purchaseId: string | null;
  label: string;
  detail: string | null;
  detectedAt: Date;
  resolvedAt: Date | null;
};

/** The record an item points to: a batch, a sale or a purchase. */
export type RecordLink = { kind: 'batch' | 'sale' | 'purchase'; id: string };
