// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import i18n from 'i18next';
import { useState } from 'react';
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { ConflictDialog } from '@/components/conflicts/conflict-dialog.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import '@/i18n/i18n.ts';
import ar from '@/i18n/locales/ar.ts';
import en from '@/i18n/locales/en.ts';
import { BackendError, type BackendErrorCode } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const ok = <T,>(data: T) => ({ success: true as const, data });
const fail = (code: BackendErrorCode) => Promise.reject(new BackendError(code));

const device = { kind: 'this' as const, number: null };
const maker = (userName: string) => ({
  device,
  userName,
  at: '2026-12-01T10:00:00.000Z',
});
const option = (kind: string, more: Record<string, unknown> = {}) => ({
  kind,
  available: true,
  reason: null,
  options: [] as unknown[],
  confirm: false,
  ...more,
});
const target = (
  recordType: string,
  id: string,
  title: string,
  amount: number | null = null,
) => ({
  recordType,
  id,
  title,
  amount,
});
const side = (
  key: string,
  userName: string,
  value: unknown,
  applied = false,
) => ({
  ...maker(userName),
  key,
  applied,
  deleted: false,
  value,
  field: null,
  differs: ['value'],
});

function conflict(more: Record<string, unknown> = {}) {
  return {
    id: 'c1',
    type: 'shortage',
    field: null,
    state: 'open',
    title: 'Milk',
    inventoryId: 'i1',
    inventoryName: 'Main store',
    makers: [maker('Sara')],
    since: '2026-12-01T10:00:00.000Z',
    units: 3,
    canResolve: true,
    token: 't1',
    currency: 'EGP',
    sides: [
      side('d1:1', 'Sara', { kind: 'number', value: 3 }, true),
      side('d2:1', 'Omar', { kind: 'number', value: 3 }),
    ],
    records: [
      {
        recordType: 'ProductBatch',
        recordId: 'b1',
        title: 'Milk',
        figures: [{ field: 'quantity', value: { kind: 'number', value: 0 } }],
      },
    ],
    choices: [
      option('cover', {
        confirm: true,
        options: [
          target('Sale', 's1', 'Mona', 3),
          target('ProductBatch', 'b2', 'Milk', 3),
        ],
      }),
    ],
    previous: null,
    ...more,
  };
}

const preview = (more: Record<string, unknown> = {}) => ({
  token: 'p1',
  changes: [],
  deletes: [],
  removedPayments: 0,
  problems: [],
  ...more,
});

const history = (more: Record<string, unknown> = {}) => ({
  id: 'e1',
  type: 'shortage',
  title: 'Milk',
  inventoryName: 'Main store',
  choice: 'cover',
  userName: 'Huda',
  device,
  at: '2026-12-02T10:00:00.000Z',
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
let getConflict = vi.fn();
let previewResolution = vi.fn();
let resolveConflict = vi.fn();
let client = createAppQueryClient();
const closed = vi.fn();

/** The units of the short batch that `parts` leave uncovered, as the backend counts them. */
const uncovered = (missing: number) =>
  vi.fn(
    async (
      _u: string,
      _id: string,
      choice: { parts: { how: string; units?: number }[] },
    ) =>
      ok(
        Math.max(
          0,
          missing -
            choice.parts.reduce(
              (sum, part) =>
                sum + (part.how === 'cancel' ? 3 : (part.units ?? 0)),
              0,
            ),
        ),
      ),
  );

function stub(missing = 3, more: Record<string, unknown> = {}) {
  getConflict = vi.fn(async () => ok(details));
  previewResolution = vi.fn(async () => ok(preview()));
  resolveConflict = vi.fn(async () => ok(history()));
  stubBackend({
    getConflict,
    previewResolution,
    resolveConflict,
    getUncoveredUnits: uncovered(missing),
    getConflictHistory: vi.fn(async () => ok(history())),
    // The sale also sold another batch, so taking off all of this one leaves it something.
    getAllSaleItems: vi.fn(async () =>
      ok([
        { batchId: 'b1', quantity: 3 },
        { batchId: 'bx', quantity: 2 },
      ]),
    ),
    getSalePayments: vi.fn(async () =>
      ok([
        {
          id: 'pay1',
          createdAt: '2026-12-01T10:00:00.000Z',
          amount: 30,
          kind: 'payment',
          userName: 'Sara',
        },
      ]),
    ),
    ...more,
  });
}

function Host() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        entry
      </button>
      {open && (
        <ConflictDialog
          userId="u1"
          conflictId="c1"
          onClose={() => {
            closed();
            setOpen(false);
          }}
        />
      )}
    </>
  );
}

async function open() {
  render(
    <QueryClientProvider client={client}>
      <ConfirmProvider>
        <Host />
      </ConfirmProvider>
    </QueryClientProvider>,
  );
  const entry = screen.getByRole('button', { name: 'entry' });
  entry.focus();
  fireEvent.click(entry);
  await screen.findByText('Main store');
  return entry;
}

const dialog = () =>
  screen.getByRole('dialog', {
    name: /not enough stock|items|deleted|paid|field|stock counts|decided/i,
  });
const radio = (name: RegExp) => screen.getByRole('radio', { name });
const pick = (name: RegExp) => fireEvent.click(radio(name));
const type = (label: RegExp, value: string) =>
  fireEvent.input(screen.getByRole('textbox', { name: label }), {
    target: { value },
  });
const button = (name: string | RegExp) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
const saveButton = () => button('Save');
const reviewButton = () => button('Review');
const review = async () => {
  await waitFor(() => expect(reviewButton().disabled).toBe(false));
  fireEvent.click(reviewButton());
  await screen.findByRole('region', { name: 'What saving will do' });
};
const save = async () => {
  await waitFor(() => expect(saveButton().disabled).toBe(false));
  fireEvent.click(saveButton());
};
const question = () => screen.queryByRole('dialog', { name: 'Please confirm' });
const saved = () => resolveConflict.mock.calls[0]?.[3];

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  // The product list scrolls to its selection; jsdom has no layout.
  Element.prototype.scrollIntoView ??= () => {};
});

beforeEach(async () => {
  await i18n.changeLanguage('en');
  closed.mockReset();
  client = createAppQueryClient();
  details = conflict();
  stub();
});

afterEach(cleanup);

