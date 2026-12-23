import { readdirSync, readFileSync } from 'node:fs';
import { join, sep } from 'node:path';
import { beforeEach, describe, expect, it } from 'vitest';
import { useCurrentSettings } from '@/store/settings.store.ts';

const defaults = {
  primaryColor: 'violet' as const,
  currency: 'EGP' as const,
  dateFormat: 'dd/MM/yyyy' as const,
  expiryWarningDays: 10,
  lowStockThreshold: 10,
  purchaseSaleEditMode: 'fullEdit' as const,
  lockMinutes: 15 as const,
};

beforeEach(() => {
  useCurrentSettings.setState(defaults);
});

describe('settings store', () => {
  it('starts with default values', () => {
    const state = useCurrentSettings.getState();
    expect(state.primaryColor).toBe('violet');
    expect(state.currency).toBe('EGP');
    expect(state.dateFormat).toBe('dd/MM/yyyy');
    expect(state.expiryWarningDays).toBe(10);
    expect(state.lowStockThreshold).toBe(10);
    expect(state.purchaseSaleEditMode).toBe('fullEdit');
    expect(state.lockMinutes).toBe(15);
  });

  it('setPrimaryColor updates the color', () => {
    useCurrentSettings.getState().setPrimaryColor('blue');
    expect(useCurrentSettings.getState().primaryColor).toBe('blue');
  });

  it('setCurrency updates the currency', () => {
    useCurrentSettings.getState().setCurrency('USD');
    expect(useCurrentSettings.getState().currency).toBe('USD');
  });

  it('persists a supported lock duration', () => {
    useCurrentSettings.getState().setLockMinutes(30);
    expect(useCurrentSettings.getState().lockMinutes).toBe(30);
  });

  it('setDateFormat updates the format pattern', () => {
    useCurrentSettings.getState().setDateFormat('MM/dd/yyyy');
    expect(useCurrentSettings.getState().dateFormat).toBe('MM/dd/yyyy');
  });

  it('setExpiryWarningDays updates the days value', () => {
    useCurrentSettings.getState().setExpiryWarningDays(30);
    expect(useCurrentSettings.getState().expiryWarningDays).toBe(30);
  });

  it('setLowStockThreshold updates the threshold', () => {
    useCurrentSettings.getState().setLowStockThreshold(5);
    expect(useCurrentSettings.getState().lowStockThreshold).toBe(5);
  });

  it('defaults purchaseSaleEditMode to fullEdit', () => {
    expect(useCurrentSettings.getState().purchaseSaleEditMode).toBe('fullEdit');
  });

  it('setPurchaseSaleEditMode updates the mode', () => {
    useCurrentSettings.getState().setPurchaseSaleEditMode('paymentOnly');
    expect(useCurrentSettings.getState().purchaseSaleEditMode).toBe(
      'paymentOnly',
    );
  });

  it('resetSettings reverts purchaseSaleEditMode to fullEdit', () => {
    useCurrentSettings.getState().setPurchaseSaleEditMode('paymentOnly');
    useCurrentSettings.getState().resetSettings();
    expect(useCurrentSettings.getState().purchaseSaleEditMode).toBe('fullEdit');
  });

  it('resetSettings reverts all values to defaults', () => {
    const { setPrimaryColor, setCurrency, setDateFormat, resetSettings } =
      useCurrentSettings.getState();
    setPrimaryColor('red');
    setCurrency('EUR');
    setDateFormat('yyyy-MM-dd');

    resetSettings();

    const state = useCurrentSettings.getState();
    expect(state.primaryColor).toBe('violet');
    expect(state.currency).toBe('EUR');
    expect(state.dateFormat).toBe('dd/MM/yyyy');
  });
});

// Spec 011 research R12: the currency belongs to the inventory. The stored device value is only what
// the handover gives to inventories that have none.
describe('device currency', () => {
  it('survives a reset', () => {
    useCurrentSettings.getState().setCurrency('SAR');
    useCurrentSettings.getState().resetSettings();
    expect(useCurrentSettings.getState().currency).toBe('SAR');
  });

  it('is read by no file but the handover', () => {
    const reads = [
      /useCurrentSettings\(\s*\(?\s*\w+\s*\)?\s*=>\s*\w+\.currency\b/,
      /useCurrentSettings\.getState\(\)\.currency\b/,
      /\{[^{}]*\bcurrency\b[^{}]*\}\s*=\s*useCurrentSettings\b/,
    ];
    const readers = readdirSync('src', { recursive: true, encoding: 'utf8' })
      .filter((path) => /\.tsx?$/.test(path))
      .filter((path) => {
        const source = readFileSync(join('src', path), 'utf8');
        return reads.some((read) => read.test(source));
      })
      .map((path) => path.split(sep).join('/'));
    expect(readers).toEqual(['lib/currency-handover.ts']);
  });
});
