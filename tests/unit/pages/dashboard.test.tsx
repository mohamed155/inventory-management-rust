// @vitest-environment jsdom
import {
  QueryCache,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query';
import { render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { BackendError } from '@/lib/backend-errors.ts';
import Dashboard from '@/pages/dashboard.tsx';
import '@/i18n/i18n.ts';

const dashboardMethods = [
  'getDueFromCustomers',
  'getDueToProviders',
  'getTotalProfit',
  'getTotalPurchasesAmount',
  'getTotalSalesAmount',
  'getAllOverduePayments',
  'getExpiringProducts',
  'getLowStockProducts',
  'getTopUpcomingPayingCustomers',
  'getTopUpcomingPayingProviders',
  'getMonthlyChartData',
] as const;

const rejectedMethod = () =>
  Promise.reject(new BackendError('NOT_IMPLEMENTED'));

describe('Dashboard', () => {
  beforeEach(() => {
    stubBackend(
      Object.fromEntries(
        dashboardMethods.map((method) => [method, vi.fn(rejectedMethod)]),
      ),
    );
  });

  it('renders its static structure without throwing or leaking rejected queries', async () => {
    const unhandledRejections: PromiseRejectionEvent[] = [];
    const onUnhandledRejection = (event: PromiseRejectionEvent) => {
      event.preventDefault();
      unhandledRejections.push(event);
    };
    window.addEventListener('unhandledrejection', onUnhandledRejection);

    const queryClient = new QueryClient({
      queryCache: new QueryCache({ onError: vi.fn() }),
      defaultOptions: { queries: { retry: false } },
    });
    expect(() =>
      render(
        <MemoryRouter>
          <QueryClientProvider client={queryClient}>
            <Dashboard />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    ).not.toThrow();

    expect(screen.getByText('لوحة التحكم')).toBeTruthy();
    expect(screen.getByText('منتجات قاربت على الانتهاء')).toBeTruthy();
    expect(screen.getByText('تنبيهات المخزون')).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(unhandledRejections).toHaveLength(0);

    window.removeEventListener('unhandledrejection', onUnhandledRejection);
    queryClient.clear();
  });
});
