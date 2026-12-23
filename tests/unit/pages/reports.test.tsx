// @vitest-environment jsdom
import type { ReactNode } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const dashboardServices = vi.hoisted(() => ({
  getTotalSalesAmount: vi.fn(),
  getTotalPurchasesAmount: vi.fn(),
  getTotalProfit: vi.fn(),
  getDueFromCustomers: vi.fn(),
  getDueToProviders: vi.fn(),
  getAllOverduePayments: vi.fn(),
  getMonthlyChartData: vi.fn(),
}));
const chartDataCalls = vi.hoisted(() => ({
  line: vi.fn(),
  bar: vi.fn(),
}));

vi.mock('@/services/dashboard.ts', () => dashboardServices);
vi.mock('recharts', () => {
  type ChartProps = { data?: unknown[] };
  return {
    Bar: () => null,
    BarChart: ({ data = [] }: ChartProps) => {
      chartDataCalls.bar(data);
      return null;
    },
    CartesianGrid: () => null,
    Legend: () => null,
    Line: () => null,
    LineChart: ({ data = [] }: ChartProps) => {
      chartDataCalls.line(data);
      return null;
    },
    ResponsiveContainer: ({ children }: { children: ReactNode }) => children,
    Tooltip: () => null,
    XAxis: () => null,
    YAxis: () => null,
  };
});

import { inventoryKeys } from '@/services/inventory.ts';
import Reports from '@/pages/reports.tsx';
import i18n from 'i18next';
import '@/i18n/i18n.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

const createQueryClient = () => new QueryClient({
  defaultOptions: { queries: { retry: false } },
});

const renderReports = () => {
  const queryClient = createQueryClient();
  queryClient.setQueryData(inventoryKeys.all, []);
  render(
    <QueryClientProvider client={queryClient}>
      <Reports />
    </QueryClientProvider>,
  );
  return queryClient;
};

afterEach(() => {
  cleanup();
  useCurrentSettings.setState({ currency: 'EGP' });
});

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useCurrentSettings.setState({ currency: 'USD' });
  dashboardServices.getTotalSalesAmount.mockReset().mockResolvedValue(125);
  dashboardServices.getTotalPurchasesAmount.mockReset().mockResolvedValue(75);
  dashboardServices.getTotalProfit.mockReset().mockResolvedValue(30);
  dashboardServices.getDueFromCustomers.mockReset().mockResolvedValue(12);
  dashboardServices.getDueToProviders.mockReset().mockResolvedValue(8);
  dashboardServices.getAllOverduePayments.mockReset().mockResolvedValue({
    totalRemainingAmount: 20,
    count: 2,
  });
  dashboardServices.getMonthlyChartData.mockReset().mockResolvedValue([]);
  chartDataCalls.line.mockClear();
  chartDataCalls.bar.mockClear();
});

describe('Reports page', () => {
  it('renders all six summary cards in the selected currency, including overdue count and amount', async () => {
    const queryClient = renderReports();

    await waitFor(() => expect(screen.getByText('Overdue payments').parentElement?.textContent).toContain('20 USD (2)'));
    for (const [title, value] of [
      ['Total sales', '125 USD'],
      ['Total Purchases', '75 USD'],
      ['Profit', '30 USD'],
      ['Due from customers', '12 USD'],
      ['Due to Providers', '8 USD'],
      ['Overdue payments', '20 USD (2)'],
    ]) {
      expect(within(screen.getByText(title).parentElement!).getByText(value)).toBeTruthy();
    }
    queryClient.clear();
  });

  it('renders six zero-valued cards for an empty inventory', async () => {
    dashboardServices.getTotalSalesAmount.mockResolvedValue(0);
    dashboardServices.getTotalPurchasesAmount.mockResolvedValue(0);
    dashboardServices.getTotalProfit.mockResolvedValue(0);
    dashboardServices.getDueFromCustomers.mockResolvedValue(0);
    dashboardServices.getDueToProviders.mockResolvedValue(0);
    dashboardServices.getAllOverduePayments.mockResolvedValue({
      totalRemainingAmount: 0,
      count: 0,
    });
    const queryClient = renderReports();

    await waitFor(() => expect(screen.getAllByText('0 USD')).toHaveLength(6));
    queryClient.clear();
  });

  it('passes monthly chart points in order with the existing month labels', async () => {
    const monthlyPoints = [
      { month: '2026-01', sales: 10, purchases: 4, profit: 3 },
      { month: '2026-03', sales: 20, purchases: 7, profit: 6 },
    ];
    dashboardServices.getMonthlyChartData.mockResolvedValue(monthlyPoints);
    const queryClient = renderReports();

    await waitFor(() => {
      expect(chartDataCalls.line).toHaveBeenCalled();
      expect(chartDataCalls.bar).toHaveBeenCalled();
    });
    const expected = monthlyPoints.map((point) => ({
      ...point,
      monthLabel: new Date(`${point.month}-01`).toLocaleDateString(undefined, {
        month: 'short',
        year: 'numeric',
      }),
    }));
    expect(chartDataCalls.line.mock.calls.at(-1)?.[0]).toEqual(expected);
    expect(chartDataCalls.bar.mock.calls.at(-1)?.[0]).toEqual(expected);
    queryClient.clear();
  });
});
