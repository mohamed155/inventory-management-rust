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
import PurchaseDialog from '@/components/dialogs/purchase-dialog.tsx';
import PaymentHistoryDialog from '@/components/dialogs/payment-history-dialog.tsx';
import UpdatePaymentDialog from '@/components/dialogs/update-payment-dialog.tsx';
import { Badge } from '@/components/ui/badge.tsx';
import { Button } from '@/components/ui/button.tsx';
import { useConfirm } from '@/context/confirm-context.tsx';
import { formatDate } from '@/lib/format-date.ts';
import { hasOpenIssue } from '@/lib/ledger-labels.ts';
import { getPurchasePayments } from '@/services/ledger.ts';
import type {
  PurchaseEditData,
  PurchaseFormData,
} from '@/models/purchase-form.ts';
import type { PurchasesListResult } from '@/models/purchases-list-result.ts';
import {
  createPurchase,
  deletePurchase,
  getAllPurchaseItems,
  getAllPurchasesPaginated,
  updatePurchase,
  updatePurchaseWithItems,
  findPurchase,
} from '@/services/purchases.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { isPhoneConflictError } from '@/util/phone.ts';
import { isPaidAmountError } from '@/util/paid.ts';
import { toPurchaseEditData } from '@/util/purchase-edit-data.ts';
import { parseInsufficientStockError } from '@/util/stock-error.ts';
import type { Purchase } from '../../generated/prisma/browser.ts';

