// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import i18n from 'i18next';
import { MemoryRouter, useLocation } from 'react-router';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { ConflictDialog } from '@/components/conflicts/conflict-dialog.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import '@/i18n/i18n.ts';
import { BackendError, type BackendErrorCode } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useInventoryStore } from '@/store/inventory.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const ok = <T,>(data: T) => ({ success: true as const, data });
const fail = (code: BackendErrorCode) => Promise.reject(new BackendError(code));
const device = { kind: 'this' as const, number: null };
const other = { kind: 'other' as const, number: null };
const at = '2026-12-01T10:00:00.000Z';
const side = (key: string, userName: string, applied = false) => ({
  device,
  userName,
  at,
  key,
  applied,
  deleted: false,
  value: null,
  field: null,
  differs: [] as string[],
});
const option = (kind: string, options: unknown[] = [], confirm = false) => ({
  kind,
  available: true,
  reason: null,
  options,
  confirm,
});
const target = (recordType: string, id: string, title: string, amount: number | null = null) => ({
  recordType,
  id,
  title,
  amount,
});

function conflict(more: Record<string, unknown> = {}) {
  return {
    id: 'c1',
    type: 'edit_delete',
    field: null,
    state: 'open',
    title: 'Mona',
    inventoryId: 'i2',
    inventoryName: 'Main store',
    makers: [],
    since: at,
    units: null,
    canResolve: true,
    token: 't1',
    currency: 'EGP',
    sides: [side('d1:1', 'Sara', true), side('d2:1', 'Omar')],
    records: [] as unknown[],
    choices: [option('delete', [], true)],
    previous: null as unknown,
    ...more,
  };
}

const entry = (more: Record<string, unknown> = {}) => ({
  id: 'e1',
  type: 'edit_delete',
  title: 'Mona',
  inventoryName: null,
  choice: 'keep',
  userName: 'Huda',
  device: other,
  at,
  source: 'decision',
  used: true,
  field: null,
  currency: 'EGP',
  sides: [],
  values: [],
  changes: [],
  cut: 0,
  deletes: [],
  alsoBy: [],
  reason: null,
  ...more,
});

let details: ReturnType<typeof conflict>;
let entries: Record<string, ReturnType<typeof entry>>;
let getConflict = vi.fn();
let previewResolution = vi.fn();
let resolveConflict = vi.fn();
let client = createAppQueryClient();
const closed = vi.fn();

function Address() {
  return <output data-testid="at">{useLocation().pathname}</output>;
}

async function open() {
  render(
    <MemoryRouter initialEntries={['/conflicts']}>
      <QueryClientProvider client={client}>
        <ConfirmProvider>
          <ConflictDialog userId="u1" conflictId="c1" onClose={closed} />
          <Address />
        </ConfirmProvider>
      </QueryClientProvider>
    </MemoryRouter>,
  );
  await screen.findByText('Main store');
  return screen.getByRole('dialog');
}

/** A change from another device reaches this one, as `DataChanged` makes every query stale. */
const received = () => act(async () => void (await client.invalidateQueries()));
const radio = (name: RegExp) => screen.getByRole('radio', { name }) as HTMLInputElement;
const button = (name: string | RegExp) => screen.getByRole('button', { name }) as HTMLButtonElement;
const reviewAndSave = async () => {
  await waitFor(() => expect(button('Review').disabled).toBe(false));
  fireEvent.click(button('Review'));
  await screen.findByRole('region', { name: 'What saving will do' });
  await waitFor(() => expect(button('Save').disabled).toBe(false));
  fireEvent.click(button('Save'));
};

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useCurrentUserStore.setState({ currentUser: { id: 'u1', role: 'admin' } as never });
  useInventoryStore.getState().setActiveInventoryId('i1');
  closed.mockReset();
  client = createAppQueryClient();
  details = conflict();
  entries = {};
  getConflict = vi.fn(async () => ok(details));
  previewResolution = vi.fn(async () =>
    ok({ token: 'p1', changes: [], deletes: [], removedPayments: 0, problems: [] }),
  );
  resolveConflict = vi.fn(async () => ok(entry()));
  stubBackend({
    getConflict: (...args: unknown[]) => getConflict(...args),
    previewResolution,
    resolveConflict,
    getConflictHistory: vi.fn(async (_u: string, id: string) =>
      entries[id] ? ok(entries[id]) : fail('NOT_FOUND'),
    ),
  });
});

