import { useQuery } from '@tanstack/react-query';
import { useEffect } from 'react';
import { getAllInventories, inventoryKeys } from '@/services/inventory.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

/**
 * Selects an existing inventory when the active one is gone, as after a saved or received decision that
 * deletes it (spec 012, FR-007). Signed out, no inventory is active and none is chosen.
 */
export function useActiveInventory() {
  const activeId = useInventoryStore((state) => state.activeInventoryId);
  const setActive = useInventoryStore((state) => state.setActiveInventoryId);
  const { data, isFetching } = useQuery({ queryKey: inventoryKeys.all, queryFn: getAllInventories });

  useEffect(() => {
    // A list that is being read again may not have the newest inventory yet.
    const [first] = data ?? [];
    if (isFetching || !first || !activeId) return;
    if (!data?.some((inventory) => inventory.id === activeId)) setActive(first.id);
  }, [data, isFetching, activeId, setActive]);
}
