// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { MemoryRouter } from 'react-router';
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

beforeEach(async () => { await i18n.changeLanguage('en'); });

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
