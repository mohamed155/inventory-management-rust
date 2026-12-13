// @vitest-environment jsdom
import type { ColumnDef } from '@tanstack/react-table';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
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
});
