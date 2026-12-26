// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { useForm } from 'react-hook-form';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dataChangedChannel, stubBackend } from '../../setup/backend.ts';
import { mergeIntoForm, useRecordChanged, type RecordRef } from '@/hooks/use-record-changed.ts';
import '@/i18n/i18n.ts';

const confirm = vi.fn();
vi.mock('@/context/confirm-context.tsx', () => ({ useConfirm: () => ({ confirm }) }));

type Values = { name: string; phone: string; products: { id: string; quantity: number }[] };

const start: Values = { name: 'Old', phone: '1', products: [{ id: 'a', quantity: 1 }] };
const record: RecordRef[] = [{ type: 'Customer', id: 'c1' }];

let channel: ReturnType<typeof dataChangedChannel>;

function setup(load: () => Promise<Values | null | undefined>, records: RecordRef[] | null = record) {
  return renderHook(() => {
    const form = useForm<Values>({ defaultValues: start });
    const changed = useRecordChanged<Values>({
      records,
      load,
      apply: (fresh) => mergeIntoForm(form, fresh),
    });
    return { form, changed };
  });
}

const emit = (records: RecordRef[] = record) => act(async () => channel.emit(records));

beforeEach(() => {
  channel = dataChangedChannel();
  stubBackend({ onDataChanged: channel.onDataChanged });
  confirm.mockReset().mockResolvedValue(true);
});
afterEach(cleanup);

describe('useRecordChanged', () => {
  it('refreshes the untouched fields, keeps the edited ones and asks before saving', async () => {
    const fresh: Values = { name: 'New', phone: '2', products: [{ id: 'b', quantity: 5 }] };
    const { result } = setup(() => Promise.resolve(fresh));
    act(() => result.current.form.setValue('name', 'Mine', { shouldDirty: true }));

    await emit();

    await waitFor(() => expect(result.current.changed.notice).toBe('changed'));
    expect(result.current.form.getValues()).toEqual({ ...fresh, name: 'Mine' });
    confirm.mockResolvedValueOnce(false);
    await act(async () => expect(await result.current.changed.canSave()).toBe(false));
    expect(result.current.changed.notice).toBe('changed');
    await act(async () => expect(await result.current.changed.canSave()).toBe(true));
    expect(confirm).toHaveBeenCalledTimes(2);
    // Accepted once, so the next save of the same state does not ask again.
    await act(async () => expect(await result.current.changed.canSave()).toBe(true));
    expect(confirm).toHaveBeenCalledTimes(2);
  });

  it('asks once when saving again while the question is open, and lets only one save go on', async () => {
    let answer: (accepted: boolean) => void = () => {};
    confirm.mockImplementation(() => new Promise<boolean>((resolve) => { answer = resolve; }));
    const { result } = setup(() => Promise.resolve({ ...start, phone: '2' }));
    await emit();

    let first!: Promise<boolean>;
    let second!: Promise<boolean>;
    await act(async () => {
      first = result.current.changed.canSave();
      second = result.current.changed.canSave();
    });
    await act(async () => answer(true));

    expect(confirm).toHaveBeenCalledTimes(1);
    expect(await second).toBe(false);
    expect(await first).toBe(true);
  });

  it('keeps an edited list of lines whole', async () => {
    const { result } = setup(() =>
      Promise.resolve({ ...start, products: [{ id: 'b', quantity: 9 }] }),
    );
    const mine = [{ id: 'a', quantity: 3 }];
    act(() => result.current.form.setValue('products', mine, { shouldDirty: true }));

    await emit();

    expect(result.current.form.getValues('products')).toEqual(mine);
    expect(result.current.changed.notice).toBe('changed');
  });

  it('asks again when another change arrives after one was accepted', async () => {
    let phone = '2';
    const { result } = setup(() => Promise.resolve({ ...start, phone }));
    await emit();
    await act(async () => void (await result.current.changed.canSave()));

    phone = '3';
    await emit();
    await act(async () => void (await result.current.changed.canSave()));

    expect(confirm).toHaveBeenCalledTimes(2);
  });

  it('matches an empty list, and says nothing when the record reads the same', async () => {
    const load = vi.fn(() => Promise.resolve(start));
    const { result } = setup(load);

    await emit([]);

    expect(load).toHaveBeenCalledTimes(1);
    expect(result.current.changed.notice).toBeNull();
    await act(async () => expect(await result.current.changed.canSave()).toBe(true));
    expect(confirm).not.toHaveBeenCalled();
  });

  it('ignores other records, and everything while nothing is being edited', async () => {
    const load = vi.fn(() => Promise.resolve(start));
    setup(load);
    await emit([{ type: 'Customer', id: 'other' }]);
    setup(load, null);

    await emit([]);

    // Only the first hook listens, and only the empty list concerns it.
    expect(load).toHaveBeenCalledTimes(1);
  });

  it('refuses to save a deleted record and keeps what was typed', async () => {
    const { result } = setup(() => Promise.resolve(null));
    act(() => result.current.form.setValue('name', 'Mine', { shouldDirty: true }));

    await emit();

    await waitFor(() => expect(result.current.changed.notice).toBe('deleted'));
    expect(result.current.form.getValues('name')).toBe('Mine');
    await act(async () => expect(await result.current.changed.canSave()).toBe(false));
    expect(confirm).not.toHaveBeenCalled();
  });

  it.each([
    ['cannot be read', () => Promise.resolve(undefined)],
    ['fails to load', () => Promise.reject(new Error('no'))],
  ])('warns when the record %s', async (_, load) => {
    const { result } = setup(load);

    await emit();

    await waitFor(() => expect(result.current.changed.notice).toBe('changed'));
  });

  it('waits for a refresh in progress before saving, and drops an outdated one', async () => {
    const resolvers: ((values: Values | null) => void)[] = [];
    const { result } = setup(() => new Promise((resolve) => resolvers.push(resolve)));
    await emit();
    await emit();
    let saved: boolean | undefined;
    act(() => {
      void result.current.changed.canSave().then((value) => {
        saved = value;
      });
    });

    await act(async () => resolvers[1]({ ...start, phone: '3' }));
    await act(async () => resolvers[0](null));

    await waitFor(() => expect(saved).toBe(true));
    expect(result.current.form.getValues('phone')).toBe('3');
    expect(result.current.changed.notice).toBeNull();
    expect(confirm).toHaveBeenCalledTimes(1);
  });
});
