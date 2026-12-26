import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Settings as SettingsIcon } from 'lucide-react';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router';
import { toast } from 'sonner';
import { useCurrency } from '@/hooks/use-currency.ts';
import { ColorSwatch } from '@/components/color-swatch.tsx';
import UserManagement from '@/components/settings/user-management/user-management.tsx';
import BackupSection from '@/components/settings/backup-section.tsx';
import NeedsAttention from '@/components/settings/needs-attention.tsx';
import { acknowledgeDataIssue, listDataIssues } from '@/services/ledger.ts';
import { ArithmeticInput } from '@/components/ui/arithmetic-input.tsx';
import { Button } from '@/components/ui/button.tsx';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input.tsx';
import { isMobilePlatform } from '@/lib/backend.ts';
import { useHoldNotices } from '@/store/dialogs.store.ts';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select.tsx';
import { inventoryKeys, updateInventoryCurrency } from '@/services/inventory.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentLang } from '@/store/lang.store.ts';
import {
  type CurrencyCode,
  type DateFormatPattern,
  type LockMinutes,
  type PurchaseSaleEditMode,
  useCurrentSettings,
} from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const CURRENCIES: CurrencyCode[] = ['EGP', 'USD', 'EUR', 'SAR', 'AED', 'GBP'];
const DATE_FORMATS: { value: DateFormatPattern; label: string }[] = [
  { value: 'dd/MM/yyyy', label: 'DD/MM/YYYY' },
  { value: 'MM/dd/yyyy', label: 'MM/DD/YYYY' },
  { value: 'yyyy-MM-dd', label: 'YYYY-MM-DD' },
];

// Plain whole-number field for phones: numeric keypad, no arithmetic operator bar.
// Reports NaN for an empty or invalid entry so the caller shows its error.
function WholeNumberInput({
  value,
  onChange,
}: {
  value: number;
  onChange: (value: number) => void;
}) {
  const [text, setText] = useState(String(value));

  useEffect(() => {
    setText((current) => (Number(current) === value ? current : String(value)));
  }, [value]);

  return (
    <Input
      type="number"
      inputMode="numeric"
      min={1}
      step={1}
      value={text}
      onChange={(event) => {
        setText(event.target.value);
        onChange(event.target.value === '' ? Number.NaN : Number(event.target.value));
      }}
    />
  );
}