afterEach(cleanup);

describe('conflict dialog: resolved while open (FR-048)', () => {
  it('says who decided and how, and leaves nothing to save', async () => {
    await open();
    fireEvent.click(radio(/^Delete it/));

    entries.c1 = entry();
    getConflict = vi.fn(async () => fail('CONFLICT_CLOSED'));
    await received();

    await screen.findByText(/Huda/);
    const dialog = screen.getByRole('dialog');
    expect(dialog.textContent).toContain('This has already been settled.');
    expect(dialog.textContent).toContain('Kept it');
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    expect(screen.getByRole('alert').textContent).toContain('This has already been settled.');
  });

  it('does not save when it is settled while the confirmation is open', async () => {
    await open();
    fireEvent.click(radio(/^Delete it/));
    await reviewAndSave();
    const question = await screen.findByRole('dialog', { name: 'Please confirm' });

    entries.c1 = entry();
    getConflict = vi.fn(async () => fail('CONFLICT_CLOSED'));
    await received();
    await screen.findByText(/Huda/);
    fireEvent.click(within(question).getByRole('button', { name: 'Save' }));

    await act(async () => {});
    expect(resolveConflict).not.toHaveBeenCalled();
    expect(closed).not.toHaveBeenCalled();
  });

  it('does not save when it changed while the confirmation is open', async () => {
    await open();
    fireEvent.click(radio(/^Delete it/));
    await reviewAndSave();
    const question = await screen.findByRole('dialog', { name: 'Please confirm' });

    details = conflict({ token: 't2' });
    await received();
    await screen.findByText(/This has changed since you opened it/);
    fireEvent.click(within(question).getByRole('button', { name: 'Save' }));

    await act(async () => {});
    expect(resolveConflict).not.toHaveBeenCalled();
  });
});

describe('conflict dialog: changed while open', () => {
  it('says so and clears the choice and its preview', async () => {
    await open();
    fireEvent.click(radio(/^Delete it/));
    fireEvent.click(button('Review'));
    await screen.findByRole('region', { name: 'What saving will do' });

    details = conflict({ token: 't2' });
    await received();

    await screen.findByText(/This has changed since you opened it/);
    expect(radio(/^Delete it/).checked).toBe(false);
    expect(screen.queryByRole('region', { name: 'What saving will do' })).toBeNull();
    expect(button('Save').disabled).toBe(true);
  });
});

