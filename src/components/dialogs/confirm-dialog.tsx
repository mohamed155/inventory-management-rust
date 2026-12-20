import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';

export default function ConfirmDialog({
  open,
  title,
  message,
  onConfirm,
  onCancel,
  variant = 'default',
  confirmLabel,
  cancelLabel,
}: {
  open: boolean;
  title: string;
  message: string;
  onConfirm: () => void;
  onCancel: () => void;
  variant: 'default' | 'secondary' | 'destructive';
  confirmLabel?: string;
  cancelLabel?: string;
}) {
  const { t } = useTranslation();
  return (
    <Dialog open={open} onOpenChange={onCancel}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
        </DialogHeader>

        <p className="text-sm">{message}</p>

        <DialogFooter>
          <Button variant="outline" onClick={onCancel}>
            {cancelLabel ?? t('Cancel')}
          </Button>
          <Button onClick={onConfirm} variant={variant}>
            {confirmLabel ?? t('Confirm')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
