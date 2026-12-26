import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { FieldValues, Path, PathValue, UseFormReturn } from 'react-hook-form';
import { useTranslation } from 'react-i18next';
import { useConfirm } from '@/context/confirm-context.tsx';
import { backend, type RecordRef } from '@/lib/backend.ts';

export type { RecordRef };
export type RecordNotice = 'changed' | 'deleted';

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/**
 * Gives a form the record's fresh values: an untouched field takes the new one and an edited field keeps
 * what was typed. A list such as the lines of a sale is one field, so lines are never mixed.
 * Returns whether the record reads differently from what the form was filled with.
 */
export function mergeIntoForm<T extends FieldValues>(form: UseFormReturn<T>, fresh: Partial<T>): boolean {
  const before = (form.formState.defaultValues ?? {}) as Record<string, unknown>;
  const next = fresh as Record<string, unknown>;
  if (Object.keys(next).every((key) => same(next[key], before[key]))) return false;

  const current = form.getValues() as Record<string, unknown>;
  const typed = Object.keys(current).filter((key) => !same(current[key], before[key]));
  form.reset({ ...before, ...next } as unknown as T);
  for (const key of typed) {
    form.setValue(key as Path<T>, current[key] as PathValue<T, Path<T>>, { shouldDirty: true });
  }
  return true;
}

/**
 * Watches the record an open edit dialog is filled with (spec 011 FR-006, research R14).
 *
 * `records` is null while nothing is being edited. `load` reads the record again: null means it is
 * deleted, and undefined that it cannot be read. `apply` puts the fresh values in the form and returns
 * whether they differ. `canSave` is called before saving: it waits for a refresh in progress, refuses a
 * deleted record and asks about a changed one.
 */
export function useRecordChanged<T>({
  records,
  load,
  apply,
}: {
  records: RecordRef[] | null;
  load: () => Promise<T | null | undefined>;
  apply: (fresh: T) => boolean;
}) {
  const { t } = useTranslation();
  const confirm = useConfirm()?.confirm;
  const [notice, setNotice] = useState<RecordNotice | null>(null);
  const noticeRef = useRef<RecordNotice | null>(null);
  /** Counts the changes seen, so that only the newest load counts and a newer change is asked about. */
  const revision = useRef(0);
  const pending = useRef<Promise<void>>(Promise.resolve());
  const asking = useRef(false);
  const latest = useRef({ records, load, apply });
  useLayoutEffect(() => {
    latest.current = { records, load, apply };
  });

  const show = useCallback((value: RecordNotice | null) => {
    noticeRef.current = value;
    setNotice(value);
  }, []);

  const key = records?.map((record) => `${record.type}:${record.id}`).join() ?? '';

  useEffect(() => {
    if (!key) return;
    const unsubscribe = backend.onDataChanged((changed) => {
      const concerns =
        changed.length === 0 ||
        changed.some((one) =>
          latest.current.records?.some((mine) => mine.type === one.type && mine.id === one.id),
        );
      if (!concerns) return;
      const mine = ++revision.current;
      pending.current = latest.current
        .load()
        .catch(() => undefined)
        .then((fresh) => {
          if (mine !== revision.current) return;
          if (fresh === null) show('deleted');
          else if (fresh === undefined || latest.current.apply(fresh)) show('changed');
          else if (noticeRef.current === 'deleted') show('changed');
        });
    });
    return () => {
      unsubscribe();
      revision.current += 1;
      pending.current = Promise.resolve();
      show(null);
    };
  }, [key, show]);

  const canSave = useCallback(async (): Promise<boolean> => {
    for (;;) {
      let waited: Promise<void>;
      do {
        waited = pending.current;
        await waited;
      } while (waited !== pending.current);

      if (noticeRef.current === 'deleted') return false;
      if (noticeRef.current !== 'changed') return true;

      // Questions queue (spec 012 FR-003), so a second save must not ask again and then save twice.
      if (asking.current) return false;
      asking.current = true;
      const asked = revision.current;
      const accepted = await confirm?.({
        title: t('Confirmation'),
        message: t('This record changed while you were editing it. Save anyway?'),
      });
      asking.current = false;
      if (!accepted) return false;
      if (asked === revision.current) {
        show(null);
        return true;
      }
    }
  }, [confirm, show, t]);

  return { notice, canSave };
}
