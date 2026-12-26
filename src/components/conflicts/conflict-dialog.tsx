import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useId, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlsoForm,
  type Also,
  noAnswers,
} from '@/components/conflicts/choices/also-form.tsx';
import { CheckAgain } from '@/components/conflicts/choices/check-again.tsx';
import { ChoiceForm } from '@/components/conflicts/choices/choice-form.tsx';
import { Decisions } from '@/components/conflicts/choices/decisions.tsx';
import { RadioRow } from '@/components/conflicts/choices/fields.tsx';
import {
  ConflictSides,
  CurrentRecords,
} from '@/components/conflicts/conflict-sides.tsx';
import {
  Entry,
  HistoryEntry,
  useHistoryTexts,
} from '@/components/conflicts/history-entry.tsx';
import {
  losses,
  ResolutionPreviewSection,
} from '@/components/conflicts/resolution-preview.tsx';
import { useConflictTexts } from '@/components/conflicts/texts.ts';
import { conflictTypeKey } from '@/components/conflicts/type-labels.ts';
import { Button } from '@/components/ui/button.tsx';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog.tsx';
import { useConfirm } from '@/context/confirm-context.tsx';
import { refreshSession } from '@/hooks/use-data-changed.ts';
import type { ConflictChoice } from '@/lib/backend.ts';
import { BackendError, isBackendErrorCode } from '@/lib/backend-errors.ts';
import {
  type ConflictData,
  conflictKeys,
  getConflict,
  type PreviewData,
  previewResolution,
  resolveConflict,
  shortageCause,
} from '@/services/conflicts.ts';

const UNKNOWN_TYPE = conflictTypeKey('');
/** The kinds whose choice can carry answers to the problems it causes. */
const WITH_ANSWERS = ['edit', 'keep_side', 'cover', 'adopt'];

const hasCode = (error: unknown, code: string) =>
  error instanceof BackendError && error.code === code;

const reasonText = (code: string) =>
  isBackendErrorCode(code) ? new BackendError(code).message : code;

/** The sales that are reduced or cancelled differently in `next`. */
function changedSales(before: Also, next: Also) {
  const parts = (also: Also, id: string) =>
    JSON.stringify(
      also.cover.filter((part) => 'saleId' in part && part.saleId === id),
    );
  const ids = [...before.cover, ...next.cover].flatMap((part) =>
    'saleId' in part ? [part.saleId] : [],
  );
  return new Set(ids.filter((id) => parts(before, id) !== parts(next, id)));
}

const withAnswers = (choice: ConflictChoice, also: Also): ConflictChoice =>
  WITH_ANSWERS.includes(choice.kind) &&
  (Object.keys(also.money).length || also.cover.length)
    ? ({ ...choice, also } as ConflictChoice)
    : choice;

/** Whether saving cancels a sale, deletes a record or removes a payment (FR-028). */
function needsConfirmation(
  data: ConflictData,
  choice: ConflictChoice,
  preview: PreviewData,
) {
  if (preview.deletes.length || preview.removedPayments) return true;
  const also = 'also' in choice ? choice.also : null;
  if (Object.values(also?.money ?? {}).some(Array.isArray)) return true;
  if (also?.cover?.some((part) => part.how === 'cancel')) return true;
  // The option says that a part *may* cancel; only these parts tell.
  if (choice.kind === 'cover')
    return choice.parts.some((part) => part.how === 'cancel');
  return data.choices.some(
    (option) => option.kind === choice.kind && option.confirm,
  );
}

type ResolveProps = {
  userId: string;
  data: ConflictData;
  onStale: () => void;
  onSaved: () => void;
  onSaving: (saving: boolean) => void;
};

