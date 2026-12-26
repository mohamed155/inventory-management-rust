import { useQueryClient } from '@tanstack/react-query';
import { Check, Pencil, Trash2, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { ReviewMark } from '@/components/conflicts/review-mark.tsx';
import { useCurrency } from '@/hooks/use-currency.ts';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { Input } from '@/components/ui/input.tsx';
import { useConfirm } from '@/context/confirm-context.tsx';
import {
  createInventory,
  deleteInventory,
  updateInventory,
  inventoryKeys,
} from '@/services/inventory.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import type { Inventory } from '@/models/inventory.ts';
import { useUnsavedGuard } from '@/hooks/use-unsaved-guard.ts';
import { backend, isMobilePlatform } from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';
import { RecordChangedNotice } from '@/components/record-changed-notice.tsx';
import { useRecordChanged } from '@/hooks/use-record-changed.ts';

function ManageInventoriesDialog({
  open,
  onClose,
  inventories,
  editId,
}: {
  open: boolean;
  onClose: () => void;
  inventories: Inventory[];
  /** An inventory to rename at once, as when a link asked for it. */
  editId?: string;
}) {
  const { t } = useTranslation();
  const { confirm } = useConfirm();
  const queryClient = useQueryClient();
  const { activeInventoryId, setActiveInventoryId } = useInventoryStore();
  const currency = useCurrency();
  const [newName, setNewName] = useState('');
  const [adding, setAdding] = useState(false);
  const [deleting, setDeleting] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingName, setEditingNameState] = useState('');
  // Also kept in a ref: a save that waited for a refresh reads the name as it is now.
  const nameRef = useRef('');
  const setEditingName = (name: string) => {
    nameRef.current = name;
    setEditingNameState(name);
  };
  const [renaming, setRenaming] = useState(false);
  // The name when editing started, or as last read since (spec 011 FR-006).
  const [editingOriginal, setEditingOriginal] = useState('');

  const record = useRecordChanged<{ name: string }>({
    records: open && editingId ? [{ type: 'Inventory', id: editingId }] : null,
    load: () => backend.getInventoryById(editingId ?? '').then(unwrap),
    apply: (fresh) => {
      if (fresh.name === editingOriginal) return false;
      if (nameRef.current === editingOriginal) setEditingName(fresh.name);
      setEditingOriginal(fresh.name);
      return true;
    },
  });
  // A deleted inventory leaves the list; its row stays while it is edited, so the typed name is not lost.
  const rows: Pick<Inventory, 'id' | 'name'>[] =
    editingId && !inventories.some((inv) => inv.id === editingId)
      ? [...inventories, { id: editingId, name: editingOriginal }]
      : inventories;
  // Typed input that a close would lose, including a cleared rename.
  const hasPendingInput =
    newName.trim() !== '' ||
    (editingId !== null && editingName !== editingOriginal);

  const clearPendingInput = () => {
    setNewName('');
    setEditingId(null);
    setEditingName('');
  };

  // Closing with typed input asks first on mobile, like other form dialogs. Discarding clears the input so
  // a reopened dialog does not show it. Desktop closes as before.
  // Set while a review mark waits for the close: its page opens only if the dialog does close.
  const leaveRef = useRef<(() => void) | null>(null);
  const guardedClose = useUnsavedGuard({ formState: { isDirty: hasPendingInput } }, () => {
    if (isMobilePlatform()) clearPendingInput();
    onClose();
    leaveRef.current?.();
    leaveRef.current = null;
  });
  const openChange = (next: boolean) => {
    leaveRef.current = null;
    guardedClose(next);
  };
  const leaveFor = (go: () => void) => {
    leaveRef.current = go;
    guardedClose(false);
  };

  const handleAdd = async () => {
    const trimmed = newName.trim();
    if (!trimmed) return;
    setAdding(true);
    try {
      await createInventory(trimmed, currency || null);
      setNewName('');
      queryClient.invalidateQueries({ queryKey: inventoryKeys.all });
    } catch (err) {
      toast.error(err instanceof Error ? err.message : t('Failed to add inventory'));
    } finally {
      setAdding(false);
    }
  };

  const handleDelete = async (inventory: Pick<Inventory, 'id' | 'name'>) => {
    const ok = await confirm({
      title: t('Delete Inventory'),
      message: t('Are you sure you want to delete this inventory and all its data?'),
      variant: 'destructive',
    });
    if (!ok) return;
    setDeleting(inventory.id);
    try {
      await deleteInventory(inventory.id);
      if (activeInventoryId === inventory.id) {
        const remaining = inventories.filter((inv) => inv.id !== inventory.id);
        if (remaining.length > 0) setActiveInventoryId(remaining[0].id);
      }
      queryClient.invalidateQueries({ queryKey: inventoryKeys.all });
    } catch (err) {
      toast.error(err instanceof Error ? err.message : t('Failed to delete inventory'));
    } finally {
      setDeleting(null);
    }
  };

  const startEdit = (inventory: Pick<Inventory, 'id' | 'name'>) => {
    setEditingId(inventory.id);
    setEditingName(inventory.name);
    setEditingOriginal(inventory.name);
  };

  // Once: a cancelled rename must not come back.
  const startedRef = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (!editId) startedRef.current = undefined;
    const linked = inventories.find((one) => one.id === editId);
    if (!open || !linked || startedRef.current === editId) return;
    startedRef.current = editId;
    startEdit(linked);
  });

  const cancelEdit = () => {
    setEditingId(null);
    setEditingName('');
  };

  const handleRename = async (id: string) => {
    if (!(await record.canSave())) return;
    const trimmed = nameRef.current.trim();
    if (!trimmed) return;
    setRenaming(true);
    try {
      await updateInventory(id, trimmed);
      setEditingId(null);
      queryClient.invalidateQueries({ queryKey: inventoryKeys.all });
    } catch (err) {
      toast.error(err instanceof Error ? err.message : t('Failed to rename inventory'));
    } finally {
      setRenaming(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={openChange}>
      <DialogContent data-form-dialog>
        <DialogHeader>
          <DialogTitle>{t('Manage Inventories')}</DialogTitle>
        </DialogHeader>
        <div className="flex flex-col gap-3">
          {rows.map((inv) => (
            <div key={inv.id} className="flex items-center justify-between gap-2">
              {editingId === inv.id ? (
                <>
                  <Input
                    value={editingName}
                    onChange={(e) => setEditingName(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') handleRename(inv.id);
                      if (e.key === 'Escape' && !isMobilePlatform()) cancelEdit();
                    }}
                    disabled={renaming}
                    className="h-7 text-sm"
                    autoFocus
                  />
                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      variant="ghost"
                      size="icon"
                      className="h-7 w-7"
                      disabled={renaming || !editingName.trim()}
                      onClick={() => handleRename(inv.id)}
                      title={t('Save')}
                    >
                      <Check size={14} className="text-green-600" />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      className="h-7 w-7"
                      onClick={cancelEdit}
                      title={t('Cancel')}
                    >
                      <X size={14} />
                    </Button>
                  </div>
                </>
              ) : (
                <>
                  <span className="flex min-w-0 flex-wrap items-center gap-2">
                    <span className="text-sm font-medium truncate">{inv.name}</span>
                    <ReviewMark records={[{ type: 'Inventory', id: inv.id }]} onOpen={leaveFor} />
                  </span>
                  <div className="flex items-center gap-1 shrink-0">
                    <Button
                      variant="ghost"
                      size="icon"
                      className="h-7 w-7"
                      onClick={() => startEdit(inv)}
                      title={t('Edit Inventory Name')}
                    >
                      <Pencil size={14} />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      className="h-7 w-7"
                      disabled={inventories.length <= 1 || deleting === inv.id}
                      onClick={() => handleDelete(inv)}
                      title={t('Delete Inventory')}
                    >
                      <Trash2 size={14} className="text-red-500" />
                    </Button>
                  </div>
                </>
              )}
            </div>
          ))}
        </div>
        <RecordChangedNotice notice={record.notice} />
        <div className="flex items-center gap-2 mt-2">
          <Input
            placeholder={t('New Inventory Name')}
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Enter') handleAdd(); }}
            disabled={adding}
          />
          <Button onClick={handleAdd} disabled={adding || !newName.trim()}>
            {t('Add Inventory')}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

export default ManageInventoriesDialog;
