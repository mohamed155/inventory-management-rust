import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { useHistoryTexts } from '@/components/conflicts/history-entry.tsx';
import DecisionLink from '@/components/dialogs/decision-link.tsx';
import { useCurrency } from '@/hooks/use-currency.ts';
import { paymentKindLabel } from '@/lib/ledger-labels.ts';
import { conflictKeys, getRecordHistory } from '@/services/conflicts.ts';
import { getPurchasePayments, getSalePayments } from '@/services/ledger.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

/** The decisions that changed a record. `recordType` is the backend's. */
function useRecordDecisions(recordType: 'Sale' | 'Purchase' | 'ProductBatch', recordId: string) {
  const userId = useCurrentUserStore((state) => state.currentUser?.id ?? '');
  const { data: history } = useQuery({
    queryKey: conflictKeys.record(userId, recordType, recordId),
    queryFn: () => getRecordHistory(userId, recordType, recordId),
    enabled: !!userId,
  });
  // A decision that another one took the place of changed nothing.
  return history?.filter((one) => one.used) ?? [];
}

function DecisionRows({ decisions }: { decisions: ReturnType<typeof useRecordDecisions> }) {
  const texts = useHistoryTexts();
  return decisions.map((decision) => (
    <li key={decision.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 py-1">
      <span>{texts.choice(decision.choice) ?? texts.type(decision.type)}</span>
      <span>{texts.maker(decision)}</span>
      <DecisionLink entryId={decision.id} />
    </li>
  ));
}

/** The decisions that changed a batch, also one that wrote no entry of its history (FR-052). */
export function BatchDecisions({ batchId }: { batchId: string }) {
  const { t } = useTranslation();
  const decisions = useRecordDecisions('ProductBatch', batchId);
  if (!decisions.length) return null;

  return (
    <section className="text-sm">
      <h3 className="font-medium">{t('Changed by a conflict decision')}</h3>
      <ul>
        <DecisionRows decisions={decisions} />
      </ul>
    </section>
  );
}

/**
 * The payment entries a conflict decision made for a sale or purchase, and the decisions that changed
 * it (spec 012, FR-052). It is part of the dialog only, never of the printed document.
 */
function DecisionEntries({ type, recordId }: { type: 'sale' | 'purchase'; recordId: string }) {
  const { t } = useTranslation();
  const currency = useCurrency();
  // The same keys as the payment history of the pages.
  const { data: payments } = useQuery({
    queryKey: [`${type}-payments`, recordId],
    queryFn: () => (type === 'sale' ? getSalePayments : getPurchasePayments)(recordId),
  });
  const decided = payments?.flatMap((payment) =>
    payment.conflictEntryId ? [{ ...payment, entryId: payment.conflictEntryId }] : [],
  );
  const decisions = useRecordDecisions(type === 'sale' ? 'Sale' : 'Purchase', recordId);
  if (!decided?.length && !decisions.length) return null;

  return (
    <section className="text-sm print:hidden">
      <h3 className="font-medium">{t('Changed by a conflict decision')}</h3>
      <ul>
        {decided?.map((payment) => (
          <li key={payment.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 py-1">
            <span>{paymentKindLabel(t, payment.kind, payment.purpose)}</span>
            <span className="tabular-nums">{`${payment.amount} ${t(currency)}`}</span>
            <DecisionLink entryId={payment.entryId} />
          </li>
        ))}
        <DecisionRows decisions={decisions} />
      </ul>
    </section>
  );
}

export default DecisionEntries;
