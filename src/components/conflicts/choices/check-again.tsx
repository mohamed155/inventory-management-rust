import { useNavigate } from 'react-router';
import type { Texts } from '@/components/conflicts/texts.ts';
import { Button } from '@/components/ui/button.tsx';
import type { ConflictData } from '@/services/conflicts.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

/** Where each type of record opens. An inventory opens from the header of any page. */
const PAGES: Record<string, string> = {
  Customer: '/customers',
  Provider: '/providers',
  Product: '/inventory',
  ProductBatch: '/inventory',
  Sale: '/sales',
  Purchase: '/purchases',
  User: '/settings',
  Inventory: '/dashboard',
};

/** Apart from the view, so that only shown links need a router. */
function RecordLinks({
  conflict,
  texts,
  onLeave,
}: {
  conflict: ConflictData;
  texts: Texts;
  onLeave: () => void;
}) {
  const { t } = texts;
  const navigate = useNavigate();
  const setInventory = useInventoryStore((state) => state.setActiveInventoryId);
  return conflict.records.map((record) => {
    const page = PAGES[record.recordType];
    if (!page) return null;
    return (
      <Button
        key={`${record.recordType}:${record.recordId}`}
        type="button"
        variant="outline"
        className="h-auto min-w-0 self-start whitespace-normal pointer-coarse:min-h-11"
        onClick={() => {
          // The page reads the selected inventory's records.
          if (conflict.inventoryId) setInventory(conflict.inventoryId);
          onLeave();
          void navigate(page, { state: { open: { type: record.recordType, id: record.recordId } } });
        }}
      >
        {t('conflicts.dialog.openRecord', {
          record: texts.known(`conflicts.record.${record.recordType}`) ?? t('conflicts.record.other'),
          title: record.title,
        })}
      </Button>
    );
  });
}

/**
 * What a decision to check again needs besides its choice (FR-047a): for a shortage, that nothing is
 * brought back; for other types, the way to the records for normal edits.
 */
export function CheckAgain({
  conflict,
  texts,
  onLeave,
}: {
  conflict: ConflictData;
  texts: Texts;
  onLeave: () => void;
}) {
  const confirm = conflict.choices.find((one) => one.kind === 'confirm');
  if (!confirm) return null;
  // By type, not by batches to count: the batches of a shortage may be gone. A dispute has the type of
  // what was decided about.
  const type = conflict.type === 'resolution' ? conflict.previous?.type : conflict.type;
  if (type === 'shortage') return <p>{texts.t('conflicts.dialog.notBroughtBack')}</p>;
  return <RecordLinks conflict={conflict} texts={texts} onLeave={onLeave} />;
}
