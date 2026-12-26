import { zodResolver } from '@hookform/resolvers/zod';
import { useQuery } from '@tanstack/react-query';
import { useEffect, useMemo } from 'react';
import { useForm } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import z from 'zod';
import { discountSchema, saleLineSchema } from '@/components/dialogs/line-schemas.ts';
import { SaleLineFields, type SaleLinesValues } from '@/components/dialogs/sale-line-fields.tsx';
import { FieldGroup } from '@/components/ui/field.tsx';
import type { SaleEditData } from '@/models/sales-form.ts';
import { getAllProducts } from '@/services/products.ts';

export type SaleLines = Pick<SaleEditData, 'products' | 'discount'>;

/**
 * The sale form's lines and discount only. It saves nothing: submitting hands them to `onSubmit`.
 * The caller owns the button (`type="submit"` with `form={id}`), and gives a new `key` to start again
 * from other lines. Stock and totals are not checked here: the backend reports them (spec 012 FR-026).
 */
export function SaleLinesForm({
  id,
  initialData,
  inventoryId,
  onSubmit,
  onChange,
}: {
  id: string;
  /** The inventory whose products are offered; the selected one when not given. */
  inventoryId?: string;
  initialData: SaleLines;
  onSubmit: (lines: SaleLines) => void;
  /** Called at each edit, so that the caller can drop its preview. */
  onChange?: () => void;
}) {
  const { t } = useTranslation();
  const { data: products } = useQuery({
    queryKey: inventoryId ? ['products', inventoryId] : ['products'],
    queryFn: () => getAllProducts(inventoryId),
  });

  const schema = useMemo(
    () =>
      z.object({
        products: z.array(saleLineSchema(t)),
        discount: discountSchema(t),
      }),
    [t],
  );

  const form = useForm<SaleLinesValues>({
    resolver: zodResolver(schema),
    defaultValues: {
      products: initialData.products.map(({ id, quantity, unitPrice }) => ({ id, quantity, unitPrice })),
      discount: initialData.discount,
    },
  });

  useEffect(() => {
    const subscription = form.watch(() => onChange?.());
    return () => subscription.unsubscribe();
  }, [form, onChange]);

  const submit = form.handleSubmit((values) =>
    onSubmit({ products: values.products, discount: values.discount ?? 0 }),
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
          <SaleLineFields form={form} products={products ?? []} />
        </div>
      </FieldGroup>
    </form>
  );
}
