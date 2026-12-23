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
import type { SaleEditData, SaleFormData } from '@/models/sales-form.ts';
import { getAllCustomers } from '@/services/customers.ts';
import { getAllProductBatches, getAllProducts } from '@/services/products.ts';
import { getExpiredUnitsToBeSold } from '@/util/expired-stock.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { RecordChangedNotice } from '@/components/record-changed-notice.tsx';
import { mergeIntoForm, useRecordChanged } from '@/hooks/use-record-changed.ts';
import { findListedRow } from '@/util/listed-row.ts';
import { toSaleEditData, type SaleEditSource } from '@/util/sale-edit-data.ts';
import { getAllSaleItems } from '@/services/sales.ts';
import { useUnsavedGuard } from '@/hooks/use-unsaved-guard.ts';

const buildDefaultValues = (
  customerStatus: 'exist' | 'add',
  initialData?: SaleEditData,
) => ({
  customerId:
    customerStatus === 'exist' ? (initialData?.customerId ?? '') : undefined,
  customerFirstname: customerStatus === 'add' ? '' : undefined,
  customerLastname: customerStatus === 'add' ? '' : undefined,
  customerPhone: customerStatus === 'add' ? '' : undefined,
  customerAddress: customerStatus === 'add' ? '' : undefined,
  products: initialData
    ? initialData.products.map((product) => ({
        id: product.id,
        quantity: product.quantity,
        unitPrice: product.unitPrice,
      }))
    : [{ id: '', quantity: 1, unitPrice: 0 }],
  paidAmount: initialData?.paidAmount ?? 0,
  discount: initialData?.discount ?? 0,
  payDueDate: initialData?.payDueDate,
  date: initialData?.date ?? new Date(),
});

