// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n from 'i18next';
import type { ReactNode } from 'react';
import { dataChangedChannel, stubBackend } from '../../setup/backend.ts';
import CustomerDialog from '@/components/dialogs/customer-dialog.tsx';
import InventoryDialog from '@/components/dialogs/inventory-dialog.tsx';
import ManageInventoriesDialog from '@/components/dialogs/manage-inventories-dialog.tsx';
import PurchaseDialog from '@/components/dialogs/purchase-dialog.tsx';
import SaleDialog from '@/components/dialogs/sale-dialog.tsx';
import UpdatePaymentDialog from '@/components/dialogs/update-payment-dialog.tsx';
import { MemoryRouter } from 'react-router';
import UserList from '@/components/settings/user-management/user-list.tsx';
import UserFormDialog from '@/components/settings/user-management/user-form-dialog.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';
import '@/i18n/i18n.ts';

const ok = <T,>(data: T) => ({ success: true as const, data });
const changedText = 'This record changed while you were editing it. Check the values before saving.';
const deletedText = 'This record was deleted and cannot be saved.';

let channel: ReturnType<typeof dataChangedChannel>;

beforeEach(async () => {
  channel = dataChangedChannel();
  await i18n.changeLanguage('en');
  useCurrentUserStore.setState({ currentUser: { id: 'u1' } as never });
});
afterEach(cleanup);

const client = () => new QueryClient({ defaultOptions: { queries: { retry: false } } });
const inProviders = (queries: QueryClient, children: ReactNode) => (
  <QueryClientProvider client={queries}>
    <ConfirmProvider>{children}</ConfirmProvider>
  </QueryClientProvider>
);
const input = (label: string) => {
  const found = screen.getByText(label).parentElement?.querySelector('input');
  if (!found) throw new Error(`no input for ${label}`);
  return found;
};

