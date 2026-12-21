// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter } from 'react-router';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import '@/i18n/i18n.ts';
import i18n from 'i18next';

const mobilePlatform = vi.hoisted(() => vi.fn(() => true));
vi.mock('@/lib/backend.ts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend.ts')>()),
  isMobilePlatform: mobilePlatform,
}));
vi.mock('@/components/settings/backup-section.tsx', () => ({ default: () => null }));
vi.mock('@/components/settings/user-management/user-management.tsx', () => ({ default: () => null }));

import Settings from '@/pages/settings.tsx';
import { useCurrentSettings } from '@/store/settings.store.ts';

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useCurrentSettings.getState().resetSettings();
  mobilePlatform.mockReturnValue(true);
});
afterEach(cleanup);

const alertInput = (label: string) =>
  screen.getByText(i18n.t(label)).closest('[data-slot="field"]')!.querySelector('input') as HTMLInputElement;

describe('settings page on mobile', () => {
  it('makes the general settings and alert controls full width', () => {
    const { container } = render(<MemoryRouter><QueryClientProvider client={createAppQueryClient()}><Settings /></QueryClientProvider></MemoryRouter>);
    const triggers = container.querySelectorAll('[data-slot="select-trigger"]');
    expect(triggers.length).toBeGreaterThan(0);
    for (const trigger of triggers) expect(trigger.className).toContain('w-full');
    expect(container.querySelector('.w-50')).toBeNull();
  });

  it('uses plain number fields for the dashboard alerts', () => {
    render(<MemoryRouter><QueryClientProvider client={createAppQueryClient()}><Settings /></QueryClientProvider></MemoryRouter>);
    const expiry = alertInput('Expiry Warning (days)');
    const stock = alertInput('Low Stock Threshold (units)');
    for (const input of [expiry, stock]) {
      expect(input.type).toBe('number');
      expect(input.min).toBe('1');
    }
    expect(screen.queryByRole('button', { name: i18n.t('number.operators.add') })).toBeNull();

    fireEvent.change(expiry, { target: { value: '30' } });
    expect(useCurrentSettings.getState().expiryWarningDays).toBe(30);
    fireEvent.change(stock, { target: { value: '0' } });
    expect(useCurrentSettings.getState().lowStockThreshold).toBe(15);
    expect(screen.getByText(i18n.t('Must be at least 1'))).toBeTruthy();
  });

  it('follows Reset to Defaults', () => {
    render(<MemoryRouter><QueryClientProvider client={createAppQueryClient()}><Settings /></QueryClientProvider></MemoryRouter>);
    const expiry = alertInput('Expiry Warning (days)');
    fireEvent.change(expiry, { target: { value: '30' } });
    fireEvent.click(screen.getByRole('button', { name: i18n.t('Reset to Defaults') }));
    expect(expiry.value).toBe('90');
  });

  it('keeps the fixed widths and arithmetic fields on desktop', () => {
    mobilePlatform.mockReturnValue(false);
    const { container } = render(<MemoryRouter><QueryClientProvider client={createAppQueryClient()}><Settings /></QueryClientProvider></MemoryRouter>);
    expect(container.querySelector('.w-50')).not.toBeNull();
    expect((alertInput('Expiry Warning (days)')).type).not.toBe('number');
  });
});