function Settings() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const currentUser = useCurrentUserStore((s) => s.currentUser);
  const isAdmin = currentUser?.role === 'admin';

  // "Needs attention" is for admins only (FR-044); the query does not run for workers.
  const { data: issues } = useQuery({
    queryKey: ['data-issues'],
    queryFn: listDataIssues,
    enabled: isAdmin,
  });
  const acknowledge = useMutation({
    mutationFn: acknowledgeDataIssue,
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['data-issues'] });
      // Closing an issue clears the warning badges on the list pages too.
      void queryClient.invalidateQueries({ queryKey: ['products'] });
      void queryClient.invalidateQueries({ queryKey: ['productBatches'] });
      void queryClient.invalidateQueries({ queryKey: ['sales'] });
      void queryClient.invalidateQueries({ queryKey: ['purchases'] });
    },
    onError: (error: unknown) => {
      toast.error(error instanceof Error ? error.message : t('Update failed'));
    },
  });

  const currentLang = useCurrentLang((s) => s.lang);
  const setCurrentLang = useCurrentLang((s) => s.setLang);

  const primaryColor = useCurrentSettings((s) => s.primaryColor);
  const currency = useCurrency();
  const activeInventoryId = useInventoryStore((s) => s.activeInventoryId);
  const changeCurrency = useMutation({
    mutationFn: ({ id, code }: { id: string; code: CurrencyCode }) =>
      updateInventoryCurrency(id, code),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: inventoryKeys.all });
    },
    onError: (error: unknown) => {
      toast.error(error instanceof Error ? error.message : t('Update failed'));
    },
  });
  const dateFormat = useCurrentSettings((s) => s.dateFormat);
  const expiryWarningDays = useCurrentSettings((s) => s.expiryWarningDays);
  const lowStockThreshold = useCurrentSettings((s) => s.lowStockThreshold);
  const purchaseSaleEditMode = useCurrentSettings(
    (s) => s.purchaseSaleEditMode,
  );
  const lockMinutes = useCurrentSettings((s) => s.lockMinutes);
  const setPrimaryColor = useCurrentSettings((s) => s.setPrimaryColor);
  const setDateFormat = useCurrentSettings((s) => s.setDateFormat);
  const setExpiryWarningDays = useCurrentSettings(
    (s) => s.setExpiryWarningDays,
  );
  const setLowStockThreshold = useCurrentSettings(
    (s) => s.setLowStockThreshold,
  );
  const setPurchaseSaleEditMode = useCurrentSettings(
    (s) => s.setPurchaseSaleEditMode,
  );
  const setLockMinutes = useCurrentSettings((s) => s.setLockMinutes);
  const resetSettings = useCurrentSettings((s) => s.resetSettings);

  const [expiryError, setExpiryError] = useState('');
  const [stockError, setStockError] = useState('');
  // A valid limit is saved as it is typed, so only an invalid entry is unsaved text.
  useHoldNotices(Boolean(expiryError || stockError));
  const mobile = isMobilePlatform();
  // On phones every control spans the card; desktop keeps the fixed 12.5rem width.
  const fieldWidth = mobile ? 'w-full' : 'w-50';
  const triggerWidth = mobile ? 'w-full' : undefined;

  function handleExpiryChange(n: number) {
    if (!Number.isFinite(n)) setExpiryError(t('number.invalid'));
    else if (n < 1) setExpiryError(t('Must be at least 1'));
    else {
      setExpiryError('');
      setExpiryWarningDays(n);
    }
  }

  function handleStockChange(n: number) {
    if (!Number.isFinite(n)) setStockError(t('number.invalid'));
    else if (n < 1) setStockError(t('Must be at least 1'));
    else {
      setStockError('');
      setLowStockThreshold(n);
    }
  }

  function handleReset() {
    resetSettings();
    setExpiryError('');
    setStockError('');
  }

  return (
    <div className="flex flex-col gap-4">
      <div className="flex justify-between items-center">
        <h2 className="text-xl font-semibold pb-2">
          <SettingsIcon className="text-lg inline-block" /> {t('Settings')}
        </h2>
        <Button variant="outline" size="sm" onClick={handleReset}>
          {t('Reset to Defaults')}
        </Button>
      </div>

      {/* General Settings */}
      <div className="flex flex-col gap-4 bg-white rounded-lg p-4 border border-solid">
        <h5>{t('General Settings')}</h5>
        <div className="flex flex-wrap gap-4">
          <Field className={fieldWidth}>
            <FieldLabel>{t('Language')}</FieldLabel>
            <Select value={currentLang} onValueChange={setCurrentLang}>
              <SelectTrigger className={triggerWidth}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="en">English</SelectItem>
                <SelectItem value="ar">عربي</SelectItem>
              </SelectContent>
            </Select>
          </Field>
          <Field className={fieldWidth}>
            <FieldLabel>{t('Currency')}</FieldLabel>
            <Select
              value={currency}
              onValueChange={(code) => {
                if (activeInventoryId) {
                  changeCurrency.mutate({ id: activeInventoryId, code: code as CurrencyCode });
                }
              }}
            >
              <SelectTrigger className={triggerWidth}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {CURRENCIES.map((c) => (
                  <SelectItem key={c} value={c}>
                    {t(c)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>
          <Field className={fieldWidth}>
            <FieldLabel>{t('Date Format')}</FieldLabel>
            <Select value={dateFormat} onValueChange={setDateFormat}>
              <SelectTrigger className={triggerWidth}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {DATE_FORMATS.map(({ value, label }) => (
                  <SelectItem key={value} value={value}>
                    {label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>
          {currentUser?.role === 'admin' && (
            <Field className={fieldWidth}>
              <FieldLabel>{t('Edit Mode')}</FieldLabel>
              <Select
                value={purchaseSaleEditMode}
                onValueChange={(value) =>
                  setPurchaseSaleEditMode(value as PurchaseSaleEditMode)
                }
              >
                <SelectTrigger className={triggerWidth}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="paymentOnly">
                    {t('Payment only')}
                  </SelectItem>
                  <SelectItem value="fullEdit">{t('Full record')}</SelectItem>
                </SelectContent>
              </Select>
            </Field>
          )}
          {mobile && (
            <Field className={fieldWidth}>
              <FieldLabel>{t('settings.lockTime')}</FieldLabel>
              <Select
                value={String(lockMinutes)}
                onValueChange={(value) => setLockMinutes(Number(value) as LockMinutes)}
              >
                <SelectTrigger className={triggerWidth}><SelectValue /></SelectTrigger>
                <SelectContent>
                  {([1, 5, 15, 30, 60] as const).map((minutes) => (
                    <SelectItem key={minutes} value={String(minutes)}>
                      {t('settings.lockTimeMinutes', { count: minutes })}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
          )}
        </div>
      </div>

      {/* Appearance */}
      <div className="flex flex-col gap-4 bg-white rounded-lg p-4 border border-solid">
        <h5>{t('Appearance')}</h5>
        <Field>
          <FieldLabel>{t('Primary Color')}</FieldLabel>
          <ColorSwatch value={primaryColor} onChange={setPrimaryColor} />
        </Field>
      </div>

      {/* Dashboard Alerts */}
      <div className="flex flex-col gap-4 bg-white rounded-lg p-4 border border-solid">
        <h5>{t('Dashboard Alerts')}</h5>
        <div className="flex flex-wrap gap-4">
          <Field className={fieldWidth}>
            <FieldLabel>{t('Expiry Warning (days)')}</FieldLabel>
            {mobile ? (
              <WholeNumberInput
                value={expiryWarningDays}
                onChange={handleExpiryChange}
              />
            ) : (
              <ArithmeticInput
                value={expiryWarningDays}
                onChange={handleExpiryChange}
              />
            )}
            {expiryError && (
              <p className="text-xs text-destructive mt-1">{expiryError}</p>
            )}
          </Field>
          <Field className={fieldWidth}>
            <FieldLabel>{t('Low Stock Threshold (units)')}</FieldLabel>
            {mobile ? (
              <WholeNumberInput
                value={lowStockThreshold}
                onChange={handleStockChange}
              />
            ) : (
              <ArithmeticInput
                value={lowStockThreshold}
                onChange={handleStockChange}
              />
            )}
            {stockError && (
              <p className="text-xs text-destructive mt-1">{stockError}</p>
            )}
          </Field>
        </div>
      </div>

      {isAdmin && (
        <>
          <NeedsAttention
            issues={issues ?? []}
            isAdmin={isAdmin}
            onAcknowledge={(id) => acknowledge.mutate(id)}
            onOpenRecord={(link) =>
              navigate(
                link.kind === 'batch' ? '/inventory' : link.kind === 'sale' ? '/sales' : '/purchases',
              )
            }
          />
          <BackupSection />
          <UserManagement />
        </>
      )}
    </div>
  );
}

export default Settings;