describe('an open edit dialog', () => {
  const customer = { id: 'c1', firstname: 'Ann', lastname: 'Old', phone: '1', address: '' };

  const anyway = 'This record changed while you were editing it. Save anyway?';
  const sure = 'Are you sure to edit this record?';
  const confirmStep = async (message: string) => {
    await screen.findByText(message);
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Confirm' })));
  };
  const freshCustomer = () =>
    vi.fn().mockResolvedValue(ok({ ...customer, lastname: 'New', phone: '2' }));

  it('refreshes the customer, keeps the typed name and saves only after a yes', async () => {
    stubBackend({ onDataChanged: channel.onDataChanged, getCustomerById: freshCustomer() });
    const onClose = vi.fn();
    render(inProviders(client(), <CustomerDialog open customer={customer} onClose={onClose} />));
    fireEvent.change(input('First Name'), { target: { value: 'Mine' } });

    await act(async () => channel.emit([{ type: 'Customer', id: 'c1' }]));

    await screen.findByText(changedText);
    expect(input('First Name').value).toBe('Mine');
    expect(input('Last Name').value).toBe('New');
    expect(input('Phone').value).toBe('2');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await confirmStep(sure);
    await confirmStep(anyway);
    await waitFor(() =>
      expect(onClose).toHaveBeenCalledWith(
        expect.objectContaining({ firstname: 'Mine', lastname: 'New', phone: '2' }),
      ),
    );
  });

  it('asks about a change that arrives while the edit is being confirmed', async () => {
    stubBackend({ onDataChanged: channel.onDataChanged, getCustomerById: freshCustomer() });
    const onClose = vi.fn();
    render(inProviders(client(), <CustomerDialog open customer={customer} onClose={onClose} />));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await screen.findByText(sure);

    await act(async () => channel.emit([{ type: 'Customer', id: 'c1' }]));
    await confirmStep(sure);

    await screen.findByText(anyway);
    expect(onClose).not.toHaveBeenCalled();
    await confirmStep(anyway);
    await waitFor(() =>
      expect(onClose).toHaveBeenCalledWith(expect.objectContaining({ lastname: 'New' })),
    );
  });

  it('says that a deleted customer cannot be saved', async () => {
    stubBackend({ onDataChanged: channel.onDataChanged });
    const onClose = vi.fn();
    render(inProviders(client(), <CustomerDialog open customer={customer} onClose={onClose} />));

    await act(async () => channel.emit([{ type: 'Customer', id: 'c1' }]));

    await screen.findByText(deletedText);
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })));
    expect(onClose).not.toHaveBeenCalled();
  });

  const user = {
    id: 'u2', firstname: 'Ann', lastname: 'Old', username: 'ann', role: 'assistant',
  } as const;

  it('refreshes the user, keeps the typed values and saves only after a yes', async () => {
    const getUserById = vi.fn().mockResolvedValue(
      ok({ ...user, lastname: 'New', role: 'admin', createdAt: '', updatedAt: '' }),
    );
    const mock = stubBackend({
      onDataChanged: channel.onDataChanged,
      getUserById,
      updateUser: vi.fn().mockResolvedValue(ok(user)),
    });
    render(
      inProviders(client(), <UserFormDialog open user={user} onClose={vi.fn()} onSuccess={vi.fn()} />),
    );
    fireEvent.change(input('First name'), { target: { value: 'Mine' } });
    fireEvent.change(input('New Password (leave blank to keep current)'), {
      target: { value: 'password123' },
    });

    await act(async () => channel.emit([{ type: 'User', id: 'u2' }]));

    await screen.findByText(changedText);
    expect(getUserById).toHaveBeenCalledWith('u2');
    expect(input('First name').value).toBe('Mine');
    expect(input('Last name').value).toBe('New');
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })));
    await screen.findByText(anyway);
    expect(mock.updateUser).not.toHaveBeenCalled();
    await confirmStep(anyway);
    await waitFor(() =>
      expect(mock.updateUser).toHaveBeenCalledWith(
        'u2',
        {
          firstname: 'Mine', lastname: 'New', username: 'ann', role: 'admin',
          password: 'password123',
        },
        'u1',
      ),
    );
  });

  it('warns when a received change altered only the password of the user', async () => {
    const getUserById = vi.fn().mockResolvedValue(
      ok({ ...user, createdAt: '2026-01-01T00:00:00.000Z', updatedAt: '2026-02-01T00:00:00.000Z' }),
    );
    const mock = stubBackend({
      onDataChanged: channel.onDataChanged,
      getUserById,
      updateUser: vi.fn().mockResolvedValue(ok(user)),
    });
    const opened = { ...user, updatedAt: new Date('2026-01-01T00:00:00.000Z') };
    render(
      inProviders(client(), <UserFormDialog open user={opened} onClose={vi.fn()} onSuccess={vi.fn()} />),
    );
    fireEvent.change(input('New Password (leave blank to keep current)'), {
      target: { value: 'password123' },
    });

    await act(async () => channel.emit([{ type: 'User', id: 'u2' }]));

    await screen.findByText(changedText);
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })));
    await screen.findByText(anyway);
    expect(mock.updateUser).not.toHaveBeenCalled();
  });

  it('warns about a password changed elsewhere for a user opened from the list', async () => {
    const stored = { ...user, createdAt: '2026-01-01T00:00:00.000Z', updatedAt: '2026-01-01T00:00:00.000Z' };
    stubBackend({
      onDataChanged: channel.onDataChanged,
      getUsers: vi.fn().mockResolvedValue(ok([stored])),
      getUserById: vi.fn().mockResolvedValue(ok({ ...stored, updatedAt: '2026-02-01T00:00:00.000Z' })),
    });
    render(<MemoryRouter>{inProviders(client(), <UserList />)}</MemoryRouter>);
    await screen.findByText('ann');
    fireEvent.click(document.querySelector('tbody button')!);

    await act(async () => channel.emit([{ type: 'User', id: 'u2' }]));

    await screen.findByText(changedText);
  });

  it('says that a deleted user cannot be saved', async () => {
    const mock = stubBackend({
      onDataChanged: channel.onDataChanged,
      getUserById: vi.fn().mockResolvedValue(ok(null)),
      updateUser: vi.fn(),
    });
    render(
      inProviders(client(), <UserFormDialog open user={user} onClose={vi.fn()} onSuccess={vi.fn()} />),
    );

    await act(async () => channel.emit([{ type: 'User', id: 'u2' }]));

    await screen.findByText(deletedText);
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })));
    expect(mock.updateUser).not.toHaveBeenCalled();
  });

  it('refreshes the sale being edited from the list behind it', async () => {
    const row = {
      id: 's1', customerId: 'c1', paidAmount: 1, discount: 0,
      date: '2026-12-01T00:00:00.000Z', payDueDate: '2026-12-20T00:00:00.000Z',
    };
    const item = { productId: 'p1', quantity: 2, unitPrice: 5 };
    stubBackend({
      onDataChanged: channel.onDataChanged,
      getAllSaleItems: vi.fn().mockResolvedValue(ok([{ ...item, quantity: 3 }])),
      getAllSalesPaginated: vi.fn().mockResolvedValue(ok({ data: [], total: 0 })),
    });
    const queries = client();
    await queries.prefetchQuery({
      queryKey: ['sales', 0],
      queryFn: () => ({
        data: [{ ...row, date: new Date(row.date), payDueDate: new Date(row.payDueDate), discount: 4 }],
        total: 1,
      }),
    });
    const initialData = {
      id: 's1', customerId: 'c1', paidAmount: 1, discount: 0,
      date: new Date(row.date), payDueDate: new Date(row.payDueDate),
      products: [{ id: 'p1', quantity: 2, unitPrice: 5 }],
    };
    render(inProviders(queries, <SaleDialog open initialData={initialData} onClose={vi.fn()} />));

    await act(async () => channel.emit([{ type: 'Sale', id: 's1' }]));

    await screen.findByText(changedText);
    expect(input('Quantity').value).toBe('3');
    expect(input('Discount').value).toBe('4');
  });

  it('keeps a typed payment when the page behind passes the same record again', async () => {
    stubBackend({ onDataChanged: channel.onDataChanged });
    const data = () => ({
      id: 's1', type: 'sale' as const, totalCost: 20, paidAmount: 10, remainingCost: 10,
      payDueDate: undefined, customerName: 'C',
    });
    const queries = client();
    const view = () => inProviders(queries, <UpdatePaymentDialog open type="sale" data={data() as never} onClose={vi.fn()} />);
    const { rerender } = render(view());
    fireEvent.change(input('Payment Amount'), { target: { value: '3' } });
    fireEvent.blur(input('Payment Amount'));

    rerender(view());

    expect(input('Payment Amount').value).toBe('3');
  });

  it('refreshes an untouched inventory rename and keeps a typed one', async () => {
    stubBackend({
      onDataChanged: channel.onDataChanged,
      getInventoryById: vi.fn().mockResolvedValue(ok({ id: 'i1', name: 'Theirs', currency: 'EGP' })),
    });
    const inventories = [{ id: 'i1', name: 'Shop', createdAt: new Date(), updatedAt: new Date() }];
    render(inProviders(client(), <ManageInventoriesDialog open onClose={vi.fn()} inventories={inventories as never} />));
    fireEvent.click(screen.getByTitle('Edit Inventory Name'));

    await act(async () => channel.emit([{ type: 'Inventory', id: 'i1' }]));

    await screen.findByText(changedText);
    expect(screen.getByDisplayValue('Theirs')).toBeTruthy();
  });

  const day = (value: string) => new Date(`${value}T00:00:00.000Z`);
  const header = { id: 'x1', paidAmount: 1, discount: 0, date: day('2026-12-01'), payDueDate: day('2026-12-20') };
  const listed = async (queries: QueryClient, key: string, queryFn: () => unknown) =>
    queries.prefetchQuery({ queryKey: [key, 0], queryFn });
  const saleData = { ...header, customerId: 'c1', products: [{ id: 'p1', quantity: 2, unitPrice: 5 }] };

  it('warns when the list behind the sale cannot be read again', async () => {
    stubBackend({
      onDataChanged: channel.onDataChanged,
      getAllSaleItems: vi.fn().mockResolvedValue(ok([{ productId: 'p1', quantity: 2, unitPrice: 5 }])),
    });
    const queries = client();
    const list = vi.fn().mockReturnValueOnce({ data: [{ ...header, customerId: 'c1' }], total: 1 });
    list.mockImplementation(() => Promise.reject(new Error('no')));
    await listed(queries, 'sales', list);
    render(inProviders(queries, <SaleDialog open initialData={saleData} onClose={vi.fn()} />));

    await act(async () => channel.emit([{ type: 'Sale', id: 'x1' }]));

    await screen.findByText(changedText);
  });

  it('does not call a listed sale without lines deleted', async () => {
    stubBackend({ onDataChanged: channel.onDataChanged });
    const queries = client();
    await listed(queries, 'sales', () => ({ data: [{ ...header, customerId: 'c1' }], total: 1 }));
    render(inProviders(queries, <SaleDialog open initialData={saleData} onClose={vi.fn()} />));

    await act(async () => channel.emit([{ type: 'Sale', id: 'x1' }]));

    await screen.findByText(changedText);
    expect(screen.queryByText(deletedText)).toBeNull();
  });

  it('refreshes the untouched lines of the purchase being edited', async () => {
    const line = {
      productId: 'p1', quantity: 2, unitPrice: 5, isExpirable: false,
      productionDate: null, expirationDate: null,
    };
    stubBackend({
      onDataChanged: channel.onDataChanged,
      getAllPurchaseItems: vi.fn().mockResolvedValue(ok([{ ...line, quantity: 7 }])),
    });
    const queries = client();
    await listed(queries, 'purchases', () => ({ data: [{ ...header, providerId: 'v1' }], total: 1 }));
    const initialData = {
      ...header, providerId: 'v1',
      products: [{ id: 'p1', isExpirable: false, quantity: 2, unitPrice: 5 }],
    };
    render(inProviders(queries, <PurchaseDialog open initialData={initialData} onClose={vi.fn()} />));

    await act(async () => channel.emit([{ type: 'Purchase', id: 'x1' }]));

    await screen.findByText(changedText);
    expect(input('Quantity').value).toBe('7');
  });

  it('refreshes a batch whose product changed and keeps the typed quantity', async () => {
    const product = { id: 'p1', name: 'Theirs', description: 'd', unitPrice: 9, isExpirable: false };
    const batch = { id: 'b1', productId: 'p1', quantity: 4, productionDate: null, expirationDate: null };
    stubBackend({
      onDataChanged: channel.onDataChanged,
      getAllProductBatches: vi.fn().mockResolvedValue(ok([{ ...batch, product }])),
    });
    const open = { ...batch, name: 'Shop', description: 'd', unitPrice: 5, isExpirable: false };
    render(inProviders(client(), <InventoryDialog open product={open as never} onClose={vi.fn()} />));
    fireEvent.change(input('Quantity'), { target: { value: '6' } });
    fireEvent.blur(input('Quantity'));

    await act(async () => channel.emit([{ type: 'Product', id: 'p1' }]));

    await screen.findByText(changedText);
    expect(input('Product name').value).toBe('Theirs');
    expect(input('Unit Price').value).toBe('9');
    expect(input('Quantity').value).toBe('6');
    expect(screen.getByText('Correction note (optional)')).toBeTruthy();
  });

  it('saves the inventory name that was read while the save waited', async () => {
    let finish: (value: unknown) => void = () => {};
    const updateInventory = vi.fn().mockResolvedValue(ok({}));
    stubBackend({
      onDataChanged: channel.onDataChanged,
      updateInventory,
      getInventoryById: vi.fn(() => new Promise((resolve) => { finish = resolve; })),
    });
    const inventories = [{ id: 'i1', name: 'Shop', createdAt: new Date(), updatedAt: new Date() }];
    render(inProviders(client(), <ManageInventoriesDialog open onClose={vi.fn()} inventories={inventories as never} />));
    fireEvent.click(screen.getByTitle('Edit Inventory Name'));
    await act(async () => channel.emit([{ type: 'Inventory', id: 'i1' }]));

    fireEvent.click(screen.getByTitle('Save'));
    await act(async () => finish(ok({ id: 'i1', name: 'Theirs', currency: 'EGP' })));
    await confirmStep(anyway);

    await waitFor(() => expect(updateInventory).toHaveBeenCalled());
    expect(updateInventory.mock.calls[0][1]).toBe('Theirs');
  });
});
