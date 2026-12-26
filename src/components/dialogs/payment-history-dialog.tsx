import { useTranslation } from 'react-i18next';
import DecisionLink from '@/components/dialogs/decision-link.tsx';
import { useCurrency } from '@/hooks/use-currency.ts';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { formatDate } from '@/lib/format-date.ts';
import { paymentKindLabel } from '@/lib/ledger-labels.ts';
import type { PaymentRow } from '@/models/ledger.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

type PaymentHistoryDialogProps = {
  open: boolean;
  payments: PaymentRow[];
  onClose: () => void;
};

/** Newest first, as the rows are given. A narrow screen wraps each row; nothing scrolls sideways. */
function PaymentHistoryDialog({ open, payments, onClose }: PaymentHistoryDialogProps) {
  const { t } = useTranslation();
  const currency = useCurrency();
  const dateFormat = useCurrentSettings((s) => s.dateFormat);

  return (
    <Dialog
      open={open}
      onOpenChange={(isOpen) => {
        if (!isOpen) onClose();
      }}
    >
      <DialogContent className="max-h-[85vh] overflow-y-auto max-w-[calc(100%-2rem)] sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{t('Payment History')}</DialogTitle>
        </DialogHeader>

        {payments.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t('No payments yet')}</p>
        ) : (
          <ul className="divide-y">
            {payments.map((payment) => (
              <li key={payment.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 py-2 text-sm">
                <span className="text-muted-foreground">
                  {formatDate(payment.createdAt, dateFormat)}
                </span>
                <span className="font-medium tabular-nums">{payment.amount}</span>
                <span>{t(currency)}</span>
                <span>{payment.userName ?? t('Unknown user')}</span>
                <span className="text-muted-foreground">{paymentKindLabel(t, payment.kind, payment.purpose)}</span>
                {payment.removed && <span className="font-medium text-destructive">{t('Removed')}</span>}
                {payment.conflictEntryId && <DecisionLink entryId={payment.conflictEntryId} />}
              </li>
            ))}
          </ul>
        )}
      </DialogContent>
    </Dialog>
  );
}

export default PaymentHistoryDialog;
