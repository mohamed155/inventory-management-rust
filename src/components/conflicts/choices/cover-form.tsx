import {
  keepPreviousData,
  useQueries,
  useQuery,
} from '@tanstack/react-query';
import { useState } from 'react';
import { type Texts, withDetails } from '@/components/conflicts/texts.ts';
import type { CoverInput } from '@/lib/backend.ts';
import {
  conflictKeys,
  getUncoveredUnits,
  type HistoryEntryData,
  type ProblemData,
  shortageCause,
  type TargetData,
} from '@/services/conflicts.ts';
import { getAllSaleItems } from '@/services/sales.ts';
import { CheckRow, NumberField } from './fields.tsx';
import { type ChoiceFormProps, useReport } from './types.ts';

const cents = (amount: number) => Math.round(amount * 100);

/** `checking`: the sale's items are still being read. */
type Refusal = 'over' | 'empties' | 'checking' | null;

/**
 * Why a sale cannot give up `units` of the batch: it holds fewer, or nothing would be left of it,
 * which is cancelling it. The backend refuses both.
 *
 * In a dispute the offered units are those without the decisions on it, which may have moved or
 * taken some. So a sale the disputed decision changed is judged by its lines from before it, in
 * `decided`. Those lines can miss a later edit: an offered total that differs from them, or a line
 * of another product among the current ones, shows one, and then the backend judges.
 */
function useRefusals(batchId: string, sales: TargetData[], decided: HistoryEntryData['changes'] = []) {
  const items = useQueries({
    queries: sales.map((sale) => ({
      queryKey: ['conflicts', 'saleItems', sale.id],
      queryFn: () => getAllSaleItems(sale.id),
    })),
  });
  return (sale: TargetData, units: number): Refusal => {
    const held = sale.amount ?? 0;
    if (units <= 0 || units < held) return null;
    if (units > held) return 'over';
    const before = decided.find(
      (one) => one.recordType === 'Sale' && one.recordId === sale.id && one.field === 'items',
    )?.before;
    const read = items[sales.findIndex((one) => one.id === sale.id)];
    // The backend sends each line's batch; the edit form's type of a line leaves it out.
    const lines = read?.data as { batchId?: string; name?: string }[] | undefined;
    // Those lines name no batch: the sale had nothing else when they add up to the offered units.
    if (before?.kind === 'lines') {
      const sold = before.lines.reduce((sum, line) => sum + line.quantity, 0);
      if (sold !== held) return null;
      const worth = before.lines.reduce(
        (sum, line) => sum + cents(line.quantity * (line.unitPrice ?? 0)),
        -cents(before.discount ?? 0),
      );
      if (sale.total != null && cents(sale.total) !== worth) return null;
      if (read?.isLoading) return 'checking';
      // A free line of another product adds nothing to the total.
      const named = new Set(before.lines.map((line) => line.productName));
      return lines?.some((line) => line.name && !named.has(line.name)) ? null : 'empties';
    }
    if (read?.isLoading) return 'checking';
    // A sale with no lines is gone by now; what to do about it is the backend's to say.
    return lines?.length && lines.every((line) => line.batchId === batchId)
      ? 'empties'
      : null;
  };
}

/** A linked sale: the units to take off it, or cancelling it. */
function SaleRows({
  sale,
  texts,
  units,
  cancelled,
  reducedElsewhere = false,
  refusal,
  onUnits,
  onCancel,
}: {
  sale: TargetData;
  texts: Texts;
  units: number;
  cancelled: boolean;
  /** A sale gives up units in one place only. */
  reducedElsewhere?: boolean;
  refusal: Refusal;
  onUnits: (units: number) => void;
  onCancel: (cancelled: boolean) => void;
}) {
  const { t } = texts;
  const names = { title: sale.title, sold: sale.amount ?? 0 };
  return (
    <div className="flex min-w-0 flex-col gap-1">
      {!cancelled && !reducedElsewhere && (
        <NumberField
          label={withDetails(texts, t('conflicts.dialog.takeOff', names), sale)}
          value={units}
          onChange={onUnits}
        />
      )}
      {!cancelled && !reducedElsewhere && refusal === 'over' && (
        <p role="alert">{t('conflicts.dialog.moreThanSold', { ...names, count: names.sold })}</p>
      )}
      {!cancelled && !reducedElsewhere && refusal === 'empties' && (
        <p role="alert">{t('conflicts.dialog.cancelInstead', names)}</p>
      )}
      <CheckRow checked={cancelled} onToggle={onCancel}>
        {withDetails(
          texts,
          t('conflicts.dialog.cancelSale', { ...names, count: names.sold }),
          sale,
        )}
      </CheckRow>
    </div>
  );
}