/** The choices, the preview and Save. Mounted again, and so cleared, when the conflict changes. */
function Resolve({ userId, data, onStale, onSaved, onSaving }: ResolveProps) {
  const texts = useConflictTexts(data.currency);
  const { t } = texts;
  const { confirm } = useConfirm();
  const name = useId();
  const formId = useId();
  const [kind, setKind] = useState('');
  const [base, setBase] = useState<ConflictChoice | null>(null);
  const [also, setAlso] = useState<Also>(noAnswers);
  // Kept while the choice stays: an answered problem is gone from the next preview.
  const [problems, setProblems] = useState<PreviewData['problems']>([]);
  const [shown, setShown] = useState<{
    preview: PreviewData;
    choice: ConflictChoice;
  } | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  // An answer for a choice that changed meanwhile is dropped.
  const round = useRef(0);
  const baseText = useRef('null');
  const previewRef = useRef<HTMLElement>(null);

  // False once the conflict changed or closed, which unmounts this.
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  useEffect(() => {
    if (shown) previewRef.current?.focus();
  }, [shown]);

  const drop = () => {
    round.current += 1;
    setShown(null);
    setError('');
  };
  const changeBase = (next: ConflictChoice | null) => {
    const text = JSON.stringify(next);
    if (text === baseText.current) return;
    baseText.current = text;
    drop();
    setBase(next);
    setAlso(noAnswers);
    setProblems([]);
  };

  const failed = (failure: unknown) => {
    if (
      hasCode(failure, 'CONFLICT_CHANGED') ||
      hasCode(failure, 'CONFLICT_CLOSED')
    )
      onStale();
    else setError(failure instanceof Error ? failure.message : String(failure));
  };

  const review = async (from: ConflictChoice, answers: Also) => {
    const choice = withAnswers(from, answers);
    drop();
    const mine = round.current;
    setBusy(true);
    try {
      const preview = await previewResolution(
        userId,
        data.id,
        data.token,
        choice,
      );
      if (mine !== round.current) return;
      setShown({ preview, choice });
      setProblems((seen) => {
        const key = (one: (typeof seen)[number]) =>
          `${one.code}:${one.recordId}`;
        const all = new Map(seen.map((one) => [key(one), one]));
        for (const one of preview.problems) all.set(key(one), one);
        return [...all.values()];
      });
    } catch (failure) {
      if (mine === round.current) failed(failure);
    } finally {
      setBusy(false);
    }
  };

  const save = async () => {
    if (!shown) return;
    const { preview, choice } = shown;
    if (needsConfirmation(data, choice, preview)) {
      const yes = await confirm({
        title: t('conflicts.dialog.confirm.title'),
        message: [
          t('conflicts.dialog.confirm.message'),
          ...losses(texts, preview),
        ].join(' · '),
        confirmLabel: t('conflicts.dialog.save'),
        variant: 'default',
      });
      // A change may have been received while the question was open (FR-048).
      if (!yes || !alive.current) return;
    }
    setBusy(true);
    onSaving(true);
    try {
      await resolveConflict(userId, data.id, preview.token, choice);
      onSaved();
    } catch (failure) {
      onSaving(false);
      setBusy(false);
      failed(failure);
    }
  };

  const option = data.choices.find((one) => one.kind === kind);
  // "A payment was recorded by mistake" needs the payment.
  const unanswered = Object.values(also.money).some(
    (one) => Array.isArray(one) && one.length === 0,
  );

  return (
    <>
      <fieldset className="flex min-w-0 flex-col gap-3">
        <legend className="mb-2 font-semibold">
          {t('conflicts.dialog.choose')}
        </legend>
        {data.choices.map((one) => {
          const hint = `${name}-${one.kind}`;
          return (
            <div key={one.kind} className="min-w-0 rounded-md border p-3">
              <RadioRow
                name={name}
                checked={kind === one.kind}
                disabled={!one.available}
                describedBy={hint}
                onSelect={() => {
                  setKind(one.kind);
                  changeBase(null);
                }}
              >
                <span className="font-medium">
                  {t(`conflicts.dialog.choice.${one.kind}`)}
                </span>
              </RadioRow>
              <div id={hint} className="ps-6 text-sm">
                <p>
                  {t(
                    // A dispute first sets the earlier decisions aside, so what applies can change.
                    one.kind === 'keep' && data.type === 'resolution'
                      ? 'conflicts.dialog.hint.keep_dispute'
                      : `conflicts.dialog.hint.${one.kind}`,
                  )}
                </p>
                {!one.available && one.reason && (
                  <p className="font-medium">{reasonText(one.reason)}</p>
                )}
              </div>
              {kind === one.kind && option?.available && (
                <div className="mt-3 ps-6">
                  <ChoiceForm
                    userId={userId}
                    conflict={data}
                    option={option}
                    texts={texts}
                    onChange={changeBase}
                    formId={formId}
                    onSubmit={(choice) => {
                      // A submitted form is the choice; the same one keeps its answers.
                      const same = JSON.stringify(choice) === baseText.current;
                      changeBase(choice);
                      void review(choice, same ? also : noAnswers);
                    }}
                  />
                </div>
              )}
            </div>
          );
        })}
      </fieldset>
      {WITH_ANSWERS.includes(kind) && problems.length > 0 && (
        <AlsoForm
          problems={problems}
          also={also}
          texts={texts}
          onChange={(next) => {
            drop();
            // The money of a sale whose reduction changed is asked about again, if it still is extra.
            const changed = changedSales(also, next);
            setAlso({
              ...next,
              money: Object.fromEntries(
                Object.entries(next.money).filter(([id]) => !changed.has(id)),
              ),
            });
            setProblems((seen) =>
              seen.filter(
                (one) =>
                  !(one.code === 'EXTRA_MONEY' && changed.has(one.recordId)),
              ),
            );
          }}
        />
      )}
      {shown && (
        <ResolutionPreviewSection
          ref={previewRef}
          preview={shown.preview}
          texts={texts}
        />
      )}
      {error && <p role="alert">{error}</p>}
      <DialogFooter>
        {kind === 'edit' ? (
          <Button
            type="submit"
            form={formId}
            variant="outline"
            disabled={busy || unanswered}
          >
            {t('conflicts.dialog.review')}
          </Button>
        ) : (
          <Button
            type="button"
            variant="outline"
            disabled={busy || !base || unanswered}
            onClick={() => base && void review(base, also)}
          >
            {t('conflicts.dialog.review')}
          </Button>
        )}
        <Button
          type="button"
          disabled={busy || !shown || shown.preview.problems.length > 0}
          onClick={() => void save()}
        >
          {t('conflicts.dialog.save')}
        </Button>
      </DialogFooter>
    </>
  );
}

