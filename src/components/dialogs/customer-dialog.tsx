import { zodResolver } from '@hookform/resolvers/zod';
import { Activity, useEffect, useMemo } from 'react';
import { Controller, useForm } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import z from 'zod';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogClose,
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
import { Input } from '@/components/ui/input.tsx';
import { useConfirm } from '@/context/confirm-context.tsx';
import { RecordChangedNotice } from '@/components/record-changed-notice.tsx';
import { mergeIntoForm, useRecordChanged } from '@/hooks/use-record-changed.ts';
import { backend } from '@/lib/backend.ts';
import { unwrap } from '@/lib/ipc.ts';
import { useUnsavedGuard } from '@/hooks/use-unsaved-guard.ts';
import type { Customer } from '../../../generated/prisma/browser.ts';

const toValues = (customer?: Partial<Customer>) => ({
    id: customer ? customer.id : undefined,
    firstname: customer ? customer.firstname : '',
    lastname: customer ? customer.lastname : '',
    phone: customer?.phone ?? '',
    address: customer ? (customer.address ?? '') : '',
  });

function CustomerDialog({
  customer,
  open,
  onClose,
  phoneError,
}: {
  customer?: Partial<Customer>;
  open: boolean;
  onClose?: (customer?: Partial<Customer>) => void;
  phoneError?: object | null;
}) {
  const { t } = useTranslation();
  const { confirm } = useConfirm();

  const formSchema = useMemo(
    () =>
      z.object({
        id: z.string().optional(),
        firstname: z.string().min(1, t('First name is required')),
        lastname: z.string().min(1, t('Last name is required')),
        phone: z.string(),
        address: z.string(),
      }),
    [t],
  );

  const form = useForm<z.infer<typeof formSchema>>({
    resolver: zodResolver(formSchema),
    defaultValues: {
      id: undefined,
      firstname: '',
      lastname: '',
      phone: '',
      address: '',
    },
  });

  useEffect(() => {
    form.reset(toValues(customer));
  }, [form, customer]);

  const record = useRecordChanged<Customer | null>({
    records: open && customer?.id ? [{ type: 'Customer', id: customer.id }] : null,
    load: () => backend.getCustomerById(customer?.id ?? '').then(unwrap) as Promise<Customer | null>,
    apply: (fresh) => fresh !== null && mergeIntoForm(form, toValues(fresh)),
  });

  useEffect(() => {
    if (!phoneError) return;
    form.setError('phone', {
      message: t('This phone number is already registered'),
    });
    form.setFocus('phone');
  }, [phoneError, form, t]);

  const onSubmit = async () => {
    if (onClose) {
      if (customer) {
        const editConfirm = await confirm(
          t('Are you sure to edit this record?'),
        );
        // Asked after that confirmation, so a change that arrived meanwhile is not saved over.
        if (editConfirm && (await record.canSave()) && (await form.trigger())) {
          onClose({
            ...form.getValues(),
            id: customer.id,
          } as Partial<Customer>);
        }
      } else {
        onClose(form.getValues() as Partial<Customer>);
      }
    }
  };

  const openChange = useUnsavedGuard(form, () => onClose?.());

  return (
    <Dialog open={open} onOpenChange={openChange}>
      <form onSubmit={form.handleSubmit(onSubmit)}>
        <DialogContent data-form-dialog>
          <DialogHeader>
            <DialogTitle>
              {customer ? t('Edit Customer') : t('Add Customer')}
            </DialogTitle>
          </DialogHeader>
          <RecordChangedNotice notice={record.notice} />
          <FieldGroup>
            <div className="flex items-center gap-4">
              <Controller
                name="firstname"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('First Name')}</FieldLabel>
                    <Input
                      {...field}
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
                name="lastname"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Last Name')}</FieldLabel>
                    <Input
                      {...field}
                      aria-invalid={fieldState.invalid}
                      autoComplete="off"
                    />
                    <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                      <FieldError errors={[fieldState.error]} />
                    </Activity>
                  </Field>
                )}
              />
            </div>
            <Controller
              name="phone"
              control={form.control}
              render={({ field, fieldState }) => (
                <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Phone')}</FieldLabel>
                  <Input
                    {...field}
                    type="tel"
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
              name="address"
              control={form.control}
              render={({ field, fieldState }) => (
                <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Address')}</FieldLabel>
                  <Input
                    {...field}
                    aria-invalid={fieldState.invalid}
                    autoComplete="off"
                  />
                </Field>
              )}
            />
          </FieldGroup>
          <DialogFooter>
            <DialogClose asChild>
              <Button variant="outline" className="bg">
                {t('Cancel')}
              </Button>
            </DialogClose>
            <Button onClick={() => form.handleSubmit(onSubmit)()}>
              {t('Save')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </form>
    </Dialog>
  );
}
export default CustomerDialog;
