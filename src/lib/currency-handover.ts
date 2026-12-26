import { backend } from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';
import { afterWrite } from '@/lib/local-writes.ts';
import { getAllInventories } from '@/services/inventory.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

// Spec 011 research R12: the currency belongs to the inventory. The value this device stored is read
// here only; a restore sets it to the active inventory's first.

/**
 * Gives the device's currency to inventories that have none. It never throws: the database remembers
 * that the handover is pending, so the next start tries again.
 */
export async function handOverCurrency(): Promise<void> {
  try {
    afterWrite(unwrap(await backend.adoptDeviceCurrency(useCurrentSettings.getState().currency)));
  } catch {
    // The app must open; see above.
  }
}

/**
 * Keeps the active inventory's currency as the device's, before a restore replaces the data: the handover
 * then gives a restored older backup the currency in use now, not one the shop has since changed. It never
 * throws: a restore must not depend on it.
 */
export async function rememberCurrency(): Promise<void> {
  try {
    const { activeInventoryId } = useInventoryStore.getState();
    const active = (await getAllInventories()).find((one) => one.id === activeInventoryId);
    if (active?.currency) useCurrentSettings.getState().setCurrency(active.currency);
  } catch {
    // The device keeps the value it had.
  }
}

/** The currency of an inventory that the handover has not filled yet. */
export const useDeviceCurrency = () => useCurrentSettings((s) => s.currency);
