// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import i18n from 'i18next';
import { useEffect } from 'react';
import { MemoryRouter, useLocation } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import '@/i18n/i18n.ts';
import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Conflicts from '@/pages/conflicts.tsx';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const ok = <T,>(data: T) => ({ success: true as const, data });

const thisDevice = { kind: 'this', number: null };
const otherDevice = { kind: 'other', number: 2 };

const item = (id: string, over: Record<string, unknown> = {}) => ({
  id,
  type: 'field',
  title: `Record ${id}`,
  inventoryName: 'Main store',
  choice: 'value',
  userName: 'Sara Ali',
  device: thisDevice,
  at: '2026-12-03T09:00:00.000Z',
  source: 'decision',
  used: true,
  ...over,
});

const details = (id: string, over: Record<string, unknown> = {}) => ({
  ...item(id),
  field: null,
  currency: null,
  sides: [],
  values: [],
  changes: [],
  cut: 0,
  deletes: [],
  alsoBy: [],
  reason: null,
  ...over,
});

const side = (key: string, over: Record<string, unknown> = {}) => ({
  key,
  applied: false,
  deleted: false,
  value: { kind: 'text', value: key },
  field: null,
  differs: ['value'],
  device: thisDevice,
  userName: 'Sara Ali',
  at: '2026-12-01T09:00:00.000Z',
  ...over,
});

let address = '';
function Address() {
  const location = useLocation();
  useEffect(() => {
    address = location.pathname + location.search;
  }, [location]);
  return null;
}

let calls: {
  list: ReturnType<typeof vi.fn>;
  get: ReturnType<typeof vi.fn>;
};

function show({
  search = '?tab=history',
  items = [item('d:1')] as unknown[],
  total = undefined as number | undefined,
  entry = details('d:1') as unknown,
} = {}) {
  calls = {
    list: vi.fn().mockResolvedValue(ok({ items, total: total ?? items.length })),
    get: entry
      ? vi.fn().mockResolvedValue(ok(entry))
      : vi.fn().mockRejectedValue(new BackendError('NOT_FOUND')),
  };
  stubBackend({
    getAllInventories: vi.fn().mockResolvedValue(ok([])),
    listConflicts: vi.fn().mockResolvedValue(ok([])),
    getConflictMarks: vi.fn().mockResolvedValue(ok([])),
    getConflictSummary: vi.fn().mockResolvedValue(
      ok({
        unresolved: 0,
        resolvableIds: [],
        updateNeeded: 0,
        everHad: true,
      }),
    ),
    listConflictHistory: calls.list,
    getConflictHistory: calls.get,
  });
  return render(
    <MemoryRouter initialEntries={[`/conflicts${search}`]}>
      <QueryClientProvider client={createAppQueryClient()}>
        <Conflicts />
        <Address />
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

const text = () => document.body.textContent!;
const rows = () =>
  within(screen.getByRole('list', { name: 'History' })).getAllByRole('listitem');
const region = (name: string) => screen.getByRole('region', { name });

/** Opens `d:1` with these details and waits for it. */
async function open(over: Record<string, unknown>) {
  const view = show({
    search: '?tab=history&entry=d%3A1',
    entry: details('d:1', over),
  });
  await screen.findByRole('heading', { level: 2 });
  return view;
}

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useCurrentSettings.setState({ dateFormat: 'dd/MM/yyyy' });
  useCurrentUserStore.setState({
    currentUser: { id: 'u1', username: 'sara', role: 'admin' } as never,
  });
});
afterEach(cleanup);

