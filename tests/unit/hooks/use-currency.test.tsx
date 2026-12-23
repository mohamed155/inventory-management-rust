// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { useCurrency } from '@/hooks/use-currency.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

const inventory = (id: string, currency: string | null) => ({
  id,
  name: id,
  currency,
  createdAt: '2026-01-01T00:00:00.000Z',
  updatedAt: '2026-01-01T00:00:00.000Z',
});

const inventories = (...values: ReturnType<typeof inventory>[]) =>
  vi.fn().mockResolvedValue({ success: true, data: values });

function renderCurrency() {
  const queryClient = createAppQueryClient();
  return renderHook(() => useCurrency(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    ),
  });
}

beforeEach(() => {
  useInventoryStore.setState({ activeInventoryId: 'a' });
  useCurrentSettings.setState({ currency: 'GBP' });
});
afterEach(cleanup);

describe('useCurrency', () => {
  it("is the active inventory's currency, and follows a switch", async () => {
    stubBackend({ getAllInventories: inventories(inventory('a', 'SAR'), inventory('b', 'USD')) });
    const { result } = renderCurrency();
    await waitFor(() => expect(result.current).toBe('SAR'));
    act(() => useInventoryStore.getState().setActiveInventoryId('b'));
    expect(result.current).toBe('USD');
  });

  it('is empty until the inventories are known, so no wrong currency is shown', () => {
    stubBackend({ getAllInventories: vi.fn().mockReturnValue(new Promise(() => {})) });
    const { result } = renderCurrency();
    expect(result.current).toBe('');
  });

  it("is the device's currency while the handover has not filled the inventory", async () => {
    stubBackend({ getAllInventories: inventories(inventory('a', null)) });
    const { result } = renderCurrency();
    await waitFor(() => expect(result.current).toBe('GBP'));
  });
});
