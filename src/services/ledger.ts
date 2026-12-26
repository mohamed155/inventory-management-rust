import {
  backend,
  type BatchMovementDto,
  type DataIssueDto,
  type PaymentRecordDto,
} from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';
import type {
  DataIssueRow,
  MovementRow,
  PaymentRow,
} from '@/models/ledger.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

// Stock and payment history and the "needs attention" list (spec 010). Dates are hydrated here;
// the rows are read-only except acknowledging a needs-attention item.

const currentUserId = () => useCurrentUserStore.getState().currentUser?.id ?? '';

const toMovement = (row: BatchMovementDto): MovementRow => ({
  id: row.id,
  createdAt: new Date(row.createdAt),
  type: row.type,
  change: row.change,
  resultingQuantity: row.resultingQuantity,
  userName: row.userName ?? null,
  note: row.note ?? null,
  saleId: row.saleId ?? null,
  purchaseId: row.purchaseId ?? null,
  reference: row.reference ?? null,
  beforeUpgrade: row.beforeUpgrade,
  purpose: row.purpose ?? null,
  conflictEntryId: row.conflictEntryId ?? null,
});

const toPayment = (row: PaymentRecordDto): PaymentRow => ({
  id: row.id,
  createdAt: new Date(row.createdAt),
  amount: row.amount ?? 0,
  kind: row.kind,
  userName: row.userName ?? null,
  purpose: row.purpose ?? null,
  conflictEntryId: row.conflictEntryId ?? null,
  removed: row.removed ?? false,
});

const toIssue = (row: DataIssueDto): DataIssueRow => ({
  id: row.id,
  kind: row.kind,
  batchId: row.batchId ?? null,
  saleId: row.saleId ?? null,
  purchaseId: row.purchaseId ?? null,
  label: row.label,
  detail: row.detail ?? null,
  detectedAt: new Date(row.detectedAt),
  resolvedAt: row.resolvedAt ? new Date(row.resolvedAt) : null,
});

export const getBatchHistory = (batchId: string) =>
  backend.getBatchHistory(batchId).then(unwrap).then((rows) => rows.map(toMovement));

export const getSalePayments = (saleId: string) =>
  backend.getSalePayments(saleId).then(unwrap).then((rows) => rows.map(toPayment));

export const getPurchasePayments = (purchaseId: string) =>
  backend.getPurchasePayments(purchaseId).then(unwrap).then((rows) => rows.map(toPayment));

/** Admin only: the backend refuses other users with `NOT_ADMIN`. */
export const listDataIssues = () =>
  backend
    .listDataIssues(useInventoryStore.getState().activeInventoryId ?? '', currentUserId())
    .then(unwrap)
    .then((rows) => rows.map(toIssue));

export const acknowledgeDataIssue = (id: string) =>
  backend.acknowledgeDataIssue(id, currentUserId()).then(unwrap).then(toIssue);
