import {
  backend,
  type ConflictChoice,
  type ConflictDetails,
  type ConflictFilter,
  type ConflictListItem,
  type HistoryDetails,
  type HistoryItem,
  type ResolutionPreview,
} from '@/lib/backend.ts';
import { BackendError } from '@/lib/backend-errors.ts';
import { unwrap } from '@/lib/ipc.ts';

export type ConflictMaker = Omit<ConflictListItem['makers'][number], 'at'> & { at: Date };
export type ConflictRow = Omit<ConflictListItem, 'since' | 'makers'> & {
  since: Date;
  makers: ConflictMaker[];
};

/** Every key holds the user: what is visible depends on who is signed in. */
export const conflictKeys = {
  all: ['conflicts'] as const,
  summary: (userId: string) => ['conflicts', 'summary', userId] as const,
  marks: (userId: string) => ['conflicts', 'marks', userId] as const,
  list: (userId: string) => ['conflicts', 'list', userId] as const,
  conflict: (userId: string, id: string) => ['conflicts', 'conflict', userId, id] as const,
  history: (userId: string, page: number, filter: ConflictFilter) =>
    ['conflicts', 'history', userId, page, filter] as const,
  entry: (userId: string, entryId: string) => ['conflicts', 'entry', userId, entryId] as const,
  record: (userId: string, recordType: string, recordId: string) =>
    ['conflicts', 'record', userId, recordType, recordId] as const,
};

export const getConflictSummary = (userId: string) =>
  backend.getConflictSummary(userId).then(unwrap);

export const getConflictMarks = (userId: string) =>
  backend.getConflictMarks(userId).then(unwrap);

const toRow = (item: ConflictListItem): ConflictRow => ({
  ...item,
  since: new Date(item.since),
  makers: item.makers.map((maker) => ({ ...maker, at: new Date(maker.at) })),
});

/** Every unresolved conflict the user may see, in the backend's order. The page filters them itself. */
export const listConflicts = (userId: string) =>
  backend
    .listConflicts(userId, { type: null, inventoryId: null })
    .then(unwrap)
    .then((items) => items.map(toRow));

type BackendOption = ConflictDetails['choices'][number];
type BackendTarget = BackendOption['options'][number];
type BackendProblem = ResolutionPreview['problems'][number];

export type TargetData = Omit<BackendTarget, 'date' | 'productionDate' | 'expirationDate'> & {
  date: Date | null;
  productionDate: Date | null;
  expirationDate: Date | null;
};
export type OptionData = Omit<BackendOption, 'options'> & { options: TargetData[] };
export type ProblemData = Omit<BackendProblem, 'sales' | 'batches'> & {
  sales: TargetData[];
  batches: TargetData[];
};
export type PreviewData = Omit<ResolutionPreview, 'problems'> & { problems: ProblemData[] };

export type ConflictData = Omit<
  ConflictDetails,
  'since' | 'makers' | 'sides' | 'previous' | 'choices'
> & {
  choices: OptionData[];
  since: Date;
  makers: ConflictMaker[];
  sides: (Omit<ConflictDetails['sides'][number], 'at'> & { at: Date })[];
  previous: HistoryEntryData | null;
};

export type HistoryRow = Omit<HistoryItem, 'at'> & { at: Date };
export type HistoryEntryData = Omit<HistoryDetails, 'at' | 'sides' | 'alsoBy'> & {
  at: Date;
  sides: (Omit<HistoryDetails['sides'][number], 'at'> & { at: Date })[];
  alsoBy: ConflictMaker[];
};

const withDate = <T extends { at: string }>(item: T) => ({ ...item, at: new Date(item.at) });

const optionalDate = (value: string | null) => (value ? new Date(value) : null);
const toTarget = (target: BackendTarget): TargetData => ({
  ...target,
  date: optionalDate(target.date),
  productionDate: optionalDate(target.productionDate),
  expirationDate: optionalDate(target.expirationDate),
});

export const HISTORY_PAGE_SIZE = 20;

/** Decisions and conflicts that closed by themselves, newest first. Pages start at 1. */
export const listConflictHistory = (userId: string, page: number, filter: ConflictFilter) =>
  backend
    .listConflictHistory(userId, page, HISTORY_PAGE_SIZE, filter)
    .then(unwrap)
    .then(({ items, total }) => ({ total, items: items.map(withDate) }));

