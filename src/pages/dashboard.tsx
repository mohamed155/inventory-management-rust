import { useQuery } from '@tanstack/react-query';
import { Plus, Users, Truck } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router';
import { useCurrency } from '@/hooks/use-currency.ts';
import { Button } from '@/components/ui/button.tsx';
import {
  Alert,
  AlertBadge,
  AlertDescription,
  AlertSubtitle,
  AlertTitle,
} from '@/components/ui/alert';
import { useLocalDay } from '@/hooks/use-app-resume.ts';
import { formatDate } from '@/lib/format-date.ts';
import {
  getExpiredProducts,
  getExpiringProducts,
  getLowStockProducts,
  getTopUpcomingPayingCustomers,
  getTopUpcomingPayingProviders,
} from '@/services/dashboard.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';

function Dashboard() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const expiryWarningDays = useCurrentSettings((s) => s.expiryWarningDays);
  const lowStockThreshold = useCurrentSettings((s) => s.lowStockThreshold);
  const currency = useCurrency();
  const dateFormat = useCurrentSettings((s) => s.dateFormat);
  // The days-left counts below are computed from the clock during render. Subscribing to the local day makes
  // the page render again when the phone resumes on a new day (FR-023), even if a refetch returns equal rows.
  useLocalDay();

  const { data: expiredProducts } = useQuery({
    queryKey: ['expiredProducts'],
    queryFn: getExpiredProducts,
  });

  const { data: expiringProducts, error: expiringProductsError } = useQuery({
    queryKey: ['expiringProducts', expiryWarningDays],
    queryFn: () => getExpiringProducts(expiryWarningDays),
  });

  const { data: lowStockProducts, error: lowStockProductsError } = useQuery({
    queryKey: ['lowStockProducts', lowStockThreshold],
    queryFn: () => getLowStockProducts(lowStockThreshold),
  });

  const { data: topCustomers } = useQuery({
    queryKey: ['topUpcomingPayingCustomers'],
    queryFn: getTopUpcomingPayingCustomers,
  });

  const { data: topProviders } = useQuery({
    queryKey: ['topUpcomingPayingProviders'],
    queryFn: getTopUpcomingPayingProviders,
  });

  return (
    <div className="flex flex-col gap-4">
      <div className="flex justify-between items-center">
        <h2 className="text-xl font-semibold pb-2">{t('Dashboard')}</h2>
      </div>
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
        <Button
          className="h-16 text-base font-semibold gap-2 bg-primary text-white"
          onClick={() => navigate('/sales', { state: { openDialog: true } })}
        >
          <Plus size={20} />
          {t('Add Sale Invoice')}
        </Button>
        <Button
          className="h-16 text-base font-semibold gap-2 bg-primary text-white"
          onClick={() => navigate('/purchases', { state: { openDialog: true } })}
        >
          <Plus size={20} />
          {t('Add Purchase Invoice')}
        </Button>
      </div>
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
        <div className="flex flex-col gap-4 bg-white rounded-lg p-4 border border-solid">
          {expiredProducts && expiredProducts.length > 0 && (
            <section className="flex flex-col gap-4">
              <h6 className="font-normal">{t('Expired products')}</h6>
              {expiredProducts.map((product, index) => (
                <Alert
                  key={`${product.name}-${product.expirationDate}-${index}`}
                  className="bg-red-50 border-red-200"
                >
                  <AlertTitle>{product.name}</AlertTitle>
                  <AlertSubtitle>
                    {product.quantity} {t('units')}
                  </AlertSubtitle>
                  <AlertDescription>
                    {t('Expired')}: {formatDate(product.expirationDate, dateFormat)}
                  </AlertDescription>
                  <AlertBadge className="bg-red-100 border-red-200 text-black">
                    {product.daysSinceExpiry}{' '}
                    {product.daysSinceExpiry === 1 ? t('day') : t('days')} {t('ago')}
                  </AlertBadge>
                </Alert>
              ))}
            </section>
          )}
          <h6 className="font-normal">{t('Products about to expire')}</h6>
          {expiringProductsError ? (
            <p className="text-sm text-destructive">{expiringProductsError.message}</p>
          ) : expiringProducts?.length === 0 && (
            <p className="text-sm text-muted-foreground">
              {t('No products about to expire')}
            </p>
          )}
          {expiringProducts?.map((product, index) => {
            const daysLeft = Math.ceil(
              (new Date(product.expirationDate).getTime() - Date.now()) /
                (1000 * 60 * 60 * 24),
            );
            return (
              <Alert
                key={`${product.name}-${product.expirationDate}-${index}`}
                className="bg-yellow-50 border-yellow-200"
              >
                <AlertTitle>{product.name}</AlertTitle>
                <AlertSubtitle>
                  {product.quantity} {t('units')}
                </AlertSubtitle>
                <AlertDescription>
                  {t('Expires')}:{' '}
                  {formatDate(product.expirationDate, dateFormat)}
                </AlertDescription>
                <AlertBadge className="bg-yellow-100 border-yellow-200 text-black">
                  {daysLeft} {daysLeft === 1 ? t('day') : t('days')} {t('left')}
                </AlertBadge>
              </Alert>
            );
          })}
        </div>
        <div className="flex flex-col gap-4 bg-white rounded-lg p-4 border border-solid">
          <h6 className="font-normal">{t('Stock alerts')}</h6>
          {lowStockProductsError ? (
            <p className="text-sm text-destructive">{lowStockProductsError.message}</p>
          ) : lowStockProducts?.length === 0 && (
            <p className="text-sm text-muted-foreground">
              {t('No stock alerts')}
            </p>
          )}
          {lowStockProducts?.map((product, index) => {
            const isOutOfStock = product.totalQuantity === 0;
            return (
              <Alert
                key={`${product.name}-${index}`}
                className={
                  isOutOfStock
                    ? 'bg-red-50 border-red-200'
                    : 'bg-orange-50 border-orange-200'
                }
              >
                <AlertTitle>{product.name}</AlertTitle>
                <AlertDescription>
                  {isOutOfStock ? t('Out of stock') : t('Low stock')}
                </AlertDescription>
                <AlertBadge
                  className={
                    isOutOfStock
                      ? 'bg-red-100 border-red-200 text-black'
                      : 'bg-orange-100 border-orange-200 text-black'
                  }
                >
                  {product.totalQuantity} {t('units')}
                </AlertBadge>
              </Alert>
            );
          })}
        </div>
        <div className="flex flex-col gap-4 bg-white rounded-lg p-4 border border-solid">
          <h6 className="font-normal">
            <Users className="text-purple-500 inline-block me-2" />
            {t('Top 5 customers about to pay')}
          </h6>
          {topCustomers?.length === 0 && (
            <p className="text-sm text-muted-foreground">
              {t('No upcoming customer payments')}
            </p>
          )}
          {topCustomers?.map((customer, index) => {
            const dueLabel = `${t('Due')}: ${formatDate(customer.payDueDate, dateFormat)}${customer.overdue ? ` (${t('Overdue')})` : ''}`;
            return (
              <Alert
                key={`${customer.name}-${customer.payDueDate}-${index}`}
                className="bg-red-50 border-red-200"
              >
                <AlertTitle>{customer.name}</AlertTitle>
                <AlertSubtitle>{dueLabel}</AlertSubtitle>
                <AlertDescription>{customer.phone}</AlertDescription>
                <AlertBadge className="bg-red-100 border-red-200 text-black">
                  {customer.amountDue} {t(currency)}
                </AlertBadge>
              </Alert>
            );
          })}
        </div>
        <div className="flex flex-col gap-4 bg-white rounded-lg p-4 border border-solid">
          <h6 className="font-normal">
            <Truck className="text-orange-500 inline-block me-2" />
            {t('Top 5 Providers About to Get Paid')}
          </h6>
          {topProviders?.length === 0 && (
            <p className="text-sm text-muted-foreground">
              {t('No upcoming provider payments')}
            </p>
          )}
          {topProviders?.map((provider, index) => {
            const dueLabel = `${t('Due')}: ${formatDate(provider.payDueDate, dateFormat)}${provider.overdue ? ` (${t('Overdue')})` : ''}`;
            return (
              <Alert
                key={`${provider.name}-${provider.payDueDate}-${index}`}
                className="bg-red-50 border-red-200"
              >
                <AlertTitle>{provider.name}</AlertTitle>
                <AlertSubtitle>{dueLabel}</AlertSubtitle>
                <AlertDescription>{provider.phone}</AlertDescription>
                <AlertBadge className="bg-red-100 border-red-200 text-black">
                  {provider.amountDue} {t(currency)}
                </AlertBadge>
              </Alert>
            );
          })}
        </div>
      </div>
    </div>
  );
}

export default Dashboard;
