// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { MemoryRouter, useNavigate } from 'react-router';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import Layout from '@/layout.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import '@/i18n/i18n.ts';
import i18n from 'i18next';

const matchMedia = (matches: boolean) => {
  vi.stubGlobal('matchMedia', vi.fn().mockImplementation((query: string) => ({
    matches: query.includes('max-width') && matches,
    media: query,
    onchange: null,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    addListener: vi.fn(),
    removeListener: vi.fn(),
    dispatchEvent: vi.fn(),
  })));
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const updater = () => ({
  onUpdateAvailable: vi.fn(),
  onUpdateDownloaded: vi.fn(),
  onUpdateError: vi.fn(),
});

beforeEach(async () => {
  stubBackend(updater());
  await i18n.changeLanguage('en');
});

describe('mobile layout', () => {
  it('opens a drawer containing navigation, inventory, settings, and logout below md', () => {
    matchMedia(true);
    const client = createAppQueryClient();
    render(<ConfirmProvider><MemoryRouter><QueryClientProvider client={client}><Layout /></QueryClientProvider></MemoryRouter></ConfirmProvider>);

    fireEvent.click(screen.getByRole('button', { name: i18n.t('menu.open') }));
    for (const label of ['Dashboard', 'Inventory', 'Purchases', 'Sales', 'Customers', 'Providers', 'Reports', 'Settings', 'Logout', 'Select Inventory']) {
      expect(label === 'Select Inventory' ? screen.getAllByText(label).length : screen.getByText(label)).toBeTruthy();
    }
    // Close is an outlined icon button that keeps its accessible name.
    const close = screen.getByRole('button', { name: i18n.t('menu.close') });
    expect(close.textContent).toBe('');
    expect(close.querySelector('svg')).toBeTruthy();
    expect(close.className.split(/\s+/)).toContain('border');
    // The dropdown sits at the start of the drawer and the manage button at the end.
    const switcher = document.querySelector('.mobile-nav-inventory')?.firstElementChild;
    expect(switcher?.className.split(/\s+/)).toContain('justify-between');
    client.clear();
  });

  it('lays the phone header out as menu at the start, dropdown in the middle, manage button at the end', () => {
    matchMedia(true);
    const client = createAppQueryClient();
    render(<ConfirmProvider><MemoryRouter><QueryClientProvider client={client}><Layout /></QueryClientProvider></MemoryRouter></ConfirmProvider>);

    const header = document.querySelector('header') as HTMLElement;
    const tokens = (el: Element) => el.className.split(/\s+/);
    expect(tokens(header)).toContain('grid-cols-[1fr_auto_1fr]');
    expect(tokens(header)).toContain('px-4');
    const [menu, switcher] = Array.from(header.children);
    // The switcher wrapper is `display: contents`, so its two children are cells of the header grid.
    expect(tokens(switcher)).toContain('contents');
    const [dropdown, manage] = Array.from(switcher.children);
    expect(tokens(menu)).toContain('justify-self-start');
    expect(tokens(dropdown)).toContain('justify-self-center');
    expect(tokens(manage)).toContain('justify-self-end');
    expect(manage.getAttribute('title')).toBe(i18n.t('Manage Inventories'));
    client.clear();
  });

  it('keeps the desktop sidenav at md and above', () => {
    matchMedia(false);
    const client = createAppQueryClient();
    render(<ConfirmProvider><MemoryRouter><QueryClientProvider client={client}><Layout /></QueryClientProvider></MemoryRouter></ConfirmProvider>);

    expect(screen.getByRole('button', { name: 'Dashboard' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: i18n.t('menu.open') })).toBeNull();
    client.clear();
  });
});

/** A page change that no menu item asked for, as a review mark in the drawer makes. */
function Elsewhere() {
  const navigate = useNavigate();
  return <>
    <button type="button" data-testid="elsewhere" onClick={() => navigate('/conflicts?record=a')}>go</button>
    <button type="button" data-testid="back" onClick={() => navigate(-1)}>back</button>
  </>;
}

describe('phone menu button with conflicts (FR-012)', () => {
  afterEach(() => useCurrentUserStore.setState({ currentUser: null }));

  const renderPhone = (unresolved: number) => {
    matchMedia(true);
    stubBackend({
      ...updater(),
      // The layout reads the signed-in user again, and signs out one it cannot find.
      getUserById: vi.fn().mockResolvedValue({ success: true, data: { id: 'user-1' } }),
      getConflictSummary: vi.fn().mockResolvedValue({
        success: true,
        data: { unresolved, resolvableIds: [], updateNeeded: 0, everHad: true },
      }),
    });
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    const client = createAppQueryClient();
    render(<ConfirmProvider><MemoryRouter><QueryClientProvider client={client}><Layout /><Elsewhere /></QueryClientProvider></MemoryRouter></ConfirmProvider>);
    return client;
  };

  it('shows the number on the menu button and says it', async () => {
    const client = renderPhone(3);

    const menu = await screen.findByRole('button', { name: 'Menu, 3 conflicts need review' });
    expect(menu.querySelector('[aria-hidden="true"]:not(svg)')?.textContent).toBe('3');
    expect(document.querySelector('header')?.children).toHaveLength(2);
    client.clear();
  });

  it('keeps its name when there is nothing to review', async () => {
    const client = renderPhone(0);

    await new Promise((resolve) => setTimeout(resolve, 0));
    const menu = screen.getByRole('button', { name: i18n.t('menu.open') });
    expect(menu.textContent).toBe('');
    client.clear();
  });

  it('closes the drawer when the page changes, as a mark inside it does', async () => {
    const client = renderPhone(1);
    fireEvent.click(await screen.findByRole('button', { name: /^Menu/ }));

    expect(screen.getByRole('button', { name: i18n.t('menu.close') })).toBeTruthy();
    fireEvent.click(screen.getByTestId('elsewhere'));

    await waitFor(() => expect(screen.queryByRole('button', { name: i18n.t('menu.close') })).toBeNull());
    // Back returns to the page the menu was opened on; the menu stays closed.
    fireEvent.click(screen.getByTestId('back'));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByRole('button', { name: i18n.t('menu.close') })).toBeNull();
    client.clear();
  });
});