describe('conflict dialog: opening', () => {
  it('7: shows both sides with no choice selected and Save unavailable', async () => {
    await open();

    expect(
      screen
        .getAllByRole('radio')
        .filter((one) => (one as HTMLInputElement).checked),
    ).toHaveLength(0);
    expect(saveButton().disabled).toBe(true);
    expect(dialog().textContent).toMatch(/Sara · This device/);
    expect(dialog().textContent).toMatch(/Omar · This device/);
    expect(dialog().textContent).toMatch(/Applies now/);
    // What happened (FR-021).
    expect(dialog().textContent).toMatch(
      /more units were sold than there were/i,
    );
  });

  it('shows an unavailable choice with its reason', async () => {
    details = conflict({
      type: 'edit_delete',
      units: null,
      choices: [
        option('keep'),
        option('delete', {
          available: false,
          reason: 'CUSTOMER_HAS_SALES',
          confirm: true,
        }),
      ],
    });
    await open();

    expect((radio(/^Delete it/) as HTMLInputElement).disabled).toBe(true);
    expect(dialog().textContent).toContain(
      'Cannot delete a customer who has sales',
    );
  });

  it('says that an admin needs to decide, with the sides and no choices', async () => {
    details = conflict({ canResolve: false, choices: [] });
    await open();

    expect(dialog().textContent).toContain('An admin needs to decide this');
    expect(dialog().textContent).toMatch(/Omar/);
    expect(screen.queryByRole('radio')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Review' })).toBeNull();
  });

  it('asks for an update for a type it does not know', async () => {
    details = conflict({ type: 'from_the_future', choices: [] });
    render(
      <QueryClientProvider client={client}>
        <ConfirmProvider>
          <ConflictDialog userId="u1" conflictId="c1" onClose={closed} />
        </ConfirmProvider>
      </QueryClientProvider>,
    );

    await screen.findByRole('dialog', {
      name: 'Update the app to resolve this',
    });
    expect(screen.queryByRole('radio')).toBeNull();
  });

  it('says who settled a conflict that is closed by now', async () => {
    stub(3, { getConflict: vi.fn(async () => fail('CONFLICT_CLOSED')) });
    render(
      <QueryClientProvider client={client}>
        <ConfirmProvider>
          <ConflictDialog userId="u1" conflictId="c1" onClose={closed} />
        </ConfirmProvider>
      </QueryClientProvider>,
    );

    await screen.findByText(/Huda/);
    expect(screen.getByRole('dialog').textContent).toContain(
      'This has already been settled.',
    );
    expect(screen.getByRole('dialog').textContent).toContain(
      'Missing units covered',
    );
  });
});

describe('conflict dialog: closing', () => {
  it('9: changes nothing and returns focus to the entry', async () => {
    const entry = await open();
    pick(/^Cover the missing units/);

    fireEvent.click(button('Close'));

    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(closed).toHaveBeenCalledTimes(1);
    expect(previewResolution).not.toHaveBeenCalled();
    expect(resolveConflict).not.toHaveBeenCalled();
    await waitFor(() => expect(document.activeElement).toBe(entry));
  });
});

describe('conflict dialog: a shortage', () => {
  it('15: shows the uncovered units and saves only when there are none', async () => {
    details = conflict({ units: 5 });
    stub(5);
    await open();
    pick(/^Cover the missing units/);

    type(/from Milk/, '3');
    await screen.findByText('Units still uncovered: 2');
    expect(reviewButton().disabled).toBe(true);
    expect(saveButton().disabled).toBe(true);

    type(/handed over/i, '2');
    await screen.findByText('Units still uncovered: 0');
    await review();
    await save();

    await waitFor(() => expect(closed).toHaveBeenCalled());
    expect(resolveConflict).toHaveBeenCalledTimes(1);
    expect(resolveConflict.mock.calls[0]).toEqual([
      'u1',
      'c1',
      'p1',
      {
        kind: 'cover',
        parts: [
          { how: 'handed_over', batchId: 'b1', units: 2 },
          { how: 'other_batch', batchId: 'b1', otherBatchId: 'b2', units: 3 },
        ],
        also: null,
      },
    ]);
  });

  describe('with no sale linked, words it by cause', () => {
    const noSale = [option('cover', { options: [target('ProductBatch', 'b2', 'Milk', 3)] })];
    const taken = (key: string, userName: string, more: Record<string, unknown> = {}) => ({
      ...side(key, userName, { kind: 'number', value: 3 }),
      ...more,
    });
    const deletedPurchase = () => [
      // The backend counts no units of a delete.
      taken('d1:1', 'Sara', { deleted: true, value: null }),
      taken('d2:1', 'Omar', { applied: true }),
    ];
    const lowered = () => [taken('d1:1', 'Sara')];
    const shown = async () => {
      await open();
      pick(/^Cover the missing units/);
      return dialog().textContent!;
    };

    it('a deleted purchase', async () => {
      details = conflict({ choices: noSale, sides: deletedPurchase() });
      const text = await shown();

      expect(text).toContain('A purchase was deleted, but some of its units were already gone from the stock.');
      expect(screen.getByRole('textbox', { name: 'Units of the deleted purchase already handed over' })).toBeTruthy();
      expect(text).toContain('Choose this if goods of the deleted purchase had already been taken from the shop.');
      expect(text).toContain('Units taken out: 3');
      expect(text).not.toMatch(/sold/i);
    });

    it('a lowered stock, claiming neither a sale nor a count', async () => {
      details = conflict({ choices: noSale, sides: lowered() });
      const text = await shown();

      expect(text).toContain('The recorded stock of this batch was lowered by more units than it had.');
      expect(text).toContain('Choose this if the units really are gone from the shop.');
      expect(screen.getByRole('textbox', { name: 'Units handed over although the stock was lowered' })).toBeTruthy();
      expect(text).toContain('Units taken out: 3');
      expect(text).not.toMatch(/sold|was counted|purchase was deleted/i);
    });

    it('both causes together, as a lowered stock', async () => {
      details = conflict({
        choices: noSale,
        sides: [taken('d1:1', 'Sara', { deleted: true }), taken('d2:1', 'Omar')],
      });
      const text = await shown();

      expect(text).toContain('The recorded stock of this batch was lowered by more units than it had.');
    });

    it('in Arabic', async () => {
      await i18n.changeLanguage('ar');
      details = conflict({ choices: noSale, sides: deletedPurchase() });
      getConflict.mockClear();
      await open();

      expect(screen.getByRole('dialog').textContent).toContain('تم حذف عملية شراء');
    });

    it('keeps the usual words when a sale is linked', async () => {
      details = conflict({ sides: deletedPurchase() });
      const text = await shown();

      expect(text).toContain('More units were sold than there were in stock.');
      expect(text).not.toContain('No sale is linked.');
    });

    it('keeps the usual words for a user who is sent no choices', async () => {
      details = conflict({ choices: [], canResolve: false, sides: deletedPurchase() });
      await open();

      expect(dialog().textContent).toContain('More units were sold than there were in stock.');
    });
  });

  it('5: reducing a paid sale asks about the extra money before saving', async () => {
    previewResolution.mockImplementation(async (_u, _i, _t, choice) =>
      ok(
        choice.also
          ? preview({ token: 'p2' })
          : preview({
              problems: [
                {
                  code: 'EXTRA_MONEY',
                  recordType: 'Sale',
                  recordId: 's1',
                  title: 'Mona',
                  amount: 30,
                  sales: [],
                  batches: [],
                },
              ],
            }),
      ),
    );
    await open();
    pick(/^Cover the missing units/);
    type(/Take off the sale of Mona/, '3');
    await review();

    expect(dialog().textContent).toContain('Mona');
    expect(saveButton().disabled).toBe(true);

    pick(/given back/);
    expect(
      screen.queryByRole('region', { name: 'What saving will do' }),
    ).toBeNull();
    await review();
    await save();

    await waitFor(() => expect(resolveConflict).toHaveBeenCalled());
    expect(resolveConflict.mock.calls[0]?.[2]).toBe('p2');
    expect(saved().also).toEqual({ money: { s1: 'returned' }, cover: [] });
  });

  it('removes any preview when the choice changes', async () => {
    await open();
    pick(/^Cover the missing units/);
    type(/handed over/i, '3');
    await review();

    type(/handed over/i, '2');

    await waitFor(() =>
      expect(
        screen.queryByRole('region', { name: 'What saving will do' }),
      ).toBeNull(),
    );
    expect(saveButton().disabled).toBe(true);
  });

  it('moves focus to the preview, which is announced', async () => {
    await open();
    pick(/^Cover the missing units/);
    type(/handed over/i, '3');
    await review();

    const region = screen.getByRole('region', { name: 'What saving will do' });
    await waitFor(() => expect(document.activeElement).toBe(region));
    expect(region.getAttribute('aria-live')).toBe('polite');
  });
});

describe('conflict dialog: confirmations (8)', () => {
  it('does not ask when nothing is cancelled, deleted or removed', async () => {
    await open();
    pick(/^Cover the missing units/);
    type(/handed over/i, '3');
    await review();
    await save();

    await waitFor(() => expect(resolveConflict).toHaveBeenCalled());
    expect(question()).toBeNull();
  });

  it('asks before cancelling a sale, and saves only on yes', async () => {
    previewResolution.mockResolvedValue(
      ok(
        preview({
          removedPayments: 30,
          deletes: [{ recordType: 'Sale', count: 1 }],
        }),
      ),
    );
    await open();
    pick(/^Cover the missing units/);
    fireEvent.click(
      screen.getByRole('checkbox', { name: /Cancel the sale of Mona/ }),
    );
    await review();
    await save();

    await waitFor(() => expect(question()).not.toBeNull());
    expect(question()!.textContent).toContain('Sales deleted: 1');
    expect(question()!.textContent).toMatch(/30/);
    fireEvent.click(
      within(question()!).getByRole('button', { name: 'Cancel' }),
    );
    await waitFor(() => expect(question()).toBeNull());
    expect(resolveConflict).not.toHaveBeenCalled();

    await save();
    await waitFor(() => expect(question()).not.toBeNull());
    fireEvent.click(within(question()!).getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(resolveConflict).toHaveBeenCalledTimes(1));
    expect(saved().parts).toEqual([{ how: 'cancel', saleId: 's1' }]);
  });

  it('asks before deleting a record', async () => {
    details = conflict({
      type: 'edit_delete',
      units: null,
      choices: [option('keep'), option('delete', { confirm: true })],
    });
    await open();
    pick(/^Delete it/);
    await review();
    await save();

    await waitFor(() => expect(question()).not.toBeNull());
    expect(resolveConflict).not.toHaveBeenCalled();
  });

  it('asks before removing a payment', async () => {
    details = conflict({
      type: 'payment_range',
      units: null,
      records: [
        { recordType: 'Sale', recordId: 's1', title: 'Mona', figures: [] },
      ],
      choices: [
        option('remove', {
          confirm: true,
          options: [target('Payment', 'pay1', 'Sara', 30)],
        }),
      ],
    });
    await open();
    pick(/^Remove a payment/);
    fireEvent.click(screen.getByRole('checkbox', { name: /Sara/ }));
    await review();
    await save();

    await waitFor(() => expect(question()).not.toBeNull());
    expect(resolveConflict).not.toHaveBeenCalled();
  });

  it('14: says how much is deleted with an inventory, and waits for the answer', async () => {
    details = conflict({
      type: 'add_delete',
      units: null,
      choices: [option('keep'), option('delete', { confirm: true })],
    });
    previewResolution.mockResolvedValue(
      ok(
        preview({
          deletes: [
            { recordType: 'Sale', count: 4 },
            { recordType: 'Purchase', count: 2 },
          ],
        }),
      ),
    );
    await open();
    pick(/^Delete it/);
    await review();

    const region = screen.getByRole('region', { name: 'What saving will do' });
    expect(region.textContent).toContain('Sales deleted: 4');
    expect(region.textContent).toContain('Purchases deleted: 2');
    await save();
    await waitFor(() => expect(question()).not.toBeNull());
    expect(question()!.textContent).toContain('Sales deleted: 4');
    expect(resolveConflict).not.toHaveBeenCalled();
  });
});

describe('conflict dialog: a received change (10)', () => {
  it('refuses to save, shows the new situation and clears the choice', async () => {
    resolveConflict = vi.fn(async () => fail('CONFLICT_CHANGED'));
    stub(3, { resolveConflict, getConflict: vi.fn(async () => ok(details)) });
    await open();
    pick(/^Cover the missing units/);
    type(/handed over/i, '3');
    await review();

    details = conflict({
      token: 't2',
      sides: [side('d3:1', 'Nour', { kind: 'number', value: 3 }, true)],
    });
    await save();

    await screen.findByText(/Nour/);
    expect(dialog().textContent).toContain(
      'This has changed since you opened it',
    );
    expect(
      (radio(/^Cover the missing units/) as HTMLInputElement).checked,
    ).toBe(false);
    expect(saveButton().disabled).toBe(true);
    expect(closed).not.toHaveBeenCalled();
  });

  it('reads the conflict again while open and clears the choice', async () => {
    await open();
    pick(/^Cover the missing units/);

    details = conflict({ token: 't2' });
    await act(async () => void (await client.invalidateQueries()));

    await waitFor(() =>
      expect(
        (radio(/^Cover the missing units/) as HTMLInputElement).checked,
      ).toBe(false),
    );
    expect(dialog().textContent).toContain(
      'This has changed since you opened it',
    );
  });

  it('keeps the choice when nothing about the conflict changed', async () => {
    await open();
    pick(/^Cover the missing units/);

    await act(async () => void (await client.invalidateQueries()));

    expect(
      (radio(/^Cover the missing units/) as HTMLInputElement).checked,
    ).toBe(true);
    expect(dialog().textContent).not.toContain(
      'This has changed since you opened it',
    );
  });
});

describe('conflict dialog texts', () => {
  const texts = (locale: Record<string, unknown>) =>
    Object.entries(locale).filter(([key]) =>
      key.startsWith('conflicts.dialog.'),
    ) as [string, string][];

  it('calls no side left or right, in either language', () => {
    expect(texts(en).length).toBeGreaterThan(0);
    expect(
      texts(en).filter(([, text]) => /\b(left|right)\b/i.test(text)),
    ).toEqual([]);
    expect(
      texts(ar).filter(([, text]) =>
        /(يمين|يسار|أيمن|أيسر|اليمنى|اليسرى)/.test(text),
      ),
    ).toEqual([]);
  });
});

describe('conflict dialog: what tells batches and sales apart', () => {
  const made = {
    productionDate: '2026-02-14T12:00:00.000Z',
    expirationDate: '2027-03-15T12:00:00.000Z',
  };
  const batch = (id: string) => ({
    ...target('ProductBatch', id, 'Milk', 3),
    ...made,
  });
  const mona = {
    ...target('Sale', 's1', 'Mona', 3),
    date: '2026-04-20T12:00:00.000Z',
    total: 150,
  };
  const dates = /Production date: \D*14\D.*2026.*Expiration date: \D*15\D.*2027/;
  const bought = /Date: \D*20\D.*2026.*Total: \D*150/;
  const box = (name: RegExp) => screen.getByRole('textbox', { name });
  const named = (element: HTMLElement) =>
    element.closest('label')?.textContent ??
    (element as HTMLInputElement).labels?.[0]?.textContent ??
    '';

  it('shows the dates of each other batch, and each sale with its date and total', async () => {
    details = conflict({
      choices: [option('cover', { options: [mona, batch('b2')] })],
    });
    await open();
    pick(/^Cover the missing units/);

    expect(named(box(/from Milk/))).toMatch(dates);
    expect(named(box(/Take off the sale of Mona/))).toMatch(bought);
    expect(
      named(screen.getByRole('checkbox', { name: /Cancel the sale of Mona/ })),
    ).toMatch(bought);
  });

  it('shows a side that cannot be kept as unavailable, with the reason', async () => {
    details = conflict({
      type: 'items',
      choices: [
        option('keep_side', {
          options: [
            target('Side', 'd1:1', 'Sara'),
            { ...target('Side', 'd2:1', 'Omar'), reason: 'CHOICE_NOT_AVAILABLE' },
          ],
        }),
      ],
    });
    await open();
    pick(/^Keep one change/);

    const refused = screen.getByRole('radio', { name: /Change 2 · Omar/ });
    expect((refused as HTMLInputElement).disabled).toBe(true);
    const described = refused.getAttribute('aria-describedby') ?? '';
    expect(document.getElementById(described)?.textContent).toMatch(/not available/);
    const other = screen.getByRole('radio', { name: /Change 1 · Sara/ });
    expect((other as HTMLInputElement).disabled).toBe(false);
  });

  it('shows the same for the batches and sales of a problem', async () => {
    details = conflict({
      type: 'items',
      choices: [option('keep_side', { options: [target('Side', 'd2:1', 'Omar')] })],
    });
    previewResolution.mockImplementation(async () =>
      ok(
        preview({
          problems: [
            {
              code: 'MISSING_UNITS',
              recordType: 'ProductBatch',
              recordId: 'b1',
              title: 'Milk',
              amount: 3,
              sales: [mona],
              batches: [batch('b2')],
            },
          ],
        }),
      ),
    );
    await open();
    pick(/^Keep one change/);
    pick(/Change 2 · Omar/);
    await review();

    expect(named(await screen.findByRole('textbox', { name: /from Milk/ }))).toMatch(dates);
    expect(named(box(/Take off the sale of Mona/))).toMatch(bought);
    expect(
      named(screen.getByRole('checkbox', { name: /Cancel the sale of Mona/ })),
    ).toMatch(bought);
  });

  it('shows the dates of each batch whose count is checked again', async () => {
    details = conflict({
      state: 'needs_review',
      choices: [option('confirm', { options: [batch('b1')] })],
    });
    await open();
    pick(/^Confirm the decision/);

    expect(named(box(/Real count of batch 1/))).toMatch(dates);
  });
});

describe('conflict dialog: what each form sends', () => {
  const select = (label: RegExp | string, value: string) =>
    fireEvent.change(screen.getByRole('combobox', { name: label }), {
      target: { value },
    });

  async function sends(
    more: Record<string, unknown>,
    fill: () => void | Promise<void>,
  ) {
    details = conflict({ units: null, ...more });
    await open();
    await fill();
    await review();
    return previewResolution.mock.calls.at(-1)?.[3];
  }

  const priceConflict = {
    type: 'field',
    field: 'unitPrice',
    sides: [
      side('d1:1', 'Sara', { kind: 'number', value: 12 }, true),
      side('d2:1', 'Omar', { kind: 'number', value: 13 }),
    ],
    choices: [
      option('value', {
        options: [
          target('Side', 'd1:1', 'Sara'),
          target('Side', 'd2:1', 'Omar'),
        ],
      }),
    ],
  };

  it('6: the value of a side', async () => {
    const sent = await sends(priceConflict, () => {
      pick(/^Choose the value/);
      pick(/13.*Omar/);
    });

    expect(sent).toEqual({
      kind: 'value',
      side: 'd2:1',
      value: null,
      password: null,
    });
  });

  it('6: a new value, which an emptied field is not', async () => {
    const sent = await sends(priceConflict, async () => {
      pick(/^Choose the value/);
      pick(/Enter another value/);
      type(/New value/, '12');
      type(/New value/, '');
      await waitFor(() => expect(reviewButton().disabled).toBe(true));
      type(/New value/, '12.5');
    });

    expect(sent).toEqual({
      kind: 'value',
      side: null,
      value: 12.5,
      password: null,
    });
  });

  it('never shows a password', async () => {
    details = conflict({
      type: 'field',
      field: 'password',
      units: null,
      sides: [
        side('d1:1', 'Sara', { kind: 'hidden' }, true),
        side('d2:1', 'Omar', { kind: 'hidden' }),
      ],
      choices: [option('value', { options: [target('Side', 'd1:1', 'Sara')] })],
    });
    await open();
    pick(/^Choose the value/);
    expect(radio(/Keep the one set in Change 1 · Sara/)).toBeTruthy();
    pick(/Set a new password/);
    const input = screen.getByLabelText('New password') as HTMLInputElement;
    expect(input.type).toBe('password');
    fireEvent.change(input, { target: { value: 'secret123' } });
    await review();

    expect(previewResolution.mock.calls[0]?.[3]).toEqual({
      kind: 'value',
      side: null,
      value: null,
      password: 'secret123',
    });
    expect(
      JSON.stringify(
        client
          .getQueryCache()
          .getAll()
          .map((one) => one.queryKey),
      ),
    ).not.toContain('secret');
  });

  it('who keeps a duplicate phone', async () => {
    const sent = await sends(
      {
        type: 'duplicate_phone',
        field: 'phone',
        choices: [
          option('assign', {
            options: [
              target('Customer', 'a', 'Mona'),
              target('Customer', 'b', 'Nada'),
            ],
          }),
        ],
      },
      () => {
        pick(/^Choose who keeps it/);
        pick(/Mona keeps it/);
      },
    );

    expect(sent).toEqual({ kind: 'assign', keeper: 'a', others: { b: null } });
  });

  it('a new admin and the user whose change applies', async () => {
    const sent = await sends(
      {
        type: 'last_admin',
        choices: [
          option('promote', {
            options: [
              target('User', 'u3', 'Nour'),
              target('HeldUser', 'u1', 'Sara'),
            ],
          }),
        ],
      },
      () => {
        pick(/^Choose another admin/);
        select(/New admin/, 'u3');
        select(/Whose change applies/, 'u1');
      },
    );

    expect(sent).toEqual({ kind: 'promote', admin: 'u3', user: 'u1' });
  });

  it.each([
    [
      'swap',
      /^Bring back the other/,
      /Inventory brought back/,
      { kind: 'swap', inventory: 'x' },
    ],
    ['move', /^Move the records/, /Moved to/, { kind: 'move', to: 'x' }],
  ])('the target of %s', async (kind, choiceName, label, expected) => {
    const sent = await sends(
      {
        type: 'add_delete',
        choices: [option(kind, { options: [target('Any', 'x', 'Second')] })],
      },
      () => {
        pick(choiceName);
        select(label, 'x');
      },
    );

    expect(sent).toEqual(expected);
  });

  it.each([
    ['count', /^Count again/, /Counted units/, { kind: 'count', count: 7 }],
    [
      'amount',
      /^Enter the paid amount/,
      /Correct paid amount/,
      { kind: 'amount', amount: 7 },
    ],
  ])('the number of %s', async (kind, choiceName, label, expected) => {
    const sent = await sends(
      {
        type: 'count_correction',
        choices: [
          option(kind, { options: [target('ProductBatch', 'b1', 'Milk', 4)] }),
        ],
      },
      () => {
        pick(choiceName);
        type(label, '3+4');
      },
    );

    expect(sent).toEqual(expected);
  });

  it.each([
    ['keep_side', /^Keep one change/],
    ['adopt', /^Use one of the decisions/],
  ])('the side of %s', async (kind, choiceName) => {
    const sent = await sends(
      {
        type: 'items',
        choices: [option(kind, { options: [target('Side', 'd2:1', 'Omar')] })],
      },
      () => {
        pick(choiceName);
        pick(/Change 2 · Omar/);
      },
    );

    expect(sent).toEqual({ kind, side: 'd2:1', also: null });
  });

  it('the real counts of a decision to check again', async () => {
    const sent = await sends(
      {
        state: 'needs_review',
        choices: [
          option('confirm', {
            options: [target('ProductBatch', 'b1', 'Milk', 4)],
          }),
        ],
      },
      () => {
        pick(/^Confirm the decision/);
        type(/Real count of batch 1/, '6');
      },
    );

    expect(sent).toEqual({ kind: 'confirm', counts: { b1: 6 } });
  });

  it('the items of an edit, filled from what applies now', async () => {
    stub(3, {
      getAllSaleItems: vi.fn(async () =>
        ok([
          {
            id: 'i1',
            saleId: 's1',
            productId: 'pr1',
            batchId: 'b1',
            quantity: 2,
            unitPrice: 10,
          },
        ]),
      ),
      getAllProducts: vi.fn(async () =>
        ok([{ id: 'pr1', name: 'Milk', unitPrice: 10, isExpirable: false }]),
      ),
    });
    const sent = await sends(
      {
        type: 'combined_rule',
        records: [
          {
            recordType: 'Sale',
            recordId: 's1',
            title: 'Mona',
            figures: [
              { field: 'discount', value: { kind: 'number', value: 1 } },
            ],
          },
        ],
        choices: [option('edit', { options: [] })],
      },
      async () => {
        pick(/^Enter the items again/);
        await waitFor(() =>
          expect(
            document.querySelectorAll('form input').length,
          ).toBeGreaterThan(0),
        );
      },
    );

    expect(sent).toEqual({
      kind: 'edit',
      discount: 1,
      also: null,
      lines: [
        {
          productId: 'pr1',
          quantity: 2,
          unitPrice: 10,
          name: null,
          isExpirable: null,
          productionDate: null,
          expirationDate: null,
        },
      ],
    });
  });
});

describe('conflict dialog: edits, disputes and problems', () => {
  const sale = {
    recordType: 'Sale',
    recordId: 's1',
    title: 'Mona',
    figures: [{ field: 'discount', value: { kind: 'number', value: 4 } }],
  };
  const items = () =>
    ok([
      {
        id: 'i1',
        saleId: 's1',
        productId: 'pr1',
        batchId: 'b1',
        quantity: 2,
        unitPrice: 10,
      },
    ]);
  const milk = () =>
    ok([{ id: 'pr1', name: 'Milk', unitPrice: 10, isExpirable: false }]);
  const lines = (quantity: number) => ({
    kind: 'lines',
    lines: [{ productName: 'Milk', quantity, unitPrice: 10 }],
    discount: null,
  });
  const editLines = (quantity: number, more: Record<string, unknown> = {}) => [
    {
      productId: 'pr1',
      quantity,
      unitPrice: 10,
      productionDate: null,
      expirationDate: null,
      ...more,
    },
  ];
  const editing = () => ({
    type: 'items',
    units: null,
    sides: [
      { ...side('d1:1', 'Sara', lines(2), true), editLines: editLines(2) },
      { ...side('d2:1', 'Omar', lines(5)), editLines: editLines(5) },
    ],
    records: [sale],
    choices: [
      option('edit', {
        options: [
          target('Side', 'd1:1', 'Sara'),
          target('Side', 'd2:1', 'Omar'),
        ],
      }),
    ],
  });
  const stubEdit = () =>
    stub(3, {
      getAllSaleItems: vi.fn(async () => items()),
      getAllProducts: vi.fn(async () => milk()),
    });
  const startFrom = async (key: string) => {
    pick(/^Enter the items again/);
    fireEvent.change(screen.getByRole('combobox', { name: 'Start from' }), {
      target: { value: key },
    });
    await waitFor(() =>
      expect(document.querySelectorAll('form input').length).toBeGreaterThan(0),
    );
  };

  it('keeps the discount when the side did not change it', async () => {
    details = conflict(editing());
    stubEdit();
    await open();
    await startFrom('d2:1');
    await review();

    const sent = previewResolution.mock.calls[0]?.[3];
    expect(sent.discount).toBe(4);
    expect(sent.lines).toMatchObject([{ productId: 'pr1', quantity: 5 }]);
  });

  it('sends the lines together with the answer to the extra money', async () => {
    details = conflict(editing());
    stubEdit();
    previewResolution.mockImplementation(async (_u, _i, _t, choice) =>
      ok(
        choice.also
          ? preview({ token: 'p2' })
          : preview({
              problems: [
                {
                  code: 'EXTRA_MONEY',
                  recordType: 'Sale',
                  recordId: 's1',
                  title: 'Mona',
                  amount: 30,
                  sales: [],
                  batches: [],
                },
              ],
            }),
      ),
    );
    await open();
    await startFrom('d2:1');
    await review();

    fireEvent.click(
      await screen.findByRole('radio', {
        name: /A payment was recorded by mistake/,
      }),
    );
    expect(reviewButton().disabled).toBe(true);
    fireEvent.click(await screen.findByRole('checkbox', { name: /30.*Sara/ }));
    await review();
    await save();

    await waitFor(() => expect(question()).not.toBeNull());
    expect(resolveConflict).not.toHaveBeenCalled();
    fireEvent.click(within(question()!).getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(resolveConflict).toHaveBeenCalled());
    expect(saved()).toMatchObject({
      kind: 'edit',
      lines: [{ productId: 'pr1', quantity: 5 }],
      also: { money: { s1: ['pay1'] } },
    });
  });

  it.each([
    ['swap', /^Bring back the other/, /Inventory brought back/],
    ['move', /^Move the records/, /Moved to/],
  ])('asks before saving %s', async (kind, choiceName, label) => {
    details = conflict({
      type: 'add_delete',
      units: null,
      choices: [
        option(kind, {
          confirm: true,
          options: [target('Any', 'x', 'Second')],
        }),
      ],
    });
    await open();
    pick(choiceName);
    fireEvent.change(screen.getByRole('combobox', { name: label }), {
      target: { value: 'x' },
    });
    await review();
    await save();

    await waitFor(() => expect(question()).not.toBeNull());
    expect(resolveConflict).not.toHaveBeenCalled();
  });

  it('covers missing units of a choice by hand and from another batch', async () => {
    details = conflict(editing());
    stub(3, {
      getAllSaleItems: vi.fn(async () => items()),
      getAllProducts: vi.fn(async () => milk()),
    });
    previewResolution.mockImplementation(async (_u, _i, _t, choice) =>
      ok(
        choice.also
          ? preview({ token: 'p2' })
          : preview({
              problems: [
                {
                  code: 'MISSING_UNITS',
                  recordType: 'ProductBatch',
                  recordId: 'b1',
                  title: 'Milk',
                  amount: 3,
                  sales: [],
                  batches: [target('ProductBatch', 'b2', 'Milk', 6)],
                },
              ],
            }),
      ),
    );
    await open();
    await startFrom('d2:1');
    await review();

    type(/handed over/i, '1');
    await screen.findByRole('textbox', { name: /from Milk/ });
    expect(screen.queryByRole('textbox', { name: /from Tea/ })).toBeNull();
    type(/from Milk/, '2');
    await review();

    expect(previewResolution.mock.calls.at(-1)?.[3].also.cover).toEqual([
      { how: 'handed_over', batchId: 'b1', units: 1 },
      { how: 'other_batch', batchId: 'b1', otherBatchId: 'b2', units: 2 },
    ]);
  });

  it('starts from a side by the ID of its product, not by its name', async () => {
    const found = editing();
    found.sides[1] = {
      ...found.sides[1]!,
      editLines: editLines(5, { productId: 'pr9' }),
    };
    details = conflict(found);
    stub(3, {
      getAllSaleItems: vi.fn(async () => items()),
      getAllProducts: vi.fn(async () =>
        ok([
          { id: 'pr1', name: 'Milk', unitPrice: 10, isExpirable: false },
          { id: 'pr9', name: 'Milk', unitPrice: 12, isExpirable: false },
        ]),
      ),
    });
    await open();
    await startFrom('d2:1');
    await review();

    expect(previewResolution.mock.calls[0]?.[3].lines).toMatchObject([
      { productId: 'pr9', quantity: 5 },
    ]);
  });

  it("starts a purchase from a side with the dates of that side's batches", async () => {
    const dates = {
      productionDate: '2026-02-01T00:00:00.000Z',
      expirationDate: '2027-02-01T00:00:00.000Z',
    };
    const found = editing();
    found.sides[1] = { ...found.sides[1]!, editLines: editLines(5, dates) };
    details = conflict({
      ...found,
      records: [{ ...sale, recordType: 'Purchase', recordId: 'p9' }],
    });
    stub(3, {
      getAllPurchaseItems: vi.fn(async () => ok([])),
      getAllProducts: vi.fn(async () =>
        ok([{ id: 'pr1', name: 'Milk', unitPrice: 10, isExpirable: true }]),
      ),
    });
    await open();
    await startFrom('d2:1');
    await review();

    expect(previewResolution.mock.calls[0]?.[3].lines).toMatchObject([
      { productId: 'pr1', quantity: 5, isExpirable: true, ...dates },
    ]);
  });

  const missing = (sales: unknown[], amount = 3) => ({
    code: 'MISSING_UNITS',
    recordType: 'ProductBatch',
    recordId: 'b1',
    title: 'Milk',
    amount,
    sales,
    batches: [] as unknown[],
  });
  const stubMissing = (
    answer: (
      cover: { how: string }[],
      money: Record<string, unknown>,
    ) => unknown,
  ) => {
    details = conflict(editing());
    stub(3, {
      getAllSaleItems: vi.fn(async () => items()),
      getAllProducts: vi.fn(async () => milk()),
    });
    previewResolution.mockImplementation(async (_u, _i, _t, choice) =>
      ok(answer(choice.also?.cover ?? [], choice.also?.money ?? {})),
    );
  };
  const huda = target('Sale', 's2', 'Huda', 4);
  const short = async () => {
    await open();
    await startFrom('d2:1');
    await review();
    await screen.findByRole('textbox', { name: /handed over/i });
  };

  it('reduces a sale that the problem names, to answer missing units', async () => {
    stubMissing((cover) =>
      preview({ problems: cover.length ? [] : [missing([huda])] }),
    );
    await short();

    type(/Take off the sale of Huda \(units, of 4\)/, '3');
    await review();

    expect(previewResolution.mock.calls.at(-1)?.[3].also.cover).toEqual([
      { how: 'reduce', saleId: 's2', batchId: 'b1', units: 3 },
    ]);
    await waitFor(() => expect(saveButton().disabled).toBe(false));
  });

  it('cancels a sale that the problem names, and asks before saving', async () => {
    stubMissing((cover) =>
      preview(
        cover.length
          ? { removedPayments: 30 }
          : { problems: [missing([huda])] },
      ),
    );
    await short();

    type(/Take off the sale of Huda/, '1');
    fireEvent.click(
      screen.getByRole('checkbox', { name: /Cancel the sale of Huda/ }),
    );
    expect(
      screen.queryByRole('textbox', { name: /Take off the sale of Huda/ }),
    ).toBeNull();
    await review();
    await save();

    expect(previewResolution.mock.calls.at(-1)?.[3].also.cover).toEqual([
      { how: 'cancel', saleId: 's2' },
    ]);
    await waitFor(() => expect(question()).not.toBeNull());
    expect(question()!.textContent).toContain('30');
    expect(resolveConflict).not.toHaveBeenCalled();
  });

  it('drops the money answer of a sale once its reduction is undone', async () => {
    const extra = {
      code: 'EXTRA_MONEY',
      recordType: 'Sale',
      recordId: 's2',
      title: 'Huda',
      amount: 30,
      sales: [],
      batches: [],
    };
    stubMissing((cover, money) => {
      if (!cover.length) return preview({ problems: [missing([huda])] });
      const reduced = cover.some((part) => part.how === 'reduce');
      return preview({ problems: reduced && !money.s2 ? [extra] : [] });
    });
    await short();
    type(/Take off the sale of Huda/, '3');
    await review();
    fireEvent.click(await screen.findByRole('radio', { name: /given back/ }));

    type(/Take off the sale of Huda/, '');
    type(/handed over/i, '3');

    expect(screen.queryByRole('radio', { name: /given back/ })).toBeNull();
    await review();
    expect(previewResolution.mock.calls.at(-1)?.[3].also).toEqual({
      money: {},
      cover: [{ how: 'handed_over', batchId: 'b1', units: 3 }],
    });
  });

  it('after a later normal edit, starts from either side and from what applies now', async () => {
    const stale = editing();
    stale.sides = stale.sides.map((one) => ({ ...one, applied: false }));
    details = conflict(stale);
    stub(3, {
      // The sale was edited normally: it holds neither side's version.
      getAllSaleItems: vi.fn(async () =>
        ok([{ batchId: 'b1', productId: 'pr1', quantity: 7, unitPrice: 10 }]),
      ),
      getAllProducts: vi.fn(async () => milk()),
    });
    await open();
    const sides = screen.getByRole('region', { name: en['conflicts.history.originals'] });
    expect(sides.textContent).not.toContain(en['conflicts.dialog.appliesNow']);

    await startFrom('d1:1');
    expect(screen.getByRole('option', { name: 'Applies now' })).toBeTruthy();
    await review();

    expect(previewResolution.mock.calls[0]?.[3].lines).toMatchObject([
      { productId: 'pr1', quantity: 2 },
    ]);
  });

  it('in a dispute, fills an earlier side with its own lines although it applied then', async () => {
    details = conflict({
      ...editing(),
      type: 'resolution',
      sides: [side('d3:1', 'Huda', { kind: 'number', value: 1 }, true)],
      previous: history({
        inventoryName: null,
        sides: [
          { ...side('p1:1', 'Nour', lines(7), true), editLines: editLines(7) },
        ],
      }),
      choices: [option('edit', { options: [target('Side', 'p1:1', 'Nour')] })],
    });
    stubEdit();
    await open();
    await startFrom('p1:1');
    await review();

    expect(previewResolution.mock.calls[0]?.[3].lines).toMatchObject([
      { productId: 'pr1', quantity: 7 },
    ]);
  });

  it('does not bring back a reduction that cancelling the sale removed', async () => {
    const second = { ...missing([huda]), recordId: 'b9', title: 'Tea' };
    stubMissing((cover) =>
      preview({ problems: cover.length ? [] : [missing([huda]), second] }),
    );
    await open();
    await startFrom('d2:1');
    await review();
    await screen.findAllByRole('textbox', { name: /handed over/i });
    const first = () =>
      screen.getAllByRole('textbox', { name: /Take off the sale of Huda/ })[0]!;
    fireEvent.input(first(), { target: { value: '2' } });

    const cancel = () =>
      screen.getAllByRole('checkbox', { name: /Cancel the sale of Huda/ })[1]!;
    fireEvent.click(cancel());
    fireEvent.click(cancel());
    fireEvent.input(
      screen.getAllByRole('textbox', { name: /handed over/i })[0]!,
      {
        target: { value: '3' },
      },
    );
    await review();

    expect(previewResolution.mock.calls.at(-1)?.[3].also.cover).toEqual([
      { how: 'handed_over', batchId: 'b1', units: 3 },
    ]);
  });

  it('says why no other batch is offered, with no sale either', async () => {
    details = conflict({ choices: [option('cover', { options: [] })] });
    await open();
    pick(/^Cover the missing units/);

    expect(dialog().textContent).toContain('No other batch has stock.');
  });

  it('shows an entered zero', async () => {
    details = conflict({
      type: 'count_correction',
      units: null,
      choices: [
        option('count', { options: [target('ProductBatch', 'b1', 'Milk', 4)] }),
      ],
    });
    await open();
    pick(/^Count again/);
    type(/Counted units/, '0');
    fireEvent.blur(screen.getByRole('textbox', { name: /Counted units/ }));

    expect(dialog().textContent).toContain('Entered: 0');
  });

  const dispute = (field: string, value: (n: number) => unknown) => {
    const originals = [
      side('o1:1', 'Lina', value(12)),
      side('o2:1', 'Karim', value(13)),
    ];
    return {
      type: 'resolution',
      field: null,
      units: null,
      sides: [side('d1:1', 'Sara', null, true), side('d2:1', 'Omar', null)],
      previous: history({
        type: 'field',
        field,
        choice: 'value',
        sides: originals,
        inventoryName: null,
      }),
      choices: [
        option('value', {
          options: [
            target('Side', 'o1:1', 'Lina'),
            target('Side', 'o2:1', 'Karim'),
          ],
        }),
      ],
    };
  };

  it('names the sides of the original of a dispute, and takes its field', async () => {
    details = conflict(
      dispute('unitPrice', (n) => ({ kind: 'number', value: n })),
    );
    await open();
    pick(/^Choose the value/);

    expect(radio(/13.*Karim/)).toBeTruthy();
    pick(/Enter another value/);
    type(/New value/, '14');
    await review();
    expect(previewResolution.mock.calls[0]?.[3]).toEqual({
      kind: 'value',
      side: null,
      value: 14,
      password: null,
    });
  });

  it('masks a new password in a dispute over one', async () => {
    details = conflict(dispute('password', () => ({ kind: 'hidden' })));
    await open();
    pick(/^Choose the value/);
    pick(/Set a new password/);

    expect(
      (screen.getByLabelText('New password') as HTMLInputElement).type,
    ).toBe('password');
  });

  it('reads the signed-in user again after saving, who may have changed', async () => {
    const getUserById = vi.fn(async () => ok(null));
    stub(3, { getUserById });
    useCurrentUserStore.setState({
      currentUser: { id: 'u1', role: 'admin' } as never,
    });
    await open();
    pick(/^Cover the missing units/);
    type(/handed over/i, '3');
    await review();
    await save();

    await waitFor(() => expect(getUserById).toHaveBeenCalledWith('u1'));
    useCurrentUserStore.setState({ currentUser: null });
  });
});

describe('conflict dialog: the built-in inventory without a name in the log', () => {
  const inventory = (recordId: string) => ({
    recordType: 'Inventory',
    recordId,
    title: '',
  });

  it('names it as the rest of the app does when it can come back', async () => {
    details = conflict({
      type: 'last_inventory',
      choices: [
        option('swap', {
          options: [target('Inventory', 'default', ''), target('Inventory', 'x', '')],
        }),
      ],
    });
    await open();
    pick(/^Bring back the other/);

    const list = screen.getByRole('combobox', { name: /Inventory brought back/ });
    expect(
      within(list)
        .getAllByRole('option')
        .slice(1)
        .map((one) => one.textContent),
    ).toEqual(['المخزن الرئيسي', 'Deleted inventory']);
  });

  it('names it in the current figures and in the preview', async () => {
    details = conflict({
      records: [{ ...inventory('default'), figures: [] }],
    });
    stub();
    previewResolution.mockResolvedValue(
      ok(
        preview({
          changes: [
            {
              ...inventory('default'),
              field: 'name',
              before: null,
              after: { kind: 'text', value: 'Shop' },
            },
          ],
        }),
      ),
    );
    await open();

    expect(screen.getByText('Inventory: المخزن الرئيسي')).toBeTruthy();
    pick(/^Cover the missing units/);
    type(/handed over/i, '3');
    await review();

    expect(
      within(screen.getByRole('region', { name: 'What saving will do' })).getByText(
        'Inventory: المخزن الرئيسي',
      ),
    ).toBeTruthy();
  });
});

describe('conflict dialog: lines added to a purchase', () => {
  const now = new Date();
  // Days of the month the calendar opens on.
  const day = (of: number) => new Date(now.getFullYear(), now.getMonth(), of);
  const production = day(2);
  const expiry = day(20);

  const editPurchase = async (
    expirable: boolean,
    recordType: 'Purchase' | 'Sale' = 'Purchase',
  ) => {
    details = conflict({
      type: 'combined_rule',
      records: [{ recordType, recordId: 'p1', title: 'Nile', figures: [] }],
      choices: [option('edit', { options: [] })],
    });
    const item = {
      id: 'i1',
      productId: 'pr1',
      batchId: 'b1',
      quantity: 2,
      unitPrice: 10,
      isExpirable: expirable,
      productionDate: expirable ? '2026-02-01T00:00:00.000Z' : null,
      expirationDate: expirable ? '2027-02-01T00:00:00.000Z' : null,
    };
    stub(3, {
      getAllPurchaseItems: vi.fn(async () => ok([item])),
      getAllSaleItems: vi.fn(async () => ok([item])),
      getAllProducts: vi.fn(async () =>
        ok([
          { id: 'pr1', name: 'Milk', unitPrice: 10, isExpirable: expirable },
          { id: 'pr2', name: 'Tea', unitPrice: 4, isExpirable: true },
        ]),
      ),
    });
    await open();
    pick(/^Enter the items again/);
    await waitFor(() =>
      expect(document.querySelectorAll('form input').length).toBeGreaterThan(0),
    );
  };

  const addLine = () =>
    fireEvent.click(screen.getAllByRole('button', { name: 'Add Product' })[0]!);
  const line = (index: number) =>
    within(
      screen.getByRole('heading', { name: `Product ${index + 1}` })
        .parentElement!.parentElement!,
    );
  const tab = (index: number, name: string) => {
    const found = line(index).getByRole('tab', { name });
    fireEvent.mouseDown(found);
    fireEvent.click(found);
  };
  const fill = (name: string, value: string) => {
    const input = document.querySelector(
      `form input[name="${name}"]`,
    ) as HTMLInputElement;
    expect(input).not.toBeNull();
    fireEvent.change(input, { target: { value } });
    fireEvent.blur(input);
  };
  const numbers = (index: number, quantity: string, price: string) => {
    fill(`products.${index}.quantity`, quantity);
    fill(`products.${index}.unitPrice`, price);
  };
  const chooseProduct = async (index: number, name: string) => {
    fireEvent.click(
      line(index).getAllByRole('combobox', { hidden: true })[0]!,
    );
    fireEvent.click(await screen.findByRole('option', { name }));
  };
  const chooseDate = async (index: number, label: string, date: Date) => {
    const field = line(index).getByText(label).parentElement!;
    fireEvent.click(within(field).getByRole('button'));
    const selector = `button[data-day="${date.toLocaleDateString()}"]`;
    await waitFor(() =>
      expect(document.querySelector(selector)).not.toBeNull(),
    );
    fireEvent.click(document.querySelector(selector)!);
  };
  const sentLines = async () => {
    await review();
    return previewResolution.mock.calls.at(-1)?.[3].lines;
  };
  const prefilled = {
    productId: 'pr1',
    name: null,
    quantity: 2,
    unitPrice: 10,
    isExpirable: false,
    productionDate: null,
    expirationDate: null,
  };

  it('adds a new product that does not expire', async () => {
    await editPurchase(false);
    addLine();
    tab(1, 'New product');
    fill('products.1.name', 'Coffee');
    numbers(1, '3', '5');
    fireEvent.click(line(1).getByRole('checkbox', { name: 'Expirable' }));

    expect(await sentLines()).toEqual([
      prefilled,
      {
        productId: '',
        name: 'Coffee',
        quantity: 3,
        unitPrice: 5,
        isExpirable: false,
        productionDate: null,
        expirationDate: null,
      },
    ]);
  });

  it('adds a new product with the dates the user picks', async () => {
    await editPurchase(false);
    addLine();
    tab(1, 'New product');
    fill('products.1.name', 'Coffee');
    numbers(1, '3', '5');
    await chooseDate(1, 'Production Date', production);
    await chooseDate(1, 'Expiration Date', expiry);

    expect((await sentLines())[1]).toEqual({
      productId: '',
      name: 'Coffee',
      quantity: 3,
      unitPrice: 5,
      isExpirable: true,
      productionDate: production.toISOString(),
      expirationDate: expiry.toISOString(),
    });
  });

  it('adds a line of an existing product with new purchase dates', async () => {
    await editPurchase(false);
    addLine();
    await chooseProduct(1, 'Tea');
    numbers(1, '3', '5');
    await chooseDate(1, 'Production Date', production);
    await chooseDate(1, 'Expiration Date', expiry);

    expect((await sentLines())[1]).toEqual({
      productId: 'pr2',
      name: null,
      quantity: 3,
      unitPrice: 5,
      isExpirable: true,
      productionDate: production.toISOString(),
      expirationDate: expiry.toISOString(),
    });
  });

  it('changes the dates of a line already in the purchase', async () => {
    await editPurchase(true);
    await chooseDate(0, 'Expiration Date', expiry);

    expect((await sentLines())[0]).toMatchObject({
      productId: 'pr1',
      name: null,
      productionDate: '2026-02-01T00:00:00.000Z',
      expirationDate: expiry.toISOString(),
    });
  });

  it('offers no way to change whether an existing product expires', async () => {
    await editPurchase(false);
    expect(screen.queryByRole('checkbox', { name: 'Expirable' })).toBeNull();
  });

  it('refuses a new product without a name', async () => {
    await editPurchase(false);
    addLine();
    tab(1, 'New product');
    fill('products.1.name', '  ');
    numbers(1, '3', '5');
    fireEvent.click(line(1).getByRole('checkbox', { name: 'Expirable' }));
    await waitFor(() => expect(reviewButton().disabled).toBe(false));
    fireEvent.click(reviewButton());

    expect(await screen.findByText('Product name is required')).toBeTruthy();
    expect(previewResolution).not.toHaveBeenCalled();
  });

  it('sends only what the chosen tab shows', async () => {
    await editPurchase(false);
    addLine();
    await chooseProduct(1, 'Tea');
    tab(1, 'New product');
    fill('products.1.name', 'Coffee');
    numbers(1, '3', '5');
    fireEvent.click(line(1).getByRole('checkbox', { name: 'Expirable' }));
    expect((await sentLines())[1]).toMatchObject({
      productId: '',
      name: 'Coffee',
      isExpirable: false,
    });

    // Back to the product chosen before, which does expire.
    tab(1, 'Exist product');
    await chooseDate(1, 'Production Date', production);
    await chooseDate(1, 'Expiration Date', expiry);
    expect((await sentLines())[1]).toMatchObject({
      productId: 'pr2',
      name: null,
      isExpirable: true,
    });
  });

  it('offers no new product on a sale', async () => {
    await editPurchase(false, 'Sale');
    expect(screen.queryByRole('tab', { name: 'New product' })).toBeNull();
  });
});

describe('conflict dialog: the contested field (FR-021)', () => {
  const header = () =>
    screen.getByRole('dialog').querySelector('[data-slot="dialog-header"]')
      ?.textContent ?? '';

  it('is named in the header', async () => {
    details = conflict({ type: 'field', field: 'firstname', units: null });
    await open();

    expect(header()).toContain('Field: First name');
  });

  it('of a dispute comes from its original', async () => {
    details = conflict({
      type: 'resolution',
      field: null,
      units: null,
      previous: history({ type: 'field', field: 'lastname', inventoryName: null }),
    });
    await open();

    expect(header()).toContain('Field: Last name');
  });
});

describe('conflict dialog: a disputed duplicate (FR-020)', () => {
  const disputed = (type: string) => ({
    type: 'resolution',
    field: null,
    units: null,
    sides: [],
    previous: history({ type, inventoryName: null }),
    choices: [
      option('assign', {
        options: [target('Customer', 'a', 'Mona'), target('Customer', 'b', 'Nada')],
      }),
    ],
  });

  it('asks for a phone, which may be left empty', async () => {
    details = conflict(disputed('duplicate_phone'));
    await open();
    pick(/^Choose who keeps it/);
    pick(/Mona keeps it/);

    expect(
      screen.getByRole('textbox', { name: /Another phone number for Nada/ }),
    ).toBeTruthy();
    await review();
    expect(previewResolution.mock.calls[0]?.[3]).toEqual({
      kind: 'assign',
      keeper: 'a',
      others: { b: null },
    });
  });

  it('asks for a username of a disputed duplicate username', async () => {
    details = conflict(disputed('duplicate_username'));
    await open();
    pick(/^Choose who keeps it/);
    pick(/Mona keeps it/);

    expect(
      screen.getByRole('textbox', { name: /A new username for Nada/ }),
    ).toBeTruthy();
    expect(reviewButton().disabled).toBe(true);
  });
});

describe('conflict dialog: what to start from (US3, edits that together break a rule)', () => {
  const sale = {
    recordType: 'Sale',
    recordId: 's1',
    title: 'Mona',
    figures: [{ field: 'discount', value: { kind: 'number', value: 4 } }],
  };
  const linesSide = (applied: boolean) => ({
    ...side(
      'd1:1',
      'Sara',
      { kind: 'lines', lines: [], discount: null },
      applied,
    ),
    editLines: [
      {
        productId: 'pr1',
        quantity: 5,
        unitPrice: 10,
        productionDate: null,
        expirationDate: null,
      },
    ],
  });
  const discountSide = (applied: boolean) => ({
    ...side('d2:1', 'Omar', { kind: 'number', value: 7 }, applied),
    field: 'discount',
    editLines: null,
  });
  const start = async (lines: boolean, discount: boolean) => {
    details = conflict({
      type: 'combined_rule',
      units: null,
      sides: [linesSide(lines), discountSide(discount)],
      records: [sale],
      choices: [
        option('edit', {
          options: [
            target('Side', 'd1:1', 'Sara'),
            target('Side', 'd2:1', 'Omar'),
          ],
        }),
      ],
    });
    stub(3, {
      getAllSaleItems: vi.fn(async () =>
        ok([{ id: 'i1', productId: 'pr1', batchId: 'b1', quantity: 2, unitPrice: 10 }]),
      ),
      getAllProducts: vi.fn(async () =>
        ok([{ id: 'pr1', name: 'Milk', unitPrice: 10, isExpirable: false }]),
      ),
    });
    await open();
    pick(/^Enter the items again/);
  };
  const offered = () =>
    within(screen.getByRole('combobox', { name: 'Start from' }))
      .getAllByRole('option')
      .slice(1)
      .map((one) => (one as HTMLOptionElement).value);
  const sentFrom = async (value: string) => {
    fireEvent.change(screen.getByRole('combobox', { name: 'Start from' }), {
      target: { value },
    });
    await waitFor(() =>
      expect(document.querySelectorAll('form input').length).toBeGreaterThan(0),
    );
    await review();
    return previewResolution.mock.calls.at(-1)?.[3];
  };

  it('offers a side that changed only the discount, with the items as they are', async () => {
    await start(true, false);

    expect(offered()).toEqual(['d1:1', 'd2:1']);
    const sent = await sentFrom('d2:1');
    expect(sent.discount).toBe(7);
    expect(sent.lines).toMatchObject([{ productId: 'pr1', quantity: 2 }]);
  });

  it('offers what applies now when no side is it', async () => {
    await start(false, false);

    expect(offered()).toEqual(['d1:1', 'd2:1', 'now']);
    const sent = await sentFrom('now');
    expect(sent.discount).toBe(4);
    expect(sent.lines).toMatchObject([{ productId: 'pr1', quantity: 2 }]);
  });
});

describe('conflict dialog: a cover that cannot be saved (FR-020a, US3/AC1)', () => {
  const onlyThisBatch = () =>
    stub(3, {
      getAllSaleItems: vi.fn(async () => ok([{ batchId: 'b1', quantity: 3 }])),
    });
  const coverConflict = async () => {
    await open();
    pick(/^Cover the missing units/);
  };
  const refused = async (message: RegExp) => {
    expect(await screen.findByText(message)).toBeTruthy();
    await waitFor(() => expect(reviewButton().disabled).toBe(true));
  };

  it('says to cancel the sale instead of emptying it', async () => {
    onlyThisBatch();
    await coverConflict();
    type(/Take off the sale of Mona/, '3');

    await refused(/Cancel the sale of Mona instead/);
  });

  it('takes all units of this batch off a sale that sold another batch too', async () => {
    await coverConflict();
    type(/Take off the sale of Mona/, '3');
    await review();
  });

  describe('in a dispute, where the current lines differ from the offered units', () => {
    const lines = (...quantities: number[]) => ({
      kind: 'lines',
      lines: quantities.map((quantity) => ({ productName: 'Milk', quantity, unitPrice: 10 })),
      discount: 0,
    });
    /** `before`: the lines of the sale before the disputed decision, when it changed them. */
    const disputed = async (
      current: { batchId: string; quantity: number; name?: string }[],
      before: number[] | null,
      /** The sale's total as offered, without the decisions on it; 10 a unit. */
      total: number | null = null,
    ) => {
      const changes = before && [
        {
          recordType: 'Sale',
          recordId: 's1',
          title: 'Mona',
          field: 'items',
          before: lines(...before),
          after: lines(...current.map((line) => line.quantity)),
        },
      ];
      details = conflict({
        type: 'resolution',
        previous: history({ inventoryName: null, changes: changes ?? [] }),
        ...(total !== null && {
          choices: [
            option('cover', {
              confirm: true,
              options: [{ ...target('Sale', 's1', 'Mona', 3), total }],
            }),
          ],
        }),
      });
      stub(3, { getAllSaleItems: vi.fn(async () => ok(current)) });
      await coverConflict();
      type(/Take off the sale of Mona/, '3');
    };

    it('says to cancel when the decision moved some units to another batch', async () => {
      await disputed(
        [
          { batchId: 'b1', quantity: 1 },
          { batchId: 'bx', quantity: 2 },
        ],
        [3],
      );

      await refused(/Cancel the sale of Mona instead/);
    });

    it('takes all the units off a sale whose total holds another product too (T137)', async () => {
      // The lines that apply now are the decision's; the other product is in a held edit.
      await disputed([{ batchId: 'b1', quantity: 1 }], [3], 32);

      await review();
    });

    it('takes all the units off a sale that has a free line of another product (T137)', async () => {
      await disputed(
        [
          { batchId: 'b1', quantity: 1, name: 'Milk' },
          { batchId: 'bx', quantity: 1, name: 'Bread' },
        ],
        [3],
        30,
      );

      await review();
    });

    it('takes all the units off a sale whose total no longer matches its old lines (T137)', async () => {
      // A held edit added a product and lowered the price or raised the discount.
      await disputed([{ batchId: 'b1', quantity: 1 }], [3], 25);

      await review();
    });

    it('says to cancel when the total is that of the units alone (T137)', async () => {
      await disputed([{ batchId: 'b1', quantity: 1, name: 'Milk' }], [3], 30);

      await refused(/Cancel the sale of Mona instead/);
    });

    it('takes the units off a sale that held more before the decision took them', async () => {
      await disputed([{ batchId: 'by', quantity: 3 }], [3, 3]);

      await review();
    });

    it('takes the units off a sale the decision left alone that holds more', async () => {
      await disputed(
        [
          { batchId: 'b1', quantity: 3 },
          { batchId: 'bx', quantity: 2 },
        ],
        null,
      );

      await review();
    });
  });

  it('refuses more units than the sale holds', async () => {
    await coverConflict();
    type(/Take off the sale of Mona/, '4');

    await refused(/Only 3 units of this batch are in the sale of Mona/);
  });

  it('refuses more units handed over than are missing', async () => {
    await coverConflict();
    type(/handed over/i, '4');

    await refused(/more than are missing/);
  });

  it('counts a cancelled sale before what is handed over', async () => {
    details = conflict({ units: 5 });
    stub(5);
    await coverConflict();
    fireEvent.click(
      screen.getByRole('checkbox', { name: /Cancel the sale of Mona/ }),
    );
    type(/handed over/i, '3');

    await refused(/more than are missing/);
    type(/handed over/i, '2');
    await review();
  });

  it('says "1 unit" when the sale holds one (FR-004)', async () => {
    details = conflict({
      choices: [option('cover', { options: [target('Sale', 's1', 'Mona', 1)] })],
    });
    await coverConflict();
    type(/Take off the sale of Mona/, '2');

    await refused(/Only 1 unit of this batch is in the sale of Mona/);
  });

  it('leaves a sale whose lines are gone to the backend', async () => {
    stub(3, { getAllSaleItems: vi.fn(async () => ok([])) });
    await coverConflict();
    type(/Take off the sale of Mona/, '3');
    await review();
  });

  it('puts the handed over units back once a cancel is undone', async () => {
    details = conflict({
      type: 'items',
      units: null,
      choices: [option('keep_side', { options: [target('Side', 'd2:1', 'Omar')] })],
    });
    previewResolution.mockImplementation(async (_u, _i, _t, choice) =>
      ok(
        preview({
          problems: choice.also
            ? []
            : [
                {
                  code: 'MISSING_UNITS',
                  recordType: 'ProductBatch',
                  recordId: 'b1',
                  title: 'Milk',
                  amount: 5,
                  sales: [target('Sale', 's1', 'Mona', 3)],
                  batches: [],
                },
              ],
        }),
      ),
    );
    await open();
    pick(/^Keep one change/);
    pick(/Change 2 · Omar/);
    await review();
    const cancel = () =>
      fireEvent.click(
        screen.getByRole('checkbox', { name: /Cancel the sale of Mona/ }),
      );

    cancel();
    type(/handed over/i, '3');
    expect(await screen.findByText(/more than are missing/)).toBeTruthy();
    cancel();
    expect(screen.queryByText(/more than are missing/)).toBeNull();
    await review();

    expect(previewResolution.mock.calls.at(-1)?.[3].also.cover).toEqual([
      { how: 'handed_over', batchId: 'b1', units: 3 },
    ]);
  });

  it('explains the same for the answers to a problem', async () => {
    details = conflict({
      type: 'items',
      units: null,
      choices: [option('keep_side', { options: [target('Side', 'd2:1', 'Omar')] })],
    });
    onlyThisBatch();
    previewResolution.mockImplementation(async (_u, _i, _t, choice) =>
      ok(
        preview({
          problems: [
            {
              code: 'MISSING_UNITS',
              recordType: 'ProductBatch',
              recordId: 'b1',
              title: 'Milk',
              amount: 3,
              sales: [target('Sale', 's1', 'Mona', 3)],
              batches: [],
            },
          ],
          token: choice.also ? 'p2' : 'p1',
        }),
      ),
    );
    await open();
    pick(/^Keep one change/);
    pick(/Change 2 · Omar/);
    await review();
    // The sale's items tell whether anything would be left of it.
    await screen.findByRole('textbox', { name: /Take off the sale of Mona/ });
    await waitFor(() => expect(client.isFetching()).toBe(0));

    type(/Take off the sale of Mona/, '3');
    expect(await screen.findByText(/Cancel the sale of Mona instead/)).toBeTruthy();
    await review();
    expect(previewResolution.mock.calls.at(-1)?.[3].also).toBeNull();

    type(/Take off the sale of Mona/, '');
    type(/handed over/i, '4');
    expect(await screen.findByText(/more than are missing/)).toBeTruthy();
    await review();
    expect(previewResolution.mock.calls.at(-1)?.[3].also).toBeNull();
  });
});

describe('conflict dialog: dates and hints', () => {
  it('uses the date picker for a date value (FR-005)', async () => {
    details = conflict({
      type: 'field',
      field: 'payDueDate',
      units: null,
      choices: [option('value', { options: [] })],
    });
    await open();
    pick(/^Choose the value/);
    pick(/Enter another value/);

    expect(document.querySelector('input[type="date"]')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /Select Date/ }));
    const day = new Date(new Date().getFullYear(), new Date().getMonth(), 15);
    fireEvent.click(
      document.querySelector(
        `[data-day="${day.toLocaleDateString()}"]`,
      ) as HTMLElement,
    );
    await review();

    expect(previewResolution.mock.calls[0]?.[3]).toEqual({
      kind: 'value',
      side: null,
      value: day.toISOString(),
      password: null,
    });
  });

  it('gives "Keep it" of a dispute its own hint (FR-021)', async () => {
    details = conflict({ type: 'resolution', choices: [option('keep')] });
    await open();

    expect(dialog().textContent).not.toContain('What applies now stays.');
    expect(dialog().textContent).toContain(en['conflicts.dialog.hint.keep_dispute']);
  });

  it('keeps the usual hint for other conflicts', async () => {
    details = conflict({ type: 'edit_delete', choices: [option('keep')] });
    await open();

    expect(dialog().textContent).toContain('What applies now stays.');
  });

  it('shows the date of a payment to remove', async () => {
    useCurrentSettings.setState({ dateFormat: 'dd/MM/yyyy' });
    details = conflict({
      type: 'payment_range',
      units: null,
      choices: [
        option('remove', {
          options: [
            {
              ...target('Payment', 'pay1', 'Sara', 30),
              date: '2026-04-20T12:00:00.000Z',
            },
          ],
        }),
      ],
    });
    await open();
    pick(/^Remove a payment/);

    expect(screen.getByRole('checkbox', { name: /Sara.*20\/04\/2026/ })).toBeTruthy();
  });

  it('shows the date of a payment recorded by mistake', async () => {
    useCurrentSettings.setState({ dateFormat: 'dd/MM/yyyy' });
    previewResolution.mockResolvedValue(
      ok(
        preview({
          problems: [
            {
              code: 'EXTRA_MONEY',
              recordType: 'Sale',
              recordId: 's1',
              title: 'Mona',
              amount: 30,
              sales: [],
              batches: [],
            },
          ],
        }),
      ),
    );
    await open();
    pick(/^Cover the missing units/);
    type(/handed over/i, '3');
    await review();
    fireEvent.click(
      await screen.findByRole('radio', { name: /recorded by mistake/ }),
    );

    expect(
      screen.getByRole('checkbox', { name: /Sara.*01\/12\/2026/ }),
    ).toBeTruthy();
  });

  it('counts the units of a sale in the singular and the plural (FR-004)', async () => {
    const sale = (id: string, title: string, amount: number) =>
      target('Sale', id, title, amount);
    details = conflict({
      choices: [
        option('cover', { options: [sale('s1', 'Mona', 1), sale('s2', 'Huda', 3)] }),
      ],
    });
    await open();
    pick(/^Cover the missing units/);

    expect(dialog().textContent).toContain('(1 unit of this batch)');
    expect(dialog().textContent).toContain('(3 units of this batch)');
  });
});

