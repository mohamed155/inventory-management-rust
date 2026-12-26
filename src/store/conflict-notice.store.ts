import { create } from 'zustand';
import { useCurrentUserStore } from '@/store/user.store.ts';

type ConflictNoticeState = {
  /** Conflicts the user answered with "Later", by ID. */
  postponed: string[];
  /** How many changes in a newer format the user answered with "Later". */
  postponedUpdates: number;
  postpone: (ids: string[], updates: number) => void;
  forget: (resolvableIds: string[], updates: number) => void;
  clear: () => void;
};

/** In memory only, so an app start forgets it too (spec 012, R11). */
export const useConflictNoticeStore = create<ConflictNoticeState>()((set) => ({
  postponed: [],
  postponedUpdates: 0,
  postpone: (ids, updates) =>
    set((state) => ({
      postponed: [...new Set([...state.postponed, ...ids])],
      postponedUpdates: updates,
    })),
  // What is no longer there is forgotten, so it is announced like new if it comes back.
  forget: (resolvableIds, updates) =>
    set((state) => ({
      postponed: state.postponed.filter((id) => resolvableIds.includes(id)),
      postponedUpdates: Math.min(state.postponedUpdates, updates),
    })),
  clear: () => set({ postponed: [], postponedUpdates: 0 }),
}));

// A sign-in forgets "Later". Unlocking and a refreshed role keep the same ID, so they do not.
useCurrentUserStore.subscribe((state, previous) => {
  if (state.currentUser?.id !== previous.currentUser?.id) {
    useConflictNoticeStore.getState().clear();
  }
});
