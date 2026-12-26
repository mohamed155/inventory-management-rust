import { useId, useState } from 'react';
import { sideText } from '@/components/conflicts/history-entry.tsx';
import { BackendError } from '@/lib/backend-errors.ts';
import { DecisionChoice } from './decisions.tsx';
import { RadioRow } from './fields.tsx';
import { type ChoiceFormProps, findSide, sideName, useReport } from './types.ts';

/** Which of the sides applies: `keep_side`, or `adopt` for two decisions. */
export function SideForm(props: ChoiceFormProps & { kind: 'keep_side' | 'adopt' }) {
  const { userId, conflict, option, texts, kind, onChange } = props;
  const name = useId();
  const [side, setSide] = useState('');
  const usable = option.options.some(({ id, reason }) => id === side && !reason);
  useReport(usable ? { kind, side, also: null } : null, onChange);
  return (
    <div className="flex min-w-0 flex-col gap-2">
      {option.options.map(({ id, reason }) => {
        const found = findSide(conflict, id);
        const reasonId = `${name}-${id}`;
        return (
          <div key={id} className="flex min-w-0 flex-col">
            <RadioRow
              name={name}
              checked={side === id}
              disabled={!!reason}
              describedBy={reason ? reasonId : undefined}
              onSelect={() => setSide(id)}
            >
              {sideName(props, id)}
              {kind === 'adopt' && found ? (
                <DecisionChoice
                  userId={userId}
                  conflict={conflict}
                  side={found.side}
                  texts={texts}
                />
              ) : (
                <>
                  {found?.side.value && (
                    <span className="block">{sideText(texts, found.about, found.side)}</span>
                  )}
                  {found?.side.deleted && (
                    <span className="block">{texts.t('conflicts.history.deletedIt')}</span>
                  )}
                </>
              )}
            </RadioRow>
            {reason && (
              <p id={reasonId} className="text-sm">
                {new BackendError(reason).message}
              </p>
            )}
          </div>
        );
      })}
    </div>
  );
}
