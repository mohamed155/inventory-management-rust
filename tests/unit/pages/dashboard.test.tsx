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
import { useCurrentSettings } from '@/store/settings.store.ts';

const dashboardMethods = [
  'getExpiringProducts',
  'getExpiredProducts',
  'getLowStockProducts',
  'getTopUpcomingPayingCustomers',
  'getTopUpcomingPayingProviders',
] as const;

const rejectedMethod = () =>
  Promise.reject(new BackendError('NOT_IMPLEMENTED'));
const invalidSetting = (detail: string) =>
  new BackendError('INVALID_DASHBOARD_SETTING', detail);

const renderDashboard = (queryClient = createAppQueryClient()) => {
  render(
    <MemoryRouter>
      <QueryClientProvider client={queryClient}>
        <Dashboard />
      </QueryClientProvider>
    </MemoryRouter>,
  );
  return queryClient;
};

const useFastRetries = (queryClient: ReturnType<typeof createAppQueryClient>) => {
  queryClient.setDefaultOptions({
    ...queryClient.getDefaultOptions(),
    queries: { ...queryClient.getDefaultOptions().queries, retryDelay: 0 },
  });
};

// The inventories query behind `useCurrency` is not one of the dashboard's.
const dashboardQueries = (queryClient: ReturnType<typeof createAppQueryClient>) =>
  queryClient.getQueryCache().getAll().filter((query) => query.queryKey[0] !== 'inventories');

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
      const queries = dashboardQueries(queryClient);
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

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  beforeEach(async () => {
    toast.error.mockClear();
    toast.info.mockClear();
    await i18n.changeLanguage('en');
    useCurrentSettings.setState({
      currency: 'EGP', dateFormat: 'dd/MM/yyyy', expiryWarningDays: 90,
      lowStockThreshold: 15,
    });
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

  it('shows expired batches above expiring products with local-day badges', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-12-10T12:00:00.000Z'));
    stubBackend({
      getExpiredProducts: vi.fn().mockResolvedValue({ success: true, data: [
        { name: 'Yesterday Tea', expirationDate: '2026-12-09T00:00:00.000Z', quantity: 2, daysSinceExpiry: 1 },
        { name: 'Earlier Tea', expirationDate: '2026-12-07T00:00:00.000Z', quantity: 1, daysSinceExpiry: 3 },
      ] }),
      getExpiringProducts: vi.fn().mockResolvedValue({ success: true, data: [
        { name: 'Soon Tea', expirationDate: '2026-12-12T00:00:00.000Z', quantity: 4 },
      ] }),
    });
    const queryClient = renderDashboard();

    expect(await screen.findByText('Yesterday Tea')).toBeTruthy();
    expect(screen.getByText('Expired: 09/12/2026')).toBeTruthy();
    expect(screen.getByText('1 day ago')).toBeTruthy();
    expect(screen.getByText('3 days ago')).toBeTruthy();
    expect(screen.getByText('2 units')).toBeTruthy();
    expect(screen.getByText('1 units')).toBeTruthy();
    expect(screen.getByText('Soon Tea')).toBeTruthy();
    expect(screen.getByText('4 units')).toBeTruthy();
    const expiredHeading = screen.getByText('Expired products');
    const expiringHeading = screen.getByText('Products about to expire');
    expect(expiredHeading.compareDocumentPosition(expiringHeading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    queryClient.clear();
  });

  it('keeps every list in step with a refetch when entries share a name and date', async () => {
    const day = '2026-12-12T00:00:00.000Z';
    const rows = (name: string, quantities: number[]) =>
      quantities.map((quantity) => ({ name, expirationDate: day, quantity }));
    const expiredRows = (name: string, quantities: number[]) =>
      quantities.map((quantity) => ({
        name,
        expirationDate: '2026-12-01T00:00:00.000Z',
        quantity,
        daysSinceExpiry: 9,
      }));
    const payments = (name: string, amounts: number[]) =>
      amounts.map((amountDue) => ({
        name,
        phone: null,
        payDueDate: day,
        amountDue,
        overdue: false,
      }));
    const ok = (data: unknown[]) => ({ success: true, data });
    stubBackend({
      getExpiringProducts: vi
        .fn()
        .mockResolvedValueOnce(ok([...rows('Tea', [41, 47]), ...rows('Milk', [11])]))
        .mockResolvedValue(ok([...rows('Rice', [21]), ...rows('Tea', [47]), ...rows('Milk', [11])])),
      getExpiredProducts: vi
        .fn()
        .mockResolvedValueOnce(ok([...expiredRows('Old Tea', [51, 57]), ...expiredRows('Old Milk', [31])]))
        .mockResolvedValue(ok([...expiredRows('Old Rice', [61]), ...expiredRows('Old Tea', [57]), ...expiredRows('Old Milk', [31])])),
      getLowStockProducts: vi
        .fn()
        .mockResolvedValueOnce(ok([{ name: 'Salt', totalQuantity: 3 }, { name: 'Salt', totalQuantity: 5 }, { name: 'Oil', totalQuantity: 6 }]))
        .mockResolvedValue(ok([{ name: 'Flour', totalQuantity: 2 }, { name: 'Salt', totalQuantity: 5 }, { name: 'Oil', totalQuantity: 6 }])),
      getTopUpcomingPayingCustomers: vi
        .fn()
        .mockResolvedValueOnce(ok([...payments('Ann', [701, 707]), ...payments('Bob', [711])]))
        .mockResolvedValue(ok([...payments('Cy', [721]), ...payments('Ann', [707]), ...payments('Bob', [711])])),
      getTopUpcomingPayingProviders: vi
        .fn()
        .mockResolvedValueOnce(ok([...payments('Dan', [801, 807]), ...payments('Eve', [811])]))
        .mockResolvedValue(ok([...payments('Fay', [821]), ...payments('Dan', [807]), ...payments('Eve', [811])])),
    });
    const queryClient = renderDashboard();
    expect(await screen.findByText('41 units')).toBeTruthy();

    await queryClient.invalidateQueries();
    expect(await screen.findByText('21 units')).toBeTruthy();
    expect(await screen.findByText('61 units')).toBeTruthy();
    expect(await screen.findByText('Flour')).toBeTruthy();
    expect(await screen.findByText('Cy')).toBeTruthy();
    expect(await screen.findByText('Fay')).toBeTruthy();

    for (const gone of ['41 units', '51 units', '3 units']) {
      expect(screen.queryByText(gone)).toBeNull();
    }
    for (const gone of [/\b701\b/, /\b801\b/]) {
      expect(screen.queryByText(gone)).toBeNull();
    }
    expect(screen.getAllByText('Tea')).toHaveLength(1);
    expect(screen.getAllByText('Old Tea')).toHaveLength(1);
    expect(screen.getAllByText('Salt')).toHaveLength(1);
    expect(screen.getAllByText('Ann')).toHaveLength(1);
    expect(screen.getAllByText('Dan')).toHaveLength(1);
    queryClient.clear();
  });

  it('hides the expired products group when the list is empty', async () => {
    stubBackend({
      getExpiredProducts: vi.fn().mockResolvedValue({ success: true, data: [] }),
    });
    const queryClient = renderDashboard();

    await waitFor(() => expect(dashboardQueries(queryClient).length).toBe(5));
    expect(screen.queryByText('Expired products')).toBeNull();
    queryClient.clear();
  });

  it('labels zero-quantity stock as out of stock and positive rows as low stock', async () => {
    stubBackend({
      getLowStockProducts: vi.fn().mockResolvedValue({ success: true, data: [
        { name: 'Empty Tea', totalQuantity: 0 },
        { name: 'Low Coffee', totalQuantity: 3 },
      ] }),
    });
    const queryClient = renderDashboard();

    expect(await screen.findByText('Empty Tea')).toBeTruthy();
    expect(screen.getByText('Out of stock')).toBeTruthy();
    expect(screen.getByText('Low stock')).toBeTruthy();
    queryClient.clear();
  });

  it('shows the whole-number validation message for a failed expiring query without a toast', async () => {
    stubBackend({
      getExpiringProducts: vi.fn(() => Promise.reject(invalidSetting('days'))),
    });
    const queryClient = createAppQueryClient();
    useFastRetries(queryClient);
    renderDashboard(queryClient);

    await waitFor(() => expect(queryClient.getQueryState(['expiringProducts', 90])?.status).toBe('error'));
    expect(screen.getByText('Expiry warning and low stock threshold must be whole numbers of 0 or more')).toBeTruthy();
    expect(screen.queryByText('No products about to expire')).toBeNull();
    expect(toast.error).not.toHaveBeenCalled();
    queryClient.clear();
  });

  it('shows the whole-number validation message for a failed stock alert query without a toast', async () => {
    stubBackend({
      getLowStockProducts: vi.fn(() => Promise.reject(invalidSetting('threshold'))),
    });
    const queryClient = createAppQueryClient();
    useFastRetries(queryClient);
    renderDashboard(queryClient);

    await waitFor(() => expect(queryClient.getQueryState(['lowStockProducts', 15])?.status).toBe('error'));
    expect(screen.getByText('Expiry warning and low stock threshold must be whole numbers of 0 or more')).toBeTruthy();
    expect(screen.queryByText('No stock alerts')).toBeNull();
    expect(toast.error).not.toHaveBeenCalled();
    queryClient.clear();
  });

  it('uses the backend overdue flag and omits a null customer phone', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-12-10T12:00:00.000Z'));
    stubBackend({
      getTopUpcomingPayingCustomers: vi.fn().mockResolvedValue({ success: true, data: [
        { name: 'Ada Lovelace', phone: null, payDueDate: '2026-12-10T00:00:00.000Z', amountDue: 5, overdue: false },
      ] }),
    });
    const queryClient = renderDashboard();

    expect(await screen.findByText('Ada Lovelace')).toBeTruthy();
    expect(screen.getByText(/Due:/).textContent).not.toContain('(Overdue)');
    expect(screen.queryByText('null')).toBeNull();
    queryClient.clear();
  });
});