function Purchases() {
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
    queryKey: ['purchase-payments', paymentHistoryId],
    queryFn: () => getPurchasePayments(paymentHistoryId ?? ''),
    enabled: !!paymentHistoryId,
  });
  const [purchaseDialogOpen, setPurchaseDialogOpen] = useState<boolean>(false);
  const [editPurchase, setEditPurchase] = useState<PurchaseEditData>();
  const [purchaseStockError, setPurchaseStockError] = useState<{
    productId: string;
    available: number;
  } | null>(null);
  const [purchasePaidError, setPurchasePaidError] = useState<Error | null>(null);
  const [purchasePhoneError, setPurchasePhoneError] = useState<object | null>(
    null,
  );

  useEffect(() => {
    if (location.state?.openDialog) {
      setEditPurchase(undefined);
      setPurchaseStockError(null);
      setPurchasePhoneError(null);
      setPurchasePaidError(null);
      setPurchaseDialogOpen(true);
      window.history.replaceState({}, '');
    }
  }, [location.state?.openDialog]);
  const [detailsDialogOpen, setDetailsDialogOpen] = useState<boolean>(false);
  const [updatePaymentOpen, setUpdatePaymentOpen] = useState<boolean>(false);
  const [selectedPurchase, setSelectedPurchase] = useState<Purchase>();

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
    const providerName = filterMap.get('providerName');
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
      providerName: providerName ? String(providerName) : undefined,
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

  const { data, refetch: refetchPurchases } = useQuery({
    queryKey: [
      'purchases',
      pagination.pageIndex,
      pagination.pageSize,
      sorting,
      filtering,
    ],
    queryFn: () =>
      getAllPurchasesPaginated({
        page: pagination.pageIndex + 1,
        orderProperty:
          sorting.length > 0 ? String(sorting[0].id) : undefined,
        orderDirection:
          sorting.length > 0 ? (sorting[0].desc ? 'desc' : 'asc') : undefined,
        filter,
      }),
    refetchOnWindowFocus: false,
  });

  const performDeletePurchase = useCallback(
    async (id: string) => {
      const confirmDelete = await confirm({
        message: t('Are you sure to delete this record?'),
        variant: 'destructive',
      });
      if (confirmDelete) {
        try {
          await deletePurchase(id);
        } catch (error) {
          toast.error(
            error instanceof Error ? error.message : t('Failed to delete purchase'),
          );
        }
        await refetchPurchases();
      }
    },
    [refetchPurchases, confirm, t],
  );

  const openDetailsDialog = useCallback((purchase: Purchase) => {
    setSelectedPurchase(purchase);
    setDetailsDialogOpen(true);
  }, []);

  const openUpdatePaymentDialog = useCallback((purchase: Purchase) => {
    setSelectedPurchase(purchase);
    setUpdatePaymentOpen(true);
  }, []);

  const openEditDialog = useCallback(
    async (purchase: PurchasesListResult) => {
      try {
        const items = await getAllPurchaseItems(purchase.id);
        setEditPurchase(toPurchaseEditData(purchase, items));
        setPurchaseStockError(null);
        setPurchasePhoneError(null);
        setPurchasePaidError(null);
        setPurchaseDialogOpen(true);
      } catch (error) {
        toast.error(
          error instanceof Error ? error.message : t('Failed to load purchase'),
        );
      }
    },
    [t],
  );

  const handleEditAction = useCallback(
    (purchase: PurchasesListResult) => {
      if (editMode === 'paymentOnly') {
        openUpdatePaymentDialog(purchase as Purchase);
        return;
      }
      openEditDialog(purchase);
    },
    [editMode, openEditDialog, openUpdatePaymentDialog],
  );

  useLinkedRecord(['Purchase'], async ({ id }) => {
    const purchase = await findPurchase(id);
    if (purchase) handleEditAction(purchase);
  });

  const columns = useMemo<ColumnDef<PurchasesListResult>[]>(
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
        accessorKey: 'providerName',
        header: () => t('Provider'),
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
              <ReviewMark records={[{ type: 'Purchase', id: info.row.original.id }]} />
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
              onClick={() => openDetailsDialog(info.row.original as Purchase)}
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
              onClick={() => performDeletePurchase(info.getValue() as string)}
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
      performDeletePurchase,
      openDetailsDialog,
      handleEditAction,
    ],
  );

  // A new key gives an empty form after a save; a cancelled draft is kept.
  const [purchaseFormKey, setPurchaseFormKey] = useState(0);

  // Counts cancelled dialogs, so a save that fails after Cancel does not mark the next one.
  const cancelCount = useRef(0);

  const handleDialogClose = async (purchase?: PurchaseFormData) => {
    if (!purchase) {
      cancelCount.current += 1;
      setPurchaseStockError(null);
      setPurchasePhoneError(null);
      setPurchasePaidError(null);
      setEditPurchase(undefined);
      setPurchaseDialogOpen(false);
      return;
    }
    const cancelsAtSave = cancelCount.current;
    try {
      if (editPurchase) {
        await updatePurchaseWithItems(editPurchase.id, purchase);
      } else {
        await createPurchase(purchase);
      }
      setPurchaseStockError(null);
      setPurchasePhoneError(null);
      setPurchasePaidError(null);
      setEditPurchase(undefined);
      setPurchaseDialogOpen(false);
      setPurchaseFormKey((key) => key + 1);
      refetchPurchases();
      queryClient.invalidateQueries({ queryKey: ['products'] });
      queryClient.invalidateQueries({ queryKey: ['productBatches'] });
    } catch (error) {
      // The dialog that asked for this save is gone: only report the failure.
      const cancelled = cancelsAtSave !== cancelCount.current;
      const stockError = cancelled ? null : parseInsufficientStockError(error);
      if (stockError) {
        setPurchaseStockError(stockError);
        return;
      }
      if (!cancelled && isPhoneConflictError(error)) {
        setPurchasePhoneError({});
        return;
      }
      if (!cancelled && isPaidAmountError(error)) {
        setPurchasePaidError(error);
        return;
      }
      toast.error(
        error instanceof Error ? error.message : t('Failed to update purchase'),
      );
    }
  };

  const handleUpdatePayment = async (data?: {
    amount: number;
    payDueDate: Date;
  }) => {
    if (data && selectedPurchase) {
      // A refused payment rejects here on purpose: the dialog stays open and shows the message.
      await updatePurchase(selectedPurchase.id, {
        amount: data.amount,
        payDueDate: data.payDueDate,
      });
      setUpdatePaymentOpen(false);
      void refetchPurchases();
      return;
    }
    setUpdatePaymentOpen(false);
  };

  return (
    <div>
      <PurchaseDialog
        key={purchaseFormKey}
        open={purchaseDialogOpen}
        onClose={handleDialogClose}
        initialData={editPurchase}
        stockError={purchaseStockError}
        phoneError={purchasePhoneError}
        paidError={purchasePaidError}
      />
      <Activity mode={selectedPurchase ? 'visible' : 'hidden'}>
        <InvoiceDialog
          open={detailsDialogOpen}
          type="purchase"
          data={
            { ...selectedPurchase, type: 'purchase' } as PurchasesListResult & {
              type: 'purchase';
            }
          }
          close={() => setDetailsDialogOpen(false)}
        />
        <UpdatePaymentDialog
          open={updatePaymentOpen}
          type="purchase"
          data={
            { ...selectedPurchase, type: 'purchase' } as PurchasesListResult & {
              type: 'purchase';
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
        <h2 className="text-xl font-semibold pb-2">{t('Purchases')}</h2>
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
              setEditPurchase(undefined);
              setPurchaseStockError(null);
              setPurchaseDialogOpen(true);
            }}
          >
            <Plus size={30} />
            {t('Add Purchase')}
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

export default Purchases;
