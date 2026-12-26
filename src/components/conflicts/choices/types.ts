import { useEffect, useRef } from 'react';
import type { Texts } from '@/components/conflicts/texts.ts';
import type { ConflictChoice } from '@/lib/backend.ts';
import type { ConflictData, OptionData } from '@/services/conflicts.ts';

export type ChoiceFormProps = {
  userId: string;
  conflict: ConflictData;
  option: OptionData;
  texts: Texts;
  /** `null` while the choice is incomplete. */
  onChange: (choice: ConflictChoice | null) => void;
};

/** Tells the dialog the choice whenever its content changes. */
export function useReport(choice: ConflictChoice | null, onChange: ChoiceFormProps['onChange']) {
  const latest = useRef({ choice, onChange });
  useEffect(() => {
    latest.current = { choice, onChange };
  });
  const text = JSON.stringify(choice);
  // biome-ignore lint/correctness/useExhaustiveDependencies: the content decides, not the object.
  useEffect(() => latest.current.onChange(latest.current.choice), [text]);
}

/**
 * A side a choice names: one of the conflict's, or, in a dispute, one of those the earlier decision
 * was about. `about` says how its value reads.
 */
export function findSide(conflict: ConflictData, key: string) {
  const own = conflict.sides.find((side) => side.key === key);
  if (own) return { side: own, about: conflict };
  const earlier = conflict.previous?.sides.find((side) => side.key === key);
  return earlier && conflict.previous ? { side: earlier, about: conflict.previous } : null;
}

/** How a side is named: its number, user, device and time, never its key or its place on screen. */
export function sideName({ conflict, texts }: Pick<ChoiceFormProps, 'conflict' | 'texts'>, key: string) {
  const index = conflict.sides.findIndex((side) => side.key === key);
  if (index >= 0) {
    return `${texts.t('conflicts.history.side', { number: index + 1 })} · ${texts.maker(conflict.sides[index]!)}`;
  }
  const found = findSide(conflict, key);
  return found ? texts.maker(found.side) : texts.t('conflicts.history.otherRecord');
}

/** The record of the conflict that is a sale or a purchase. */
export const saleOrPurchase = (conflict: ConflictData) =>
  conflict.records.find((record) => record.recordType === 'Sale' || record.recordType === 'Purchase');