function Explanation({ data }: { data: ConflictData }) {
  const { t, i18n } = useTranslation();
  const cause = shortageCause(data);
  const about = data.state === 'needs_review' ? 'needs_review' : data.type;
  const key = `conflicts.dialog.about.${cause ? `${about}.${cause}` : about}`;
  return i18n.exists(key) ? <p>{t(key)}</p> : null;
}

/** The field the sides differ in. A dispute has none of its own; it is about the original's. */
function contestedField({ type, field, previous }: ConflictData) {
  if (field || type !== 'resolution') return field;
  return (
    previous?.field ?? previous?.sides.find((side) => side.field)?.field ?? null
  );
}

function Body({
  userId,
  data,
  changed,
  onClose,
  ...handlers
}: ResolveProps & { changed: boolean; onClose: () => void }) {
  const texts = useConflictTexts(data.currency);
  const { t } = texts;
  const unknown = conflictTypeKey(data.type) === UNKNOWN_TYPE;
  return (
    <>
      {changed && (
        <p role="alert" className="font-medium">
          {t('conflicts.dialog.changed')}
        </p>
      )}
      <Explanation data={data} />
      {data.units !== null && (
        <p>{t('conflicts.page.units', { count: data.units })}</p>
      )}
      {data.type === 'resolution' ? (
        <Decisions userId={userId} conflict={data} texts={texts} />
      ) : (
        data.sides.length > 0 && <ConflictSides conflict={data} texts={texts} />
      )}
      <CurrentRecords conflict={data} texts={texts} />
      {data.previous && (
        <section
          aria-label={t('conflicts.dialog.previous')}
          className="min-w-0"
        >
          <h3 className="font-semibold">{t('conflicts.dialog.previous')}</h3>
          <Entry entry={data.previous} />
        </section>
      )}
      {data.state === 'needs_review' && data.canResolve && (
        <CheckAgain conflict={data} texts={texts} onLeave={onClose} />
      )}
      {!unknown &&
        (!data.canResolve || data.choices.length === 0 ? (
          <p className="font-medium">
            {t('conflicts.error.RESOLUTION_NOT_ALLOWED')}
          </p>
        ) : (
          <Resolve key={data.token} userId={userId} data={data} {...handlers} />
        ))}
    </>
  );
}

