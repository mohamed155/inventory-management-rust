import { zodResolver } from '@hookform/resolvers/zod';
import { useQuery } from '@tanstack/react-query';
import { Activity, useEffect, useMemo, useRef, useState } from 'react';
import { Controller, useForm } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import z from 'zod';
import {
  Tabs,
  TabsList,
  TabsTrigger,
} from '@/components/animate-ui/components/animate/tabs.tsx';
import Combobox from '@/components/combobox.tsx';
import DatePicker from '@/components/date-picker.tsx';
import { Button } from '@/components/ui/button.tsx';
import { Checkbox } from '@/components/ui/checkbox.tsx';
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
import { ArithmeticInput } from '@/components/ui/arithmetic-input.tsx';
import { ReviewMark } from '@/components/conflicts/review-mark.tsx';
import { RecordChangedNotice } from '@/components/record-changed-notice.tsx';
import { mergeIntoForm, useRecordChanged } from '@/hooks/use-record-changed.ts';
import { useUnsavedGuard } from '@/hooks/use-unsaved-guard.ts';
import { Input } from '@/components/ui/input.tsx';
import { useConfirm } from '@/context/confirm-context.tsx';
import { getAllProductBatches, getAllProducts } from '@/services/products.ts';
import type {
  Product,
  ProductBatch,
} from '../../../generated/prisma/browser.ts';

const nextTenYears = new Date();
nextTenYears.setFullYear(nextTenYears.getFullYear() + 10);

const toValues = (status: 'new' | 'add', product?: Partial<Product & ProductBatch>) => ({
  productId: product ? product.productId : status === 'add' ? '' : undefined,
  name: product ? product.name : status === 'new' ? '' : undefined,
  description: product ? product.description || undefined : status === 'new' ? '' : undefined,
  unitPrice: product ? (product.unitPrice ?? 0) : 0,
  quantity: product ? product.quantity : 0,
  isExpirable: product ? (product.isExpirable ?? true) : true,
  productionDate: product ? (product.productionDate ?? undefined) : undefined,
  expirationDate: product ? (product.expirationDate ?? undefined) : undefined,
  note: '',
});

