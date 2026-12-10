// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useState } from 'react';
import type { ColumnDef, ColumnFiltersState, PaginationState } from '@tanstack/react-table';
import { afterEach, describe, expect, it, vi } from 'vitest';
import DataTable from '@/components/data-table.tsx';
import '@/i18n/i18n.ts';

afterEach(cleanup);

Object.defineProperties(Element.prototype, {
  hasPointerCapture: { configurable: true, value: () => false },
  releasePointerCapture: { configurable: true, value: () => {} },
  setPointerCapture: { configurable: true, value: () => {} },
  scrollIntoView: { configurable: true, value: () => {} },
});

type Row = { status: string };

function FilterTable({ onChange }: { onChange: (filters: ColumnFiltersState) => void }) {
  const [columnFilters, setColumnFilters] = useState<ColumnFiltersState>([]);
  const pagination: PaginationState = { pageIndex: 0, pageSize: 10 };
  const columns: ColumnDef<Row>[] = [{
    accessorKey: 'status',
    header: 'Status',
    meta: { filterVariant: 'select', selectOptions: ['All', 'Paid', 'Partial'] },
  }];

  return <DataTable
    data={[{ status: 'Paid' }]}
    total={1}
    columns={columns}
    showFilters
    pagination={pagination}
    onPaginationChange={() => {}}
    columnFilters={columnFilters}
    onColumnFiltersChange={(updater) => {
      setColumnFilters((current) => {
        const next = typeof updater === 'function' ? updater(current) : updater;
        onChange(next);
        return next;
      });
    }}
  />;
}

describe('TableColumnFilter select', () => {
  it('keeps the selected option controlled by DataTable column filter state', async () => {
    const onChange = vi.fn();
    render(<FilterTable onChange={onChange} />);
    const trigger = screen.getByRole('combobox');

    for (const option of ['Paid', 'Partial', 'All']) {
      fireEvent.click(trigger);
      fireEvent.click(await screen.findByRole('option', { name: option }));

      await waitFor(() => {
        expect(onChange).toHaveBeenLastCalledWith([{ id: 'status', value: option }]);
        expect(trigger.textContent).toContain(option);
      });
    }
  });
});
