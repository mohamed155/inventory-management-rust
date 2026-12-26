// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { dataChangedChannel, stubBackend } from '../../setup/backend.ts';
import { useActiveInventory } from '@/hooks/use-active-inventory.ts';
import { useDataChanged } from '@/hooks/use-data-changed.ts';
import { inventoryKeys } from '@/services/inventory.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

const clients: QueryClient[] = [];

const inventories = (...ids: string[]) => ({
  success: true,
  data: ids.map((id) => ({ id, name: id, createdAt: '2026-01-01T00:00:00Z', updatedAt: '2026-01-01T00:00:00Z' })),
});

function setup(active: string | null, ...ids: string[]) {
  const channel = dataChangedChannel();
  const getAllInventories = vi.fn().mockResolvedValue(inventories(...ids));
  stubBackend({ getAllInventories, onDataChanged: channel.onDataChanged });
  useInventoryStore.setState({ activeInventoryId: active });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  clients.push(client);
  renderHook(
    () => {
      useDataChanged();
      useActiveInventory();
    },
    {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    },
  );
  return { channel, client, getAllInventories };
}

const active = () => useInventoryStore.getState().activeInventoryId;
const loaded = (client: QueryClient) =>
  waitFor(() => expect(client.getQueryState(inventoryKeys.all)?.status).toBe('success'));

afterEach(() => {
  cleanup();
  for (const client of clients.splice(0)) client.clear();
  useInventoryStore.setState({ activeInventoryId: null });
});

describe('the active inventory is deleted by a decision (spec 012, FR-007)', () => {
  it('selects an existing one after a received decision', async () => {
    const { channel, client, getAllInventories } = setup('a', 'a', 'b');
    await loaded(client);
    getAllInventories.mockResolvedValue(inventories('b'));

    act(() => channel.emit([{ type: 'Inventory', id: 'a' }]));

    await waitFor(() => expect(active()).toBe('b'));
  });

  it('selects an existing one after a saved decision, which refreshes every query', async () => {
    const { client, getAllInventories } = setup('a', 'a', 'b');
    await loaded(client);
    // "Bring back the other inventory and delete this one instead" (FR-049).
    getAllInventories.mockResolvedValue(inventories('restored'));

    await act(() => client.invalidateQueries());

    await waitFor(() => expect(active()).toBe('restored'));
  });

  it('keeps one that still exists', async () => {
    const { client } = setup('b', 'a', 'b');
    await loaded(client);

    expect(active()).toBe('b');
  });

  it('selects none when nobody is signed in to one', async () => {
    const { client } = setup(null, 'a');
    await loaded(client);

    expect(active()).toBeNull();
  });
});
