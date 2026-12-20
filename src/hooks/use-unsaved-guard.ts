import { useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import { useConfirm } from '@/context/confirm-context.tsx';
import { isMobilePlatform } from '@/lib/backend.ts';

type DirtyForm = { formState: { isDirty: boolean } };

export function useUnsavedGuard(form: DirtyForm, onClose: () => void): (open: boolean) => void {
  const confirm = useConfirm()?.confirm;
  const { t } = useTranslation();

  return useCallback((open: boolean) => {
    if (open) return;
    if (!isMobilePlatform() || !form.formState.isDirty) {
      onClose();
      return;
    }
    if (!confirm) return;
    void confirm({
      title: t('unsaved.title'),
      message: t('unsaved.body'),
      confirmLabel: t('unsaved.discard'),
      cancelLabel: t('unsaved.keep'),
      variant: 'destructive',
    }).then((approved) => {
      if (approved) onClose();
    });
  }, [confirm, form.formState.isDirty, onClose, t]);
}