function SaleDialog({
  open,
  onClose,
  stockError,
  phoneError,
  paidError,
  initialData,
}: {
  open: boolean;
  onClose?: (sale?: SaleFormData) => void;
  stockError?: { productId: string; available: number } | null;
  phoneError?: object | null;
  /** The backend's refusal of a paid amount above the total (FR-023) or below 0; its message is shown on the field. */
  paidError?: Error | null;
  initialData?: SaleEditData;
}) {
  const { t } = useTranslation();
  const currentUser = useCurrentUserStore((state) => state.currentUser);

  const [customerStatus, setCustomerStatus] = useState<'exist' | 'add'>(
    'exist',
  );

  const { data: customers } = useQuery({
    queryKey: ['customers'],
    queryFn: () =>
      getAllCustomers().then((customers) =>
        customers.map((c) => ({ ...c, name: `${c.firstname} ${c.lastname}` })),
      ),
  });

  const { data: products } = useQuery({
    queryKey: ['products'],
    queryFn: () => getAllProducts(),
  });

  const { data: productBatches } = useQuery({
    queryKey: ['productBatches'],
    queryFn: () => getAllProductBatches(),
  });

  // The sale read again after it changed, kept for the sale it was opened with (spec 011 FR-006).
  const [reloaded, setReloaded] = useState<{ of: SaleEditData; data: SaleEditData }>();
  const reloadedRef = useRef(reloaded);
  const latestData = useCallback(
    () =>
      initialData && reloadedRef.current?.of === initialData ? reloadedRef.current.data : initialData,
    [initialData],
  );
  const queries = useContext(QueryClientContext);
  const held = reloaded && reloaded.of === initialData ? reloaded.data : initialData;

  const editQuantities = useMemo(() => {
    const quantities = new Map<string, number>();
    for (const product of held?.products ?? []) {
      quantities.set(
        product.id,
        (quantities.get(product.id) ?? 0) + product.quantity,
      );
    }
    return quantities;
  }, [held]);

  const getProductStock = useCallback(
    (productId: string) => {
      const batches =
        productBatches?.filter((b) => b.productId === productId) || [];
      const current = batches.reduce(
        (sum: number, b) => sum + (b.quantity || 0),
        0,
      );
      return current + (editQuantities.get(productId) ?? 0);
    },
    [productBatches, editQuantities],
  );

  const formSchema = useMemo(
    () =>
      z
        .object({
          ...(customerStatus === 'exist'
            ? {
                customerId: z.string().min(1, t('Customer is required')),
              }
            : {
                customerFirstname: z
                  .string()
                  .min(1, t('Customer First Name is required')),
                customerLastname: z
                  .string()
                  .min(1, t('Customer Last Name is required')),
                customerPhone: z.string(),
                customerAddress: z.string(),
              }),
          products: z.array(
            z.object({
              id: z.string().min(1, t('Product is required')),
              quantity: z.number({ error: t('number.invalid') }).min(1, t('Quantity must be at least 1')),
              unitPrice: z.number({ error: t('number.invalid') }).min(0, t('Unit Price must be positive')),
            }),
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
        })
        .superRefine((data, ctx) => {
          data.products.forEach((product, index) => {
            if (!product.id) return;
            const stock = getProductStock(product.id);
            if (product.quantity > stock) {
              ctx.addIssue({
                code: z.ZodIssueCode.custom,
                message: `${t('Insufficient stock')} (${t('Available Stock')}: ${stock})`,
                path: ['products', index, 'quantity'],
              });
            }
          });
        }),
    [t, customerStatus, getProductStock],
  );

  const form = useForm<z.infer<typeof formSchema>>({
    resolver: zodResolver(formSchema),
    defaultValues: buildDefaultValues(customerStatus, initialData),
  });

  const {
    fields: productFields,
    append: appendProduct,
    remove: removeProduct,
  } = useFieldArray({
    control: form.control,
    name: 'products',
  });

  const record = useRecordChanged<SaleEditData>({
    records: open && initialData ? [{ type: 'Sale', id: initialData.id }] : null,
    load: async () => {
      if (!initialData) return undefined;
      const items = await getAllSaleItems(initialData.id);
      const row = await findListedRow<SaleEditSource>(queries, 'sales', initialData.id);
      // Deleted only if it is in no list and has no lines: a record may be saved without any.
      if (!row) return items.length === 0 ? null : undefined;
      return toSaleEditData(row, items);
    },
    apply: (data) => {
      if (!initialData) return false;
      reloadedRef.current = { of: initialData, data };
      setReloaded(reloadedRef.current);
      return mergeIntoForm(form, buildDefaultValues(customerStatus, data));
    },
  });

  useEffect(() => {
    if (initialData) {
      setCustomerStatus('exist');
    }
  }, [initialData]);

  useEffect(() => {
    if (!stockError) return;
    const index = form
      .getValues('products')
      .findIndex((product) => product.id === stockError.productId);
    if (index === -1) {
      toast.error(
        `${t('Insufficient stock')} (${t('Available Stock')}: ${stockError.available})`,
      );
      return;
    }
    form.setError(`products.${index}.quantity`, {
      message: `${t('Insufficient stock')} (${t('Available Stock')}: ${stockError.available})`,
    });
    form.setFocus(`products.${index}.quantity`);
  }, [stockError, form, t]);

  useEffect(() => {
    if (!phoneError) return;
    form.setError('customerPhone', {
      message: t('This phone number is already registered'),
    });
    form.setFocus('customerPhone');
  }, [phoneError, form, t]);

  useEffect(() => {
    if (!paidError) return;
    form.setError('paidAmount', {
      message: paidError.message,
    });
    form.setFocus('paidAmount');
  }, [paidError, form, t]);

  useEffect(() => {
    if (customerStatus === 'add') {
      form.unregister('customerId');
    } else {
      form.unregister([
        'customerFirstname',
        'customerLastname',
        'customerPhone',
        'customerAddress',
      ]);
    }
    form.reset(buildDefaultValues(customerStatus, latestData()));
  }, [customerStatus, form, initialData, latestData]);

  const watchedProducts = form.watch('products');
  const expiredUnits = getExpiredUnitsToBeSold(
    watchedProducts.map(({ id, quantity }) => ({ id, quantity })),
    productBatches ?? [],
    held?.held ?? [],
  );
  const watchedDiscount = form.watch('discount');
  const subtotal = watchedProducts.reduce(
    (sum, p) => sum + (p.unitPrice || 0) * (p.quantity || 0),
    0,
  );
  const totalAfterDiscount = subtotal - (watchedDiscount ?? 0);

  const onSubmit = async () => {
    if (onClose) {
      if (!currentUser) return;
      // The merged values are checked again, as the refresh came after the first validation.
      if (!(await record.canSave()) || !(await form.trigger())) return;
      const values = form.getValues();
      const totalCost =
        values.products.reduce((sum, p) => sum + p.unitPrice * p.quantity, 0) -
        (values.discount ?? 0);
      // Half a cent of tolerance: float totals such as 3 x 0.7 fall just under 2.1.
      if (values.paidAmount > totalCost + 0.005) {
        form.setError('paidAmount', {
          message: t('Paid amount cannot exceed total'),
        });
        return;
      }
      const result: SaleFormData = {
        ...values,
        userId: currentUser.id,
        payDueDate: values.payDueDate ?? values.date,
      };
      onClose(result);
    }
  };

  const openChange = useUnsavedGuard(form, () => onClose?.());

  const addProduct = () => {
    appendProduct({
      id: '',
      quantity: 1,
      unitPrice: 0,
    });
  };

  const availableProducts = useMemo(
    () => (products || []).filter((product) => getProductStock(product.id) > 0),
    [products, getProductStock],
  );

  return (
    <Dialog open={open} onOpenChange={openChange}>
      <form onSubmit={form.handleSubmit(onSubmit)}>
        <DialogContent data-form-dialog className="grid max-h-[90vh] grid-rows-[auto_1fr_auto]">
          <DialogHeader>
            <DialogTitle>
              {initialData ? t('Edit Sale') : t('Add Sale')}
            </DialogTitle>
          </DialogHeader>
          <div className="overflow-y-auto pb-2">
            <Tabs
              className="mb-4"
              value={customerStatus}
              onValueChange={(value: string) =>
                setCustomerStatus(value as 'exist' | 'add')
              }
            >
              <TabsList className="w-full">
                <TabsTrigger value="exist">{t('Exist customer')}</TabsTrigger>
                <TabsTrigger value="add">{t('New customer')}</TabsTrigger>
              </TabsList>
            </Tabs>
            <RecordChangedNotice notice={record.notice} />
            <FieldGroup>
              <Activity mode={customerStatus === 'add' ? 'visible' : 'hidden'}>
                <Controller
                  name="customerFirstname"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Customer First Name')}</FieldLabel>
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
                  name="customerLastname"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Customer Last Name')}</FieldLabel>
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
                  name="customerPhone"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Customer Phone')}</FieldLabel>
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
                  name="customerAddress"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Customer Address')}</FieldLabel>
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
                mode={customerStatus === 'exist' ? 'visible' : 'hidden'}
              >
                <Controller
                  name="customerId"
                  control={form.control}
                  render={({ field, fieldState }) => (
                    <Field data-invalid={fieldState.invalid}>
                      <FieldLabel>{t('Choose Customer')}</FieldLabel>
                      <Combobox
                        {...field}
                        list={customers || []}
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
                  const productId = form.watch(`products.${index}.id`);
                  const stock = productId ? getProductStock(productId) : 0;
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
                      <Controller
                        name={`products.${index}.id` as const}
                        control={form.control}
                        render={({ field, fieldState }) => (
                          <Field data-invalid={fieldState.invalid}>
                            <FieldLabel>{t('Choose Product')}</FieldLabel>
                            <Combobox
                              {...field}
                              list={availableProducts}
                              valueProp="id"
                              labelProp="name"
                            />
                            {productId && (
                              <p className="text-sm text-muted-foreground">
                                {t('Available Stock')}: {stock}
                              </p>
                            )}
                            {expiredUnits[index] > 0 && (
                              <p className="text-sm text-amber-600">
                                {t('Expired units to be sold')}: {expiredUnits[index]}
                              </p>
                            )}
                            <Activity
                              mode={fieldState.invalid ? 'visible' : 'hidden'}
                            >
                              <FieldError errors={[fieldState.error]} />
                            </Activity>
                          </Field>
                        )}
                      />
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
                                mode={fieldState.invalid ? 'visible' : 'hidden'}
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
                              <Activity
                                mode={fieldState.invalid ? 'visible' : 'hidden'}
                              >
                                <FieldError errors={[fieldState.error]} />
                              </Activity>
                            </Field>
                          )}
                        />
                      </div>
                    </div>
                  );
                })}
                <Button type="button" className="w-full" onClick={addProduct}>
                  <Plus size={16} />
                  {t('Add Product')}
                </Button>
                <div className="flex justify-between items-center text-sm font-medium px-3 py-2 border-2 rounded-md">
                  <span>{t('Total')}</span>
                  <span>{subtotal.toFixed(2)}</span>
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
                      <FieldLabel>{t('Sale Date')}</FieldLabel>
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

export default SaleDialog;
