import { useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  ColumnDef,
  ColumnFiltersState,
  PaginationState,
  SortingState,
} from '@tanstack/react-table';
import { endOfDay, startOfDay } from 'date-fns';
import { Edit, Funnel, FunnelX, Plus, Trash2 } from 'lucide-react';
import { Activity, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useLocation } from 'react-router';
import { toast } from 'sonner';
import { ReviewMark } from '@/components/conflicts/review-mark.tsx';
import { useLinkedRecord } from '@/hooks/use-linked-record.ts';
import { useCurrency } from '@/hooks/use-currency.ts';
import DataTable from '@/components/data-table.tsx';
import InvoiceDialog from '@/components/dialogs/invoice-dialog.tsx';
import SaleDialog from '@/components/dialogs/sale-dialog.tsx';
import PaymentHistoryDialog from '@/components/dialogs/payment-history-dialog.tsx';
import UpdatePaymentDialog from '@/components/dialogs/update-payment-dialog.tsx';
import { Badge } from '@/components/ui/badge.tsx';
import { Button } from '@/components/ui/button.tsx';
import { useConfirm } from '@/context/confirm-context.tsx';
import { formatDate } from '@/lib/format-date.ts';
import { hasOpenIssue } from '@/lib/ledger-labels.ts';
import { getSalePayments } from '@/services/ledger.ts';
import type { SaleEditData, SaleFormData } from '@/models/sales-form.ts';
import type { SalesListResult } from '@/models/sales-list-result.ts';
import {
  createSale,
  deleteSale,
  getAllSaleItems,
  getAllSalesPaginated,
  updateSale,
  updateSaleWithItems,
  findSale,
} from '@/services/sales.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { isPhoneConflictError } from '@/util/phone.ts';
import { isPaidAmountError } from '@/util/paid.ts';
import { toSaleEditData } from '@/util/sale-edit-data.ts';
import { parseInsufficientStockError } from '@/util/stock-error.ts';
import type { Sale } from '../../generated/prisma/browser.ts';

