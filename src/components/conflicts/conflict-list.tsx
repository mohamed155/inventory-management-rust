import { useTranslation } from 'react-i18next';
import { useHistoryTexts } from '@/components/conflicts/history-entry.tsx';
import { conflictTypeKey } from '@/components/conflicts/type-labels.ts';
import { Button } from '@/components/ui/button.tsx';
import { formatDate } from '@/lib/format-date.ts';
import type { ConflictMaker, ConflictRow } from '@/services/conflicts.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

const UNKNOWN_TYPE = conflictTypeKey('');

/** The unresolved conflicts, in the order they are given. */
export function ConflictList({
  conflicts,
  onOpen,
}: {
  conflicts: ConflictRow[];
  onOpen: (id: string) => void;
}) {
  const { t } = useTranslation();
  const { field: fieldName } = useHistoryTexts();
  const dateFormat = useCurrentSettings((state) => state.dateFormat);
  const time = (date: Date) => formatDate(date, `${dateFormat} HH:mm`);
  const device = ({ device }: ConflictMaker) => {
    if (device.kind === 'this') return t('conflicts.device.this');
    return device.number === null
      ? t('conflicts.device.other')
      : t('conflicts.device.numbered', { number: device.number });
  };

  return (
    <ul className="flex flex-col gap-3">
      {conflicts.map((conflict) => {
        const typeKey = conflictTypeKey(conflict.type);
        const inventory =
          conflict.inventoryId &&
          (conflict.inventoryName ?? t('conflicts.page.deletedInventory'));
        return (
          <li
            key={conflict.id}
            className="min-w-0 break-words rounded-lg border bg-white p-4 [overflow-wrap:anywhere]"
          >
            <h2 id={`conflict-${conflict.id}`} className="font-semibold">
              {t(typeKey)}
            </h2>
            {conflict.title && <p>{conflict.title}</p>}
            {conflict.field && (
              <p>
                {t('conflicts.history.concerns', {
                  field: fieldName(conflict.field),
                })}
              </p>
            )}
            {inventory && <p className="text-sm text-muted-foreground">{inventory}</p>}
            {conflict.units !== null && (
              <p>{t('conflicts.page.units', { count: conflict.units })}</p>
            )}
            <div className="mt-2 text-sm">
              {conflict.makers.map((maker, index) => (
                <p key={index}>
                  {[maker.userName, device(maker), time(maker.at)].filter(Boolean).join(' · ')}
                </p>
              ))}
            </div>
            <p className="text-sm text-muted-foreground">
              {t('conflicts.page.since', { date: time(conflict.since) })}
            </p>
            {conflict.state === 'needs_review' && (
              <p className="font-medium">{t('conflicts.page.checkAgain')}</p>
            )}
            {!conflict.canResolve && typeKey !== UNKNOWN_TYPE && (
              <p className="font-medium">{t('conflicts.error.RESOLUTION_NOT_ALLOWED')}</p>
            )}
            <Button
              type="button"
              variant="outline"
              className="mt-2 h-auto whitespace-normal pointer-coarse:min-h-11"
              aria-describedby={`conflict-${conflict.id}`}
              onClick={() => onOpen(conflict.id)}
            >
              {t('conflicts.page.open')}
            </Button>
          </li>
        );
      })}
    </ul>
  );
}
