// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { useEffect } from 'react';
import { MemoryRouter, useLocation } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import '@/i18n/i18n.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Conflicts from '@/pages/conflicts.tsx';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const ok = <T,>(data: T) => ({ success: true as const, data });

const item = (id: string, over: Record<string, unknown> = {}) => ({
  id,
  type: 'field',
  field: 'phone',
  state: 'open',
  title: `Record ${id}`,
  inventoryId: 'inv-a',
  inventoryName: 'Main store',
  makers: [
    { device: { kind: 'this', number: null }, userName: 'Sara Ali', at: '2026-12-01T09:00:00.000Z' },
    { device: { kind: 'other', number: 2 }, userName: null, at: '2026-12-02T09:00:00.000Z' },
  ],
  since: '2026-12-02T09:00:00.000Z',
  units: null,
  canResolve: true,
  ...over,
});

const long = 'Abdelrahman'.repeat(12);

const items = [
  item('1', { type: 'shortage', field: null, units: 3 }),
  item('2'),
  item('3', { inventoryId: 'inv-b', inventoryName: 'Second store' }),
  item('4', { type: 'duplicate_username', inventoryId: null, inventoryName: null }),
];

let address = '';
function Address() {
  const location = useLocation();
  useEffect(() => {
    address = location.pathname + location.search;
  }, [location]);
  return null;
}

