import * as DialogPrimitive from '@radix-ui/react-dialog';
import { useQuery } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogOverlay,
  DialogPortal,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { conflictKeys, getConflictSummary } from '@/services/conflicts.ts';
import { useConflictNoticeStore } from '@/store/conflict-notice.store.ts';
import { useDialogsStore } from '@/store/dialogs.store.ts';
import { useLockStore } from '@/store/lock.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

/**
 * The popup that announces new conflicts (spec 012, R11). It sits outside the router, beside the lock
 * screen. It is built on the Radix content, not on `DialogContent`, so it does not count itself as an
 * open dialog and steps back while any other one is open.
 */
export function ConflictNotice({ onReview }: { onReview: () => void }) {
  const { t } = useTranslation();
  const userId = useCurrentUserStore((state) => state.currentUser?.id ?? '');
  const isAdmin = useCurrentUserStore((state) => state.currentUser?.role === 'admin');
  const locked = useLockStore((state) => state.locked);
  const openDialogs = useDialogsStore((state) => state.count);
  const { postponed, postponedUpdates, postpone, forget } = useConflictNoticeStore();
  const { data, isError, refetch } = useQuery({
    queryKey: conflictKeys.summary(userId),
    queryFn: () => getConflictSummary(userId),
    enabled: userId !== '',
  });

  useEffect(() => {
    if (data) forget(data.resolvableIds, data.updateNeeded);
  }, [data, forget]);

  const newCount = data?.resolvableIds.filter((id) => !postponed.includes(id)).length ?? 0;
  const updates = data?.updateNeeded ?? 0;
  const newUpdates = isAdmin && updates > postponedUpdates;
  const wanted =
    userId !== '' && !locked && openDialogs === 0 && (newCount > 0 || newUpdates);

  // The counts are read again before the popup opens, so what closed meanwhile is not announced.
  const [readFor, setReadFor] = useState<string | null>(null);
  useEffect(() => {
    // After a failed read, the next successful one starts this again.
    if (!wanted || isError) return;
    let current = true;
    void refetch().then((result) => {
      if (current && !result.isError) setReadFor(userId);
    });
    return () => {
      current = false;
      setReadFor(null);
    };
  }, [wanted, isError, userId, refetch]);

  if (!data || !wanted || readFor !== userId) return null;

  // Only what was shown: an assistant never saw the update line.
  const later = () => postpone(data.resolvableIds, newUpdates ? updates : postponedUpdates);
  const review = () => {
    later();
    onReview();
  };
  const conflictsLine =
    newCount > 0 &&
    t(postponed.length > 0 ? 'conflicts.notice.newCount' : 'conflicts.notice.count', {
      count: newCount,
    });
  const updateLine = newUpdates && t('conflicts.notice.update', { count: updates });

  return (
    <Dialog open onOpenChange={(open) => !open && later()}>
      <DialogPortal>
        <DialogOverlay />
        <DialogPrimitive.Content
          onInteractOutside={(event) => event.preventDefault()}
          {...(conflictsLine && updateLine ? {} : { 'aria-describedby': undefined })}
          className="bg-background fixed top-[50%] left-[50%] z-50 grid w-full max-w-[calc(100%-2rem)] translate-x-[-50%] translate-y-[-50%] gap-4 rounded-lg border p-6 shadow-lg sm:max-w-md"
        >
          <DialogHeader>
            <DialogTitle className="leading-snug">{conflictsLine || updateLine}</DialogTitle>
            {conflictsLine && updateLine && <DialogDescription>{updateLine}</DialogDescription>}
          </DialogHeader>
          <DialogFooter className="max-md:static max-md:pb-0">
            <Button variant="outline" onClick={later}>
              {t('conflicts.notice.later')}
            </Button>
            <Button onClick={review}>{t('conflicts.notice.review')}</Button>
          </DialogFooter>
        </DialogPrimitive.Content>
      </DialogPortal>
    </Dialog>
  );
}
