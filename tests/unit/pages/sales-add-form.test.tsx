// @vitest-environment jsdom
// Real Sales page and sale dialog; only the backend is stubbed.
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Sales from '@/pages/sales.tsx';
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
  await i18n.changeLanguage('en');
  useCurrentUserStore.setState({ currentUser: {
    id: 'user-1', firstname: 'Ada', lastname: 'Lovelace', username: 'ada', role: 'admin',
  } as any });
  api = stubBackend({
    getAllCustomers: vi.fn().mockResolvedValue(ok([{ id: 'customer-1', firstname: 'Grace', lastname: 'Hopper' }])),
    getAllProducts: vi.fn().mockResolvedValue(ok([{ id: 'product-1', name: 'Tea' }])),
    getAllProductBatches: vi.fn().mockResolvedValue(ok([
      { id: 'batch-1', productId: 'product-1', quantity: 9, expirationDate: null, productionDate: null },
    ])),
  });
});

const renderSales = () => render(
  <MemoryRouter><QueryClientProvider client={createAppQueryClient()}><ConfirmProvider>
    <Sales />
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

const addSale = async () => {
  fireEvent.click(screen.getByRole('button', { name: 'Add Sale' }));
  await screen.findByRole('dialog');
};

const choose = async (label: string, option: string) => {
  fireEvent.click(field(label).getByRole('combobox'));
  fireEvent.click(await screen.findByRole('option', { name: new RegExp(option) }));
  // The closing list hands focus back to its button on a timer. Wait for it, or that late focus
  // change dismisses the next list the test opens.
  await waitFor(() => expect(document.activeElement).toBe(field(label).getByRole('combobox')));
};

const fillSale = async () => {
  await choose('Choose Customer', 'Grace Hopper');
  await choose('Choose Product', 'Tea');
  type(input('products.0.quantity'), '2');
  type(input('products.0.unitPrice'), '5');
  type(field('Paid Amount').getByRole('textbox'), '10');
};

const save = () => fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Save' }));

const formValues = () => ({
  customer: field('Choose Customer').getByRole('combobox').textContent,
  product: field('Choose Product').getByRole('combobox').textContent,
  quantity: input('products.0.quantity').value,
  unitPrice: input('products.0.unitPrice').value,
  paid: (field('Paid Amount').getByRole('textbox') as HTMLInputElement).value,
});

const filled = {
  customer: expect.stringContaining('Grace Hopper'),
  product: expect.stringContaining('Tea'),
  quantity: '2',
  unitPrice: '5',
  paid: '10',
};

describe('Sales page add-sale form', () => {
  it('keeps the values after a failed save and starts empty after a successful one', async () => {
    renderSales();
    await addSale();
    const empty = formValues();
    await fillSale();

    (api.createSale as any).mockRejectedValueOnce(new BackendError('INSUFFICIENT_STOCK', 'product-1:1'));
    save();
    await screen.findByText('Insufficient stock (Available Stock: 1)');
    expect(formValues()).toEqual(filled);

    save();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(api.createSale).toHaveBeenCalledTimes(2);

    await addSale();
    expect(formValues()).toEqual(empty);
  });

  it('keeps an unsaved draft when the dialog is cancelled', async () => {
    renderSales();
    await addSale();
    await fillSale();
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    await addSale();
    expect(formValues()).toEqual(filled);
  });
});