function show({
  list = items,
  search = '',
  updateNeeded = 0,
  marks = [] as unknown[],
  stores = [] as { id: string; name: string }[],
} = {}) {
  stubBackend({
    getAllInventories: vi.fn().mockResolvedValue(ok(stores)),
    listConflicts: vi.fn().mockResolvedValue(ok(list)),
    getConflictMarks: vi.fn().mockResolvedValue(ok(marks)),
    getConflictSummary: vi.fn().mockResolvedValue(
      ok({ unresolved: list.length, resolvableIds: [], updateNeeded, everHad: true }),
    ),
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

const rows = () => screen.queryAllByRole('listitem');
const titles = () => rows().map((row) => row.querySelector('h2')?.textContent);
const loaded = (count: number) => waitFor(() => expect(rows()).toHaveLength(count));
const choose = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useCurrentSettings.setState({ dateFormat: 'dd/MM/yyyy' });
  useCurrentUserStore.setState({
    currentUser: { id: 'u1', username: 'sara', role: 'admin' } as never,
  });
});
afterEach(cleanup);

describe('Conflicts page: the list', () => {
  it('keeps the order of the backend: stock and money first, then the oldest', async () => {
    show();
    await loaded(4);

    expect(titles()).toEqual([
      'Not enough stock',
      'Same field edited differently',
      'Same field edited differently',
      'Duplicate username',
    ]);
    expect(rows().map((row) => row.textContent?.match(/Record \d/)?.[0])).toEqual([
      'Record 1',
      'Record 2',
      'Record 3',
      'Record 4',
    ]);
    expect(screen.getByRole('tab', { name: 'To review' })).toBeTruthy();
  });

  it('shows the records, inventory, devices, users, time and missing units', async () => {
    show({ list: [items[0]] });
    await loaded(1);
    const text = rows()[0].textContent!;

    for (const part of [
      'Record 1',
      'Main store',
      'This device',
      'Sara Ali',
      'Device 2',
      '01/12/2026',
      '02/12/2026',
      '3 units missing',
    ]) {
      expect(text).toContain(part);
    }
    expect(text).not.toContain('phone');
    expect(text).not.toContain('inv-a');
  });

  it('names the contested field, so two of one record differ (FR-021)', async () => {
    show({
      list: [
        item('1', { field: 'firstname' }),
        item('2', { field: 'lastname' }),
        item('3', { type: 'shortage', field: null }),
      ],
    });
    await loaded(3);

    expect(rows()[0]!.textContent).toContain('Field: First name');
    expect(rows()[1]!.textContent).toContain('Field: Last name');
    expect(rows()[2]!.textContent).not.toContain('Field:');
  });

  it('says when the only other device has no number, and when the inventory is gone', async () => {
    show({
      list: [
        item('1', {
          inventoryName: null,
          makers: [{ device: { kind: 'other', number: null }, userName: null, at: '2026-12-01T09:00:00.000Z' }],
        }),
      ],
    });
    await loaded(1);

    expect(rows()[0].textContent).toContain('Another device');
    expect(rows()[0].textContent).toContain('Deleted inventory');
  });

  it('says "An admin needs to decide this" when the user may not resolve it', async () => {
    show({ list: [item('1', { canResolve: false }), item('2')] });
    await loaded(2);

    expect(rows()[0].textContent).toContain('An admin needs to decide this');
    expect(rows()[1].textContent).not.toContain('An admin needs to decide this');
  });

  it('asks to check a decision again', async () => {
    show({ list: [item('1', { state: 'needs_review' })] });
    await loaded(1);

    expect(rows()[0].textContent).toContain('Please check this decision again');
  });

  it('lists a type it does not know with "Update the app to resolve this"', async () => {
    show({ list: [item('1', { type: 'from_the_future', canResolve: false })] });
    await loaded(1);

    expect(titles()).toEqual(['Update the app to resolve this']);
    expect(rows()[0].textContent).not.toContain('An admin needs to decide this');
  });

  it('shows that changes in a newer format need an update, and never "nothing needs review"', async () => {
    show({ list: [], updateNeeded: 2 });

    expect(await screen.findByText('Update the app to resolve this')).toBeTruthy();
    expect(screen.getByText('2 changes need a newer version of the app')).toBeTruthy();
    expect(screen.queryByText('Nothing needs review')).toBeNull();
  });

  it('lets long names wrap on a 360 px screen', async () => {
    show({
      list: [
        item('1', {
          title: long,
          inventoryName: `${long}-store`,
          makers: [{ device: { kind: 'this', number: null }, userName: `${long}-user`, at: '2026-12-01T09:00:00.000Z' }],
        }),
      ],
    });
    await loaded(1);

    // jsdom has no layout: the classes that let text wrap inside its box are checked instead.
    const row = rows()[0];
    expect(row.className).toContain('min-w-0');
    expect(row.className).toContain('break-words');
    expect(row.querySelector('.whitespace-nowrap, .truncate')).toBeNull();
    for (const select of screen.getAllByRole('combobox')) {
      expect(select.className).toContain('w-full');
      expect(select.className).toContain('min-w-0');
    }
  });
});

describe('Conflicts page: filters and the address', () => {
  it('filters by type, by inventory and by both, and keeps them in the address', async () => {
    show();
    await loaded(4);

    choose('Type', 'field');
    await loaded(2);
    expect(address).toBe('/conflicts?type=field');

    choose('Inventory', 'inv-b');
    await loaded(1);
    expect(address).toBe('/conflicts?type=field&inventory=inv-b');
    expect(rows()[0].textContent).toContain('Record 3');

    choose('Type', '');
    await loaded(1);
    expect(address).toBe('/conflicts?inventory=inv-b');
  });

  it('reads the filters from the address', async () => {
    show({ search: '?type=shortage&inventory=inv-a' });
    await loaded(1);

    expect((screen.getByLabelText('Type') as HTMLSelectElement).value).toBe('shortage');
    expect((screen.getByLabelText('Inventory') as HTMLSelectElement).value).toBe('inv-a');
  });

  it('shows only the conflicts of the record in the address', async () => {
    show({
      search: '?record=customer-1',
      marks: [{ recordType: 'Customer', recordId: 'customer-1', conflictIds: ['2', '3'] }],
    });
    await loaded(2);

    fireEvent.click(screen.getByRole('button', { name: 'Clear filter' }));
    await loaded(4);
    expect(address).toBe('/conflicts');
  });

  it('shows the conflicts of every record in the address, as a mark on a batch row asks', async () => {
    show({
      search: '?record=batch-1&record=product-1',
      marks: [
        { recordType: 'ProductBatch', recordId: 'batch-1', conflictIds: ['1'] },
        { recordType: 'Product', recordId: 'product-1', conflictIds: ['3'] },
      ],
    });
    await loaded(2);
  });

  it('says that nothing needs review when there are no conflicts', async () => {
    show({ list: [] });

    expect(await screen.findByText('Nothing needs review')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Clear filter' })).toBeNull();
  });

  it('names a filtered inventory that has no conflicts, and says "Deleted" only when it is gone', async () => {
    const view = show({
      search: '?inventory=inv-c',
      stores: [{ id: 'inv-c', name: 'Third store' }],
    });
    const selected = () => (screen.getByLabelText('Inventory') as HTMLSelectElement).selectedOptions[0];

    await waitFor(() => expect(selected().textContent).toBe('Third store'));
    view.unmount();

    show({ search: '?inventory=inv-gone' });
    await waitFor(() => expect(selected().textContent).toBe('Deleted inventory'));
  });

  it('offers to clear a filter that matches nothing while conflicts exist', async () => {
    show({ search: '?type=items' });

    expect(await screen.findByText('No conflicts match this filter')).toBeTruthy();
    expect(screen.queryByText('Nothing needs review')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Clear filter' }));
    await loaded(4);
  });
});
