import { useEffect } from 'react';
import { create } from 'zustand';

type DialogsState = {
  /** Open dialogs plus pages holding unsaved text. A notice waits while this is above 0 (R11). */
  count: number;
  /** Adds one until the returned function is called. Calling that again does nothing. */
  hold: () => () => void;
};

export const useDialogsStore = create<DialogsState>()((set) => ({
  count: 0,
  hold: () => {
    set((state) => ({ count: state.count + 1 }));
    let released = false;
    return () => {
      if (released) return;
      released = true;
      set((state) => ({ count: state.count - 1 }));
    };
  },
}));

/** Holds notices back while `active` is true and the calling component is mounted. */
export function useHoldNotices(active: boolean) {
  const hold = useDialogsStore((state) => state.hold);
  useEffect(() => (active ? hold() : undefined), [active, hold]);
}