describe("conflict dialog: a value the normal forms refuse (T133, FR-025)", () => {
  const field = async (name: string, record: Record<string, unknown> | null = null) => {
    details = conflict({
      type: 'field',
      field: name,
      units: null,
      ...(record && { records: [record] }),
      choices: [option('value', { options: [] })],
    });
    await open();
    pick(/^Choose the value/);
    pick(/Enter another value|Set a new password/);
  };
  const refused = async (message: string) => {
    expect((await screen.findByRole('alert')).textContent).toBe(message);
    expect(reviewButton().disabled).toBe(true);
  };
  const day = (date: number) =>
    new Date(new Date().getFullYear(), new Date().getMonth(), date);
  const pickDay = (date: number) => {
    // The button's name is the chosen date once there is one.
    const picker = within(screen.getByRole('group', { name: 'New value' })).getByRole('button');
    if (picker.getAttribute('aria-expanded') !== 'true') fireEvent.click(picker);
    fireEvent.click(
      document.querySelector(`[data-day="${day(date).toLocaleDateString()}"]`) as HTMLElement,
    );
  };
  const figure = (name: string, value: string | null) => ({
    field: name,
    value: { kind: 'text', value },
  });
  const record = (recordType: string, ...figures: unknown[]) => ({
    recordType,
    recordId: 'r1',
    title: 'Mona',
    figures,
  });

  it('a password of fewer than 8 characters', async () => {
    await field('password');
    const input = screen.getByLabelText('New password');
    fireEvent.change(input, { target: { value: 'seven77' } });

    await refused('Password must be at least 8 characters');
    fireEvent.change(input, { target: { value: 'eight888' } });
    expect(screen.queryByRole('alert')).toBeNull();
    await review();
  });

  it('a negative discount', async () => {
    await field('discount');
    type(/New value/, '-5');

    await refused('Discount cannot be negative');
    type(/New value/, '0');
    await review();
  });

  it.each(['Sale', 'Purchase'])('a due date before the date of the %s', async (kind) => {
    await field('payDueDate', record(kind, figure('date', day(10).toISOString())));
    pickDay(9);

    await refused('Payment due date cannot be before the transaction date');
    pickDay(10);
    await review();
  });

  it('a date after the due date', async () => {
    await field('date', record('Sale', figure('payDueDate', day(10).toISOString())));
    pickDay(11);

    await refused('Payment due date cannot be before the transaction date');
    pickDay(10);
    await review();
  });

  const batch = () =>
    record(
      'ProductBatch',
      figure('productionDate', day(10).toISOString()),
      figure('expirationDate', day(20).toISOString()),
    );

  it('an expiration date that is not after the production date', async () => {
    await field('expirationDate', batch());
    pickDay(10);

    await refused('Expiration date can not be before production date');
    pickDay(11);
    await review();
  });

  it('a production date that is not before the expiration date', async () => {
    await field('productionDate', batch());
    pickDay(21);

    await refused('Expiration date can not be before production date');
  });

  it.each([
    ['productionDate', 'Production Date is required'],
    ['expirationDate', 'Expiration Date is required'],
  ])('an empty %s of a product that expires', async (name, message) => {
    await field(name, batch());
    fireEvent.click(screen.getByRole('checkbox', { name: 'Leave it empty' }));

    await refused(message);
  });

  it('a blank inventory name (T152)', async () => {
    await field('name', record('Inventory'));
    type(/New value/, '   ');

    await refused('Inventory Name is required');
    type(/New value/, '');
    expect(reviewButton().disabled).toBe(true);
  });

  it('sends an inventory name without the spaces around it (T152)', async () => {
    await field('name', record('Inventory'));
    type(/New value/, '  Corner shop ');
    await review();

    expect(previewResolution.mock.calls[0]?.[3]).toMatchObject({ value: 'Corner shop' });
  });

  it('allows an empty date on a batch that does not expire', async () => {
    await field(
      'expirationDate',
      record('ProductBatch', figure('productionDate', null), figure('expirationDate', null)),
    );
    fireEvent.click(screen.getByRole('checkbox', { name: 'Leave it empty' }));

    await review();
  });
});

