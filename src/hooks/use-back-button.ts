import { useEffect } from 'react';
import { backend, isMobilePlatform } from '@/lib/backend.ts';
import { useLockStore } from '@/store/lock.store.ts';

const RADIX_LAYERS = '[role="dialog"], [role="listbox"], [data-radix-popper-content-wrapper]';

function topmostOpenLayer(): HTMLElement | null {
  const layers = Array.from(document.querySelectorAll<HTMLElement>(RADIX_LAYERS));
  return layers.reverse().find((layer) => {
    if (layer.getAttribute('aria-hidden') === 'true') return false;
    if (layer.getAttribute('data-state') === 'closed') return false;
    if (
      layer.matches('[data-radix-popper-content-wrapper]') &&
      layer.querySelector('[data-state="open"]') === null
    ) return false;
    return true;
  }) ?? null;
}

export function useBackButton(): void {
  useEffect(() => {
    // Only Android has a system back button (spec 009 FR-020).
    if (!isMobilePlatform()) return undefined;
    return backend.onBackButton(() => {
    if (useLockStore.getState().locked) return;

    const layer = topmostOpenLayer();
    if (layer) {
      layer.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
      return;
    }

    const historyIndex = window.history.state?.idx;
    if (typeof historyIndex === 'number' && historyIndex > 0) {
      window.history.back();
      return;
    }
    void backend.leaveApp();
    });
  }, []);
}