const toEntry = (entry: HistoryDetails): HistoryEntryData => ({
  ...withDate(entry),
  sides: entry.sides.map(withDate),
  alsoBy: entry.alsoBy.map(withDate),
});

/** What the dialog shows of one conflict. Fails with `NOT_FOUND` or `CONFLICT_CLOSED`. */
export const getConflict = (userId: string, id: string): Promise<ConflictData> =>
  backend
    .getConflict(userId, id)
    .then(unwrap)
    .then((conflict) => ({
      ...conflict,
      ...toRow(conflict),
      sides: conflict.sides.map(withDate),
      choices: conflict.choices.map((one) => ({ ...one, options: one.options.map(toTarget) })),
      previous: conflict.previous && toEntry(conflict.previous),
    }));

/**
 * How an open shortage with no linked sale is worded; null keeps the usual words. A side says only
 * whether it deleted something, which for a short side is a purchase. Everything else is a lowered
 * stock. A user who is sent no choices can't know whether a sale is linked.
 */
export function shortageCause({
  type,
  state,
  choices,
  sides,
}: ConflictData): 'purchaseDeleted' | 'stockLowered' | null {
  if (type !== 'shortage' || state !== 'open') return null;
  const cover = choices.find((one) => one.kind === 'cover');
  if (!cover || cover.options.some((one) => one.recordType === 'Sale')) return null;
  return sides.some((side) => side.deleted) && sides.every((side) => side.deleted || side.applied)
    ? 'purchaseDeleted'
    : 'stockLowered';
}

/** The missing units of a shortage that a `cover` choice does not cover yet. */
export const getUncoveredUnits = (userId: string, id: string, choice: ConflictChoice) =>
  backend.getUncoveredUnits(userId, id, choice).then(unwrap);

/**
 * What saving `choice` would do; changes nothing. Call it from a mutation, never a query: a query
 * key would keep a typed password.
 */
export const previewResolution = (
  userId: string,
  id: string,
  token: string,
  choice: ConflictChoice,
): Promise<PreviewData> =>
  backend
    .previewResolution(userId, id, token, choice)
    .then(unwrap)
    .then((preview) => ({
      ...preview,
      problems: preview.problems.map((problem) => ({
        ...problem,
        sales: problem.sales.map(toTarget),
        batches: problem.batches.map(toTarget),
      })),
    }));

/** Saves `choice` with the token of its preview. Refresh every query afterwards. */
export const resolveConflict = (
  userId: string,
  id: string,
  token: string,
  choice: ConflictChoice,
): Promise<HistoryEntryData> =>
  backend.resolveConflict(userId, id, token, choice).then(unwrap).then(toEntry);

/** One entry, by its ID or its conflict's. `null` when it is not there for this user. */
export const getConflictHistory = (
  userId: string,
  entryId: string,
): Promise<HistoryEntryData | null> =>
  backend
    .getConflictHistory(userId, entryId)
    .then(unwrap)
    .then(toEntry)
    .catch((error: unknown) => {
      if (error instanceof BackendError && error.code === 'NOT_FOUND') return null;
      throw error;
    });

/** The decisions whose change touched a record. `recordType` is the backend's, such as `Sale`. */
export const getRecordHistory = (userId: string, recordType: string, recordId: string) =>
  backend
    .getRecordHistory(userId, recordType, recordId)
    .then(unwrap)
    .then((items) => items.map(withDate));

// What a choice form offers, read for the conflict's own inventory, which need not be the active one.
export const listConflictBatches = (inventoryId: string) =>
  backend.getAllProductBatches(inventoryId).then(unwrap);

/** `[id, name]` of each customer. */
export const listConflictCustomers = (inventoryId: string) =>
  backend
    .getAllCustomers(inventoryId)
    .then(unwrap)
    .then((list) =>
      list.map((one): [string, string] => [one.id, `${one.firstname} ${one.lastname}`]),
    );

/** `[id, name]` of each provider. */
export const listConflictProviders = (inventoryId: string) =>
  backend
    .getAllProviders(inventoryId)
    .then(unwrap)
    .then((list) => list.map((one): [string, string] => [one.id, one.name]));
