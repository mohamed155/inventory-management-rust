import { Plus, X } from 'lucide-react';
import { Activity } from 'react';
import { Controller, useFieldArray, type UseFormReturn } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import Combobox from '@/components/combobox.tsx';
import { ArithmeticInput } from '@/components/ui/arithmetic-input.tsx';
import { Button } from '@/components/ui/button.tsx';
import { Field, FieldError, FieldLabel } from '@/components/ui/field.tsx';
import type { SaleEditData } from '@/models/sales-form.ts';
import type { getAllProducts } from '@/services/products.ts';

export type SaleLinesValues = {
  products: SaleEditData['products'];
  discount?: number;
};

/** The product lines and discount of a sale, for the sale dialog and the lines-only form. */
export function SaleLineFields({
  form,
  products,
  productNote,
  showTotals = false,
}: {
  form: UseFormReturn<SaleLinesValues>;
  /** The products a line can name. */
  products: Awaited<ReturnType<typeof getAllProducts>>;
  /** What the normal form adds under a chosen product: its stock and expired units. */
  productNote?: (index: number, productId: string) => React.ReactNode;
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
      id: '',
      quantity: 1,
      unitPrice: 0,
    });
  };

  const watchedProducts = form.watch('products');
  const watchedDiscount = form.watch('discount');
  const subtotal = watchedProducts.reduce(
    (sum, p) => sum + (p.unitPrice || 0) * (p.quantity || 0),
    0,
  );
  const totalAfterDiscount = subtotal - (watchedDiscount ?? 0);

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
        const productId = form.watch(`products.${index}.id`);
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
                    list={products}
                    valueProp="id"
                    labelProp="name"
                  />
                  {productId && productNote?.(index, productId)}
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
      {showTotals && (
        <div className="flex justify-between items-center text-sm font-medium px-3 py-2 border-2 rounded-md">
          <span>{t('Total')}</span>
          <span>{subtotal.toFixed(2)}</span>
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
