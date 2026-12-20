import {
  type ColumnDef,
  type ColumnFiltersState,
  flexRender,
  getCoreRowModel,
  getFilteredRowModel,
  getPaginationRowModel,
  getSortedRowModel,
  type PaginationState,
  type SortingState,
  useReactTable,
} from '@tanstack/react-table';
import { MoveDown, MoveUp } from 'lucide-react';
import {
  Activity,
  type Dispatch,
  memo,
  type SetStateAction,
  useState,
  useMemo,
} from 'react';
import { useTranslation } from 'react-i18next';
import TableColumnFilter from '@/components/table-column-filter.tsx';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { useMediaQuery } from '@/hooks/use-media-query.ts';
import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationItem,
  PaginationLink,
  PaginationNext,
  PaginationPrevious,
} from '@/components/ui/pagination.tsx';
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table.tsx';

function DataTableInner<T>({
  data,
  total,
  columns,
  showFilters,
  pagination,
  onPaginationChange,
  sorting,
  onSortingChange,
  columnFilters,
  onColumnFiltersChange,
}: {
  data: T[] | undefined;
  total: number;
  columns: ColumnDef<T>[];
  showFilters?: boolean;
  pagination: PaginationState;
  onPaginationChange: Dispatch<SetStateAction<PaginationState>>;
  sorting?: SortingState;
  onSortingChange?: Dispatch<SetStateAction<SortingState>>;
  columnFilters?: ColumnFiltersState;
  onColumnFiltersChange?: Dispatch<SetStateAction<ColumnFiltersState>>;
}) {
  const { t } = useTranslation();
  const isMobile = useMediaQuery('(max-width: 767px)');
  const [expandedRows, setExpandedRows] = useState<Set<string>>(() => new Set());
  const [actionsRow, setActionsRow] = useState<string | null>(null);
  const [filtersOpen, setFiltersOpen] = useState(false);
  // The phone "Sort and filter" sheet edits a draft, applied only by its Apply button.
  const [draftSorting, setDraftSorting] = useState<SortingState>([]);
  const [draftFilters, setDraftFilters] = useState<ColumnFiltersState>([]);

  const table = useReactTable<T>({
    columns,
    data: data || [],
    rowCount: total,
    debugTable: true,
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
    getFilteredRowModel: getFilteredRowModel(),
    getPaginationRowModel: getPaginationRowModel(),
    onPaginationChange: onPaginationChange,
    onSortingChange: onSortingChange,
    onColumnFiltersChange: onColumnFiltersChange,
    state: { pagination, sorting, columnFilters },
    manualPagination: true,
    manualSorting: true,
    manualFiltering: true,
  });

  // Holds the draft, so the sheet sorts and filters exactly as the table itself would.
  const draftTable = useReactTable<T>({
    columns,
    data: data || [],
    getCoreRowModel: getCoreRowModel(),
    onSortingChange: setDraftSorting,
    onColumnFiltersChange: setDraftFilters,
    state: { sorting: draftSorting, columnFilters: draftFilters },
    // All manual: it only tracks the draft, and must not reset anything when rows reload.
    manualPagination: true,
    manualSorting: true,
    manualFiltering: true,
  });

  const openFilters = () => {
    setDraftSorting(sorting ?? []);
    setDraftFilters(columnFilters ?? []);
    setFiltersOpen(true);
  };

  const applyFilters = () => {
    table.setSorting(draftSorting);
    table.setColumnFilters(draftFilters);
    setFiltersOpen(false);
  };

  const visiblePages = useMemo(() => {
    if (data) {
      const totalPages = table.getPageCount();
      const currentPage = pagination.pageIndex;
      const maxVisiblePages = 5;

      if (totalPages <= maxVisiblePages + 2) {
        return Array.from({ length: totalPages }, (_, i) => i);
      }

      if (currentPage < 3) {
        return [0, 1, 2, 3, 4];
      }

      if (currentPage > totalPages - 4) {
        return [
          totalPages - 5,
          totalPages - 4,
          totalPages - 3,
          totalPages - 2,
          totalPages - 1,
        ];
      }

      return [
        currentPage - 2,
        currentPage - 1,
        currentPage,
        currentPage + 1,
        currentPage + 2,
      ];
    }
  }, [pagination.pageIndex, table, data]);

  const showStartEllipsis = useMemo(() => {
    return table.getPageCount() > 7 && !visiblePages?.includes(0);
  }, [table, visiblePages]);

  const showEndEllipsis = useMemo(() => {
    const lastPage = table.getPageCount() - 1;
    return table.getPageCount() > 7 && !visiblePages?.includes(lastPage);
  }, [table, visiblePages]);

  if (isMobile) {
    return (
      <div className="space-y-3">
        <Button variant="outline" className="w-full" onClick={openFilters}>
          {t('table.sortAndFilter')}
        </Button>
        <div className="space-y-3">
          {table.getRowModel().rows.map((row) => {
            const cells = row.getVisibleCells();
            const primary = cells.filter((cell) => cell.column.columnDef.meta?.mobile === 'primary');
            // Action columns are shown once, in the actions menu, never as expanded fields (US2/AC3).
            const isActionCell = (cell: (typeof cells)[number]) => cell.column.id === 'actions' || cell.column.id === 'id';
            const secondary = cells.filter((cell) => !isActionCell(cell) && (cell.column.columnDef.meta?.mobile === 'secondary' || cell.column.columnDef.meta?.mobile === undefined));
            const actions = cells.filter(isActionCell);
            const expanded = expandedRows.has(row.id);

            return (
              <article key={row.id} className="rounded-md border bg-white p-3 shadow-sm">
                <dl className="space-y-2">
                  {primary.map((cell) => {
                    const header = table.getFlatHeaders().find((candidate) => candidate.column.id === cell.column.id);
                    return (
                      <div key={cell.id} className="grid grid-cols-[minmax(0,1fr)_minmax(0,2fr)] gap-2">
                        <dt className="font-medium">{header ? flexRender(header.column.columnDef.header, header.getContext()) : cell.column.id}</dt>
                        <dd className="min-w-0 break-words">{flexRender(cell.column.columnDef.cell, cell.getContext())}</dd>
                      </div>
                    );
                  })}
                  {expanded && secondary.map((cell) => {
                    const header = table.getFlatHeaders().find((candidate) => candidate.column.id === cell.column.id);
                    return (
                      <div key={cell.id} className="grid grid-cols-[minmax(0,1fr)_minmax(0,2fr)] gap-2">
                        <dt className="font-medium">{header ? flexRender(header.column.columnDef.header, header.getContext()) : cell.column.id}</dt>
                        <dd className="min-w-0 break-words">{flexRender(cell.column.columnDef.cell, cell.getContext())}</dd>
                      </div>
                    );
                  })}
                </dl>
                <div className="mt-2 flex items-center justify-between">
                  {secondary.length > 0 && (
                    <Button variant="ghost" onClick={() => setExpandedRows((previous) => {
                      const next = new Set(previous);
                      if (next.has(row.id)) next.delete(row.id);
                      else next.add(row.id);
                      return next;
                    })}>
                      {t(expanded ? 'table.collapse' : 'table.expand')}
                    </Button>
                  )}
                  {actions.length > 0 && (
                    <Button variant="outline" aria-label={t('table.actions')} onClick={() => setActionsRow(actionsRow === row.id ? null : row.id)}>
                      {t('table.actions')}
                    </Button>
                  )}
                </div>
                {actionsRow === row.id && <div className="mt-2 flex flex-wrap gap-2">{actions.map((cell) => <div key={cell.id}>{flexRender(cell.column.columnDef.cell, cell.getContext())}</div>)}</div>}
              </article>
            );
          })}
        </div>
        <Dialog open={filtersOpen} onOpenChange={setFiltersOpen}>
          <DialogContent>
            <DialogHeader><DialogTitle>{t('table.sortAndFilter')}</DialogTitle></DialogHeader>
            <div className="space-y-4">
              {draftTable.getAllLeafColumns().filter((column) => column.getCanSort() || column.getCanFilter()).map((column) => {
                const header = draftTable.getFlatHeaders().find((candidate) => candidate.column.id === column.id);
                return (
                  <div key={column.id} className="space-y-2 [&_[data-slot=select-trigger]]:w-full">
                    {column.getCanSort() && header ? (
                      <Button variant="ghost" className="w-full justify-start" onClick={column.getToggleSortingHandler()}>
                        {flexRender(column.columnDef.header, header.getContext())}
                        {column.getIsSorted() === 'asc' ? <MoveUp size={16} /> : column.getIsSorted() === 'desc' ? <MoveDown size={16} /> : null}
                      </Button>
                    ) : <div className="font-medium">{column.id}</div>}
                    {column.getCanFilter() && <TableColumnFilter column={column} debounce={0} />}
                  </div>
                );
              })}
            </div>
            <DialogFooter className="max-md:mt-auto">
              <Button type="button" onClick={applyFilters}>{t('table.apply')}</Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
        <Pagination>
          <PaginationContent>
            <PaginationItem><PaginationPrevious aria-disabled={table.getPageCount() === 0 || pagination.pageIndex === 0} content={t('Previous')} className="pagination-button" onClick={() => table.previousPage()} /></PaginationItem>
            {visiblePages?.map((page) => <PaginationLink key={page} isActive={pagination.pageIndex === page} onClick={() => table.setPageIndex(page)} className="pagination-button">{page + 1}</PaginationLink>)}
            <PaginationItem><PaginationNext aria-disabled={table.getPageCount() === 0 || pagination.pageIndex === table.getPageCount() - 1} content={t('Next')} className="pagination-button" onClick={() => table.nextPage()} /></PaginationItem>
          </PaginationContent>
        </Pagination>
      </div>
    );
  }

  return (
    <>
      <Table className="rounded-md overflow-hidden">
        <TableHeader>
          {table.getHeaderGroups().map((headerGroup) => (
            <TableRow
              key={headerGroup.id}
              className="bg-primary hover:bg-primary"
            >
              {headerGroup.headers.map((header) => (
                <TableHead
                  key={header.id}
                  colSpan={header.colSpan}
                  className="text-white h-[30px]"
                >
                  <div
                    className={`flex ${
                      header.column.getCanSort()
                        ? 'cursor-pointer select-none pointer-coarse:min-h-11 pointer-coarse:min-w-11 pointer-coarse:items-center'
                        : ''
                    }`}
                    {...{
                      onClick: header.column.getToggleSortingHandler(),
                    }}
                  >
                    {flexRender(
                      header.column.columnDef.header,
                      header.getContext(),
                    )}
                    {{
                      asc: <MoveUp size={16} />,
                      desc: <MoveDown size={16} />,
                    }[header.column.getIsSorted() as string] ?? null}
                  </div>
                  <Activity
                    mode={
                      showFilters && header.column.getCanFilter()
                        ? 'visible'
                        : 'hidden'
                    }
                  >
                    <div className="my-1">
                      <TableColumnFilter column={header.column} />
                    </div>
                  </Activity>
                </TableHead>
              ))}
            </TableRow>
          ))}
        </TableHeader>
        <TableBody>
          {table.getRowModel().rows.map((row) => (
            <TableRow key={row.id}>
              {row.getVisibleCells().map((cell) => (
                <TableCell key={cell.id}>
                  {flexRender(cell.column.columnDef.cell, cell.getContext())}
                </TableCell>
              ))}
            </TableRow>
          ))}
        </TableBody>
      </Table>
      <Pagination>
        <PaginationContent>
          <PaginationItem>
            <PaginationPrevious
              aria-disabled={
                table.getPageCount() === 0 || pagination.pageIndex === 0
              }
              content={t('Previous')}
              className="pagination-button"
              onClick={() => table.previousPage()}
            />
          </PaginationItem>
          <Activity mode={showStartEllipsis ? 'visible' : 'hidden'}>
            <PaginationItem>
              <PaginationEllipsis />
            </PaginationItem>
          </Activity>
          {visiblePages?.map((i) => (
            <PaginationLink
              key={i}
              isActive={pagination.pageIndex === i}
              onClick={() => table.setPageIndex(i)}
              className="pagination-button"
            >
              {i + 1}
            </PaginationLink>
          ))}
          <Activity mode={showEndEllipsis ? 'visible' : 'hidden'}>
            <PaginationItem>
              <PaginationEllipsis />
            </PaginationItem>
          </Activity>
          <PaginationItem>
            <PaginationNext
              aria-disabled={
                table.getPageCount() === 0 ||
                pagination.pageIndex === table.getPageCount() - 1
              }
              content={t('Next')}
              className="pagination-button"
              onClick={() => table.nextPage()}
            />
          </PaginationItem>
        </PaginationContent>
      </Pagination>
    </>
  );
}

const DataTable = memo(DataTableInner) as typeof DataTableInner;

export default DataTable;
