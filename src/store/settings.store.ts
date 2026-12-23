import { createJSONStorage, persist } from 'zustand/middleware';
import { create } from 'zustand/react';

export type ColorToken =
  | 'violet'
  | 'blue'
  | 'green'
  | 'orange'
  | 'red'
  | 'zinc';
export type CurrencyCode = 'EGP' | 'USD' | 'EUR' | 'SAR' | 'AED' | 'GBP';
export type DateFormatPattern = 'dd/MM/yyyy' | 'MM/dd/yyyy' | 'yyyy-MM-dd';
export type PurchaseSaleEditMode = 'paymentOnly' | 'fullEdit';
export type LockMinutes = 1 | 5 | 15 | 30 | 60;

interface SettingsState {
  primaryColor: ColorToken;
  currency: CurrencyCode;
  dateFormat: DateFormatPattern;
  expiryWarningDays: number;
  lowStockThreshold: number;
  purchaseSaleEditMode: PurchaseSaleEditMode;
  lockMinutes: LockMinutes;
  setPrimaryColor: (color: ColorToken) => void;
  setCurrency: (currency: CurrencyCode) => void;
  setDateFormat: (format: DateFormatPattern) => void;
  setExpiryWarningDays: (days: number) => void;
  setLowStockThreshold: (threshold: number) => void;
  setPurchaseSaleEditMode: (mode: PurchaseSaleEditMode) => void;
  setLockMinutes: (minutes: LockMinutes) => void;
  resetSettings: () => void;
}

const defaults = {
  primaryColor: 'violet' as ColorToken,
  currency: 'EGP' as CurrencyCode,
  dateFormat: 'dd/MM/yyyy' as DateFormatPattern,
  expiryWarningDays: 90,
  lowStockThreshold: 15,
  purchaseSaleEditMode: 'fullEdit' as PurchaseSaleEditMode,
  lockMinutes: 15 as LockMinutes,
};

export const useCurrentSettings = create<SettingsState>()(
  persist(
    (set) => ({
      ...defaults,
      setPrimaryColor: (primaryColor) => set({ primaryColor }),
      setCurrency: (currency) => set({ currency }),
      setDateFormat: (dateFormat) => set({ dateFormat }),
      setExpiryWarningDays: (expiryWarningDays) => set({ expiryWarningDays }),
      setLowStockThreshold: (lowStockThreshold) => set({ lowStockThreshold }),
      setPurchaseSaleEditMode: (purchaseSaleEditMode) =>
        set({ purchaseSaleEditMode }),
      setLockMinutes: (lockMinutes) => set({ lockMinutes }),
      // The currency is only what the handover gives to inventories without one, so it stays.
      resetSettings: () => set(({ currency }) => ({ ...defaults, currency })),
    }),
    {
      name: 'app-settings',
      storage: createJSONStorage(() => localStorage),
    },
  ),
);