function InventoryDialog({
  product,
  open,
  onClose,
}: {
  product?: Partial<Product & ProductBatch>;
  open: boolean;
  onClose?: (
    product?: Partial<Product & ProductBatch> & { note?: string | null },
  ) => void;
}) {
  const { t } = useTranslation();
  const { confirm } = useConfirm();

  const [status, setStatus] = useState<'new' | 'add'>('new');

  const { data } = useQuery({
    queryKey: ['products'],
    queryFn: () => getAllProducts(),
  });

  const formSchema = useMemo(
    () =>
      z
        .object({
          ...(status === 'new' || product
            ? {
                name: z.string().min(1, t('Product name is required')),
                description: z.string(),
              }
            : {
                productId: z.string().min(1, t('Product is required')),
              }),
          unitPrice: z.number({ error: t('number.invalid') }).min(0, t('Unit Price must be positive')),
          quantity: z.number({ error: t('number.invalid') }).min(1, t('Quantity can not be zero or less')),
          isExpirable: z.boolean(),
          productionDate: z.date().optional(),
          expirationDate: z.date().optional(),
          note: z
            .string()
            .max(500, t('Note must be 500 characters or fewer'))
            .optional(),
        })
        .refine((data) => !data.isExpirable || !!data.productionDate, {
          message: t('Production Date is required'),
          path: ['productionDate'],
        })
        .refine((data) => !data.isExpirable || !!data.expirationDate, {
          message: t('Expiration Date is required'),
          path: ['expirationDate'],
        })
        .refine(
          (data) =>
            !data.isExpirable ||
            !data.expirationDate ||
            !data.productionDate ||
            data.expirationDate > data.productionDate,
          {
            message: t('Expiration date can not be before production date'),
            path: ['expirationDate'],
          },
        ),
    [t, status, product],
  );

  const form = useForm<z.infer<typeof formSchema>>({
    resolver: zodResolver(formSchema),
    defaultValues: {
      productId: !product && status === 'add' ? '' : undefined,
      name: status === 'new' ? '' : undefined,
      description: status === 'new' ? '' : undefined,
      unitPrice: 0,
      quantity: 0,
      isExpirable: true,
      productionDate: undefined,
      expirationDate: undefined,
      note: '',
    },
  });

  useEffect(() => {
    if (status === 'new') {
      form.unregister('productId');
    } else {
      form.unregister(['name', 'description']);
    }
    form.reset(toValues(status, product));
  }, [status, form, product]);

  const record = useRecordChanged<Partial<Product & ProductBatch>>({
    records:
      open && product?.id
        ? [
            { type: 'ProductBatch', id: product.id },
            { type: 'Product', id: product.productId ?? '' },
          ]
        : null,
    load: async () => {
      const batches = await getAllProductBatches();
      const batch = batches.find((one) => one.id === product?.id) as
        | (ProductBatch & { product: Product })
        | undefined;
      if (!batch) return null;
      const { name, description, unitPrice, isExpirable } = batch.product;
      return { ...batch, name, description, unitPrice, isExpirable };
    },
    apply: (fresh) => mergeIntoForm(form, toValues(status, fresh)),
  });

  const isExpirable = form.watch('isExpirable');
  // The note is asked for only when an existing batch's quantity is changed (story 1, AC6).
  const quantity = form.watch('quantity');
  const quantityChanged = !!product && quantity !== form.formState.defaultValues?.quantity;

  const onSubmit = async () => {
    if (!onClose) return;
    if (product) {
      if (!(await confirm(t('Are you sure to edit this record?')))) return;
      // Asked after that confirmation, so a change that arrived meanwhile is not saved over.
      if (!(await record.canSave()) || !(await form.trigger())) return;
    }
    // Read last, after everything that could wait for a refresh.
    const values = form.getValues();
    const payload = {
      ...values,
      ...(values.isExpirable
        ? {}
        : { productionDate: undefined, expirationDate: undefined }),
    };
    onClose(
      (product
        ? { ...payload, productId: product.productId, id: product.id }
        : payload) as Partial<Product & ProductBatch>,
    );
  };

  // Set while a review mark waits for the close: its page opens only if the form does close.
  const leaveRef = useRef<(() => void) | null>(null);
  const guardedClose = useUnsavedGuard(form, () => {
    onClose?.();
    leaveRef.current?.();
    leaveRef.current = null;
  });
  const openChange = (next: boolean) => {
    leaveRef.current = null;
    guardedClose(next);
  };
  const leaveFor = (go: () => void) => {
    leaveRef.current = go;
    guardedClose(false);
  };

  return (
    <Dialog open={open} onOpenChange={openChange}>
      <form onSubmit={form.handleSubmit(onSubmit)}>
        <DialogContent data-form-dialog>
          <DialogHeader>
            <DialogTitle>
              {product ? t('Edit Product') : t('Add Product')}
            </DialogTitle>
            {product?.id && (
              <ReviewMark
                records={[
                  { type: 'ProductBatch', id: product.id },
                  { type: 'Product', id: product.productId },
                ]}
                onOpen={leaveFor}
                className="self-start"
              />
            )}
          </DialogHeader>
          <Activity mode={!product ? 'visible' : 'hidden'}>
            <Tabs
              value={status}
              onValueChange={(value: string) =>
                setStatus(value as 'new' | 'add')
              }
            >
              <TabsList className="w-full">
                <TabsTrigger value="new">{t('New Product')}</TabsTrigger>
                <TabsTrigger value="add">{t('Add Quantity')}</TabsTrigger>
              </TabsList>
            </Tabs>
          </Activity>
          <RecordChangedNotice notice={record.notice} />
          <FieldGroup>
            <Activity mode={status === 'new' ? 'visible' : 'hidden'}>
              <Controller
                name="name"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Product name')}</FieldLabel>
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
                name="description"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Description')}</FieldLabel>
                    <Input
                      {...field}
                      aria-invalid={fieldState.invalid}
                      autoComplete="off"
                    />
                  </Field>
                )}
              />
            </Activity>
            <Activity mode={status === 'add' ? 'visible' : 'hidden'}>
              <Controller
                name="productId"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Choose Product')}</FieldLabel>
                    <Combobox
                      {...field}
                      list={data || []}
                      valueProp="id"
                      labelProp="name"
                      onChange={(value) => {
                        field.onChange(value);
                        const selected = data?.find(
                          (p) => p.id === (value as string),
                        );
                        if (selected) {
                          form.setValue('isExpirable', selected.isExpirable);
                        }
                      }}
                    />
                    <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                      <FieldError errors={[fieldState.error]} />
                    </Activity>
                  </Field>
                )}
              />
            </Activity>
            <Controller
              name="unitPrice"
              control={form.control}
              render={({ field, fieldState }) => (
                <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Unit Price')}</FieldLabel>
                  <ArithmeticInput
                    value={field.value}
                    onChange={field.onChange}
                    onBlur={field.onBlur}
                    name={field.name}
                    ref={field.ref}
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
              name="quantity"
              control={form.control}
              render={({ field, fieldState }) => (
                <Field data-invalid={fieldState.invalid}>
                  <FieldLabel>{t('Quantity')}</FieldLabel>
                  <ArithmeticInput
                    value={field.value}
                    onChange={field.onChange}
                    onBlur={field.onBlur}
                    name={field.name}
                    ref={field.ref}
                    aria-invalid={fieldState.invalid}
                    autoComplete="off"
                  />
                  <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                    <FieldError errors={[fieldState.error]} />
                  </Activity>
                </Field>
              )}
            />
            {quantityChanged && (
              <Controller
                name="note"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Correction note (optional)')}</FieldLabel>
                    <Input
                      {...field}
                      value={field.value ?? ''}
                      aria-invalid={fieldState.invalid}
                      autoComplete="off"
                    />
                    <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                      <FieldError errors={[fieldState.error]} />
                    </Activity>
                  </Field>
                )}
              />
            )}
            <Controller
              name="isExpirable"
              control={form.control}
              render={({ field }) => (
                <Field orientation="horizontal">
                  <Checkbox
                    id="isExpirable"
                    checked={field.value}
                    onCheckedChange={(checked) => field.onChange(checked === true)}
                  />
                  <FieldLabel htmlFor="isExpirable">{t('Expirable')}</FieldLabel>
                </Field>
              )}
            />
            <Activity mode={isExpirable ? 'visible' : 'hidden'}>
              <Controller
                name="productionDate"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Production Date')}</FieldLabel>
                    <DatePicker
                      {...field}
                      dismissable
                      onChange={(date) =>
                        field.onChange({ target: { value: date } })
                      }
                    ></DatePicker>
                    <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                      <FieldError errors={[fieldState.error]} />
                    </Activity>
                  </Field>
                )}
              />
              <Controller
                name="expirationDate"
                control={form.control}
                render={({ field, fieldState }) => (
                  <Field data-invalid={fieldState.invalid}>
                    <FieldLabel>{t('Expiration Date')}</FieldLabel>
                    <DatePicker
                      {...field}
                      dismissable
                      onChange={(date) =>
                        field.onChange({ target: { value: date } })
                      }
                      aria-invalid={fieldState.invalid}
                      maxDate={nextTenYears}
                    ></DatePicker>
                    <Activity mode={fieldState.invalid ? 'visible' : 'hidden'}>
                      <FieldError errors={[fieldState.error]} />
                    </Activity>
                  </Field>
                )}
              />
            </Activity>
          </FieldGroup>
          <DialogFooter>
            <DialogClose asChild>
              <Button variant="outline" className="bg">
                {t('Cancel')}
              </Button>
            </DialogClose>
            <Button onClick={form.handleSubmit(onSubmit)}>{t('Save')}</Button>
          </DialogFooter>
        </DialogContent>
      </form>
    </Dialog>
  );
}
export default InventoryDialog;
