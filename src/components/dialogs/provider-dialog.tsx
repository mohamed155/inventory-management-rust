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
import type { Provider } from '../../../generated/prisma/browser.ts';

const toValues = (provider?: Partial<Provider>) => ({
    id: provider ? provider.id : undefined,
    name: provider ? provider.name : '',
    phone: provider?.phone ?? '',
    address: provider ? (provider.address ?? '') : '',
  });

function ProviderDialog({
  provider,
  open,
  onClose,
  phoneError,
}: {
  provider?: Partial<Provider>;
  open: boolean;
  onClose?: (provider?: Partial<Provider>) => void;
  phoneError?: object | null;
}) {
  const { t } = useTranslation();
  const { confirm } = useConfirm();

  const formSchema = useMemo(
    () =>
      z.object({
        id: z.string().optional(),
        name: z.string().min(1, t('Name is required')),
        phone: z.string(),
        address: z.string(),
      }),
    [t],
  );

  const form = useForm<z.infer<typeof formSchema>>({
    resolver: zodResolver(formSchema),
    defaultValues: {
      id: undefined,
      name: '',
      phone: '',
      address: '',
    },
  });

  useEffect(() => {
    form.reset(toValues(provider));
  }, [form, provider]);

  const record = useRecordChanged<Provider | null>({
    records: open && provider?.id ? [{ type: 'Provider', id: provider.id }] : null,
    load: () => backend.getProviderById(provider?.id ?? '').then(unwrap) as Promise<Provider | null>,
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
      if (provider) {
        const editConfirm = await confirm(
          t('Are you sure to edit this record?'),
        );
        // Asked after that confirmation, so a change that arrived meanwhile is not saved over.
        if (editConfirm && (await record.canSave()) && (await form.trigger())) {
          onClose({
            ...form.getValues(),
            id: provider.id,
          } as Partial<Provider>);
        }
      } else {
        onClose(form.getValues() as Partial<Provider>);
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
              {provider ? t('Edit Provider') : t('Add Provider')}
            </DialogTitle>
          </DialogHeader>
          <RecordChangedNotice notice={record.notice} />
          <FieldGroup>
            <Controller
              name="name"
              control={form.control}
              render={({ field, fieldState }) => (
                <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Name')}</FieldLabel>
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

export default ProviderDialog;
