import { useQuery } from '@tanstack/react-query';
import type {
  ColumnDef,
  ColumnFiltersState,
  PaginationState,
  SortingState,
} from '@tanstack/react-table';
import { endOfDay, startOfDay } from 'date-fns';
import { Edit, Funnel, FunnelX, History, Plus, Trash2 } from 'lucide-react';
import { useCallback, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router';
import { toast } from 'sonner';
import { ReviewMark } from '@/components/conflicts/review-mark.tsx';
import { useLinkedRecord } from '@/hooks/use-linked-record.ts';
import { useCurrency } from '@/hooks/use-currency.ts';
import DataTable from '@/components/data-table.tsx';
import BatchHistoryDialog from '@/components/dialogs/batch-history-dialog.tsx';
import InventoryDialog from '@/components/dialogs/inventory-dialog.tsx';
import { Badge } from '@/components/ui/badge.tsx';
import { Button } from '@/components/ui/button.tsx';
import { useConfirm } from '@/context/confirm-context.tsx';
import { useLocalDay } from '@/hooks/use-app-resume.ts';
import { formatDate } from '@/lib/format-date.ts';
import { hasOpenIssue } from '@/lib/ledger-labels.ts';
import { getBatchHistory } from '@/services/ledger.ts';
import {
  createProductBatch,
  deleteProductBatch,
  getAllProductBatchesPaginated,
  updateProductBatch,
  getAllProductBatches,
} from '@/services/products.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import type { Product, ProductBatch } from '../../generated/prisma/browser.ts';
import type { ProductWhereInput } from '../../generated/prisma/models/Product.ts';
import type { ProductBatchWhereInput } from '../../generated/prisma/models/ProductBatch.ts';

const notifyMutationError = (error: unknown) => {
  toast.error(error instanceof Error ? error.message : String(error));
};

function Inventory() {
  const { t } = useTranslation();
  const dateFormat = useCurrentSettings((s) => s.dateFormat);
  const currency = useCurrency();
  const lowStockThreshold = useCurrentSettings((s) => s.lowStockThreshold);
  const { confirm } = useConfirm();
  const navigate = useNavigate();
  const [dialogOpen, setDialogOpen] = useState(false);
  // The batch whose stock history is open (spec 010, story 5).
  const [historyBatch, setHistoryBatch] = useState<(Product & ProductBatch) | undefined>(undefined);
  const { data: batchMovements } = useQuery({
    queryKey: ['batch-history', historyBatch?.id],
    queryFn: () => getBatchHistory(historyBatch?.id ?? ''),
    enabled: !!historyBatch?.id,
  });
  // Expiry labels are computed from the clock when a row renders. The table is keyed by the local day, so it
  // renders the labels again when the phone resumes on a new day (FR-023), without refetching the products.
  const today = useLocalDay();
  const [currentProduct, setCurrentProduct] = useState<
    Product & ProductBatch
  >();

  const [pagination, setPagination] = useState<PaginationState>({
    pageIndex: 0,
    pageSize: 10,
  });
  const [sorting, setSorting] = useState<SortingState>([]);
  const [filtering, setFiltering] = useState<ColumnFiltersState>([]);
  const [showFilters, setShowFilters] = useState<boolean>(false);

  const filter = useMemo(() => {
    const filterMap = new Map(filtering.map((f) => [f.id, f.value]));

    const quantity = filterMap.get('quantity');
    const productionDate = filterMap.get('productionDate');
    const expirationDate = filterMap.get('expirationDate');
    const name = filterMap.get('name');
    const description = filterMap.get('description');

    return {
      quantity: quantity ? { equals: Number(quantity) } : undefined,
      productionDate: productionDate
        ? {
            gte: startOfDay(new Date(productionDate as string)),
            lte: endOfDay(new Date(productionDate as string)),
          }
        : undefined,
      expirationDate: expirationDate
        ? {
            gte: startOfDay(new Date(expirationDate as string)),
            lte: endOfDay(new Date(expirationDate as string)),
          }
        : undefined,
      product:
        name || description
          ? {
              name: name ? { contains: String(name) } : undefined,
              description: description
                ? {
                    contains: String(description),
                  }
                : undefined,
            }
          : undefined,
    } as ProductBatchWhereInput & { product: ProductWhereInput };
  }, [filtering]);

  const { data, refetch: refetchProducts } = useQuery({
    queryKey: [
      'products',
      pagination.pageIndex,
      pagination.pageSize,
      sorting,
      filtering,
    ],
    queryFn: () =>
      getAllProductBatchesPaginated({
        page: pagination.pageIndex + 1,
        orderProperty:
          sorting.length > 0 ? (sorting[0].id as keyof Product) : undefined,
        orderDirection:
          sorting.length > 0 ? (sorting[0].desc ? 'desc' : 'asc') : undefined,
        filter,
      }),
    refetchOnWindowFocus: false,
  });

  const editProduct = useCallback((product: Product & ProductBatch) => {
    setCurrentProduct(product);
    setDialogOpen(true);
  }, []);

  useLinkedRecord(['ProductBatch', 'Product'], async ({ type, id }) => {
    const batches = (await getAllProductBatches()) as (Product & ProductBatch & { product: Product })[];
    // A product has no form of its own; it is edited with one of its batches.
    const batch = batches.find((one) => (type === 'Product' ? one.productId : one.id) === id);
    if (!batch) return;
    const { name, description, unitPrice, isExpirable } = batch.product as Product & ProductBatch;
    editProduct({ ...batch, name, description, unitPrice, isExpirable } as Product & ProductBatch);
  });

  const deleteProduct = useCallback(
    async (id: string) => {
      const confirmDelete = await confirm({
        message: t('Are you sure to delete this record?'),
        variant: 'destructive',
      });
      if (confirmDelete) {
        void deleteProductBatch(id)
          .then(() => refetchProducts())
          .catch((error: unknown) => {
            notifyMutationError(error);
            void refetchProducts();
          });
      }
    },
    [refetchProducts, confirm, t],
  );

  const columns = useMemo<ColumnDef<Product & ProductBatch>[]>(
    () => [
      {
        accessorKey: 'name',
        header: () => t('Name'),
        cell: (info) => (
          <span className="flex flex-wrap items-center gap-2">
            {info.getValue() as string}
            {hasOpenIssue(info.row.original) && (
              <Badge variant="destructive">{t('Needs attention')}</Badge>
            )}
            <ReviewMark
              records={[
                { type: 'ProductBatch', id: info.row.original.id },
                { type: 'Product', id: info.row.original.productId },
              ]}
            />
          </span>
        ),
        meta: { mobile: 'primary' },
      },
      { accessorKey: 'description', header: () => t('Description') },
      {
        id: 'unitPrice',
        accessorFn: (row) => (row as Product & ProductBatch & { unitPrice: number }).unitPrice ?? 0,
        header: () => t('Unit Price'),
        enableSorting: false,
        enableColumnFilter: false,
        cell: (info) => {
          const price = info.getValue() as number;
          return `${price} ${t(currency)}`;
        },
      },
      {
        accessorKey: 'quantity',
        header: () => t('Batch Quantity'),
        cell: (info) => {
          const qty = info.getValue() as number;
          return (
            <Badge variant="default">
              {qty} {qty > 1 ? t('Units') : t('Unit')}
            </Badge>
          );
        },
        meta: {
          filterVariant: 'number',
        },
      },
      {
        id: 'totalQuantity',
        accessorFn: (row) => (row as Product & ProductBatch & { totalQuantity: number }).totalQuantity,
        header: () => t('Total Quantity'),
        enableSorting: false,
        enableColumnFilter: false,
        meta: { mobile: 'primary' },
        cell: (info) => {
          const qty = info.getValue() as number;
          const className =
            qty <= lowStockThreshold
              ? 'border-transparent bg-red-500 text-white'
              : qty <= lowStockThreshold * 3
                ? 'border-transparent bg-orange-500 text-white'
                : '';
          return (
            <Badge className={className}>
              {qty} {qty > 1 ? t('Units') : t('Unit')}
            </Badge>
          );
        },
      },
      {
        accessorKey: 'productionDate',
        header: () => t('Production Date'),
        cell: (info) => formatDate(info.getValue() as Date, dateFormat),
        meta: {
          filterVariant: 'date',
        },
      },
      {
        accessorKey: 'expirationDate',
        header: () => t('Expire Date'),
        cell: (info) => {
          const raw = info.getValue();
          if (!raw) return '';
          const expireDate = new Date(raw as Date);
          const today = new Date();
          const daysUntilExpiry = Math.floor(
            (expireDate.getTime() - today.getTime()) / (1000 * 60 * 60 * 24),
          );
          const isExpiringSoon = daysUntilExpiry <= 30 && daysUntilExpiry > 0;
          const isExpired = daysUntilExpiry <= 0;
          return (
            <span
              className={
                isExpired
                  ? 'text-red-600'
                  : isExpiringSoon
                    ? 'text-yellow-600'
                    : ''
              }
            >
              {formatDate(expireDate, dateFormat)}
              {isExpiringSoon && ` (${daysUntilExpiry} ${t('days')})`}
              {isExpired && ` (${t('Expired')})`}
            </span>
          );
        },
        meta: {
          filterVariant: 'date',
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
              className="cursor-pointer"
              onClick={() =>
                editProduct(info.row.original as Product & ProductBatch)
              }
            >
              <Edit className="text-primary" />
            </Button>
            <Button
              variant="outline"
              className="cursor-pointer"
              onClick={() => deleteProduct(info.getValue() as string)}
            >
              <Trash2 className="text-red-600" />
            </Button>
            <Button
              variant="outline"
              onClick={() => setHistoryBatch(info.row.original as Product & ProductBatch)}
            >
              <History className="text-primary" />
              {t('History')}
            </Button>
          </div>
        ),
      },
    ],
    [t, dateFormat, currency, lowStockThreshold, editProduct, deleteProduct],
  );

  const handleDialogClose = (
    productBatch?: Partial<Product & ProductBatch>,
  ) => {
    if (productBatch) {
      if (productBatch?.id) {
        void updateProductBatch(
          productBatch.id,
          productBatch as Product & ProductBatch,
        )
          .then(() => refetchProducts())
          .catch((error: unknown) => {
            notifyMutationError(error);
            void refetchProducts();
          });
      } else {
        void createProductBatch(productBatch as Product & ProductBatch)
          .then(() => refetchProducts())
          .catch((error: unknown) => {
            notifyMutationError(error);
            void refetchProducts();
          });
      }
    }
    setDialogOpen(false);
    setTimeout(() => {
      setCurrentProduct(undefined);
    }, 250);
  };

  return (
    <div>
      <InventoryDialog
        open={dialogOpen}
        product={currentProduct}
        onClose={handleDialogClose}
      />
      <BatchHistoryDialog
        open={!!historyBatch}
        batchId={historyBatch?.id}
        batchName={historyBatch?.name ?? ''}
        movements={batchMovements ?? []}
        records={
          historyBatch && [
            { type: 'ProductBatch', id: historyBatch.id },
            { type: 'Product', id: historyBatch.productId },
          ]
        }
        onClose={() => setHistoryBatch(undefined)}
        onOpenRecord={(link) => navigate(link.kind === 'sale' ? '/sales' : '/purchases')}
      />
      <div className="flex justify-between items-center mb-4">
        <h2 className="text-xl font-semibold pb-2">{t('Inventory')}</h2>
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
            onClick={() => setDialogOpen(true)}
          >
            <Plus size={30} />
            {t('Add Product')}
          </Button>
        </div>
      </div>
      <DataTable
        key={today}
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

export default Inventory;
