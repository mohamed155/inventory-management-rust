// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ReactNode } from 'react';
import { dataChangedChannel, stubBackend } from '../../setup/backend.ts';
import { useDataChanged } from '@/hooks/use-data-changed.ts';

afterEach(cleanup);

describe('useDataChanged', () => {
  it('refreshes every query when data changes, until it is unmounted', () => {
    const channel = dataChangedChannel();
    stubBackend({ onDataChanged: channel.onDataChanged });
    const client = new QueryClient();
    const invalidate = vi.spyOn(client, 'invalidateQueries');
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );

    const { unmount } = renderHook(() => useDataChanged(), { wrapper });
    act(() => channel.emit([{ type: 'Sale', id: 's1' }]));

    expect(invalidate).toHaveBeenCalledTimes(1);
    expect(invalidate.mock.calls[0]).toEqual([]);
    unmount();
    expect(channel.listeners.size).toBe(0);
  });
});
