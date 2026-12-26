import { useQuery } from '@tanstack/react-query';
import { Part } from '@/components/conflicts/conflict-sides.tsx';
import { figureText, sideText, type Texts } from '@/components/conflicts/history-entry.tsx';
import { conflictKeys, type ConflictData, getConflictHistory } from '@/services/conflicts.ts';

/** The decision behind a side of a dispute: the side's key is the ID of its history entry. */
function useDecision(userId: string, key: string) {
  return useQuery({
    queryKey: conflictKeys.entry(userId, key),
    queryFn: () => getConflictHistory(userId, key),
  }).data;
}

/**
 * What a side of a dispute decided, in words: the choice and its values from its history entry. The
 * side's own value stands in when the entry has none or is not listed, so nothing is said twice.
 */
export function DecisionChoice({
  userId,
  conflict,
  side,
  texts,
}: {
  userId: string;
  conflict: ConflictData;
  side: ConflictData['sides'][number];
  texts: Texts;
}) {
  const entry = useDecision(userId, side.key);
  const values = entry?.values.length
    ? entry.values.map((figure) => `${texts.field(figure.field)}: ${figureText(texts, entry, figure)}`)
    : side.value
      ? [sideText(texts, conflict, side)]
      : [];
  return (
    <>
      {/* "Deleted it" is said below for a side that deleted, with its mark. */}
      {entry && !(side.deleted && entry.choice === 'delete') && (
        <div className="font-medium">{texts.choice(entry.choice)}</div>
      )}
      {values.length > 0 && (
        <Part differs={side.differs.some((part) => part !== 'deleted')} texts={texts}>
          {values.map((value, index) => (
            <div key={index}>{value}</div>
          ))}
        </Part>
      )}
      {side.deleted && (
        <Part differs={side.differs.includes('deleted')} texts={texts}>
          {texts.t('conflicts.history.deletedIt')}
        </Part>
      )}
    </>
  );
}

/** Different decisions of one conflict, two columns from `md` (FR-046). */
export function Decisions({
  userId,
  conflict,
  texts,
}: {
  userId: string;
  conflict: ConflictData;
  texts: Texts;
}) {
  const { t } = texts;
  return (
    <section aria-label={t('conflicts.dialog.decisions')} className="flex min-w-0 flex-col gap-2">
      <h3 className="font-semibold">{t('conflicts.dialog.decisions')}</h3>
      <ul className="grid gap-3 md:grid-cols-2">
        {conflict.sides.map((side, index) => (
          <li key={side.key} className="min-w-0 rounded-md border p-3">
            <h4 className="font-medium">{t('conflicts.dialog.decision', { number: index + 1 })}</h4>
            <p className="text-sm text-muted-foreground">{texts.maker(side)}</p>
            <DecisionChoice userId={userId} conflict={conflict} side={side} texts={texts} />
            {side.applied && <p className="text-sm font-medium">{t('conflicts.dialog.appliesNow')}</p>}
          </li>
        ))}
      </ul>
    </section>
  );
}