describe('Conflicts page: the History tab', () => {
  it('opens from the tab, keeps it in the address and goes back to a bare address', async () => {
    show({ search: '' });
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'History' }), {
      button: 0,
    });

    await screen.findByRole('list', { name: 'History' });
    expect(address).toBe('/conflicts?tab=history');
    expect(calls.list).toHaveBeenCalledWith('u1', 1, 20, {
      type: null,
      inventoryId: null,
    });

    fireEvent.mouseDown(screen.getByRole('tab', { name: 'To review' }), {
      button: 0,
    });
    await waitFor(() => expect(address).toBe('/conflicts'));
  });

  it('lists the type, record, inventory, choice, user, device and time, newest as given', async () => {
    show({
      items: [
        item('d:2', { device: otherDevice, choice: 'keep' }),
        item('d:1', { type: 'shortage', choice: 'cover', used: false }),
      ],
    });
    await screen.findByRole('list', { name: 'History' });
    const [first, second] = rows();

    for (const part of [
      'Same field edited differently',
      'Record d:2',
      'Main store',
      'Kept it',
      'Sara Ali',
      'Device 2',
      '03/12/2026',
    ]) {
      expect(first.textContent).toContain(part);
    }
    expect(first.textContent).not.toContain('Not used');
    expect(second.textContent).toContain('Not enough stock');
    expect(second.textContent).toContain('Missing units covered');
    expect(second.textContent).toContain('Not used');
  });

  it('gives an old entry without a type or inventory a neutral heading', async () => {
    show({
      items: [
        item('note:1', {
          type: null,
          inventoryName: null,
          choice: null,
          source: 'closed_by_itself',
        }),
      ],
    });
    await screen.findByRole('list', { name: 'History' });

    expect(rows()[0].textContent).toContain('Settled conflict');
    expect(text()).not.toContain('Update the app');
    expect(text()).not.toContain('Deleted inventory');
  });

  it('says when there is no history', async () => {
    show({ items: [] });

    expect(await screen.findByText('No history yet')).toBeTruthy();
  });

  it('pages through a long history', async () => {
    show({ total: 45 });
    await screen.findByRole('list', { name: 'History' });
    expect((screen.getByRole('button', { name: 'Newer' }) as HTMLButtonElement).disabled).toBe(
      true,
    );

    fireEvent.click(screen.getByRole('button', { name: 'Older' }));

    await waitFor(() =>
      expect(calls.list).toHaveBeenLastCalledWith('u1', 2, 20, expect.anything()),
    );
  });

  it('filters by type on the server, and clearing keeps the tab', async () => {
    show({ items: [], search: '?tab=history&type=shortage' });

    expect(await screen.findByText('No entry matches this filter.')).toBeTruthy();
    expect(calls.list).toHaveBeenCalledWith('u1', 1, 20, {
      type: 'shortage',
      inventoryId: null,
    });

    fireEvent.click(screen.getByRole('button', { name: 'Clear filter' }));
    await waitFor(() => expect(address).toBe('/conflicts?tab=history'));
  });

  it('opens an entry from the list and goes back', async () => {
    show();
    await screen.findByRole('list', { name: 'History' });

    fireEvent.click(screen.getByRole('button', { name: 'Details' }));

    await screen.findByRole('button', { name: 'Back to history' });
    expect(address).toBe('/conflicts?tab=history&entry=d%3A1');
    expect(calls.get).toHaveBeenCalledWith('u1', 'd:1');

    fireEvent.click(screen.getByRole('button', { name: 'Back to history' }));
    await screen.findByRole('list', { name: 'History' });
    expect(address).toBe('/conflicts?tab=history');
  });
});