const whole = (count: number | undefined) =>
  count !== undefined && Number.isInteger(count) && count > 0 ? count : 0;

/**
 * Where the units a choice misses come from: handed over, other batches of the product, or the sales
 * the problem names. The amount still missing is the backend's; Review checks the answer.
 */
export function MissingUnits({
  problem,
  texts,
  cover,
  onChange,
}: {
  problem: ProblemData;
  texts: Texts;
  /** The parts that answer all the problems. */
  cover: CoverInput[];
  onChange: (cover: CoverInput[]) => void;
}) {
  const { t } = texts;
  const batchId = problem.recordId;
  // Kept here, so that a typed zero stays although it is no part of the answer.
  const [units, setUnits] = useState<Record<string, number>>({});
  const others = problem.batches;
  const refusalOf = useRefusals(batchId, problem.sales);

  /** The units typed as handed over or taken from another batch. */
  const exact = (typed: Record<string, number>) =>
    others.reduce(
      (sum, { id }) => sum + whole(typed[id]),
      whole(typed.handed),
    );
  /** What the reduced and cancelled sales of `parts` leave missing. */
  const room = (parts: CoverInput[]) =>
    parts.reduce((left, part) => {
      if (part.how === 'reduce' && part.batchId === batchId)
        return left - part.units;
      if (part.how !== 'cancel') return left;
      const sale = problem.sales.find((one) => one.id === part.saleId);
      return left - (sale?.amount ?? 0);
    }, problem.amount ?? 0);

  /** `parts` with the typed units handed over or from another batch, if the sales leave room. */
  const withExact = (parts: CoverInput[], typed: Record<string, number>) => {
    if (exact(typed) > Math.max(0, room(parts))) return parts;
    const all = [...parts];
    if (whole(typed.handed))
      all.push({ how: 'handed_over', batchId, units: whole(typed.handed) });
    for (const { id } of others) {
      if (whole(typed[id])) {
        all.push({
          how: 'other_batch',
          batchId,
          otherBatchId: id,
          units: whole(typed[id]),
        });
      }
    }
    return all;
  };

  /** `key` is `handed`, a batch or a sale. */
  const set = (key: string, value: number) => {
    const next = { ...units, [key]: value };
    setUnits(next);
    // Rebuilt for this batch; cancelled sales, the other batches' parts and the reductions of the
    // other sales stay as the answer has them.
    const parts = cover.filter(
      (part) =>
        part.how === 'cancel' ||
        part.batchId !== batchId ||
        (part.how === 'reduce' && part.saleId !== key),
    );
    // A part that cannot be saved is left out, so the problem stays until it is corrected.
    const sale = problem.sales.find((one) => one.id === key);
    const refused = sale && refusalOf(sale, whole(value));
    // While the sale is still being read, the backend is the guard.
    if (sale && whole(value) && (!refused || refused === 'checking')) {
      parts.push({ how: 'reduce', saleId: key, batchId, units: whole(value) });
    }
    onChange(withExact(parts, next));
  };

  const cancel = (saleId: string, on: boolean) => {
    const { [saleId]: _, ...next } = units;
    setUnits(next);
    // The room for this batch's other parts changes with the sale.
    const parts = cover.filter((part) =>
      part.how === 'reduce' || part.how === 'cancel'
        ? part.saleId !== saleId
        : part.batchId !== batchId,
    );
    if (on) parts.push({ how: 'cancel', saleId });
    onChange(withExact(parts, next));
  };

  return (
    <fieldset className="flex min-w-0 flex-col gap-2">
      <legend className="font-medium">
        {t('conflicts.dialog.missing', {
          title: problem.title,
          number: problem.amount ?? 0,
        })}
      </legend>
      <NumberField
        label={t('conflicts.field.handed_over')}
        value={units.handed ?? Number.NaN}
        onChange={(value) => set('handed', value)}
      />
      {others.map((batch, index) => (
        <NumberField
          key={batch.id}
          label={withDetails(
            texts,
            t('conflicts.dialog.fromBatch', {
              number: index + 1,
              title: batch.title,
              stock: batch.amount ?? 0,
            }),
            batch,
          )}
          value={units[batch.id] ?? Number.NaN}
          onChange={(value) => set(batch.id, value)}
        />
      ))}
      {others.length === 0 && (
        <p className="text-sm">{t('conflicts.dialog.noOtherBatch')}</p>
      )}
      {problem.sales.map((sale) => {
        const reduced = cover.find(
          (part) => part.how === 'reduce' && part.saleId === sale.id,
        );
        const here = reduced?.how === 'reduce' && reduced.batchId === batchId;
        const refusal = refusalOf(sale, whole(units[sale.id]));
        return (
          <SaleRows
            key={sale.id}
            sale={sale}
            texts={texts}
            units={
              here || refusal
                ? (units[sale.id] ?? Number.NaN)
                : units[sale.id] === 0
                  ? 0
                  : Number.NaN
            }
            cancelled={cover.some(
              (part) => part.how === 'cancel' && part.saleId === sale.id,
            )}
            reducedElsewhere={!!reduced && !here}
            refusal={refusal}
            onUnits={(value) => set(sale.id, value)}
            onCancel={(on) => cancel(sale.id, on)}
          />
        );
      })}
      {exact(units) > Math.max(0, room(cover)) && (
        <p role="alert">{t('conflicts.dialog.tooMany')}</p>
      )}
    </fieldset>
  );
}

