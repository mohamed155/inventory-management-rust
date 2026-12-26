// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mockProducts = vi.hoisted(() => vi.fn());
const mockBatches = vi.hoisted(() => vi.fn());
vi.mock('@/services/products.ts', () => ({
  getAllProducts: mockProducts,
  getAllProductBatches: mockBatches,
}));

import { PurchaseLinesForm } from '@/components/dialogs/purchase-lines-form.tsx';
import { SaleLinesForm } from '@/components/dialogs/sale-lines-form.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

afterEach(cleanup);
beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage('en');
  mockProducts.mockResolvedValue([{ id: 'product-1', name: 'Tea' }]);
  mockBatches.mockResolvedValue([]);
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as never;
});

const show = (form: ReactNode) =>
  render(
    <QueryClientProvider client={createAppQueryClient()}>
      {form}
      <button type="submit" form="lines">Review</button>
    </QueryClientProvider>,
  );

const type = (name: string, value: string) => {
  const input = document.querySelector(`input[name="${name}"]`) as HTMLInputElement;
  expect(input).not.toBeNull();
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
};

const review = () => fireEvent.click(screen.getByRole('button', { name: 'Review' }));

describe('SaleLinesForm', () => {
  it('returns only the lines and discount, without checking stock', async () => {
    const onSubmit = vi.fn();
    const onChange = vi.fn();
    show(
      <SaleLinesForm
        id="lines"
        initialData={{ discount: 0.5, products: [{ id: 'product-1', quantity: 1, unitPrice: 2 }] }}
        onSubmit={onSubmit}
        onChange={onChange}
      />,
    );
    // The product has no stock, and is still named.
    expect(await screen.findByText('Tea')).toBeTruthy();
    expect(screen.queryByText(/Available Stock/)).toBeNull();
    expect(screen.queryByText('Paid Amount')).toBeNull();
    expect(onChange).not.toHaveBeenCalled();

    type('products.0.quantity', '7');
    expect(onChange).toHaveBeenCalled();
    review();

    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0]![0]).toEqual({
      discount: 0.5,
      products: [{ id: 'product-1', quantity: 7, unitPrice: 2 }],
    });
  });
});

describe('PurchaseLinesForm', () => {
  it('returns only the lines and discount, without dates on a line that does not expire', async () => {
    const onSubmit = vi.fn();
    show(
      <PurchaseLinesForm
        id="lines"
        initialData={{
          discount: 1,
          products: [{ id: 'product-1', isExpirable: false, quantity: 5, unitPrice: 2, productionDate: new Date('2026-01-01') }],
        }}
        onSubmit={onSubmit}
      />,
    );
    expect(await screen.findByText('Tea')).toBeTruthy();
    expect(screen.queryByText('New product')).toBeNull();
    expect(screen.queryByText('Expirable')).toBeNull();
    expect(screen.queryByText('Paid Amount')).toBeNull();
    review();

    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect(onSubmit.mock.calls[0]![0]).toStrictEqual({
      discount: 1,
      products: [{
        id: 'product-1', isExpirable: false, quantity: 5, unitPrice: 2,
        productionDate: undefined, expirationDate: undefined,
      }],
    });
  });

  it('refuses a line without a product', async () => {
    const onSubmit = vi.fn();
    show(
      <PurchaseLinesForm
        id="lines"
        initialData={{ discount: 0, products: [{ id: '', isExpirable: false, quantity: 5, unitPrice: 2 }] }}
        onSubmit={onSubmit}
      />,
    );
    review();
    expect(await screen.findByText('Product is required')).toBeTruthy();
    expect(onSubmit).not.toHaveBeenCalled();
  });
});