/**
 * One conflict: what happened, its sides, the choices, the preview and Save (spec 012, IPC contract
 * "Screens"). It shows only what the backend sends. Mount it to open it.
 */
export function ConflictDialog({
  userId,
  conflictId,
  onClose,
}: {
  userId: string;
  conflictId: string;
  onClose: () => void;
}) {
  const { t, field: fieldName } = useHistoryTexts();
  const queryClient = useQueryClient();
  // Whatever had the focus gets it back.
  const [opener] = useState(() => document.activeElement as HTMLElement | null);
  const [saving, setSaving] = useState(false);
  const queryKey = conflictKeys.conflict(userId, conflictId);
  const { data: read, refetch } = useQuery({
    queryKey,
    // A closed or hidden conflict is an answer this dialog shows, not an error to report.
    queryFn: () =>
      getConflict(userId, conflictId).then(
        (data) => ({ data, gone: null }),
        (failure: unknown) => {
          if (
            hasCode(failure, 'CONFLICT_CLOSED') ||
            hasCode(failure, 'NOT_FOUND')
          ) {
            return { data: null, gone: failure as BackendError };
          }
          throw failure;
        },
      ),
    gcTime: 0,
  });
  const data = read?.data;
  const gone = saving ? null : read?.gone;

  // The token of the conflict as first shown, and whether it changed since (FR-027).
  const [seen, setSeen] = useState<{ token: string; changed: boolean } | null>(
    null,
  );
  if (data && data.token !== seen?.token)
    setSeen({ token: data.token, changed: seen !== null });
  const [refused, setRefused] = useState(0);

  const title = data
    ? t(conflictTypeKey(data.type))
    : t('conflicts.page.title');

  const field = data && contestedField(data);

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        className="break-words [overflow-wrap:anywhere] md:max-w-3xl"
        onInteractOutside={(event) => event.preventDefault()}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          opener?.focus();
        }}
      >
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>
            {data &&
              [
                data.title,
                field &&
                  t('conflicts.history.concerns', { field: fieldName(field) }),
                data.inventoryName,
              ]
                .filter(Boolean)
                .map((one, index) => (
                  <span key={index} className="block">
                    {one}
                  </span>
                ))}
          </DialogDescription>
        </DialogHeader>
        {gone?.code === 'CONFLICT_CLOSED' ? (
          <>
            <p role="alert" className="font-medium">
              {t('conflicts.error.CONFLICT_CLOSED')}
            </p>
            <HistoryEntry userId={userId} entryId={conflictId} />
          </>
        ) : gone ? (
          <p role="alert">{gone.message}</p>
        ) : (
          data && (
            <Body
              key={`${data.token}:${refused}`}
              userId={userId}
              data={data}
              onClose={onClose}
              changed={!!seen?.changed || refused > 0}
              onStale={() => {
                setRefused((count) => count + 1);
                void refetch();
              }}
              onSaving={setSaving}
              onSaved={() => {
                onClose();
                // The decision may be about the signed-in user (as for a received change).
                void refreshSession();
                // Everything may have changed (FR-007), except this conflict, which is closed now.
                void queryClient.invalidateQueries({
                  predicate: (query) =>
                    !(
                      query.queryKey[0] === queryKey[0] &&
                      query.queryKey[1] === queryKey[1]
                    ),
                });
              }}
            />
          )
        )}
      </DialogContent>
    </Dialog>
  );
}
