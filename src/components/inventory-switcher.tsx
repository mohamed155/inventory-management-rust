import { useQuery } from '@tanstack/react-query';
import { Settings2 } from 'lucide-react';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import ManageInventoriesDialog from '@/components/dialogs/manage-inventories-dialog.tsx';
import { Button } from '@/components/ui/button.tsx';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select.tsx';
import { getAllInventories, inventoryKeys } from '@/services/inventory.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

// `header` is for the phone header: the wrapper disappears so the dropdown and the manage button
// become cells of the header grid (dropdown in the middle, manage button at the end). `drawer` is
// for the phone side menu: the dropdown sits at the start and the manage button at the end.
function InventorySwitcher({
  variant = 'inline',
  editId,
  onEditClosed,
}: {
  variant?: 'inline' | 'header' | 'drawer';
  /** Opens the manage dialog on this inventory. */
  editId?: string;
  onEditClosed?: () => void;
}) {
  const { t } = useTranslation();
  const { activeInventoryId, setActiveInventoryId } = useInventoryStore();
  const [manageOpen, setManageOpen] = useState(false);

  const { data: inventories = [] } = useQuery({
    queryKey: inventoryKeys.all,
    queryFn: getAllInventories,
  });

  return (
    <div
      className={
        variant === 'header'
          ? 'contents'
          : `flex items-center gap-1 ${variant === 'drawer' ? 'justify-between' : ''}`
      }
    >
      <Select
        value={activeInventoryId ?? ''}
        onValueChange={setActiveInventoryId}
      >
        <SelectTrigger className={`w-[180px] h-8 text-sm ${variant === 'header' ? 'justify-self-center' : ''}`}>
          <SelectValue placeholder={t('Select Inventory')} />
        </SelectTrigger>
        <SelectContent position="popper" side="bottom" sideOffset={4}>
          {inventories.map((inv) => (
            <SelectItem key={inv.id} value={inv.id}>
              {inv.name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Button
        variant="ghost"
        size="icon"
        className={`h-8 w-8 ${variant === 'header' ? 'justify-self-end' : ''}`}
        onClick={() => setManageOpen(true)}
        title={t('Manage Inventories')}
      >
        <Settings2 size={16} />
      </Button>
      <ManageInventoriesDialog
        open={manageOpen || !!editId}
        onClose={() => {
          setManageOpen(false);
          onEditClosed?.();
        }}
        editId={editId}
        inventories={inventories}
      />
    </div>
  );
}

export default InventorySwitcher;
