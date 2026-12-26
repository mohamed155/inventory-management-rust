import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import {
  type PurchaseLines,
  PurchaseLinesForm,
} from '@/components/dialogs/purchase-lines-form.tsx';
import {
  type SaleLines,
  SaleLinesForm,
} from '@/components/dialogs/sale-lines-form.tsx';
import type { ConflictChoice } from '@/lib/backend.ts';
import type { Figure } from '@/lib/backend.ts';
import { getAllProducts } from '@/services/products.ts';
import { getAllPurchaseItems } from '@/services/purchases.ts';
import { getAllSaleItems } from '@/services/sales.ts';
import { toPurchaseEditData } from '@/util/purchase-edit-data.ts';
import { toSaleEditData } from '@/util/sale-edit-data.ts';
import { SelectField } from './fields.tsx';
import {
  type ChoiceFormProps,
  findSide,
  saleOrPurchase,
  sideName,
} from './types.ts';

const numberOf = (figures: Figure[], field: string) => {
  const value = figures.find((one) => one.field === field)?.value;
  return value?.kind === 'number' ? (value.value ?? 0) : 0;
};

const NOW = 'now';
const noRecord = {
  id: '',
  paidAmount: 0,
  discount: 0,
  payDueDate: new Date(0),
  date: new Date(0),
};

/**
 * The normal edit form's lines, filled with what applies now or with one side. A side's product that
 * is gone by now is left for the user to choose.
 */
export function EditForm(
  props: ChoiceFormProps & {
    formId: string;
    onSubmit: (choice: ConflictChoice) => void;
  },
) {
  const { conflict, option, texts, formId, onSubmit, onChange } = props;
  const { t } = texts;
  const record = saleOrPurchase(conflict);
  const sale = record?.recordType === 'Sale';
  const inventoryId = conflict.inventoryId ?? undefined;
  const sides = option.options.flatMap(({ id }) => {
    const found = findSide(conflict, id);
    const side = found?.side;
    let changed: { discount: number | null; lines: NonNullable<typeof found>['side']['editLines'] };
    if (side?.value?.kind === 'lines' && side.editLines) {
      changed = { discount: side.value.discount, lines: side.editLines };
    } else if (side?.value?.kind === 'number' && side.field === 'discount') {
      // It changed only the discount: the items stay as they are.
      changed = { discount: side.value.value, lines: null };
    } else return [];
    // A side of an earlier decision applied then; the record holds what was decided since.
    const current = side.applied && found?.about === conflict;
    return [{ key: id, current, ...changed }];
  });
  const [chosen, setChosen] = useState('');
  const from = sides.length ? chosen : NOW;
  const side = sides.find((one) => one.key === from && !one.current);
  const options: [string, string][] = sides.map(({ key }) => [
    key,
    sideName(props, key),
  ]);
  // A side that is what applies now stands for it; else it is offered by itself.
  if (!sides.some((one) => one.current))
    options.push([NOW, t('conflicts.dialog.appliesNow')]);

  const { data: items } = useQuery({
    queryKey: [
      'conflicts',
      'items',
      record?.recordType,
      record?.recordId,
      conflict.token,
    ],
    queryFn: async () => {
      const id = record!.recordId;
      const discount = numberOf(record!.figures, 'discount');
      if (sale) {
        const data = toSaleEditData(
          { ...noRecord, customerId: '', discount },
          await getAllSaleItems(id),
        );
        return { discount, products: data.products };
      }
      const data = toPurchaseEditData(
        { ...noRecord, providerId: '', discount },
        await getAllPurchaseItems(id),
      );
      return { discount, products: data.products };
    },
    enabled: !!record,
  });
  const { data: products } = useQuery({
    queryKey: ['products', inventoryId],
    queryFn: () => getAllProducts(inventoryId),
    enabled: !!side?.lines,
  });

  if (!record) return null;

  let initial: SaleLines | PurchaseLines | null = null;
  if (from && items && !side) initial = items;
  else if (side && !side.lines && items) {
    initial = { ...items, discount: side.discount ?? items.discount };
  } else if (side?.lines && items && products) {
    initial = {
      // A side says a discount only when it changed it.
      discount: side.discount ?? items.discount,
      products: side.lines.map((line) => {
        const product = products.find((one) => one.id === line.productId);
        const price = {
          id: product?.id ?? '',
          quantity: line.quantity,
          unitPrice: line.unitPrice ?? 0,
        };
        if (sale) return price;
        return {
          ...price,
          isExpirable: product?.isExpirable ?? false,
          productionDate: line.productionDate
            ? new Date(line.productionDate)
            : undefined,
          expirationDate: line.expirationDate
            ? new Date(line.expirationDate)
            : undefined,
        };
      }),
    } as PurchaseLines;
  }

  const submit = (lines: SaleLines | PurchaseLines) =>
    onSubmit({
      kind: 'edit',
      discount: lines.discount,
      also: null,
      lines: (lines as PurchaseLines).products.map((line) => ({
        productId: line.id,
        name: line.name ?? null,
        quantity: line.quantity,
        unitPrice: line.unitPrice,
        isExpirable: sale ? null : line.isExpirable,
        productionDate: line.productionDate?.toISOString() ?? null,
        expirationDate: line.expirationDate?.toISOString() ?? null,
      })),
    });
  const changed = () => onChange(null);
  const common = { id: formId, inventoryId, onChange: changed };

  return (
    <div className="flex min-w-0 flex-col gap-3">
      {sides.length > 0 && (
        <SelectField
          label={t('conflicts.dialog.startFrom')}
          value={chosen}
          placeholder={t('conflicts.dialog.select')}
          options={options}
          onChange={(key) => {
            setChosen(key);
            changed();
          }}
        />
      )}
      {initial &&
        (sale ? (
          <SaleLinesForm
            key={from}
            {...common}
            initialData={initial as SaleLines}
            onSubmit={submit}
          />
        ) : (
          <PurchaseLinesForm
            key={from}
            allowNewProducts
            {...common}
            initialData={initial as PurchaseLines}
            onSubmit={submit}
          />
        ))}
    </div>
  );
}
