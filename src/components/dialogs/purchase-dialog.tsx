import { zodResolver } from '@hookform/resolvers/zod';
import { QueryClientContext, useQuery } from '@tanstack/react-query';
import { Plus, X } from 'lucide-react';
import { Activity, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { Controller, useFieldArray, useForm } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import { toast } from 'sonner';
import z from 'zod';
import {
  Tabs,
  TabsList,
  TabsTrigger,
} from '@/components/animate-ui/components/animate/tabs.tsx';
import Combobox from '@/components/combobox.tsx';
import DatePicker from '@/components/date-picker.tsx';
import { ArithmeticInput } from '@/components/ui/arithmetic-input.tsx';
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
import { Input } from '@/components/ui/input.tsx';
import type {
  PurchaseEditData,
  PurchaseFormData,
} from '@/models/purchase-form.ts';
import { getAllProducts } from '@/services/products.ts';
import { getAllProviders } from '@/services/providers.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { RecordChangedNotice } from '@/components/record-changed-notice.tsx';
import { mergeIntoForm, useRecordChanged } from '@/hooks/use-record-changed.ts';
import { findListedRow } from '@/util/listed-row.ts';
import { toPurchaseEditData, type PurchaseEditSource } from '@/util/purchase-edit-data.ts';
import { getAllPurchaseItems } from '@/services/purchases.ts';
import { useUnsavedGuard } from '@/hooks/use-unsaved-guard.ts';

const nextTenYears = new Date();
nextTenYears.setFullYear(nextTenYears.getFullYear() + 10);

const buildDefaultValues = (
  providerStatus: 'exist' | 'add',
  initialData?: PurchaseEditData,
) => ({
  providerId:
    providerStatus === 'exist' ? (initialData?.providerId ?? '') : undefined,
  providerName: providerStatus === 'add' ? '' : undefined,
  providerPhone: providerStatus === 'add' ? '' : undefined,
  providerAddress: providerStatus === 'add' ? '' : undefined,
  products: initialData
    ? initialData.products.map((product) => ({
        status: 'exist' as const,
        id: product.id,
        name: '',
        isExpirable: product.isExpirable,
        quantity: product.quantity,
        unitPrice: product.unitPrice,
        productionDate: product.productionDate,
        expirationDate: product.expirationDate,
      }))
    : [
        {
          status: 'exist' as const,
          name: '',
          isExpirable: true,
          quantity: 0,
          unitPrice: 0,
          productionDate: undefined,
          expirationDate: undefined,
        },
      ],
  paidAmount: initialData?.paidAmount ?? 0,
  discount: initialData?.discount ?? 0,
  payDueDate: initialData?.payDueDate,
  date: initialData?.date ?? new Date(),
});

function PurchaseDialog({
  open,
  onClose,
  initialData,
  stockError,
  phoneError,
  paidError,
}: {
  open: boolean;
  onClose?: (purchase?: PurchaseFormData) => void;
  initialData?: PurchaseEditData;
  stockError?: { productId: string; available: number } | null;
  phoneError?: object | null;
  /** The backend's refusal of a paid amount above the total (FR-023) or below 0; its message is shown on the field. */
  paidError?: Error | null;
}) {
  const { t } = useTranslation();
  const currentUser = useCurrentUserStore((state) => state.currentUser);

  const [providerStatus, setProviderStatus] = useState<'exist' | 'add'>(
    'exist',
  );

  const { data: providers } = useQuery({
    queryKey: ['providers'],
    queryFn: () => getAllProviders(),
  });

  const { data: products } = useQuery({
    queryKey: ['products'],
    queryFn: () => getAllProducts(),
  });

  const formSchema = useMemo(
    () =>
      z
        .object({
          ...(providerStatus === 'exist'
            ? {
                providerId: z.string().min(1, t('Provider is required')),
              }
            : {
                providerName: z.string().min(1, t('Provider Name is required')),
                providerPhone: z.string(),
                providerAddress: z.string(),
              }),
          products: z.array(
            z
              .object({
                status: z.enum(['exist', 'add']),
                id: z.string().optional(),
                name: z.string().optional(),
                isExpirable: z.boolean(),
                productionDate: z.date().optional(),
                expirationDate: z.date().optional(),
                quantity: z.number({ error: t('number.invalid') }).min(1, t('Quantity must be at least 1')),
                unitPrice: z.number({ error: t('number.invalid') }).min(0, t('Unit Price must be positive')),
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
                  message: t(
                    'Expiration date can not be before production date',
                  ),
                  path: ['expirationDate'],
                },
              ),
          ),
          paidAmount: z.number({ error: t('number.invalid') }).min(0, t('Paid amount cannot be negative')),
          discount: z
            .number({ error: t('number.invalid') })
            .min(0, t('Discount cannot be negative'))
            .optional(),
          payDueDate: z.date().optional(),
          date: z.date(),
        })
        .refine((data) => !data.payDueDate || data.payDueDate >= data.date, {
          message: t('Payment due date cannot be before the transaction date'),
          path: ['payDueDate'],
        }),
    [t, providerStatus],
  );

  const form = useForm<z.infer<typeof formSchema>>({
    resolver: zodResolver(formSchema),
    defaultValues: buildDefaultValues(providerStatus, initialData),
  });

  const {
    fields: productFields,
    append: appendProduct,
    remove: removeProduct,
  } = useFieldArray({
    control: form.control,
    name: 'products',
  });

  // The purchase read again after it changed, kept for the purchase it was opened with (spec 011 FR-006).
  const [reloaded, setReloaded] = useState<{ of: PurchaseEditData; data: PurchaseEditData }>();
  const reloadedRef = useRef(reloaded);
  const latestData = useCallback(
    () =>
      initialData && reloadedRef.current?.of === initialData ? reloadedRef.current.data : initialData,
    [initialData],
  );
  const queries = useContext(QueryClientContext);
  const record = useRecordChanged<PurchaseEditData>({
    records: open && initialData ? [{ type: 'Purchase', id: initialData.id }] : null,
    load: async () => {
      if (!initialData) return undefined;
      const items = await getAllPurchaseItems(initialData.id);
      const row = await findListedRow<PurchaseEditSource>(queries, 'purchases', initialData.id);
      // Deleted only if it is in no list and has no lines: a record may be saved without any.
      if (!row) return items.length === 0 ? null : undefined;
      return toPurchaseEditData(row, items);
    },
    apply: (data) => {
      if (!initialData) return false;
      reloadedRef.current = { of: initialData, data };
      setReloaded(reloadedRef.current);
      return mergeIntoForm(form, buildDefaultValues(providerStatus, data));
    },
  });

  useEffect(() => {
    if (initialData) {
      setProviderStatus('exist');
    }
  }, [initialData]);

  useEffect(() => {
    if (providerStatus === 'add') {
      form.unregister('providerId');
    } else {
      form.unregister(['providerName', 'providerPhone', 'providerAddress']);
    }
    for (let idx = 0; idx < form.getValues().products.length; idx++) {
      if (form.getValues().products[idx].status === 'exist') {
        form.unregister(`products.${idx}.name`);
      } else {
        form.unregister(`products.${idx}.id`);
      }
    }
    form.reset(buildDefaultValues(providerStatus, latestData()));
  }, [providerStatus, form, initialData, latestData]);

  useEffect(() => {
    if (!stockError) return;
    const index = form
      .getValues('products')
      .findIndex((product) => product.id === stockError.productId);
    if (index === -1) {
      toast.error(
        `${t('Cannot reduce below already sold quantity')} (${t('Minimum')}: ${stockError.available})`,
      );
      return;
    }
    form.setError(`products.${index}.quantity`, {
      message: `${t('Cannot reduce below already sold quantity')} (${t('Minimum')}: ${stockError.available})`,
    });
    form.setFocus(`products.${index}.quantity`);
  }, [stockError, form, t]);

  useEffect(() => {
    if (!paidError) return;
    form.setError('paidAmount', {
      message: paidError.message,
    });
    form.setFocus('paidAmount');
  }, [paidError, form, t]);

  useEffect(() => {
    if (!phoneError) return;
    form.setError('providerPhone', {
      message: t('This phone number is already registered'),
    });
    form.setFocus('providerPhone');
  }, [phoneError, form, t]);

  const watchedProducts = form.watch('products');
  const watchedDiscount = form.watch('discount');
  const total = watchedProducts.reduce(
    (sum, p) => sum + (p.unitPrice || 0) * (p.quantity || 0),
    0,
  );
  const totalAfterDiscount = total - (watchedDiscount ?? 0);

  const onSubmit = async () => {
    if (onClose) {
      if (!currentUser) return;
      // The merged values are checked again, as the refresh came after the first validation.
      if (!(await record.canSave()) || !(await form.trigger())) return;
      const values = form.getValues();
      const result: PurchaseFormData = {
        ...values,
        userId: currentUser.id,
        discount: values.discount ?? 0,
        payDueDate: values.payDueDate ?? values.date,
        products: values.products.map((product) => ({
          ...product,
          ...(product.isExpirable
            ? {}
            : { productionDate: undefined, expirationDate: undefined }),
        })),
      };
      onClose(result);
    }
  };

  const openChange = useUnsavedGuard(form, () => onClose?.());

  const addProduct = () => {
    appendProduct({
      status: 'exist',
      name: '',
      isExpirable: true,
      quantity: 0,
      unitPrice: 0,
      productionDate: undefined,
      expirationDate: undefined,
    });
  };

  return (
    <Dialog open={open} onOpenChange={openChange}>
      <form onSubmit={form.handleSubmit(onSubmit)}>
        <DialogContent data-form-dialog className="grid max-h-[90vh] grid-rows-[auto_1fr_auto]">
          <DialogHeader>
            <DialogTitle>
              {initialData ? t('Edit Purchase') : t('Add Purchase')}
            </DialogTitle>
          </DialogHeader>
          <div className="overflow-y-auto pb-2">
            <Tabs
              className="mb-4"
              value={providerStatus}
              onValueChange={(value: string) =>
                setProviderStatus(value as 'exist' | 'add')
              }
            >
              <TabsList className="w-full">
                <TabsTrigger value="exist">{t('Exist provider')}</TabsTrigger>
                <TabsTrigger value="add">{t('New provider')}</TabsTrigger>
              </TabsList>
            </Tabs>
            <RecordChangedNotice notice={record.notice} />
            <FieldGroup>
              <Activity mode={providerStatus === 'add' ? 'visible' : 'hidden'}>
                <Controller
                  name="providerName"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Provider Name')}</FieldLabel>
                      <Input
                        {...field}
                        aria-invalid={fieldState.invalid}
                        autoComplete="off"
                      />
                      <Activity
                        mode={fieldState.invalid ? 'visible' : 'hidden'}
                      >
                        <FieldError errors={[fieldState.error]} />
                      </Activity>
                    </Field>
                  )}
                />
                <Controller
                  name="providerPhone"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Provider Phone')}</FieldLabel>
                      <Input
                        {...field}
                        type="tel"
                        aria-invalid={fieldState.invalid}
                        autoComplete="off"
                      />
                      <Activity
                        mode={fieldState.invalid ? 'visible' : 'hidden'}
                      >
                        <FieldError errors={[fieldState.error]} />
                      </Activity>
                    </Field>
                  )}
                />
                <Controller
                  name="providerAddress"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Provider Address')}</FieldLabel>
                      <Input
                        {...field}
                        aria-invalid={fieldState.invalid}
                        autoComplete="off"
                      />
                    </Field>
                  )}
                />
              </Activity>
              <Activity
                mode={providerStatus === 'exist' ? 'visible' : 'hidden'}
              >
                <Controller
                  name="providerId"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Choose Provider')}</FieldLabel>
                      <Combobox
                        {...field}
                        list={providers || []}
                        valueProp="id"
                        labelProp="name"
                      />
                      <Activity
                        mode={fieldState.invalid ? 'visible' : 'hidden'}
                      >
                        <FieldError errors={[fieldState.error]} />
                      </Activity>
                    </Field>
                  )}
                />
              </Activity>
              <div className="flex flex-col gap-2 mt-4">
                <div className="flex justify-between items-center">
                  <h6>{t('Products')}</h6>
                  <Button type="button" onClick={addProduct}>
                    <Plus size={30} />
                    {t('Add Product')}
                  </Button>
                </div>
                {productFields.map((product, index) => {
                  const productStatus =
                    form.watch(`products.${index}.status`) || 'exist';
                  const productExpirable =
                    form.watch(`products.${index}.isExpirable`) ?? true;
                  return (
                    <div key={product.id} className="p-3 border-2 rounded-md">
                      <div className="flex justify-between items-center mb-2">
                        <h6>
                          {t('Product')} {index + 1}
                        </h6>
                        <div>
                          <Activity
                            mode={
                              productFields.length === 1 ? 'hidden' : 'visible'
                            }
                          >
                            <Button
                              type="button"
                              variant="ghost"
                              onClick={() => removeProduct(index)}
                            >
                              <X />
                            </Button>
                          </Activity>
                        </div>
                      </div>
                      <Tabs
                        value={productStatus}
                        onValueChange={(value: string) => {
                          form.setValue(
                            `products.${index}.status`,
                            value as 'exist' | 'add',
                          );
                        }}
                      >
                        <TabsList className="w-full">
                          <TabsTrigger value="exist">
                            {t('Exist product')}
                          </TabsTrigger>
                          <TabsTrigger value="add">
                            {t('New product')}
                          </TabsTrigger>
                        </TabsList>
                        <Activity
                          mode={productStatus === 'add' ? 'visible' : 'hidden'}
                        >
                          <Controller
                            name={`products.${index}.name` as const}
                            control={form.control}
                            render={({ field, fieldState }) => (
                              <Field data-invalid={fieldState.invalid}>
                                <FieldLabel>{t('Product Name')}</FieldLabel>
                                <Input
                                  {...field}
                                  aria-invalid={fieldState.invalid}
                                  autoComplete="off"
                                />
                                <Activity
                                  mode={
                                    fieldState.invalid ? 'visible' : 'hidden'
                                  }
                                >
                                  <FieldError errors={[fieldState.error]} />
                                </Activity>
                              </Field>
                            )}
                          />
                        </Activity>
                        <Activity
                          mode={
                            productStatus === 'exist' ? 'visible' : 'hidden'
                          }
                        >
                          <Controller
                            name={`products.${index}.id` as const}
                            control={form.control}
                            render={({ field, fieldState }) => (
                              <Field data-invalid={fieldState.invalid}>
                                <FieldLabel>{t('Choose Product')}</FieldLabel>
                                <Combobox
                                  {...field}
                                  list={products || []}
                                  valueProp="id"
                                  labelProp="name"
                                  onChange={(value) => {
                                    field.onChange(value);
                                    const selected = products?.find(
                                      (item) => item.id === (value as string),
                                    );
                                    if (selected) {
                                      form.setValue(
                                        `products.${index}.isExpirable`,
                                        selected.isExpirable,
                                      );
                                    }
                                  }}
                                />
                                <Activity
                                  mode={
                                    fieldState.invalid ? 'visible' : 'hidden'
                                  }
                                >
                                  <FieldError errors={[fieldState.error]} />
                                </Activity>
                              </Field>
                            )}
                          />
                        </Activity>
                        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                          <Controller
                            name={`products.${index}.quantity` as const}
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
                                <Activity
                                  mode={
                                    fieldState.invalid ? 'visible' : 'hidden'
                                  }
                                >
                                  <FieldError errors={[fieldState.error]} />
                                </Activity>
                              </Field>
                            )}
                          />
                          <Controller
                            name={`products.${index}.unitPrice` as const}
                            control={form.control}
                            render={({ field, fieldState }) => (
                              <Field data-invalid={fieldState.invalid}>
                                <FieldLabel>{t('Unit Cost')}</FieldLabel>
                                <ArithmeticInput
                                  value={field.value}
                                  onChange={field.onChange}
                                  onBlur={field.onBlur}
                                  name={field.name}
                                  ref={field.ref}
                                  aria-invalid={fieldState.invalid}
                                  autoComplete="off"
                                />
                                <Activity
                                  mode={
                                    fieldState.invalid ? 'visible' : 'hidden'
                                  }
                                >
                                  <FieldError errors={[fieldState.error]} />
                                </Activity>
                              </Field>
                            )}
                          />
                        </div>
                        <Controller
                          name={`products.${index}.isExpirable` as const}
                          control={form.control}
                          render={({ field }) => (
                            <Field orientation="horizontal">
                              <Checkbox
                                id={`isExpirable-${index}`}
                                checked={field.value}
                                onCheckedChange={(checked) =>
                                  field.onChange(checked === true)
                                }
                              />
                              <FieldLabel htmlFor={`isExpirable-${index}`}>
                                {t('Expirable')}
                              </FieldLabel>
                            </Field>
                          )}
                        />
                        <Activity
                          mode={productExpirable ? 'visible' : 'hidden'}
                        >
                          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                            <Controller
                              name={`products.${index}.productionDate` as const}
                              control={form.control}
                              render={({ field, fieldState }) => (
                                <Field data-invalid={fieldState.invalid}>
                                  <FieldLabel>
                                    {t('Production Date')}
                                  </FieldLabel>
                                  <DatePicker
                                    {...field}
                                    dismissable
                                    onChange={(date) =>
                                      field.onChange({
                                        target: { value: date },
                                      })
                                    }
                                  ></DatePicker>
                                  <Activity
                                    mode={
                                      fieldState.invalid ? 'visible' : 'hidden'
                                    }
                                  >
                                    <FieldError errors={[fieldState.error]} />
                                  </Activity>
                                </Field>
                              )}
                            />
                            <Controller
                              name={`products.${index}.expirationDate` as const}
                              control={form.control}
                              render={({ field, fieldState }) => (
                                <Field data-invalid={fieldState.invalid}>
                                  <FieldLabel>
                                    {t('Expiration Date')}
                                  </FieldLabel>
                                  <DatePicker
                                    {...field}
                                    dismissable
                                    onChange={(date) =>
                                      field.onChange({
                                        target: { value: date },
                                      })
                                    }
                                    aria-invalid={fieldState.invalid}
                                    maxDate={nextTenYears}
                                  ></DatePicker>
                                  <Activity
                                    mode={
                                      fieldState.invalid ? 'visible' : 'hidden'
                                    }
                                  >
                                    <FieldError errors={[fieldState.error]} />
                                  </Activity>
                                </Field>
                              )}
                            />
                          </div>
                        </Activity>
                      </Tabs>
                    </div>
                  );
                })}
                <Button type="button" className="w-full" onClick={addProduct}>
                  <Plus size={16} />
                  {t('Add Product')}
                </Button>
                <div className="flex justify-between items-center text-sm font-medium px-3 py-2 border-2 rounded-md">
                  <span>{t('Total')}</span>
                  <span>{total.toFixed(2)}</span>
                </div>
                <Controller
                  name="discount"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Discount')}</FieldLabel>
                      <ArithmeticInput
                        value={field.value ?? 0}
                        onChange={field.onChange}
                        aria-invalid={fieldState.invalid}
                        autoComplete="off"
                      />
                      <Activity
                        mode={fieldState.invalid ? 'visible' : 'hidden'}
                      >
                        <FieldError errors={[fieldState.error]} />
                      </Activity>
                    </Field>
                  )}
                />
                <div className="flex justify-between items-center text-sm font-medium px-3 py-2 border-2 rounded-md">
                  <span>{t('Total After Discount')}</span>
                  <span>{totalAfterDiscount.toFixed(2)}</span>
                </div>
                <Controller
                  name="paidAmount"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Paid Amount')}</FieldLabel>
                      <ArithmeticInput
                        value={field.value}
                        onChange={field.onChange}
                        aria-invalid={fieldState.invalid}
                        autoComplete="off"
                      />
                      <Activity
                        mode={fieldState.invalid ? 'visible' : 'hidden'}
                      >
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
                        dismissable
                        onChange={(date) =>
                          field.onChange({ target: { value: date } })
                        }
                        aria-invalid={fieldState.invalid}
                      ></DatePicker>
                      <Activity
                        mode={fieldState.invalid ? 'visible' : 'hidden'}
                      >
                        <FieldError errors={[fieldState.error]} />
                      </Activity>
                    </Field>
                  )}
                />
                <Controller
                  name="date"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Purchase Date')}</FieldLabel>
                      <DatePicker
                        {...field}
                        onChange={(date) =>
                          field.onChange({ target: { value: date } })
                        }
                        aria-invalid={fieldState.invalid}
                      ></DatePicker>
                      <Activity
                        mode={fieldState.invalid ? 'visible' : 'hidden'}
                      >
                        <FieldError errors={[fieldState.error]} />
                      </Activity>
                    </Field>
                  )}
                />
              </div>
            </FieldGroup>
          </div>
          <DialogFooter>
            <DialogClose asChild>
              <Button type="button" variant="outline" className="bg">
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

export default PurchaseDialog;