describe('Conflicts page: a history entry', () => {
  it('is read for the link, even when it names the conflict and is on no loaded page', async () => {
    show({
      search: '?tab=history&entry=conflict-9',
      items: [],
      entry: details('d:7'),
    });

    expect(await screen.findByText('Record d:7')).toBeTruthy();
    expect(calls.get).toHaveBeenCalledWith('u1', 'conflict-9');
  });

  it('says so when the entry is not there for this user', async () => {
    show({ search: '?tab=history&entry=gone', entry: null });

    expect(await screen.findByText('This history entry is not available.')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Back to history' })).toBeTruthy();
  });

  it('shows the sides, marks the applied one and the difference, and names the chosen side', async () => {
    await open({
      choice: 'keep_side',
      sides: [
        side('aa:1', { value: { kind: 'text', value: '0100' } }),
        side('bb:2', {
          value: { kind: 'text', value: '0200' },
          applied: true,
          device: otherDevice,
          userName: 'Omar',
        }),
      ],
      values: [{ field: 'side', value: { kind: 'text', value: 'bb:2' } }],
    });
    const sides = within(region('Original changes')).getAllByRole('listitem');

    expect(sides).toHaveLength(2);
    expect(sides[0].textContent).toContain('0100');
    expect(sides[0].textContent).not.toContain('Was in use');
    expect(sides[1].textContent).toContain('Was in use');
    expect(sides[1].textContent).toContain('Different');
    expect(region('What was decided').textContent).toContain('Omar');
    expect(region('What was decided').textContent).toContain('0200');
    expect(text()).not.toContain('aa:1');
    expect(text()).not.toContain('bb:2');
  });

  it.each([
    ['count_correction', -10, 'Stock changed by -10'],
    ['paid_correction', 5.5, 'Paid amount changed by +5.5'],
    ['shortage', 3, 'Units sold: 3'],
    ['payment_range', 40, 'Amount paid: 40'],
  ])('labels the value of a %s side as what it is', async (type, value, label) => {
    await open({
      type,
      sides: [side('aa:1', { value: { kind: 'number', value } })],
    });

    expect(region('Original changes').textContent).toContain(label);
  });

  it('never shows a password, and says when a side deleted the record', async () => {
    await open({
      sides: [
        side('aa:1', { value: { kind: 'hidden' } }),
        side('bb:2', { value: null, deleted: true }),
      ],
      values: [{ field: 'password', value: { kind: 'hidden' } }],
    });

    expect(region('Original changes').textContent).toContain('Hidden');
    expect(region('Original changes').textContent).toContain('Deleted it');
    expect(region('What was decided').textContent).toContain('Password: Hidden');
  });

  it('shows what changed with labels, and no internal ID', async () => {
    const change = (field: string, before: unknown, after: unknown) => ({
      recordType: 'Sale',
      recordId: 'sale-uuid',
      title: 'Ann Test',
      field,
      before,
      after,
    });
    const lines = {
      kind: 'lines',
      lines: [{ productName: 'Tea', quantity: 2, unitPrice: 10 }],
      discount: 0,
    };
    await open({
      currency: 'USD',
      changes: [
        change('total', { kind: 'number', value: 30 }, { kind: 'number', value: 19.999999999 }),
        change(
          'customerId',
          { kind: 'text', value: '3f2b8c1e-9a4d-4e57-8b0a-1c2d3e4f5a6b' },
          { kind: 'text', value: '7a1c9e30-2b4f-4d18-9c6e-5f0a1b2c3d4e' },
        ),
        change('items', lines, lines),
      ],
      cut: 2,
      deletes: [{ recordType: 'Sale', count: 3 }],
    });
    const changed = region('What changed').textContent!;

    expect(changed).toContain('Sale: Ann Test');
    expect(changed).toContain('Total: from 30.00 USD to 20.00 USD');
    expect(changed).toContain('Customer changed');
    expect(changed).toContain('Units moved to another batch');
    expect(changed).toContain('2 more changes are not shown');
    expect(changed).toContain('Sales deleted: 3');
    expect(text()).not.toContain('3f2b8c1e');
    expect(text()).not.toContain('7a1c9e30');
  });

  it('names the built-in inventory when no change named it', async () => {
    await open({
      changes: [
        {
          recordType: 'Inventory',
          recordId: 'default',
          title: '',
          field: 'name',
          before: null,
          after: { kind: 'text', value: 'Shop' },
        },
      ],
    });

    expect(region('What changed').textContent).toContain('Inventory: المخزن الرئيسي');
  });

  it('never shows an ID, and leaves out the links of a deleted record', async () => {
    const [a, b] = [
      '3f2b8c1e-9a4d-4e57-8b0a-1c2d3e4f5a6b',
      '7a1c9e30-2b4f-4d18-9c6e-5f0a1b2c3d4e',
    ];
    const text_ = (value: string) => ({ kind: 'text', value });
    await open({
      choice: 'value',
      sides: [side('aa:1', { value: text_(a) }), side('bb:2', { value: text_(b) })],
      values: [
        { field: 'customerId', value: text_(b) },
        { field: 'side', value: text_('bb:2') },
      ],
      changes: [
        {
          recordType: 'Sale',
          recordId: a,
          title: 'Ann Test',
          field: 'customerId',
          before: text_(a),
          after: null,
        },
      ],
    });

    expect(region('Original changes').textContent).toContain('Another record');
    expect(region('What was decided').textContent).toContain('Customer: Another record');
    expect(text()).not.toContain('Customer changed');
    expect(text()).not.toContain(a);
    expect(text()).not.toContain(b);
  });

  it('says which customer each side chose, and the field concerned', async () => {
    const name = (value: string) => ({ kind: 'text', value });
    await open({
      field: 'customerId',
      choice: 'value',
      sides: [
        side('aa:1', { value: name('Mona Test'), field: 'customerId' }),
        side('bb:2', { value: name('Omar Test'), field: 'customerId' }),
      ],
      values: [{ field: 'customerId', value: name('Mona Test') }],
      changes: [
        {
          recordType: 'Sale',
          recordId: 's',
          title: 'Ann Test',
          field: 'customerId',
          before: name('Omar Test'),
          after: name('Mona Test'),
        },
      ],
    });

    expect(text()).toContain('Field: Customer');
    expect(region('Original changes').textContent).toContain('Mona Test');
    expect(region('Original changes').textContent).toContain('Omar Test');
    expect(region('What was decided').textContent).toContain('Customer: Mona Test');
    expect(region('What changed').textContent).toContain(
      'Customer: from Omar Test to Mona Test',
    );
  });

  it('shows amounts in the currency of the entry, and units without one', async () => {
    const number = (value: number) => ({ kind: 'number', value });
    await open({
      currency: 'SAR',
      field: 'unitPrice',
      sides: [
        side('aa:1', { value: number(12.5), field: 'unitPrice' }),
        side('bb:2', {
          value: {
            kind: 'lines',
            lines: [{ productName: 'Tea', quantity: 2, unitPrice: 10 }],
            discount: 1,
          },
        }),
      ],
      values: [
        { field: 'removed', value: number(3) },
        { field: 'quantity', value: number(7) },
      ],
    });

    expect(region('Original changes').textContent).toContain('12.50 SAR');
    expect(region('Original changes').textContent).toContain('Tea × 2 @ 10.00 SAR');
    expect(region('Original changes').textContent).toContain('Discount: 1.00 SAR');
    expect(region('What was decided').textContent).toContain('Payment removed: 3.00 SAR');
    expect(region('What was decided').textContent).not.toContain('7.00');
  });

  it.each([
    ['paid_correction', 5.5, 'Paid amount changed by +5.50 SAR'],
    ['payment_range', 40, 'Amount paid: 40.00 SAR'],
    ['count_correction', -10, 'Stock changed by -10'],
  ])('gives a %s side a currency only when it is money', async (type, value, label) => {
    await open({
      type,
      currency: 'SAR',
      sides: [side('aa:1', { value: { kind: 'number', value } })],
    });

    expect(region('Original changes').textContent).toContain(label);
    if (type === 'count_correction') expect(text()).not.toContain('SAR');
  });

  it('names the field of a side that the entry does not name', async () => {
    await open({
      type: 'edit_delete',
      currency: 'USD',
      sides: [
        side('aa:1', { value: { kind: 'text', value: 'Port Rd' }, field: 'address' }),
        side('bb:2', { value: { kind: 'number', value: 5 }, field: 'discount' }),
      ],
      values: [{ field: 'side', value: { kind: 'text', value: 'aa:1' } }],
    });

    expect(region('Original changes').textContent).toContain('Address: Port Rd');
    expect(region('Original changes').textContent).toContain('Discount: 5.00 USD');
    expect(region('What was decided').textContent).toContain('Address: Port Rd (');
  });

  it('reads the sides as the field that was chosen', async () => {
    await open({
      choice: 'value',
      sides: [
        side('aa:1', {
          value: { kind: 'text', value: '2026-05-01T12:00:00.000Z' },
          field: 'payDueDate',
        }),
      ],
      values: [
        {
          field: 'payDueDate',
          value: { kind: 'text', value: '2026-05-01T12:00:00.000Z' },
        },
      ],
    });
    expect(region('Original changes').textContent).toContain('01/05/2026');
    cleanup();

    await open({
      choice: 'value',
      sides: [
        side('aa:1', {
          value: { kind: 'text', value: 'assistant' },
          field: 'role',
        }),
      ],
      values: [{ field: 'role', value: { kind: 'text', value: 'admin' } }],
    });
    expect(region('Original changes').textContent).toContain('Assistant');
    expect(region('What was decided').textContent).toContain('Role: Admin');
  });

  it('formats a date or an ID of a side whose field is not named', async () => {
    await open({
      type: 'edit_delete',
      choice: 'keep',
      sides: [
        side('aa:1', {
          value: { kind: 'text', value: '2026-05-01T12:00:00.000Z' },
        }),
        side('bb:2', {
          value: {
            kind: 'text',
            value: '3f2b8c1e-9a4d-4e57-8b0a-1c2d3e4f5a6b',
          },
        }),
        side('cc:3', {
          value: {
            kind: 'number',
            value: Date.parse('2026-06-02T12:00:00.000Z'),
          },
        }),
      ],
    });
    const sides = region('Original changes').textContent!;

    expect(sides).toContain('01/05/2026');
    expect(sides).toContain('02/06/2026');
    expect(sides).toContain('Another record');
    expect(sides).not.toContain('3f2b8c1e');
  });

  it('marks what differs: the delete, not the value, when only the delete differs', async () => {
    await open({
      sides: [
        side('aa:1', {
          value: { kind: 'text', value: 'x' },
          differs: ['deleted'],
        }),
        side('bb:2', { value: null, deleted: true, differs: ['deleted'] }),
      ],
    });
    const [first, second] = within(region('Original changes')).getAllByRole('listitem');

    expect(first.textContent).not.toContain('Different');
    expect(second.textContent).toContain('Different: Deleted it');
  });

  it('lists the values of a shortage choice and who else decided the same', async () => {
    await open({
      type: 'shortage',
      choice: 'cover',
      values: [
        { field: 'handed_over', value: { kind: 'number', value: 2 } },
        { field: 'cancel', value: { kind: 'text', value: 'Ann Test' } },
      ],
      alsoBy: [
        {
          device: otherDevice,
          userName: 'Omar',
          at: '2026-12-04T09:00:00.000Z',
        },
      ],
    });

    expect(region('What was decided').textContent).toContain('Units handed over: 2');
    expect(region('What was decided').textContent).toContain('Cancelled the sale: Ann Test');
    expect(text()).toContain('Also decided by');
    expect(text()).toContain('Omar · Device 2 · 04/12/2026');
  });

  it('names the batch, sale or record each value is about', async () => {
    const named = (field: string, value: string) => ({
      field,
      value: { kind: 'text' as const, value },
    });
    await open({
      type: 'shortage',
      choice: 'cover',
      values: [
        named('sale', 'Ann Test'),
        named('batch', 'Rice'),
        named('from_batch', 'Rice'),
        named('expirationDate', '2026-06-10T12:00:00.000Z'),
        named('record', '3f2b8c1a-1111-4222-8333-944445555666'),
      ],
    });

    const decided = region('What was decided').textContent;
    expect(decided).toContain('Sale to: Ann Test');
    expect(decided).toContain('Batch: Rice');
    expect(decided).toContain('From batch: Rice');
    expect(decided).toContain('Expiration date: 10/06/2026');
    expect(decided).toContain('Other record: Another record');
  });

  it('can not be edited or deleted', async () => {
    await open({ sides: [side('aa:1')] });

    expect(screen.queryByRole('textbox')).toBeNull();
    expect(screen.getAllByRole('button').map((button) => button.textContent)).toEqual([
      'Back to history',
    ]);
  });

  it.each([
    ['record_deleted', 'The record was deleted'],
    ['changed_here', 'It was changed on this device'],
    ['changes_received', 'Changes from another device settled it'],
  ])('says that one closed by itself, and why (%s)', async (reason, words) => {
    await open({
      source: 'closed_by_itself',
      choice: null,
      userName: null,
      reason,
    });

    expect(text()).toContain('Closed by itself');
    expect(text()).toContain(words);
    expect(text()).toContain('Record d:1');
    expect(text()).toContain('03/12/2026');
    expect(screen.queryByRole('region', { name: 'Original changes' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'What was decided' })).toBeNull();
  });

  it('is written in Arabic too', async () => {
    await i18n.changeLanguage('ar');
    await open({
      source: 'closed_by_itself',
      choice: null,
      reason: 'record_deleted',
    });

    expect(text()).toContain('أُغلق من تلقاء نفسه');
  });
});
