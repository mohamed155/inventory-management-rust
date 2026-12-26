import { Plus, X } from 'lucide-react';
import { Activity } from 'react';
import { Controller, useFieldArray, type UseFormReturn } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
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
import { Field, FieldError, FieldLabel } from '@/components/ui/field.tsx';
import { Input } from '@/components/ui/input.tsx';
import type { getAllProducts } from '@/services/products.ts';

const nextTenYears = new Date();
nextTenYears.setFullYear(nextTenYears.getFullYear() + 10);

export type PurchaseLinesValues = {
  products: {
    status: 'exist' | 'add';
    id?: string;
    name?: string;
    isExpirable: boolean;
    quantity: number;
    unitPrice: number;
    productionDate?: Date;
    expirationDate?: Date;
  }[];
  discount?: number;
};

/** The product lines and discount of a purchase, for the purchase dialog and the lines-only form. */
export function PurchaseLineFields({
  form,
  products,
  allowProductChanges = false,
  allowNewProducts = false,
  showTotals = false,
}: {
  form: UseFormReturn<PurchaseLinesValues>;
  /** The products a line can name. */
  products: Awaited<ReturnType<typeof getAllProducts>>;
  /** Lets a line create a product and change whether any product expires, as the normal form does. */
  allowProductChanges?: boolean;
  /** Lets a line create a product, without changing whether a stored one expires. */
  allowNewProducts?: boolean;
  showTotals?: boolean;
}) {
  const { t } = useTranslation();
  const {
    fields: productFields,
    append: appendProduct,
    remove: removeProduct,
  } = useFieldArray({
    control: form.control,
    name: 'products',
  });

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

  const watchedProducts = form.watch('products');
  const watchedDiscount = form.watch('discount');
  const total = watchedProducts.reduce(
    (sum, p) => sum + (p.unitPrice || 0) * (p.quantity || 0),
    0,
  );
  const totalAfterDiscount = total - (watchedDiscount ?? 0);

  return (
    <>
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
                // Set for a new product, and not to be seen or changed on a stored one.
                const chosen = products.find(
                  (item) =>
                    item.id === form.getValues(`products.${index}.id`),
                );
                if (!allowProductChanges && value === 'exist' && chosen) {
                  form.setValue(
                    `products.${index}.isExpirable`,
                    chosen.isExpirable,
                  );
                }
              }}
            >
              {(allowProductChanges || allowNewProducts) && (
                <TabsList className="w-full">
                  <TabsTrigger value="exist">
                    {t('Exist product')}
                  </TabsTrigger>
                  <TabsTrigger value="add">
                    {t('New product')}
                  </TabsTrigger>
                </TabsList>
              )}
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
                        list={products}
                        valueProp="id"
                        labelProp="name"
                        onChange={(value) => {
                          field.onChange(value);
                          const selected = products.find(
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
              {(allowProductChanges ||
                (allowNewProducts && productStatus === 'add')) && (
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
              )}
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
      {showTotals && (
        <div className="flex justify-between items-center text-sm font-medium px-3 py-2 border-2 rounded-md">
          <span>{t('Total')}</span>
          <span>{total.toFixed(2)}</span>
        </div>
      )}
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
      {showTotals && (
        <div className="flex justify-between items-center text-sm font-medium px-3 py-2 border-2 rounded-md">
          <span>{t('Total After Discount')}</span>
          <span>{totalAfterDiscount.toFixed(2)}</span>
        </div>
      )}
    </>
  );
}
