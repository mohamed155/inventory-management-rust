import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useCurrentLang } from '@/store/lang.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';

const importBackend = vi.hoisted(() => ({
  takePreferencesImport: vi.fn(),
  confirmPreferencesImport: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({ backend: importBackend }));

import { runPreferencesImport } from '@/lib/preferences-import.ts';

const APPLIED_FLAG = 'preferences-import-applied';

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

beforeEach(() => {
  localStorage.removeItem(APPLIED_FLAG);
});

afterEach(() => {
  vi.clearAllMocks();
  vi.restoreAllMocks();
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
      expect(localStorage.getItem(APPLIED_FLAG)).toBe('true');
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

  it('does not reapply after confirmation fails and retries confirmation on later runs', async () => {
    importBackend.takePreferencesImport.mockResolvedValue({
      kind: 'apply',
      preferences: importedPreferences,
    });
    const confirmationFlags: Array<string | null> = [];
    importBackend.confirmPreferencesImport
      .mockImplementationOnce(async () => {
        confirmationFlags.push(localStorage.getItem(APPLIED_FLAG));
        throw new Error('confirmation unavailable');
      })
      .mockImplementation(async () => {
        confirmationFlags.push(localStorage.getItem(APPLIED_FLAG));
      });

    const setLang = vi.spyOn(useCurrentLang.getState(), 'setLang');
    const setPrimaryColor = vi.spyOn(
      useCurrentSettings.getState(),
      'setPrimaryColor',
    );
    const setCurrency = vi.spyOn(useCurrentSettings.getState(), 'setCurrency');
    const setDateFormat = vi.spyOn(
      useCurrentSettings.getState(),
      'setDateFormat',
    );
    const setExpiryWarningDays = vi.spyOn(
      useCurrentSettings.getState(),
      'setExpiryWarningDays',
    );
    const setLowStockThreshold = vi.spyOn(
      useCurrentSettings.getState(),
      'setLowStockThreshold',
    );
    const setPurchaseSaleEditMode = vi.spyOn(
      useCurrentSettings.getState(),
      'setPurchaseSaleEditMode',
    );
    const setActiveInventoryId = vi.spyOn(
      useInventoryStore.getState(),
      'setActiveInventoryId',
    );

    await runPreferencesImport();
    expect(localStorage.getItem(APPLIED_FLAG)).toBe('true');
    expect(setLang).toHaveBeenCalledTimes(1);
    expect(setPrimaryColor).toHaveBeenCalledTimes(1);
    expect(setCurrency).toHaveBeenCalledTimes(1);
    expect(setDateFormat).toHaveBeenCalledTimes(1);
    expect(setExpiryWarningDays).toHaveBeenCalledTimes(1);
    expect(setLowStockThreshold).toHaveBeenCalledTimes(1);
    expect(setPurchaseSaleEditMode).toHaveBeenCalledTimes(1);
    expect(setActiveInventoryId).toHaveBeenCalledTimes(1);

    await runPreferencesImport();
    await runPreferencesImport();

    expect(importBackend.confirmPreferencesImport).toHaveBeenCalledTimes(3);
    expect(confirmationFlags).toEqual(['true', 'true', 'true']);
    expect(setLang).toHaveBeenCalledTimes(1);
    expect(setPrimaryColor).toHaveBeenCalledTimes(1);
    expect(setCurrency).toHaveBeenCalledTimes(1);
    expect(setDateFormat).toHaveBeenCalledTimes(1);
    expect(setExpiryWarningDays).toHaveBeenCalledTimes(1);
    expect(setLowStockThreshold).toHaveBeenCalledTimes(1);
    expect(setPurchaseSaleEditMode).toHaveBeenCalledTimes(1);
    expect(setActiveInventoryId).toHaveBeenCalledTimes(1);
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
