import { backend } from '@/lib/backend.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentLang } from '@/store/lang.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

const APPLIED_FLAG = 'preferences-import-applied';

export async function runPreferencesImport(): Promise<void> {
  try {
    const result = await backend.takePreferencesImport();
    if (result.kind === 'none') return;

    let alreadyApplied = false;
    try {
      alreadyApplied = localStorage.getItem(APPLIED_FLAG) === 'true';
    } catch {
      // Storage may be unavailable; keep the previous import behavior.
    }

    if (!alreadyApplied) {
      const { preferences } = result;
      useCurrentLang.getState().setLang(preferences.lang);
      const settings = useCurrentSettings.getState();
      settings.setPrimaryColor(preferences.settings.primaryColor);
      settings.setCurrency(preferences.settings.currency);
      settings.setDateFormat(preferences.settings.dateFormat);
      settings.setExpiryWarningDays(preferences.settings.expiryWarningDays);
      settings.setLowStockThreshold(preferences.settings.lowStockThreshold);
      settings.setPurchaseSaleEditMode(preferences.settings.purchaseSaleEditMode);
      if (preferences.activeInventoryId !== null) {
        useInventoryStore
          .getState()
          .setActiveInventoryId(preferences.activeInventoryId);
      }

      try {
        localStorage.setItem(APPLIED_FLAG, 'true');
      } catch {
        // Storage may be unavailable; keep the previous import behavior.
      }
    }

    await backend.confirmPreferencesImport();
  } catch {
    // Startup must continue with the currently persisted preferences.
  }
}