describe("conflict dialog: a kept side's date the normal forms refuse (T136, FR-025)", () => {
  const day = (date: number) => new Date(2026, 6, date).toISOString();
  const figure = (name: string, value: string | null) => ({
    field: name,
    value: { kind: 'text', value },
  });
  const record = (recordType: string, ...figures: unknown[]) => ({
    recordType,
    recordId: 'r1',
    title: 'Mona',
    figures,
  });
  /** A conflict about `name` whose sides set `sara` and `omar`; `sara`'s applies. */
  const kept = async (
    name: string,
    current: Record<string, unknown>,
    sara: string | null,
    omar: string | null,
  ) => {
    details = conflict({
      type: 'field',
      field: name,
      units: null,
      records: [current],
      sides: [
        side('d1:1', 'Sara', { kind: 'text', value: sara }, true),
        side('d2:1', 'Omar', { kind: 'text', value: omar }),
      ],
      choices: [
        option('value', {
          options: [target('Side', 'd1:1', 'Sara'), target('Side', 'd2:1', 'Omar')],
        }),
      ],
    });
    await open();
    pick(/^Choose the value/);
  };
  const radio = (userName: string) =>
    screen.getByRole<HTMLInputElement>('radio', {
      name: new RegExp(`Change \\d · ${userName}`),
    });
  const unavailable = (userName: string, reason: string) => {
    const one = radio(userName);
    expect(one.disabled).toBe(true);
    expect(document.getElementById(one.getAttribute('aria-describedby') ?? '')?.textContent).toBe(
      reason,
    );
  };
  const available = async (userName: string) => {
    expect(radio(userName).disabled).toBe(false);
    fireEvent.click(radio(userName));
    await review();
  };
  const DUE = 'Payment due date cannot be before the transaction date';

  it.each(['Sale', 'Purchase'])('a due date before the date of the %s', async (kind) => {
    await kept(
      'payDueDate',
      record(kind, figure('date', day(15)), figure('payDueDate', day(20))),
      day(20),
      day(1),
    );

    unavailable('Omar', DUE);
    await available('Sara');
  });

  it('a date after the due date', async () => {
    await kept(
      'date',
      record('Sale', figure('date', day(1)), figure('payDueDate', day(10))),
      day(1),
      day(11),
    );

    unavailable('Omar', DUE);
    await available('Sara');
  });

  const batch = () =>
    record('ProductBatch', figure('productionDate', day(10)), figure('expirationDate', day(20)));

  it.each([
    ['expirationDate', day(20), day(10), 'Expiration date can not be before production date'],
    ['productionDate', day(10), day(21), 'Expiration date can not be before production date'],
    ['expirationDate', day(20), null, 'Expiration Date is required'],
    ['productionDate', day(10), null, 'Production Date is required'],
  ])('a %s the batch cannot take (%#)', async (name, sara, omar, reason) => {
    await kept(name, batch(), sara, omar);

    unavailable('Omar', reason);
    await available('Sara');
  });
});
