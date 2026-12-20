import { useEffect, useRef } from 'react';
import { isMobilePlatform } from '@/lib/backend.ts';
import { checkLockNow, useLockStore } from '@/store/lock.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

export { checkLockNow };

export function useLock(): void {
  const currentUserId = useCurrentUserStore((state) => state.currentUser?.id ?? null);
  const previousUserId = useRef(currentUserId);

  useEffect(() => {
    if (!isMobilePlatform()) return;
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
