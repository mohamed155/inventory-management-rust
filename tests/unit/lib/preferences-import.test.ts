import { afterEach, describe, expect, it, vi } from 'vitest';
import { useCurrentLang } from '@/store/lang.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

const importBackend = vi.hoisted(() => ({
  takePreferencesImport: vi.fn(),
  confirmPreferencesImport: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({ backend: importBackend }));

import { runPreferencesImport } from '@/lib/preferences-import.ts';

const importedPreferences = {
  lang: 'en' as const,
  settings: {
    primaryColor: 'blue' as const,
    currency: 'USD' as const,
    dateFormat: 'yyyy-MM-dd' as const,
    expiryWarningDays: 14,
    lowStockThreshold: 7,
    purchaseSaleEditMode: 'paymentOnly' as const,
  },
  activeInventoryId: 'inventory-imported',
};

afterEach(() => {
  vi.clearAllMocks();
  useCurrentLang.setState({ lang: 'ar' });
  useCurrentSettings.setState({
    primaryColor: 'violet',
    currency: 'EGP',
    dateFormat: 'dd/MM/yyyy',
    expiryWarningDays: 90,
    lowStockThreshold: 15,
    purchaseSaleEditMode: 'fullEdit',
  });
  useInventoryStore.setState({ activeInventoryId: null });
});

describe('runPreferencesImport', () => {
  it('applies imported preferences before confirmation', async () => {
    importBackend.takePreferencesImport.mockResolvedValue({
      kind: 'apply',
      preferences: importedPreferences,
    });
    importBackend.confirmPreferencesImport.mockImplementation(async () => {
      expect(useCurrentLang.getState().lang).toBe('en');
      expect(useCurrentSettings.getState()).toMatchObject(
        importedPreferences.settings,
      );
      expect(useInventoryStore.getState().activeInventoryId).toBe(
        'inventory-imported',
      );
    });

    await runPreferencesImport();

    expect(importBackend.confirmPreferencesImport).toHaveBeenCalledOnce();
  });

  it('does not change stores or confirm when there is no import', async () => {
    importBackend.takePreferencesImport.mockResolvedValue({ kind: 'none' });

    await runPreferencesImport();

    expect(useCurrentLang.getState().lang).toBe('ar');
    expect(useCurrentSettings.getState()).toMatchObject({
      primaryColor: 'violet',
      currency: 'EGP',
      dateFormat: 'dd/MM/yyyy',
      expiryWarningDays: 90,
      lowStockThreshold: 15,
      purchaseSaleEditMode: 'fullEdit',
    });
    expect(useInventoryStore.getState().activeInventoryId).toBeNull();
    expect(importBackend.confirmPreferencesImport).not.toHaveBeenCalled();
  });

  it('resolves when taking preferences is rejected and leaves current stores intact', async () => {
    importBackend.takePreferencesImport.mockRejectedValue(new Error('unavailable'));

    await expect(runPreferencesImport()).resolves.toBeUndefined();

    expect(useCurrentLang.getState().lang).toBe('ar');
    expect(useInventoryStore.getState().activeInventoryId).toBeNull();
    expect(importBackend.confirmPreferencesImport).not.toHaveBeenCalled();
  });
});
