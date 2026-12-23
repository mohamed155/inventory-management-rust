import { zodResolver } from '@hookform/resolvers/zod';
import { Activity, useContext, useEffect, useMemo, useState } from 'react';
import { QueryClientContext } from '@tanstack/react-query';
import { Controller, useForm } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import z from 'zod';
import DatePicker from '@/components/date-picker.tsx';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import {
  Field,
  FieldError,
  FieldGroup,
  FieldLabel,
} from '@/components/ui/field.tsx';
import { ArithmeticInput } from '@/components/ui/arithmetic-input.tsx';
import { RecordChangedNotice } from '@/components/record-changed-notice.tsx';
import { mergeIntoForm, useRecordChanged } from '@/hooks/use-record-changed.ts';
import { findListedRow } from '@/util/listed-row.ts';
import { getAllSaleItems } from '@/services/sales.ts';
import { getAllPurchaseItems } from '@/services/purchases.ts';
import { useUnsavedGuard } from '@/hooks/use-unsaved-guard.ts';
import type { PurchasesListResult } from '@/models/purchases-list-result.ts';
import type { SalesListResult } from '@/models/sales-list-result.ts';

type PaymentData =
  | (PurchasesListResult & { type: 'purchase' })
  | (SalesListResult & { type: 'sale' });

type UpdatePaymentProps = {
  open: boolean;
  type: 'purchase' | 'sale';
  data?: PaymentData;
  /** May reject with the backend error; the dialog then stays open and shows its message. */
  onClose: (data?: { amount: number; payDueDate: Date }) => void | Promise<void>;
};

function UpdatePaymentDialog({
  open,
  type,
  data,
  onClose,
}: UpdatePaymentProps) {
  const { t } = useTranslation();
  const [saveError, setSaveError] = useState<string | null>(null);

  // The record read again after it changed, kept for the record the dialog was opened with (FR-006).
  const [reloaded, setReloaded] = useState<PaymentData>();
  const shown = reloaded && reloaded.id === data?.id ? reloaded : data;
  const currentRemainingCost = Number(shown?.remainingCost ?? 0);

  const formSchema = useMemo(
    () =>
      z.object({
        amount: z
          .number({ error: t('number.invalid') })
          .min(0.01, t('Paid can not be zero or less'))
          .max(currentRemainingCost + 0.005, t('New paid amount cannot exceed remaining cost')),
        payDueDate: z.date(),
      }),
    [t, currentRemainingCost],
  );

  const form = useForm<z.infer<typeof formSchema>>({
    resolver: zodResolver(formSchema),
    defaultValues: {
      amount: Number(data?.remainingCost ?? 0),
      payDueDate: data?.payDueDate,
    },
  });
  const openChange = useUnsavedGuard(form, () => onClose());

  // The pages pass a new object on every render, so only another record or other figures reset the form.
  const { id, remainingCost: owed, payDueDate: due } = data ?? {};
  useEffect(() => {
    setReloaded(undefined);
    form.reset({ amount: Number(owed ?? 0), payDueDate: due });
  }, [form, open, id, owed, due]);

  const queries = useContext(QueryClientContext);
  const record = useRecordChanged<PaymentData>({
    records: open && id ? [{ type: type === 'sale' ? 'Sale' : 'Purchase', id }] : null,
    load: async () => {
      if (!id) return undefined;
      const items = await (type === 'sale' ? getAllSaleItems(id) : getAllPurchaseItems(id));
      const row = await findListedRow<PaymentData>(queries, type === 'sale' ? 'sales' : 'purchases', id);
      // Deleted only if it is in no list and has no lines: a record may be saved without any.
      if (!row) return items.length === 0 ? null : undefined;
      return { ...row, type } as PaymentData;
    },
    apply: (fresh) => {
      setReloaded(fresh);
      return mergeIntoForm(form, { amount: Number(fresh.remainingCost), payDueDate: fresh.payDueDate });
    },
  });

  const onSubmit = async () => {
    setSaveError(null);
    // The merged values are checked again, as the refresh came after the first validation.
    if (!(await record.canSave()) || !(await form.trigger())) return;
    try {
      await onClose(form.getValues());
    } catch (error) {
      setSaveError(error instanceof Error ? error.message : String(error));
    }
  };

  if (shown) {
    const { totalCost, paidAmount, remainingCost } = shown;

    return (
      <Dialog open={open} onOpenChange={openChange}>
        <form onSubmit={form.handleSubmit(onSubmit)}>
          <DialogContent data-form-dialog>
            <DialogHeader>
              <DialogTitle>{t('Update Payment')}</DialogTitle>
            </DialogHeader>
            <p>{`${type === 'purchase' ? t('Provider') : t('Customer')}: ${shown.type === 'purchase' ? shown.providerName : shown.customerName}`}</p>
            <p>{`${t('Total')}: ${totalCost}`}</p>
            <p>{`${t('Current Paid')}: ${paidAmount}`}</p>
            <p>{`${t('Current Remaining')}: ${remainingCost}`}</p>
            <RecordChangedNotice notice={record.notice} />
            <FieldGroup>
              <Controller
                  name="amount"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Payment Amount')}</FieldLabel>
                    <ArithmeticInput
                      value={field.value}
                      onChange={field.onChange}
                      aria-invalid={fieldState.invalid}
                      autoComplete="off"
                    />
                    <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                      <FieldError errors={[fieldState.error]} />
                    </Activity>
                  </Field>
                )}
              />
              <Controller
                name="payDueDate"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Payment Due Date')}</FieldLabel>
                    <DatePicker
                      {...field}
                      onChange={(date) =>
                        field.onChange({ target: { value: date } })
                      }
                    ></DatePicker>
                  </Field>
                )}
              />
            </FieldGroup>
            {saveError && (
              <p role="alert" className="text-destructive text-sm">
                {saveError}
              </p>
            )}
            <DialogFooter>
              <Button className="w-full" onClick={form.handleSubmit(onSubmit)}>
                {t('Update Payment')}
              </Button>
            </DialogFooter>
          </DialogContent>
        </form>
      </Dialog>
    );
  }
}

export default UpdatePaymentDialog;
