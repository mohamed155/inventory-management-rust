// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render as renderPlain, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import Sidenav from '@/components/sidenav.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import '@/i18n/i18n.ts';
import i18n from 'i18next';

const toast = vi.hoisted(() => ({ error: vi.fn() }));
vi.mock('sonner', () => ({ toast }));
vi.mock('react-router', async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  useNavigate: () => vi.fn(),
}));

const clients: ReturnType<typeof createAppQueryClient>[] = [];
const render = (ui: React.ReactElement) => {
  const client = createAppQueryClient();
  clients.push(client);
  return renderPlain(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
};

afterEach(() => {
  cleanup();
  for (const client of clients.splice(0)) client.clear();
  useCurrentUserStore.setState({ currentUser: null });
  window.location.hash = '';
});

describe('Sidenav updater', () => {
  it('moves from Download update to Downloading to Update now', async () => {
    let available: (() => void) | undefined;
    let downloaded: (() => void) | undefined;
    const backend = stubBackend({
      onUpdateAvailable: vi.fn((callback) => { available = callback; }),
      onUpdateDownloaded: vi.fn((callback) => { downloaded = callback; }),
      onUpdateError: vi.fn(),
      downloadUpdate: vi.fn(),
      installUpdate: vi.fn(),
    });
    await i18n.changeLanguage('en');
    render(<Sidenav />);
    available?.();
    fireEvent.click(await screen.findByRole('button', { name: 'Download update' }));
    expect(backend.downloadUpdate).toHaveBeenCalledOnce();
    expect(screen.getByRole('button', { name: 'Downloading...' })).toBeTruthy();
    downloaded?.();
    fireEvent.click(await screen.findByRole('button', { name: 'Update now' }));
    expect(backend.installUpdate).toHaveBeenCalledOnce();
  });

  it('shows a translated error toast and returns to Download update after an update error', async () => {
    let available: (() => void) | undefined;
    let errored: ((payload: { stage: 'download' | 'install' }) => void) | undefined;
    stubBackend({
      onUpdateAvailable: vi.fn((callback) => { available = callback; }),
      onUpdateError: vi.fn((callback) => { errored = callback; }),
    });
    await i18n.changeLanguage('en');
    render(<Sidenav />);
    available?.();
    fireEvent.click(await screen.findByRole('button', { name: 'Download update' }));
    errored?.({ stage: 'download' });

    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledWith('Update failed', {
        description: 'Check your connection and try again.',
      }),
    );
    expect(screen.getByRole('button', { name: 'Download update' })).toBeTruthy();
  });
});

const summary = (over: Record<string, unknown>) =>
  vi.fn().mockResolvedValue({
    success: true,
    data: { unresolved: 0, resolvableIds: [], updateNeeded: 0, everHad: false, ...over },
  });

async function renderSignedIn(over: Record<string, unknown>, language = 'en') {
  const backend = stubBackend({
    getConflictSummary: summary(over),
    onUpdateAvailable: vi.fn(),
    onUpdateDownloaded: vi.fn(),
    onUpdateError: vi.fn(),
  });
  await i18n.changeLanguage(language);
  useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
  render(<Sidenav />);
  await waitFor(() => expect(backend.getConflictSummary).toHaveBeenCalledWith('user-1'));
  await new Promise((resolve) => setTimeout(resolve, 0));
}

const selected = (name: string) => screen.getByRole('button', { name }).className.includes('!bg-primary');

describe('Sidenav conflicts entry (FR-012, FR-015)', () => {
  it('is hidden while the shop never had a conflict', async () => {
    await renderSignedIn({ everHad: false });
    expect(screen.queryByRole('button', { name: /Conflicts/ })).toBeNull();
  });

  it('shows without a count when none is left, and ignores changes that need an update', async () => {
    await renderSignedIn({ everHad: true, updateNeeded: 3 });
    expect((await screen.findByRole('button', { name: 'Conflicts' })).textContent).toBe('Conflicts');
  });

  it.each([
    ['en', 1, 'Conflicts 1 conflict needs review'],
    ['en', 4, 'Conflicts 4 conflicts need review'],
    ['ar', 2, 'التعارضات تعارضان يحتاجان إلى مراجعة'],
  ])('shows the number with a spoken label in %s', async (language, unresolved, name) => {
    await renderSignedIn({ everHad: true, unresolved }, language);
    const entry = await screen.findByRole('button', {
      name: (spoken) => spoken.replace(/\s+/g, ' ').trim() === (name as string),
    });
    const shown = entry.querySelector('[aria-hidden="true"]:not(svg)');
    expect(shown?.textContent).toBe(String(unresolved));
  });

  it('is selected on its page, and its filters do not select another entry', async () => {
    window.location.hash = '#/conflicts?inventory=inventory-1&record=sales-1';
    await renderSignedIn({ everHad: true });
    await screen.findByRole('button', { name: 'Conflicts' });
    expect(selected('Conflicts')).toBe(true);
    expect(selected('Inventory')).toBe(false);
    expect(selected('Sales')).toBe(false);
  });
});
