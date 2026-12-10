// @vitest-environment jsdom
// Real Purchases page and purchase dialog; only the backend is stubbed.
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({ error: vi.fn(), success: vi.fn() }));
vi.mock('sonner', () => ({ toast }));

import { stubBackend } from '../../setup/backend.ts';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Purchases from '@/pages/purchases.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

Object.defineProperties(Element.prototype, {
  hasPointerCapture: { configurable: true, value: () => false },
  scrollIntoView: { configurable: true, value: () => {} },
});
globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as never;

const ok = <T,>(data: T) => ({ success: true as const, data });

let api: ReturnType<typeof stubBackend>;
afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage('en');
  useCurrentUserStore.setState({ currentUser: {
    id: 'user-1', firstname: 'Ada', lastname: 'Lovelace', username: 'ada', role: 'admin',
  } as any });
  api = stubBackend({
    getAllProviders: vi.fn().mockResolvedValue(ok([{ id: 'provider-1', name: 'Acme' }])),
    getAllProducts: vi.fn().mockResolvedValue(ok([{ id: 'product-1', name: 'Tea' }])),
  });
});

const renderPurchases = () => render(
  <MemoryRouter><QueryClientProvider client={createAppQueryClient()}><ConfirmProvider>
    <Purchases />
  </ConfirmProvider></QueryClientProvider></MemoryRouter>,
);

const input = (name: string) => document.querySelector(`input[name="${name}"]`) as HTMLInputElement;
const type = (element: HTMLElement, value: string) => {
  fireEvent.focus(element);
  fireEvent.change(element, { target: { value } });
  fireEvent.blur(element);
};
const field = (label: string) => within(
  within(screen.getByRole('dialog')).getByText(label).closest('[data-slot="field"]') as HTMLElement,
);

const addPurchase = async () => {
  fireEvent.click(screen.getByRole('button', { name: 'Add Purchase' }));
  await screen.findByRole('dialog');
};

const choose = async (label: string, option: string) => {
  fireEvent.click(field(label).getByRole('combobox'));
  fireEvent.click(await screen.findByRole('option', { name: new RegExp(option) }));
};

const fillPurchase = async () => {
  await choose('Choose Provider', 'Acme');
  await choose('Choose Product', 'Tea');
  fireEvent.click(within(screen.getByRole('dialog')).getByRole('checkbox'));
  type(input('products.0.quantity'), '2');
  type(input('products.0.unitPrice'), '5');
  type(field('Paid Amount').getByRole('textbox'), '10');
};

const save = () => fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Save' }));

const formValues = () => ({
  provider: field('Choose Provider').getByRole('combobox').textContent,
  product: field('Choose Product').getByRole('combobox').textContent,
  expirable: within(screen.getByRole('dialog')).getByRole('checkbox').getAttribute('aria-checked'),
  quantity: input('products.0.quantity').value,
  unitPrice: input('products.0.unitPrice').value,
  paid: (field('Paid Amount').getByRole('textbox') as HTMLInputElement).value,
});

const filled = {
  provider: expect.stringContaining('Acme'),
  product: expect.stringContaining('Tea'),
  expirable: 'false',
  quantity: '2',
  unitPrice: '5',
  paid: '10',
};

describe('Purchases page add-purchase form', () => {
  it('keeps the values after a failed save and starts empty after a successful one', async () => {
    renderPurchases();
    await addPurchase();
    const empty = formValues();
    await fillPurchase();

    (api.createPurchase as any).mockRejectedValueOnce(new BackendError('DATABASE'));
    save();
    await waitFor(() => expect(toast.error).toHaveBeenCalled());
    expect(formValues()).toEqual(filled);

    save();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(api.createPurchase).toHaveBeenCalledTimes(2);

    await addPurchase();
    expect(formValues()).toEqual(empty);
  });

  it('keeps an unsaved draft when the dialog is closed', async () => {
    renderPurchases();
    await addPurchase();
    await fillPurchase();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    await addPurchase();
    expect(formValues()).toEqual(filled);
  });
});