/**
 * The parts that cover a shortage, combined freely (FR-020a). The backend counts what is left
 * uncovered; the choice is complete only when that is nothing.
 */
export function CoverForm({
  userId,
  conflict,
  option,
  texts,
  onChange,
}: ChoiceFormProps) {
  const { t } = texts;
  const [units, setUnits] = useState<Record<string, number>>({});
  const [cancelled, setCancelled] = useState<string[]>([]);
  const cause = shortageCause(conflict);
  const batchId =
    conflict.records.find((one) => one.recordType === 'ProductBatch')
      ?.recordId ?? '';
  const sales = option.options.filter((one) => one.recordType === 'Sale');
  const batches = option.options.filter(
    (one) => one.recordType === 'ProductBatch',
  );

  const entered = (key: string) => {
    const value = units[key];
    return value === undefined || !Number.isFinite(value) ? 0 : value;
  };
  const parts: CoverInput[] = [];
  const add = (key: string, part: (units: number) => CoverInput) => {
    if (entered(key) > 0) parts.push(part(entered(key)));
  };
  add('handed_over', (count) => ({
    how: 'handed_over',
    batchId,
    units: count,
  }));
  for (const { id } of batches) {
    add(id, (count) => ({
      how: 'other_batch',
      batchId,
      otherBatchId: id,
      units: count,
    }));
  }
  for (const { id } of sales) {
    if (cancelled.includes(id)) parts.push({ how: 'cancel', saleId: id });
    else
      add(id, (count) => ({
        how: 'reduce',
        saleId: id,
        batchId,
        units: count,
      }));
  }
  const whole = Object.values(units).every(
    (value) =>
      !Number.isFinite(value) || (Number.isInteger(value) && value >= 0),
  );

  const uncovered = (of: CoverInput[]) => ({
    queryKey: [
      ...conflictKeys.conflict(userId, conflict.id),
      'uncovered',
      conflict.token,
      of,
    ],
    // A refusal is shown here, not reported as a failed database.
    queryFn: () =>
      getUncoveredUnits(userId, conflict.id, {
        kind: 'cover',
        parts: of,
        also: null,
      }).then(
        (left) => ({ left, message: null }),
        (failure: Error) => ({ left: undefined, message: failure.message }),
      ),
  });
  const { data, isPlaceholderData } = useQuery({
    ...uncovered(parts),
    enabled: whole,
    placeholderData: keepPreviousData,
  });
  const left = data?.left;

  // Units handed over or from another batch must not be more than the sales leave missing (FR-020a).
  const exact = parts.reduce(
    (sum, part) =>
      part.how === 'handed_over' || part.how === 'other_batch'
        ? sum + part.units
        : sum,
    0,
  );
  const { data: room } = useQuery({
    ...uncovered(
      parts.filter((part) => part.how === 'reduce' || part.how === 'cancel'),
    ),
    enabled: whole && exact > 0,
  });
  const tooMany = room?.left !== undefined && exact > room.left;
  const fits = exact === 0 || (room?.left !== undefined && !tooMany);

  const refusalOf = useRefusals(
    batchId,
    sales,
    conflict.type === 'resolution' ? conflict.previous?.changes : [],
  );
  const refusals = sales.map((sale) =>
    cancelled.includes(sale.id) ? null : refusalOf(sale, entered(sale.id)),
  );
  useReport(
    whole &&
      left === 0 &&
      !isPlaceholderData &&
      parts.length &&
      fits &&
      !refusals.some(Boolean)
      ? { kind: 'cover', parts, also: null }
      : null,
    onChange,
  );

  const field = (key: string, label: string) => (
    <NumberField
      key={key}
      label={label}
      value={units[key] ?? Number.NaN}
      onChange={(value) => setUnits((all) => ({ ...all, [key]: value }))}
    />
  );
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <p role="status" className="font-medium">
        {left !== undefined &&
          t('conflicts.dialog.uncovered', { number: left })}
      </p>
      {field(
        'handed_over',
        t(cause ? `conflicts.dialog.handedOver.${cause}` : 'conflicts.field.handed_over'),
      )}
      {sales.length === 0 && (
        <p className="text-sm">
          {t(
            cause
              ? `conflicts.dialog.handedOverNoSale.${cause}`
              : 'conflicts.dialog.handedOverNoSale',
          )}
        </p>
      )}
      {batches.map((batch, index) =>
        field(
          batch.id,
          withDetails(
            texts,
            t('conflicts.dialog.fromBatch', {
              number: index + 1,
              title: batch.title,
              stock: batch.amount ?? 0,
            }),
            batch,
          ),
        ),
      )}
      {batches.length === 0 && (
        <p className="text-sm">{t('conflicts.dialog.noOtherBatch')}</p>
      )}
      {sales.map((sale, index) => (
        <SaleRows
          key={sale.id}
          sale={sale}
          texts={texts}
          units={units[sale.id] ?? Number.NaN}
          cancelled={cancelled.includes(sale.id)}
          refusal={refusals[index] ?? null}
          onUnits={(value) => setUnits((all) => ({ ...all, [sale.id]: value }))}
          onCancel={(on) => {
            setCancelled(
              on
                ? [...cancelled, sale.id]
                : cancelled.filter((id) => id !== sale.id),
            );
            setUnits(({ [sale.id]: _, ...rest }) => rest);
          }}
        />
      ))}
      {tooMany && <p role="alert">{t('conflicts.dialog.tooMany')}</p>}
      {!whole && <p role="alert">{t('conflicts.dialog.invalidNumber')}</p>}
      {data?.message && <p role="alert">{data.message}</p>}
    </div>
  );
}
