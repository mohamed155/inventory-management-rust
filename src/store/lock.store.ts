import { createJSONStorage, persist } from 'zustand/middleware';
import { create } from 'zustand/react';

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
