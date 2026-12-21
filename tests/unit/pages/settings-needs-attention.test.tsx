// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter } from 'react-router';
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mobilePlatform = vi.hoisted(() => vi.fn(() => false));
vi.mock('@/lib/backend.ts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/backend.ts')>()),
  isMobilePlatform: mobilePlatform,
}));
vi.mock('@/components/settings/backup-section.tsx', () => ({ default: () => null }));
vi.mock('@/components/settings/user-management/user-management.tsx', () => ({ default: () => null }));
const ledger = vi.hoisted(() => ({ listDataIssues: vi.fn(), acknowledgeDataIssue: vi.fn() }));
vi.mock('@/services/ledger.ts', () => ledger);

import Settings from '@/pages/settings.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const issue = {
  id: 'issue-1', kind: 'negative_stock', batchId: 'batch-1', saleId: null, purchaseId: null,
  label: 'Tea went below zero', detail: null, detectedAt: new Date('2026-03-01T09:00:00.000Z'),
  resolvedAt: null,
};

function renderSettings() {
  const queryClient = createAppQueryClient();
  render(<MemoryRouter><QueryClientProvider client={queryClient}><Settings /></QueryClientProvider></MemoryRouter>);
  return queryClient;
}

const setUser = (role: string) => useCurrentUserStore.setState({ currentUser: {
  id: 'user-1', firstname: 'Ada', lastname: 'Lovelace', username: 'ada', role,
} as any });

beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage('en');
  useCurrentSettings.getState().resetSettings();
  ledger.listDataIssues.mockResolvedValue([issue]);
});
afterEach(cleanup);

describe('settings needs-attention section', () => {
  it.each([
    ['en', 'Needs attention', 'Tea went below zero'],
    ['ar', 'يحتاج إلى انتباه', 'Tea went below zero'],
  ])('shows the section to an admin in %s', async (lang, heading, issueLabel) => {
    await i18n.changeLanguage(lang);
    setUser('admin');
    const queryClient = renderSettings();

    expect(await screen.findByText(issueLabel)).toBeTruthy();
    expect(screen.getByRole('heading', { name: heading })).toBeTruthy();
    expect(ledger.listDataIssues).toHaveBeenCalled();
    queryClient.clear();
  });

  it.each([
    ['en', 'Needs attention'],
    ['ar', 'يحتاج إلى انتباه'],
  ])('hides the section from a non-admin user in %s and never loads the issues', async (lang, heading) => {
    await i18n.changeLanguage(lang);
    setUser('assistant');
    const queryClient = renderSettings();

    // The rest of the page renders, so the absence below is the section's own gate.
    expect(screen.getByText(i18n.t('Expiry Warning (days)'))).toBeTruthy();
    expect(screen.queryByRole('heading', { name: heading })).toBeNull();
    expect(screen.queryByText('Tea went below zero')).toBeNull();
    expect(ledger.listDataIssues).not.toHaveBeenCalled();
    queryClient.clear();
  });
});
