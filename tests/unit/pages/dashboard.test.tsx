// @vitest-environment jsdom
import {
  QueryCache,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({
  error: vi.fn(),
  info: vi.fn(),
}));
vi.mock('sonner', () => ({ toast }));
import { stubBackend } from '../../setup/backend.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { BackendError } from '@/lib/backend-errors.ts';
import Dashboard from '@/pages/dashboard.tsx';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const dashboardMethods = [
  'getExpiringProducts',
  'getLowStockProducts',
  'getTopUpcomingPayingCustomers',
  'getTopUpcomingPayingProviders',
] as const;

const rejectedMethod = () =>
  Promise.reject(new BackendError('NOT_IMPLEMENTED'));

describe('Dashboard', () => {
  it('opens with empty widgets and no notice when its queries are not supported yet', async () => {
    const methods = Object.fromEntries(
      dashboardMethods.map((method) => [method, vi.fn(rejectedMethod)]),
    );
    stubBackend(methods);
    const queryClient = createAppQueryClient();

    render(
      <MemoryRouter>
        <QueryClientProvider client={queryClient}>
          <Dashboard />
        </QueryClientProvider>
      </MemoryRouter>,
    );

    await waitFor(() => {
      const queries = queryClient.getQueryCache().getAll();
      expect(queries).toHaveLength(dashboardMethods.length);
      expect(queries.every((query) => query.state.status === 'error')).toBe(
        true,
      );
    });
    expect(toast.info).not.toHaveBeenCalled();
    expect(toast.error).not.toHaveBeenCalled();
    for (const method of dashboardMethods) {
      expect(methods[method]).toHaveBeenCalledOnce();
    }
    queryClient.clear();
    cleanup();
  });

  afterEach(cleanup);

  beforeEach(async () => {
    toast.error.mockClear();
    toast.info.mockClear();
    await i18n.changeLanguage('en');
    stubBackend(
      Object.fromEntries(
        dashboardMethods.map((method) => [method, vi.fn(rejectedMethod)]),
      ),
    );
  });

  it('renders its static structure without throwing or leaking rejected queries', async () => {
    await i18n.changeLanguage('ar');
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
