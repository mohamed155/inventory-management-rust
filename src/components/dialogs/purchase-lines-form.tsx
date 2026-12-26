import { zodResolver } from '@hookform/resolvers/zod';
import { useQuery } from '@tanstack/react-query';
import { useEffect, useMemo } from 'react';
import { useForm } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import z from 'zod';
import { discountSchema, purchaseLineSchema } from '@/components/dialogs/line-schemas.ts';
import { PurchaseLineFields, type PurchaseLinesValues } from '@/components/dialogs/purchase-line-fields.tsx';
import { FieldGroup } from '@/components/ui/field.tsx';
import type { PurchaseEditData } from '@/models/purchase-form.ts';
import { getAllProducts } from '@/services/products.ts';

export type PurchaseLines = {
  discount: PurchaseEditData['discount'];
  /** A line that adds a product has its `name` and an empty `id`. */
  products: (PurchaseEditData['products'][number] & { name?: string })[];
};

/**
 * The purchase form's lines and discount only. It saves nothing: submitting hands them to `onSubmit`.
 * The caller owns the button (`type="submit"` with `form={id}`), and gives a new `key` to start again
 * from other lines. Stock and totals are not checked here: the backend reports them (spec 012 FR-026).
 */
export function PurchaseLinesForm({
  id,
  initialData,
  inventoryId,
  onSubmit,
  onChange,
  allowNewProducts = false,
}: {
  id: string;
  /** The inventory whose products are offered; the selected one when not given. */
  inventoryId?: string;
  initialData: PurchaseLines;
  onSubmit: (lines: PurchaseLines) => void;
  /** Called at each edit, so that the caller can drop its preview. */
  onChange?: () => void;
  /** Lets a line add a product. */
  allowNewProducts?: boolean;
}) {
  const { t } = useTranslation();
  const { data: products } = useQuery({
    queryKey: inventoryId ? ['products', inventoryId] : ['products'],
    queryFn: () => getAllProducts(inventoryId),
  });

  const schema = useMemo(
    () =>
      z.object({
        products: z.array(
          purchaseLineSchema(t)
            .refine((line) => line.status === 'add' || !!line.id, {
              message: t('Product is required'),
              path: ['id'],
            })
            .refine((line) => line.status !== 'add' || !!line.name?.trim(), {
              message: t('Product name is required'),
              path: ['name'],
            }),
        ),
        discount: discountSchema(t),
      }),
    [t],
  );

  const form = useForm<PurchaseLinesValues>({
    resolver: zodResolver(schema),
    defaultValues: {
      products: initialData.products.map((product) => ({ name: '', ...product, status: 'exist' as const })),
      discount: initialData.discount,
    },
  });

  useEffect(() => {
    const subscription = form.watch(() => onChange?.());
    return () => subscription.unsubscribe();
  }, [form, onChange]);

  const submit = form.handleSubmit((values) =>
    onSubmit({
      discount: values.discount ?? 0,
      products: values.products.map((line) => ({
        ...(line.status === 'add'
          ? { id: '', name: line.name ?? '' }
          : { id: line.id ?? '' }),
        isExpirable: line.isExpirable,
        quantity: line.quantity,
        unitPrice: line.unitPrice,
        productionDate: line.isExpirable ? line.productionDate : undefined,
        expirationDate: line.isExpirable ? line.expirationDate : undefined,
      })),
    }),
  );

  return (
    <form
      id={id}
      onSubmit={(event) => {
        // A submit event reaches an outer form through a portal too.
        event.stopPropagation();
        void submit(event);
      }}
    >
      <FieldGroup>
        <div className="flex flex-col gap-2">
          <PurchaseLineFields
            form={form}
            products={products ?? []}
            allowNewProducts={allowNewProducts}
          />
        </div>
      </FieldGroup>
    </form>
  );
}
