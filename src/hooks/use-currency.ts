import { useQuery } from '@tanstack/react-query';
import { useDeviceCurrency } from '@/lib/currency-handover.ts';
import { getAllInventories, inventoryKeys } from '@/services/inventory.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import type { CurrencyCode } from '@/store/settings.store.ts';

/**
 * The active inventory's currency. It is empty while the inventories load, so that no amount is shown
 * in the wrong currency; the router fills them in before any page renders.
 */
export function useCurrency(): CurrencyCode | '' {
  const activeInventoryId = useInventoryStore((s) => s.activeInventoryId);
  const deviceCurrency = useDeviceCurrency();
  const { data } = useQuery({ queryKey: inventoryKeys.all, queryFn: getAllInventories });
  if (!data) return '';
  return data.find((inventory) => inventory.id === activeInventoryId)?.currency ?? deviceCurrency;
}
