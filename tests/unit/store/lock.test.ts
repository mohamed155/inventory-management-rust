import { beforeEach, describe, expect, it } from 'vitest';
import { useLockStore } from '@/store/lock.store.ts';

beforeEach(() => {
  localStorage.removeItem('lock');
  useLockStore.setState({ backgroundedAt: null, locked: false, appKey: 0 });
});

describe('lock state', () => {
  it('locks after the configured background interval and can unlock', () => {
    const store = useLockStore.getState();
    store.recordBackgroundedAt(1000);
    useLockStore.getState().checkLock(1000 + 15 * 60_000 - 1, 15, true);
    expect(useLockStore.getState().locked).toBe(false);
    useLockStore.getState().checkLock(1000 + 15 * 60_000, 15, true);
    expect(useLockStore.getState().locked).toBe(true);
    useLockStore.getState().unlock();
    expect(useLockStore.getState()).toMatchObject({ locked: false, backgroundedAt: null });
  });

  it('locks on a cold start with a persisted user and elapsed background time', () => {
    useLockStore.getState().recordBackgroundedAt(500);
    useLockStore.getState().checkLock(500 + 60 * 60_000, 30, true);
    expect(useLockStore.getState().locked).toBe(true);
  });

  it('increments appKey when switching users and clears the lock timestamp', () => {
    useLockStore.getState().recordBackgroundedAt(1);
    useLockStore.getState().switchUser();
    expect(useLockStore.getState()).toMatchObject({ appKey: 1, locked: false, backgroundedAt: null });
  });
});
