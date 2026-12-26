import { useTranslation } from 'react-i18next';
import { ReviewMark, type MarkedRecord } from '@/components/conflicts/review-mark.tsx';
import { BatchDecisions } from '@/components/dialogs/decision-entries.tsx';
import DecisionLink from '@/components/dialogs/decision-link.tsx';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { formatDate } from '@/lib/format-date.ts';
import { movementTypeLabel, signedChange } from '@/lib/ledger-labels.ts';
import type { HistoryLink, MovementRow } from '@/models/ledger.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

type BatchHistoryDialogProps = {
  open: boolean;
  /** To list the conflict decisions that changed the batch. */
  batchId?: string;
  batchName: string;
  movements: MovementRow[];
  onClose: () => void;
  /** The batch and its product, for the "Needs review" mark. */
  records?: MarkedRecord[];
  /** Opens the sale or purchase of a row; only offered while that record still exists. */
  onOpenRecord?: (link: HistoryLink) => void;
};

/** Newest first, as the rows are given. A narrow screen wraps each row; nothing scrolls sideways. */
function BatchHistoryDialog({
  open,
  batchId,
  batchName,
  movements,
  onClose,
  records,
  onOpenRecord,
}: BatchHistoryDialogProps) {
  const { t } = useTranslation();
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
          <DialogTitle>{t('Batch History')}</DialogTitle>
          <p className="text-sm text-muted-foreground">{batchName}</p>
          {records && <ReviewMark records={records} className="self-start" />}
        </DialogHeader>

        {movements.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t('No history yet')}</p>
        ) : (
          <ul className="divide-y">
            {movements.map((movement) => {
              const link: HistoryLink | null = movement.saleId
                ? { kind: 'sale', id: movement.saleId }
                : movement.purchaseId
                  ? { kind: 'purchase', id: movement.purchaseId }
                  : null;
              return (
                <li key={movement.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 py-2 text-sm">
                  <span className="text-muted-foreground">
                    {formatDate(movement.createdAt, dateFormat)}
                  </span>
                  <span className="font-medium">
                    {movementTypeLabel(t, movement.type, movement.purpose)}
                  </span>
                  <span className="tabular-nums">{signedChange(movement.change)}</span>
                  <span>{`${t('Resulting quantity')}: ${movement.resultingQuantity}`}</span>
                  <span>{movement.userName ?? t('Unknown user')}</span>
                  {movement.beforeUpgrade && <span>{t('Before upgrade')}</span>}
                  {movement.note && <span className="w-full break-words">{movement.note}</span>}
                  {link && onOpenRecord ? (
                    <Button variant="link" className="h-auto p-0" onClick={() => onOpenRecord(link)}>
                      {t(link.kind === 'sale' ? 'Open sale' : 'Open purchase')}
                    </Button>
                  ) : (
                    movement.reference && <span className="text-muted-foreground break-words">{movement.reference}</span>
                  )}
                  {movement.conflictEntryId && <DecisionLink entryId={movement.conflictEntryId} />}
                </li>
              );
            })}
          </ul>
        )}
        {batchId && <BatchDecisions batchId={batchId} />}
      </DialogContent>
    </Dialog>
  );
}

export default BatchHistoryDialog;
