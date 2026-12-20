// @vitest-environment jsdom
import type { ColumnDef } from '@tanstack/react-table';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import DataTable from '@/components/data-table.tsx';
import '@/i18n/i18n.ts';
import i18n from 'i18next';

type Row = { name: string; email: string; hidden: string; id: string };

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

describe('DataTable mobile cards', () => {
  it('shows primary fields, expands secondary fields, and hides hidden fields', () => {
    matchMedia(true);
    const columns: ColumnDef<Row>[] = [
      { accessorKey: 'name', header: 'Name', meta: { mobile: 'primary' } as never },
      { accessorKey: 'email', header: 'Email', meta: { mobile: 'secondary' } as never },
      { accessorKey: 'hidden', header: 'Internal', meta: { mobile: 'hidden' } as never },
      { id: 'actions', header: 'Actions', meta: { mobile: 'hidden' } as never, cell: () => <button>Delete row</button> },
    ];
    render(<DataTable data={[{ id: '1', name: 'Ada', email: 'ada@example.com', hidden: 'private' }]} total={1} columns={columns} pagination={{ pageIndex: 0, pageSize: 20 }} onPaginationChange={vi.fn()} />);

    expect(screen.getByText('Ada')).toBeTruthy();
    expect(screen.queryByText('ada@example.com')).toBeNull();
    expect(screen.queryByText('private')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: i18n.t('table.expand') }));
    expect(screen.getByText('ada@example.com')).toBeTruthy();
  });

  it('shows row actions once on an expanded card, even without a mobile hint', () => {
    matchMedia(true);
    const columns: ColumnDef<Row>[] = [
      { accessorKey: 'name', header: 'Name', meta: { mobile: 'primary' } as never },
      { accessorKey: 'email', header: 'Email', meta: { mobile: 'secondary' } as never },
      // No mobile hint: the old card treated these as secondary fields, so they also rendered inside the expanded fields.
      { id: 'actions', header: 'Actions', cell: () => <button>Delete row</button> },
      { accessorKey: 'id', header: 'Edit column', cell: () => <button>Edit row</button> },
    ];
    render(<DataTable data={[{ id: '1', name: 'Ada', email: 'ada@example.com', hidden: 'private' }]} total={1} columns={columns} pagination={{ pageIndex: 0, pageSize: 20 }} onPaginationChange={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: i18n.t('table.expand') }));
    fireEvent.click(screen.getByRole('button', { name: i18n.t('table.actions') }));

    expect(screen.getAllByRole('button', { name: 'Delete row' })).toHaveLength(1);
    expect(screen.getAllByRole('button', { name: 'Edit row' })).toHaveLength(1);
    expect(screen.getByText('ada@example.com')).toBeTruthy();
    expect(screen.queryByText('Edit column')).toBeNull();
  });

  it('provides sorting and filters in a sheet and keeps row actions in the card menu', () => {
    matchMedia(true);
    const columns: ColumnDef<Row>[] = [
      { accessorKey: 'name', header: 'Name', enableSorting: true, enableColumnFilter: true, meta: { mobile: 'primary' } as never },
      { accessorKey: 'email', header: 'Email', enableColumnFilter: true, meta: { mobile: 'secondary' } as never },
      { id: 'actions', header: 'Actions', meta: { mobile: 'hidden' } as never, cell: () => <button>Delete row</button> },
    ];
    render(<DataTable data={[{ id: '1', name: 'Ada', email: 'ada@example.com', hidden: 'private' }]} total={1} columns={columns} pagination={{ pageIndex: 0, pageSize: 20 }} onPaginationChange={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: i18n.t('table.actions') }));
    expect(screen.getByRole('button', { name: 'Delete row' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: i18n.t('table.sortAndFilter') }));
    const sheet = screen.getByRole('dialog');
    expect(within(sheet).getByText('Name')).toBeTruthy();
    expect(within(sheet).getAllByRole('textbox').length).toBeGreaterThan(0);
  });

  it('applies the sheet filters only when Apply is pressed', () => {
    matchMedia(true);
    const columns: ColumnDef<Row>[] = [
      { accessorKey: 'name', header: 'Name', enableColumnFilter: true, meta: { mobile: 'primary' } as never },
    ];
    const onColumnFiltersChange = vi.fn();
    render(<DataTable data={[{ id: '1', name: 'Ada', email: 'ada@example.com', hidden: 'private' }]} total={1} columns={columns} pagination={{ pageIndex: 0, pageSize: 20 }} onPaginationChange={vi.fn()} columnFilters={[]} onColumnFiltersChange={onColumnFiltersChange} />);

    const open = () => fireEvent.click(screen.getByRole('button', { name: i18n.t('table.sortAndFilter') }));
    const firstFilter = () => within(screen.getByRole('dialog')).getAllByRole('textbox')[0] as HTMLInputElement;

    vi.useFakeTimers();
    open();
    fireEvent.change(firstFilter(), { target: { value: 'Ad' } });
    act(() => { vi.runAllTimers(); });
    expect(onColumnFiltersChange).not.toHaveBeenCalled();

    // Closing without Apply throws the draft away.
    fireEvent.click(screen.getByRole('button', { name: i18n.t('dialog.close') }));
    open();
    expect(firstFilter().value).toBe('');

    fireEvent.change(firstFilter(), { target: { value: 'Ad' } });
    act(() => { vi.runAllTimers(); });
    fireEvent.click(screen.getByRole('button', { name: i18n.t('table.apply') }));
    expect(onColumnFiltersChange).toHaveBeenCalledTimes(1);
    expect(onColumnFiltersChange.mock.calls[0][0]).toBeTypeOf('function');
    expect(onColumnFiltersChange.mock.calls[0][0]([])).toEqual([expect.objectContaining({ value: 'Ad' })]);
    expect(screen.queryByRole('dialog')).toBeNull();
    vi.useRealTimers();
  });
});
