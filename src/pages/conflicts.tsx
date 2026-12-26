import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useLocation, useSearchParams } from 'react-router';
import { ConflictDialog } from '@/components/conflicts/conflict-dialog.tsx';
import { ConflictList } from '@/components/conflicts/conflict-list.tsx';
import { HistoryEntry, useHistoryTexts } from '@/components/conflicts/history-entry.tsx';
import { CONFLICT_TYPES, conflictTypeKey } from '@/components/conflicts/type-labels.ts';
import { Button } from '@/components/ui/button.tsx';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs.tsx';
import {
  conflictKeys,
  getConflictMarks,
  getConflictSummary,
  HISTORY_PAGE_SIZE,
  listConflictHistory,
  listConflicts,
} from '@/services/conflicts.ts';
import { getAllInventories, inventoryKeys } from '@/services/inventory.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

function Filter({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: string;
  options: [value: string, text: string][];
  onChange: (value: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <label className="flex w-full min-w-0 flex-col gap-1 text-sm sm:w-64">
      {label}
      <select
        aria-label={label}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="border-input h-9 w-full min-w-0 rounded-md border bg-white px-3 pointer-coarse:min-h-11"
      >
        <option value="">{t('conflicts.page.all')}</option>
        {options.map(([optionValue, text]) => (
          <option key={optionValue} value={optionValue}>
            {text}
          </option>
        ))}
      </select>
    </label>
  );
}

/** Decisions and conflicts that closed by themselves. The filters and the entry are in the address. */
function History({
  userId,
  stores,
  onFilter,
}: {
  userId: string;
  stores: { id: string; name: string }[];
  onFilter: (name: string, value: string) => void;
}) {
  const texts = useHistoryTexts();
  const { t } = texts;
  const [params, setParams] = useSearchParams();
  const type = params.get('type') ?? '';
  const inventory = params.get('inventory') ?? '';
  const entryId = params.get('entry');

  // The page belongs to the filter it was chosen under.
  const [chosen, setChosen] = useState({ filter: '', page: 1 });
  const filterName = JSON.stringify([type, inventory]);
  const page = chosen.filter === filterName ? chosen.page : 1;
  const toPage = (next: number) => setChosen({ filter: filterName, page: next });

  const filter = { type: type || null, inventoryId: inventory || null };
  const { data } = useQuery({
    queryKey: conflictKeys.history(userId, page, filter),
    queryFn: () => listConflictHistory(userId, page, filter),
    enabled: !entryId,
  });

  const openEntry = (id: string | null) =>
    setParams((current) => {
      if (id) current.set('entry', id);
      else current.delete('entry');
      return current;
    });

  if (entryId) {
    return (
      <>
        <Button variant="outline" className="self-start" onClick={() => openEntry(null)}>
          {t('conflicts.history.back')}
        </Button>
        <HistoryEntry userId={userId} entryId={entryId} />
      </>
    );
  }

  const inventories = new Map(stores.map((store) => [store.id, store.name]));
  if (inventory && !inventories.has(inventory)) {
    inventories.set(inventory, t('conflicts.page.deletedInventory'));
  }
  const filtered = !!(type || inventory);
  const pages = Math.max(1, Math.ceil((data?.total ?? 0) / HISTORY_PAGE_SIZE));

  return (
    <>
      <div className="flex flex-col gap-3 sm:flex-row">
        <Filter
          label={t('conflicts.page.type')}
          value={type}
          options={[...new Set([...CONFLICT_TYPES, ...(type ? [type] : [])])].map((one) => [
            one,
            t(conflictTypeKey(one)),
          ])}
          onChange={(value) => onFilter('type', value)}
        />
        <Filter
          label={t('conflicts.page.inventory')}
          value={inventory}
          options={[...inventories]}
          onChange={(value) => onFilter('inventory', value)}
        />
      </div>
      {data?.total === 0 && (
        <p>{t(filtered ? 'conflicts.history.noMatch' : 'conflicts.history.empty')}</p>
      )}
      {filtered && data?.total === 0 && (
        <Button
          variant="outline"
          className="self-start"
          onClick={() => setParams({ tab: 'history' }, { replace: true })}
        >
          {t('conflicts.page.clearFilter')}
        </Button>
      )}
      {!!data?.items.length && (
        <ul aria-label={t('conflicts.history.title')} className="flex flex-col gap-3">
          {data.items.map((item) => (
            <li
              key={item.id}
              className="min-w-0 break-words rounded-lg border bg-white p-4 [overflow-wrap:anywhere]"
            >
              <h2 className="font-semibold">{texts.type(item.type)}</h2>
              {item.title && <p>{item.title}</p>}
              {item.inventoryName && (
                <p className="text-sm text-muted-foreground">{item.inventoryName}</p>
              )}
              <p>
                {item.source === 'closed_by_itself'
                  ? t('conflicts.history.closedByItself')
                  : texts.choice(item.choice)}
              </p>
              <p className="text-sm">{texts.maker(item)}</p>
              {!item.used && <p className="font-medium">{t('conflicts.history.notUsed')}</p>}
              <Button variant="outline" className="mt-2" onClick={() => openEntry(item.id)}>
                {t('conflicts.history.details')}
              </Button>
            </li>
          ))}
        </ul>
      )}
      {pages > 1 && (
        <div className="flex gap-2">
          <Button variant="outline" disabled={page <= 1} onClick={() => toPage(page - 1)}>
            {t('conflicts.history.newer')}
          </Button>
          <Button variant="outline" disabled={page >= pages} onClick={() => toPage(page + 1)}>
            {t('conflicts.history.older')}
          </Button>
        </div>
      )}
    </>
  );
}

/** The conflicts of all inventories. The tab, the filters and the record are in the address. */
function Conflicts() {
  const { t } = useTranslation();
  const userId = useCurrentUserStore((state) => state.currentUser?.id ?? '');
  const [params, setParams] = useSearchParams();
  const type = params.get('type') ?? '';
  const inventory = params.get('inventory') ?? '';
  // Several when a mark stands for several records, as on a batch row.
  const records = params.getAll('record');
  const ofRecords = records.length > 0;
  // A mark asks for its conflict beside the address, which names only the record.
  const asked = (useLocation().state as { conflict?: string } | null)?.conflict;
  const openId = params.get('conflict') ?? asked;

  const { data: conflicts } = useQuery({
    queryKey: conflictKeys.list(userId),
    queryFn: () => listConflicts(userId),
  });
  const { data: summary } = useQuery({
    queryKey: conflictKeys.summary(userId),
    queryFn: () => getConflictSummary(userId),
  });
  const { data: marks } = useQuery({
    queryKey: conflictKeys.marks(userId),
    queryFn: () => getConflictMarks(userId),
    enabled: ofRecords,
  });

  const { data: stores } = useQuery({
    queryKey: inventoryKeys.all,
    queryFn: getAllInventories,
  });

  const setFilter = (name: string, value: string) =>
    setParams(
      (current) => {
        if (value) current.set(name, value);
        else current.delete(name);
        return current;
      },
      { replace: true },
    );

  const ofRecord =
    ofRecords && marks
      ? new Set(marks.filter((mark) => records.includes(mark.recordId)).flatMap((mark) => mark.conflictIds))
      : null;
  const shown =
    conflicts && (!ofRecords || ofRecord)
      ? conflicts.filter(
          (conflict) =>
            (!type || conflict.type === type) &&
            (!inventory || conflict.inventoryId === inventory) &&
            (!ofRecord || ofRecord.has(conflict.id)),
        )
      : null;

  // The options are what is listed, plus what the address asks for.
  const types = new Set(conflicts?.map((conflict) => conflict.type));
  if (type) types.add(type);
  const inventories = new Map<string, string>();
  for (const conflict of conflicts ?? []) {
    if (conflict.inventoryId) {
      inventories.set(
        conflict.inventoryId,
        conflict.inventoryName ?? t('conflicts.page.deletedInventory'),
      );
    }
  }
  if (inventory && !inventories.has(inventory) && stores) {
    const store = stores.find((one) => one.id === inventory);
    inventories.set(inventory, store?.name ?? t('conflicts.page.deletedInventory'));
  }

  const open = (id: string | null) =>
    setParams(
      (current) => {
        if (id) current.set('conflict', id);
        else current.delete('conflict');
        return current;
      },
      // Replacing also drops what a mark asked for.
      { replace: true },
    );

  const tab = params.get('tab') === 'history' ? 'history' : 'review';
  const setTab = (next: string) =>
    setParams((current) => {
      if (next === 'history') current.set('tab', next);
      else current.delete('tab');
      current.delete('entry');
      return current;
    });

  const updateNeeded = (summary?.updateNeeded ?? 0) > 0;
  const noMatch = shown?.length === 0 && (conflicts?.length ?? 0) > 0;
  const clearFilters = (
    <Button variant="outline" className="self-start" onClick={() => setParams({}, { replace: true })}>
      {t('conflicts.page.clearFilter')}
    </Button>
  );

  return (
    <div className="flex min-w-0 flex-col gap-4">
      <h1 className="text-2xl font-semibold">{t('conflicts.page.title')}</h1>
      <Tabs value={tab} onValueChange={setTab}>
        <TabsList>
          <TabsTrigger value="review">{t('conflicts.page.toReview')}</TabsTrigger>
          <TabsTrigger value="history">{t('conflicts.history.title')}</TabsTrigger>
        </TabsList>
        <TabsContent value="review" className="flex min-w-0 flex-col gap-4">
          <div className="flex flex-col gap-3 sm:flex-row">
            <Filter
              label={t('conflicts.page.type')}
              value={type}
              options={[...types].map((one) => [one, t(conflictTypeKey(one))])}
              onChange={(value) => setFilter('type', value)}
            />
            <Filter
              label={t('conflicts.page.inventory')}
              value={inventory}
              options={[...inventories]}
              onChange={(value) => setFilter('inventory', value)}
            />
          </div>
          {updateNeeded && (
            <div role="status" className="rounded-lg border bg-white p-4">
              <p className="font-medium">{t('conflicts.type.unknown')}</p>
              <p>{t('conflicts.notice.update', { count: summary!.updateNeeded })}</p>
            </div>
          )}
          {noMatch && <p>{t('conflicts.page.noMatch')}</p>}
          {/* The record has no control of its own, so it can be cleared while it matches too. */}
          {(noMatch || (ofRecords && !!shown?.length)) && clearFilters}
          {!!shown?.length && <ConflictList conflicts={shown} onOpen={open} />}
          {conflicts?.length === 0 && summary && !updateNeeded && (
            <p>{t('conflicts.page.nothing')}</p>
          )}
        </TabsContent>
        <TabsContent value="history" className="flex min-w-0 flex-col gap-4">
          <History userId={userId} stores={stores ?? []} onFilter={setFilter} />
        </TabsContent>
      </Tabs>
      {openId && userId && (
        <ConflictDialog key={openId} userId={userId} conflictId={openId} onClose={() => open(null)} />
      )}
    </div>
  );
}

export default Conflicts;
