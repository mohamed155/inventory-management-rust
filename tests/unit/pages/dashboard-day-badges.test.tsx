// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import type { ReactElement } from 'react';
import { MemoryRouter } from 'react-router';
import i18n from 'i18next';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

const platform = vi.hoisted(() => ({ mobile: true }));
const backend = vi.hoisted(() => ({
  setWindowTitle: vi.fn(),
  getExpiringProducts: vi.fn(),
  getExpiredProducts: vi.fn(),
  getLowStockProducts: vi.fn(),
  getTopUpcomingPayingCustomers: vi.fn(),
  getTopUpcomingPayingProviders: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({
  backend,
  isMobilePlatform: () => platform.mobile,
}));

import '@/i18n/i18n.ts';
import Dashboard from '@/pages/dashboard.tsx';
import { useAppResume } from '@/hooks/use-app-resume.ts';

const DAY_MS = 24 * 60 * 60 * 1000;
const ok = <T,>(data: T) => ({ success: true as const, data });

/** Mounted as in the app shell: the resume hook runs next to the dashboard. */
function ShellWithDashboard() {
  useAppResume();
  return <Dashboard />;
}

function resume() {
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' });
  act(() => {
    document.dispatchEvent(new Event('visibilitychange'));
  });
}

beforeAll(async () => {
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

const EXPIRING = (start: number) => [
  { name: 'Milk', quantity: 4, expirationDate: new Date(start + 2 * DAY_MS).toISOString() },
];

function stubOtherDashboardQueries() {
  for (const method of [
    'getExpiredProducts',
    'getLowStockProducts',
    'getTopUpcomingPayingCustomers',
    'getTopUpcomingPayingProviders',
  ] as const) {
    backend[method].mockResolvedValue(ok([]));
  }
}

const renderWith = (ui: ReactElement) => {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  return render(
    <MemoryRouter>
      <QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>
    </MemoryRouter>,
  );
};

describe('dashboard days-left badges on resume (T137, FR-023)', () => {
  it('counts from the new day when the phone resumes, without a refetch', async () => {
    platform.mobile = true;
    vi.useFakeTimers({ toFake: ['Date'], shouldAdvanceTime: true });
    const start = new Date(2026, 11, 15, 9, 0).getTime();
    vi.setSystemTime(start);
    backend.getExpiringProducts.mockResolvedValue(ok(EXPIRING(start)));
    stubOtherDashboardQueries();

    renderWith(<Dashboard />);
    expect(await screen.findByText('2 days left')).toBeTruthy();

    // Resume on the next day. The dashboard alone runs no refetch, so only the resume itself can re-render it.
    vi.setSystemTime(start + DAY_MS);
    resume();

    expect(await screen.findByText('1 day left')).toBeTruthy();
    expect(screen.queryByText('2 days left')).toBeNull();
    expect(backend.getExpiringProducts).toHaveBeenCalledTimes(1);
  });

  it('counts from the new day when the resume also refetches equal rows', async () => {
    platform.mobile = true;
    vi.useFakeTimers({ toFake: ['Date'], shouldAdvanceTime: true });
    const start = new Date(2026, 11, 15, 9, 0).getTime();
    vi.setSystemTime(start);
    backend.getExpiringProducts.mockResolvedValue(ok(EXPIRING(start)));
    stubOtherDashboardQueries();

    renderWith(<ShellWithDashboard />);
    expect(await screen.findByText('2 days left')).toBeTruthy();

    vi.setSystemTime(start + DAY_MS);
    resume();
    await waitFor(() => expect(backend.getExpiringProducts).toHaveBeenCalledTimes(2));

    expect(await screen.findByText('1 day left')).toBeTruthy();
    expect(screen.queryByText('2 days left')).toBeNull();
  });

  it('keeps the badge when the phone resumes on the same day', async () => {
    platform.mobile = true;
    vi.useFakeTimers({ toFake: ['Date'], shouldAdvanceTime: true });
    const start = new Date(2026, 11, 15, 9, 0).getTime();
    vi.setSystemTime(start);
    backend.getExpiringProducts.mockResolvedValue(ok(EXPIRING(start)));
    stubOtherDashboardQueries();

    renderWith(<ShellWithDashboard />);
    expect(await screen.findByText('2 days left')).toBeTruthy();

    vi.setSystemTime(start + 60 * 60 * 1000);
    resume();

    expect(screen.getByText('2 days left')).toBeTruthy();
    expect(backend.getExpiringProducts).toHaveBeenCalledTimes(1);
  });
});
