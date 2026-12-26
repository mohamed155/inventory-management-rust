// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ReactNode } from 'react';
import { dataChangedChannel, stubBackend } from '../../setup/backend.ts';
import { useDataChanged } from '@/hooks/use-data-changed.ts';
import type { CurrentUser } from '@/models/user.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const ok = <T,>(data: T) => ({ success: true as const, data });

const signedIn: CurrentUser = {
  id: 'u1',
  firstname: 'Sara',
  lastname: 'Hassan',
  username: 'sara',
  role: 'admin',
};

const stored = (over: Record<string, unknown> = {}) => ({
  ...signedIn,
  createdAt: '2026-01-01T00:00:00.000Z',
  updatedAt: '2026-01-01T00:00:00.000Z',
  signInBlocked: false,
  ...over,
});

const wrapper = ({ children }: { children: ReactNode }) => (
  <QueryClientProvider client={new QueryClient()}>{children}</QueryClientProvider>
);

const current = () => useCurrentUserStore.getState().currentUser;

beforeEach(() => useCurrentUserStore.setState({ currentUser: signedIn }));
afterEach(() => {
  cleanup();
  useCurrentUserStore.setState({ currentUser: null });
});

describe('the signed-in user of an open session', () => {
  it('takes a held demotion at the start of the app', async () => {
    stubBackend({ getUserById: vi.fn().mockResolvedValue(ok(stored({ role: 'assistant' }))) });

    renderHook(() => useDataChanged(), { wrapper });

    await waitFor(() => expect(current()?.role).toBe('assistant'));
    expect(current()?.id).toBe('u1');
  });

  it('is signed out when a received change blocks them', async () => {
    const channel = dataChangedChannel();
    const getUserById = vi.fn().mockResolvedValue(ok(stored()));
    stubBackend({ getUserById, onDataChanged: channel.onDataChanged });
    renderHook(() => useDataChanged(), { wrapper });
    await waitFor(() => expect(getUserById).toHaveBeenCalledTimes(1));

    getUserById.mockResolvedValue(ok(stored({ signInBlocked: true })));
    act(() => channel.emit([{ type: 'Sale', id: 's1' }]));

    await waitFor(() => expect(current()).toBeNull());
  });

  it('stays signed in when their username becomes held (spec 012, FR-061)', async () => {
    const channel = dataChangedChannel();
    const getUserById = vi.fn().mockResolvedValue(ok(stored()));
    stubBackend({ getUserById, onDataChanged: channel.onDataChanged });
    renderHook(() => useDataChanged(), { wrapper });
    await waitFor(() => expect(getUserById).toHaveBeenCalledTimes(1));

    getUserById.mockResolvedValue(ok(stored({ username: 'sara#u1', heldUsername: 'sara' })));
    act(() => channel.emit([{ type: 'User', id: 'u1' }]));

    // The stored name, which the backup commands look the user up by.
    await waitFor(() => expect(current()?.username).toBe('sara#u1'));
    expect(current()?.id).toBe('u1');
  });

  it('is signed out when they are deleted', async () => {
    stubBackend({ getUserById: vi.fn().mockResolvedValue(ok(null)) });

    renderHook(() => useDataChanged(), { wrapper });

    await waitFor(() => expect(current()).toBeNull());
  });

  it('stays signed in when the user cannot be read', async () => {
    const getUserById = vi.fn().mockRejectedValue(new Error('busy'));
    stubBackend({ getUserById });

    renderHook(() => useDataChanged(), { wrapper });
    await waitFor(() => expect(getUserById).toHaveBeenCalled());
    await act(async () => {});

    expect(current()).toEqual(signedIn);
  });

  it('ignores an answer about someone who is no longer signed in', async () => {
    let answer: (value: unknown) => void = () => {};
    stubBackend({
      getUserById: vi.fn(() => new Promise((resolve) => (answer = resolve))),
    });
    renderHook(() => useDataChanged(), { wrapper });
    const other = { ...signedIn, id: 'u2' };
    act(() => useCurrentUserStore.setState({ currentUser: other }));

    await act(async () => answer(ok(null)));

    expect(current()).toEqual(other);
  });
});