function Sales() {
  const { t } = useTranslation();
  const currency = useCurrency();
  const dateFormat = useCurrentSettings((s) => s.dateFormat);
  const editMode = useCurrentSettings((s) => s.purchaseSaleEditMode);
  const { confirm } = useConfirm();
  const location = useLocation();
  const queryClient = useQueryClient();
  // The record whose payment history is open (spec 010, story 5).
  const [paymentHistoryId, setPaymentHistoryId] = useState<string | undefined>(undefined);
  const { data: paymentRecords } = useQuery({
    queryKey: ['sale-payments', paymentHistoryId],
    queryFn: () => getSalePayments(paymentHistoryId ?? ''),
    enabled: !!paymentHistoryId,
  });
  const [saleDialogOpen, setSaleDialogOpen] = useState<boolean>(false);
  const [editSale, setEditSale] = useState<SaleEditData>();
  const [saleStockError, setSaleStockError] = useState<{
    productId: string;
    available: number;
  } | null>(null);
  const [salePaidError, setSalePaidError] = useState<Error | null>(null);
  const [salePhoneError, setSalePhoneError] = useState<object | null>(null);

  useEffect(() => {
    if (location.state?.openDialog) {
      setEditSale(undefined);
      setSaleStockError(null);
      setSalePhoneError(null);
      setSalePaidError(null);
      setSaleDialogOpen(true);
      window.history.replaceState({}, '');
    }
  }, [location.state?.openDialog]);
  const [detailsDialogOpen, setDetailsDialogOpen] = useState<boolean>(false);
  const [updatePaymentOpen, setUpdatePaymentOpen] = useState<boolean>(false);
  const [selectedSale, setSelectedSale] = useState<Sale>();

  const [pagination, setPagination] = useState<PaginationState>({
    pageIndex: 0,
    pageSize: 10,
  });
  const [sorting, setSorting] = useState<SortingState>([]);
  const [filtering, setFiltering] = useState<ColumnFiltersState>([]);
  const [showFilters, setShowFilters] = useState<boolean>(false);

  const filter = useMemo(() => {
    const filterMap = new Map(filtering.map((f) => [f.id, f.value]));

    const date = filterMap.get('date');
    const customerName = filterMap.get('customerName');
    const itemsCount = filterMap.get('itemsCount');
    const totalCost = filterMap.get('totalCost');
    const paidAmount = filterMap.get('paidAmount');
    const remainingCost = filterMap.get('remainingCost');
    const status = filterMap.get('status');

    return {
      date: date
        ? {
            from: startOfDay(new Date(date as string)),
            to: endOfDay(new Date(date as string)),
          }
        : undefined,
      customerName: customerName ? String(customerName) : undefined,
      itemsCount: itemsCount ? String(itemsCount) : undefined,
      totalCost: totalCost ? String(totalCost) : undefined,
      paidAmount: paidAmount ? String(paidAmount) : undefined,
      remainingCost: remainingCost ? String(remainingCost) : undefined,
      status:
        status === t('Paid')
          ? 'paid'
          : status === t('Partial')
            ? 'partial'
            : undefined,
    };
  }, [filtering, t]);

  const { data, refetch: refetchSales } = useQuery({
    queryKey: [
      'sales',
      pagination.pageIndex,
      pagination.pageSize,
      sorting,
      filtering,
    ],
    queryFn: () =>
      getAllSalesPaginated({
        page: pagination.pageIndex + 1,
        orderProperty:
          sorting.length > 0 ? String(sorting[0].id) : undefined,
        orderDirection:
          sorting.length > 0 ? (sorting[0].desc ? 'desc' : 'asc') : undefined,
        filter,
      }),
    refetchOnWindowFocus: false,
  });

  const performDeleteSale = useCallback(
    async (id: string) => {
      const confirmDelete = await confirm({
        message: t('Are you sure to delete this record?'),
        variant: 'destructive',
      });
      if (confirmDelete) {
        try {
          await deleteSale(id);
        } catch (error) {
          toast.error(
            error instanceof Error ? error.message : t('Failed to update sale'),
          );
        }
        await refetchSales();
      }
    },
    [refetchSales, confirm, t],
  );

  const openDetailsDialog = useCallback((sale: Sale) => {
    setSelectedSale(sale);
    setDetailsDialogOpen(true);
  }, []);

  const openUpdatePaymentDialog = useCallback((sale: Sale) => {
    setSelectedSale(sale);
    setUpdatePaymentOpen(true);
  }, []);

  const openEditDialog = useCallback(
    async (sale: SalesListResult) => {
      try {
        const items = await getAllSaleItems(sale.id);
        setEditSale(toSaleEditData(sale, items));
        setSaleStockError(null);
        setSalePhoneError(null);
        setSalePaidError(null);
        setSaleDialogOpen(true);
      } catch (error) {
        toast.error(
          error instanceof Error ? error.message : t('Failed to load sale'),
        );
      }
    },
    [t],
  );

  const handleEditAction = useCallback(
    (sale: SalesListResult) => {
      if (editMode === 'paymentOnly') {
        openUpdatePaymentDialog(sale as Sale);
        return;
      }
      openEditDialog(sale);
    },
    [editMode, openEditDialog, openUpdatePaymentDialog],
  );

  useLinkedRecord(['Sale'], async ({ id }) => {
    const sale = await findSale(id);
    if (sale) handleEditAction(sale);
  });

  const columns = useMemo<ColumnDef<SalesListResult>[]>(
    () => [
      {
        accessorKey: 'date',
        header: () => t('Date'),
        cell: (info) => formatDate(info.getValue() as Date, dateFormat),
        meta: {
          filterVariant: 'date',
          mobile: 'primary',
        },
      },
      {
        accessorKey: 'customerName',
        header: () => t('Customer'),
        meta: { mobile: 'primary' },
      },
      {
        accessorKey: 'itemsCount',
        header: () => t('Products'),
        cell: (info) => `${info.getValue()} ${t('Products')}`,
      },
      {
        accessorKey: 'totalCost',
        header: () => t('Total Cost'),
        cell: (info) => `${info.getValue()} ${t(currency)}`,
        meta: { mobile: 'primary' },
      },
      {
        accessorKey: 'paidAmount',
        header: () => t('Paid'),
        cell: (info) => `${info.getValue()} ${t(currency)}`,
      },
      {
        accessorKey: 'remainingCost',
        header: () => t('Remaining'),
        cell: (info) => `${info.getValue()} ${t(currency)}`,
        meta: { mobile: 'primary' },
      },
      {
        id: 'status',
        accessorFn: (row) => row.status,
        header: () => t('Status'),
        cell: (info) => {
          const isPaid = info.row.original.status === 'paid';
          return (
            <span className="flex flex-wrap items-center gap-2">
              <Badge variant={isPaid ? 'default' : 'secondary'}>
                {isPaid ? t('Paid') : t('Partial')}
              </Badge>
              {hasOpenIssue(info.row.original) && (
                <Badge variant="destructive">{t('Needs attention')}</Badge>
              )}
              <ReviewMark records={[{ type: 'Sale', id: info.row.original.id }]} />
            </span>
          );
        },
        meta: {
          filterVariant: 'select',
          selectOptions: [t('all'), t('Paid'), t('Partial')],
          mobile: 'primary',
        },
      },
      {
        accessorKey: 'id',
        header: () => t('Actions'),
        enableSorting: false,
        enableColumnFilter: false,
        cell: (info) => (
          <div className="flex gap-2">
            <Button
              variant="outline"
              onClick={() => openDetailsDialog(info.row.original as Sale)}
            >
              <span className="text-primary">{t('View')}</span>
            </Button>
            <Button
              variant="outline"
              className="cursor-pointer"
              onClick={() => handleEditAction(info.row.original)}
            >
              <Edit className="text-primary" />
            </Button>
            <Button
              variant="outline"
              className="cursor-pointer"
              onClick={() => performDeleteSale(info.getValue() as string)}
            >
              <Trash2 className="text-red-600" />
            </Button>
            <Button
              variant="outline"
              onClick={() => setPaymentHistoryId(info.row.original.id)}
            >
              {t('Payments')}
            </Button>
          </div>
        ),
      },
    ],
    [
      t,
      currency,
      dateFormat,
      performDeleteSale,
      openDetailsDialog,
      handleEditAction,
    ],
  );

  // A new key gives an empty form after a save; a cancelled draft is kept.
  const [saleFormKey, setSaleFormKey] = useState(0);

  // Counts cancelled dialogs, so a save that fails after Cancel does not mark the next one.
  const cancelCount = useRef(0);

  const handleDialogClose = async (sale?: SaleFormData) => {
    if (!sale) {
      cancelCount.current += 1;
      setSaleStockError(null);
      setSalePhoneError(null);
      setSalePaidError(null);
      setEditSale(undefined);
      setSaleDialogOpen(false);
      return;
    }
    const cancelsAtSave = cancelCount.current;
    try {
      if (editSale) {
        await updateSaleWithItems(editSale.id, sale);
      } else {
        await createSale(sale);
      }
      setSaleStockError(null);
      setSalePhoneError(null);
      setSalePaidError(null);
      setEditSale(undefined);
      setSaleDialogOpen(false);
      setSaleFormKey((key) => key + 1);
      refetchSales();
      queryClient.invalidateQueries({ queryKey: ['products'] });
      queryClient.invalidateQueries({ queryKey: ['productBatches'] });
    } catch (error) {
      // The dialog that asked for this save is gone: only report the failure.
      const cancelled = cancelsAtSave !== cancelCount.current;
      const stockError = cancelled ? null : parseInsufficientStockError(error);
      if (stockError) {
        setSaleStockError(stockError);
        return;
      }
      if (!cancelled && isPhoneConflictError(error)) {
        setSalePhoneError({});
        return;
      }
      if (!cancelled && isPaidAmountError(error)) {
        setSalePaidError(error);
        return;
      }
      toast.error(
        error instanceof Error
          ? error.message
          : editSale
            ? t('Failed to update sale')
            : t('Failed to create sale'),
      );
    }
  };

  const handleUpdatePayment = async (data?: {
    amount: number;
    payDueDate: Date;
  }) => {
    if (data && selectedSale) {
      // A refused payment rejects here on purpose: the dialog stays open and shows the message.
      await updateSale(selectedSale.id, {
        amount: data.amount,
        payDueDate: data.payDueDate,
      });
      setUpdatePaymentOpen(false);
      void refetchSales();
      return;
    }
    setUpdatePaymentOpen(false);
  };

  return (
    <div>
      <SaleDialog
        key={saleFormKey}
        open={saleDialogOpen}
        onClose={handleDialogClose}
        stockError={saleStockError}
        phoneError={salePhoneError}
        paidError={salePaidError}
        initialData={editSale}
      />
      <Activity mode={selectedSale ? 'visible' : 'hidden'}>
        <InvoiceDialog
          open={detailsDialogOpen}
          type="sale"
          data={
            { ...selectedSale, type: 'sale' } as SalesListResult & {
              type: 'sale';
            }
          }
          close={() => setDetailsDialogOpen(false)}
        />
        <UpdatePaymentDialog
          open={updatePaymentOpen}
          type="sale"
          data={
            { ...selectedSale, type: 'sale' } as SalesListResult & {
              type: 'sale';
            }
          }
          onClose={handleUpdatePayment}
        />
      </Activity>
      <PaymentHistoryDialog
        open={!!paymentHistoryId}
        payments={paymentRecords ?? []}
        onClose={() => setPaymentHistoryId(undefined)}
      />
      <div className="flex justify-between items-center mb-4">
        <h2 className="text-xl font-semibold pb-2">{t('Sales')}</h2>
        <div className="flex items-center gap-2">
          <Button
            variant={showFilters ? 'outline' : 'default'}
            className="border-primary border-2 max-md:hidden"
            onClick={() => setShowFilters(!showFilters)}
          >
            {showFilters ? <FunnelX /> : <Funnel />}
          </Button>
          <Button
            className="bg-primary text-white"
            onClick={() => {
              setEditSale(undefined);
              setSaleStockError(null);
              setSaleDialogOpen(true);
            }}
          >
            <Plus size={30} />
            {t('Add Sale')}
          </Button>
        </div>
      </div>
      <DataTable
        data={data?.data}
        total={data?.total || 0}
        columns={columns}
        showFilters={showFilters}
        pagination={pagination}
        onPaginationChange={setPagination}
        sorting={sorting}
        onSortingChange={setSorting}
        columnFilters={filtering}
        onColumnFiltersChange={setFiltering}
      />
    </div>
  );
}

export default Sales;
