import { useEffect, useRef } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { isMobilePlatform } from '@/lib/backend.ts';
import { checkLockNow } from '@/hooks/use-lock.ts';

const localDay = (date: Date) => [
  date.getFullYear(),
  String(date.getMonth() + 1).padStart(2, '0'),
  String(date.getDate()).padStart(2, '0'),
].join('-');

const refreshKeys = new Set([
  'expiredProducts',
  'expiringProducts',
  'lowStockProducts',
  'topUpcomingPayingCustomers',
  'topUpcomingPayingProviders',
  'totalSalesAmount',
  'totalPurchasesAmount',
  'totalProfit',
  'dueFromCustomers',
  'dueToProviders',
  'allOverduePayments',
  'monthlyChartData',
]);

export function useAppResume(): void {
  const queryClient = useQueryClient();
  const lastActiveDay = useRef(localDay(new Date()));

  useEffect(() => {
    if (!isMobilePlatform()) return;
    const onVisibilityChange = () => {
      if (document.visibilityState !== 'visible') return;
      checkLockNow();
      const day = localDay(new Date());
      if (day !== lastActiveDay.current) {
        lastActiveDay.current = day;
        void queryClient.invalidateQueries({
          predicate: (query) => refreshKeys.has(String(query.queryKey[0])),
        });
      }
    };
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => document.removeEventListener('visibilitychange', onVisibilityChange);
  }, [queryClient]);
}
