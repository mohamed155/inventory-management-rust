// @vitest-environment jsdom
import { renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const backButton = vi.hoisted(() => ({
  handler: undefined as (() => void) | undefined,
  onBackButton: vi.fn((callback: () => void) => {
    backButton.handler = callback;
    return vi.fn();
  }),
  leaveApp: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({
  backend: backButton,
  isMobilePlatform: () => true,
}));

import { useBackButton } from '@/hooks/use-back-button.ts';
import { useLockStore } from '@/store/lock.store.ts';

beforeEach(() => {
  backButton.handler = undefined;
  backButton.onBackButton.mockClear();
  backButton.leaveApp.mockClear();
  useLockStore.setState({ locked: false });
});

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe('useBackButton', () => {
  it('does nothing while locked', async () => {
    useLockStore.setState({ locked: true });
    renderHook(() => useBackButton());
    await waitFor(() => expect(backButton.handler).toBeTypeOf('function'));
    backButton.handler?.();
    expect(backButton.leaveApp).not.toHaveBeenCalled();
  });

  it('sends Escape only to the topmost open Radix layer', async () => {
    const lower = document.createElement('div');
    const upper = document.createElement('div');
    lower.setAttribute('role', 'dialog');
    upper.setAttribute('role', 'listbox');
    const lowerKey = vi.fn();
    const upperKey = vi.fn();
    lower.addEventListener('keydown', lowerKey);
    upper.addEventListener('keydown', upperKey);
    document.body.append(lower, upper);
    renderHook(() => useBackButton());
    await waitFor(() => expect(backButton.handler).toBeTypeOf('function'));
    backButton.handler?.();
    expect(lowerKey).not.toHaveBeenCalled();
    expect(upperKey).toHaveBeenCalledOnce();
    expect(upperKey.mock.calls[0]?.[0]).toMatchObject({ key: 'Escape' });
  });

  it('uses browser history when there is a prior route', async () => {
    Object.defineProperty(window.history, 'state', { configurable: true, value: { idx: 2 } });
    const back = vi.spyOn(window.history, 'back').mockImplementation(() => {});
    renderHook(() => useBackButton());
    await waitFor(() => expect(backButton.handler).toBeTypeOf('function'));
    backButton.handler?.();
    expect(back).toHaveBeenCalledOnce();
    expect(backButton.leaveApp).not.toHaveBeenCalled();
  });

  it('leaves the app when there is no prior route', async () => {
    Object.defineProperty(window.history, 'state', { configurable: true, value: { idx: 0 } });
    renderHook(() => useBackButton());
    await waitFor(() => expect(backButton.handler).toBeTypeOf('function'));
    backButton.handler?.();
    expect(backButton.leaveApp).toHaveBeenCalledOnce();
  });
});
