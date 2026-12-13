import { useEffect, useRef } from 'react';
import { isMobilePlatform } from '@/lib/backend.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useLockStore } from '@/store/lock.store.ts';

export function checkLockNow(): void {
  if (!isMobilePlatform()) return;
  const lockMinutes = useCurrentSettings.getState().lockMinutes;
  const hasUser = useCurrentUserStore.getState().currentUser !== null;
  useLockStore.getState().checkLock(Date.now(), lockMinutes, hasUser);
}

export function useLock(): void {
  const currentUserId = useCurrentUserStore((state) => state.currentUser?.id ?? null);
  const initialCheck = useRef(false);
  const previousUserId = useRef(currentUserId);

  useEffect(() => {
    if (!isMobilePlatform()) return;
    if (!initialCheck.current) {
      initialCheck.current = true;
      checkLockNow();
      return;
    }
    if (currentUserId !== previousUserId.current) {
      useLockStore.getState().clearBackgroundedAt();
    }
    previousUserId.current = currentUserId;
  }, [currentUserId]);

  useEffect(() => {
    if (!isMobilePlatform()) return;
    const onVisibilityChange = () => {
      if (document.visibilityState === 'hidden') {
        useLockStore.getState().recordBackgroundedAt(Date.now());
      } else if (document.visibilityState === 'visible') {
        checkLockNow();
      }
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => document.removeEventListener('visibilitychange', onVisibilityChange);
  }, []);
}
