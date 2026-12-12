import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { backend } from '@/lib/backend.ts';

function OldAppRemovalDialog({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [eligible, setEligible] = useState(false);

  useEffect(() => {
    let active = true;
    setEligible(false);
    if (open) {
      void backend
        .getOldAppStatus()
        .then(({ installed, offerAnswered }) => {
          if (active) setEligible(installed && !offerAnswered);
        })
        .catch(() => {
          if (active) setEligible(false);
        });
    }
    return () => {
      active = false;
    };
  }, [open]);

  const answer = async (accept: boolean) => {
    try {
      const result = await backend.answerOldAppRemoval(accept);
      if (accept) {
        if (result === 'removed') toast.success(t('The old app was removed.'));
        else toast.error(t('The old app was not removed.'));
      }
    } catch {
      if (accept) toast.error(t('The old app was not removed.'));
    } finally {
      setEligible(false);
      onClose();
    }
  };

  return (
    <Dialog
      open={open && eligible}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) {
          setEligible(false);
          onClose();
        }
      }}
    >
      <DialogContent>
        <DialogHeader className="text-start">
          <DialogTitle>{t('Remove the old app?')}</DialogTitle>
          <DialogDescription>
            {t(
              'Your data has moved to this app. The old app is no longer needed. Your data stays on this computer.',
            )}
          </DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="outline" onClick={() => void answer(false)}>
            {t('Keep it')}
          </Button>
          <Button onClick={() => void answer(true)}>{t('Remove')}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export default OldAppRemovalDialog;
