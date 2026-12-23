// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@/components/settings/backup-section.tsx', () => ({ default: () => null }));
vi.mock('@/components/settings/user-management/user-management.tsx', () => ({ default: () => null }));

import { stubBackend } from '../../setup/backend.ts';
import Settings from '@/pages/settings.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const inventory = (id: string, currency: string) => ({
  id,
  name: id,
  currency,
  createdAt: '2026-01-01T00:00:00.000Z',
  updatedAt: '2026-01-01T00:00:00.000Z',
});

// Radix Select uses these, and jsdom has none of them.
beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useInventoryStore.setState({ activeInventoryId: 'a' });
  useCurrentSettings.setState({ currency: 'GBP' });
  useCurrentUserStore.setState({ currentUser: { id: 'user-1', role: 'assistant' } as never });
});
afterEach(cleanup);

function renderSettings() {
  const backend = stubBackend({
    getAllInventories: vi.fn().mockResolvedValue({
      success: true,
      data: [inventory('a', 'SAR'), inventory('b', 'EUR')],
    }),
    updateInventory: vi.fn().mockResolvedValue({ success: true, data: inventory('a', 'USD') }),
  });
  render(
    <MemoryRouter>
      <QueryClientProvider client={createAppQueryClient()}>
        <Settings />
      </QueryClientProvider>
    </MemoryRouter>,
  );
  return backend;
}

const currencyShown = () => screen.getByText(i18n.t('Currency')).parentElement?.textContent ?? '';

describe('settings currency', () => {
  it("shows the active inventory's currency and changes only that inventory", async () => {
    const backend = renderSettings();
    await waitFor(() => expect(currencyShown()).toContain(i18n.t('SAR')));

    const trigger = screen.getByText(i18n.t('Currency')).parentElement!.querySelector('button')!;
    fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    fireEvent.keyDown(await screen.findByRole('option', { name: i18n.t('USD') }), { key: 'Enter' });

    await waitFor(() => expect(backend.updateInventory).toHaveBeenCalledWith('a', null, 'USD', 'user-1'));
    expect(backend.updateInventory).toHaveBeenCalledOnce();
  });

  it('leaves the currency alone on reset', async () => {
    const backend = renderSettings();
    await waitFor(() => expect(currencyShown()).toContain(i18n.t('SAR')));

    fireEvent.click(screen.getByRole('button', { name: i18n.t('Reset to Defaults') }));

    expect(backend.updateInventory).not.toHaveBeenCalled();
    expect(currencyShown()).toContain(i18n.t('SAR'));
    expect(useCurrentSettings.getState().currency).toBe('GBP');
  });
});