describe('conflict dialog: two decisions', () => {
  beforeEach(() => {
    details = conflict({
      type: 'resolution',
      choices: [option('adopt', [target('Side', 'd1:1', 'Sara'), target('Side', 'd2:1', 'Omar')])],
      previous: entry({ userName: 'Sara', choice: 'keep' }),
    });
    entries = {
      'd1:1': entry({ userName: 'Sara', choice: 'keep' }),
      'd2:1': entry({ userName: 'Omar', choice: 'delete', used: false }),
    };
  });

  it('shows both side by side: who, what each decided and which applies', async () => {
    await open();

    const region = screen.getByRole('region', { name: 'The decisions' });
    await within(region).findByText('Deleted it');
    const [first, second] = within(region).getAllByRole('listitem');
    expect(first!.textContent).toMatch(/Sara · This device/);
    expect(first!.textContent).toContain('Kept it');
    expect(first!.textContent).toContain('Applies now');
    expect(second!.textContent).toMatch(/Omar · This device/);
    expect(second!.textContent).toContain('Deleted it');
    expect(second!.textContent).not.toContain('Applies now');
    expect(region.querySelector('ul')!.className).toContain('md:grid-cols-2');
    // The decisions are not listed a second time as plain sides.
    expect(screen.queryByRole('region', { name: 'Original changes' })).toBeNull();
  });

  const valued = () => {
    const text = (value: string) => ({ kind: 'text', value });
    details.sides = [
      { ...side('d1:1', 'Sara', true), value: text('Nile St'), differs: ['value', 'deleted'] },
      { ...side('d2:1', 'Omar'), deleted: true, differs: ['value', 'deleted'] },
    ] as never;
  };

  it('marks what differs, by icon, weight and words, as for other sides', async () => {
    valued();
    await open();

    const region = screen.getByRole('region', { name: 'The decisions' });
    const [first, second] = within(region).getAllByRole('listitem');
    await within(second!).findByText('Deleted it');
    expect(first!.textContent).toContain('Different: ');
    expect(within(first!).getByText('Nile St', { exact: false }).closest('.font-bold')).toBeTruthy();
    expect(first!.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(within(second!).getByText('Deleted it', { exact: false }).closest('.font-bold')).toBeTruthy();
  });

  it('says a value once, and keeps it when the decision is not listed', async () => {
    valued();
    entries = {
      'd1:1': entry({ choice: 'value', values: [{ field: 'address', value: { kind: 'text', value: 'Nile St' } }] }),
    };
    await open();

    const region = screen.getByRole('region', { name: 'The decisions' });
    const [first, second] = within(region).getAllByRole('listitem');
    await within(first!).findByText(/Address/);
    expect(first!.textContent!.match(/Nile St/g)).toHaveLength(1);
    expect(second!.textContent).toContain('Deleted it');

    entries = {};
    await received();
    await waitFor(() => expect(first!.textContent).toContain('Nile St'));
  });

  it('adopts one, which is named by what it decided', async () => {
    await open();
    fireEvent.click(radio(/^Use one of the decisions/));
    await waitFor(() => expect(radio(/Omar/).closest('label')!.textContent).toContain('Deleted it'));
    fireEvent.click(radio(/Omar/));
    await reviewAndSave();

    await waitFor(() => expect(resolveConflict).toHaveBeenCalled());
    expect(resolveConflict.mock.calls[0]?.[3]).toEqual({ kind: 'adopt', side: 'd2:1', also: null });
  });
});

describe('conflict dialog: check again', () => {
  const shortage = () =>
    conflict({
      type: 'shortage',
      state: 'needs_review',
      sides: [side('d1:1', 'Sara', true)],
      records: [
        {
          recordType: 'ProductBatch',
          recordId: 'b1',
          title: 'Milk',
          figures: [{ field: 'quantity', value: { kind: 'number', value: 4 } }],
        },
      ],
      choices: [option('confirm', [target('ProductBatch', 'b1', 'Milk', 4)])],
      previous: entry({
        type: 'shortage',
        choice: 'cover',
        changes: [
          {
            recordType: 'Sale',
            recordId: 's1',
            title: 'Mona',
            field: 'quantity',
            before: { kind: 'number', value: 5 },
            after: { kind: 'number', value: 2 },
          },
        ],
      }),
    });

  it('shows what was decided and the stock now, and takes real counts with a calculation', async () => {
    details = shortage();
    const dialog = await open();

    expect(dialog.textContent).toContain('Please check the decision');
    expect(screen.getByRole('region', { name: 'The earlier decision' }).textContent).toContain('5');
    expect(screen.getByRole('region', { name: 'As it is now' }).textContent).toContain('4');
    // Said before any choice (FR-047a).
    expect(dialog.textContent).toContain('Cancelled or reduced sales are not brought back.');
    fireEvent.click(radio(/^Confirm the decision/));
    const field = screen.getByRole('textbox', { name: /Real count of batch 1/ });
    fireEvent.input(field, { target: { value: '3+2' } });
    fireEvent.blur(field);
    await reviewAndSave();

    await waitFor(() => expect(resolveConflict).toHaveBeenCalled());
    expect(resolveConflict.mock.calls[0]?.[3]).toEqual({ kind: 'confirm', counts: { b1: 5 } });
    expect(screen.queryByRole('button', { name: /^Open / })).toBeNull();
  });

  it('knows a shortage by its type, also when none of its batches is left', async () => {
    details = shortage();
    details.choices = [option('confirm')];
    const dialog = await open();

    expect(dialog.textContent).toContain('Cancelled or reduced sales are not brought back.');
    expect(screen.queryByRole('button', { name: /^Open / })).toBeNull();
  });

  it('links to the records of another type, in the inventory of the conflict', async () => {
    details = conflict({
      state: 'needs_review',
      records: [{ recordType: 'Customer', recordId: 'r1', title: 'Mona', figures: [] }],
      choices: [option('confirm')],
      previous: entry(),
    });
    await open();

    fireEvent.click(button('Open Customer: Mona'));

    expect(screen.getByTestId('at').textContent).toBe('/customers');
    expect(useInventoryStore.getState().activeInventoryId).toBe('i2');
    expect(closed).toHaveBeenCalled();
    expect(resolveConflict).not.toHaveBeenCalled();
  });
});
