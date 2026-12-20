import { createJSONStorage, persist } from 'zustand/middleware';
import { create } from 'zustand/react';
import { isMobilePlatform } from '@/lib/backend.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

export type LockState = {
  backgroundedAt: number | null;
  locked: boolean;
  appKey: number;
  recordBackgroundedAt: (timestamp: number) => void;
  clearBackgroundedAt: () => void;
  checkLock: (now: number, lockMinutes: number, hasUser: boolean) => void;
  unlock: () => void;
  switchUser: () => void;
};

export const useLockStore = create<LockState>()(
  persist(
    (set, get) => ({
      backgroundedAt: null,
      locked: false,
      appKey: 0,
      recordBackgroundedAt: (backgroundedAt) => set({ backgroundedAt }),
      clearBackgroundedAt: () => set({ backgroundedAt: null }),
      checkLock: (now, lockMinutes, hasUser) => {
        const backgroundedAt = get().backgroundedAt;
        if (
          hasUser && backgroundedAt !== null &&
          now - backgroundedAt >= lockMinutes * 60_000
        ) {
          set({ locked: true });
        }
      },
      unlock: () => set({ locked: false, backgroundedAt: null }),
      switchUser: () => set((state) => ({
        locked: false,
        backgroundedAt: null,
        appKey: state.appKey + 1,
      })),
    }),
    {
      name: 'lock',
      storage: createJSONStorage(() => localStorage),
      partialize: (state) => ({ backgroundedAt: state.backgroundedAt }) as LockState,
    },
  ),
);

/** Applies the lock rule to the current state on mobile. Desktop is never locked. */
export function checkLockNow(): void {
  if (!isMobilePlatform()) return;
  const lockMinutes = useCurrentSettings.getState().lockMinutes;
  const hasUser = useCurrentUserStore.getState().currentUser !== null;
  useLockStore.getState().checkLock(Date.now(), lockMinutes, hasUser);
}

// The stores above hydrate from synchronous storage, so the persisted background time and user are already
// known here. Deciding now, before any component renders, keeps the lock screen from being painted late.
checkLockNow();
