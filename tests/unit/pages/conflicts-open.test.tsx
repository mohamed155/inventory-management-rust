// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { useEffect } from 'react';
import { MemoryRouter, useLocation } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { marking } from '../../setup/marks.tsx';
import { ReviewMark } from '@/components/conflicts/review-mark.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import '@/i18n/i18n.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import Conflicts from '@/pages/conflicts.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';

const ok = <T,>(data: T) => ({ success: true as const, data });
const device = { kind: 'this' as const, number: null };
const at = '2026-12-01T10:00:00.000Z';

const item = (id: string, title: string) => ({
  id,
  type: 'edit_delete',
  field: null,
  state: 'open',
  title,
  inventoryId: 'i1',
  inventoryName: 'Main store',
  makers: [{ device, userName: 'Sara', at }],
  since: at,
  units: null,
  canResolve: true,
});

const details = (id: string) => ({
  ...item(id, id === 'c2' ? 'Bread' : 'Milk'),
  token: 't1',
  currency: 'EGP',
  sides: [],
  records: [],
  choices: [{ kind: 'keep', available: true, reason: null, options: [], confirm: false }],
  previous: null,
});

let items: ReturnType<typeof item>[];
let listConflicts = vi.fn();
let getConflict = vi.fn();

let address = '';
function Address() {
  const location = useLocation();
  useEffect(() => {
    address = location.pathname + location.search;
  }, [location]);
  return null;
}

function stub(more: Record<string, unknown> = {}) {
  listConflicts = vi.fn(async () => ok(items));
  getConflict = vi.fn(async (_u: string, id: string) => ok(details(id)));
  stubBackend({
    listConflicts,
    getConflict,
    getConflictSummary: vi.fn(async () =>
      ok({ unresolved: items.length, resolvableIds: [], updateNeeded: 0, everHad: true }),
    ),
    getAllInventories: vi.fn().mockResolvedValue(ok([])),
    ...more,
  });
}

function show(entry: string | { pathname: string; search?: string; state?: unknown }, extra?: React.ReactNode) {
  return render(
    <MemoryRouter initialEntries={[entry]}>
      <QueryClientProvider client={createAppQueryClient()}>
        <ConfirmProvider>
          {extra ?? <Conflicts />}
          <Address />
        </ConfirmProvider>
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

const dialog = () => screen.findByRole('dialog', { name: 'Edited and deleted' });

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useCurrentUserStore.setState({ currentUser: { id: 'u1', username: 'sara', role: 'admin' } as never });
  items = [item('c1', 'Milk'), item('c2', 'Bread')];
  address = '';
  stub();
});

afterEach(cleanup);

describe('conflicts page: opening a conflict (T062)', () => {
  it('opens the dialog of an entry of the list, and closing returns to it', async () => {
    show('/conflicts?type=edit_delete');
    const open = (await screen.findAllByRole('button', { name: 'Open' }))[1]!;
    open.focus();
    fireEvent.click(open);

    expect((await dialog()).textContent).toContain('Bread');
    expect(getConflict).toHaveBeenCalledWith('u1', 'c2');
    expect(address).toBe('/conflicts?type=edit_delete&conflict=c2');

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(address).toBe('/conflicts?type=edit_delete');
    await waitFor(() => expect(document.activeElement).toBe(open));
  });

  it('opens the conflict the address names', async () => {
    show('/conflicts?conflict=c2');

    expect((await dialog()).textContent).toContain('Bread');
  });

  it('opens the conflict a mark stands for', async () => {
    show({ pathname: '/conflicts', search: '?record=r1', state: { conflict: 'c1' } });

    expect((await dialog()).textContent).toContain('Milk');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(address).toBe('/conflicts?record=r1');
  });

  it('stays closed when the address names none', async () => {
    show('/conflicts');

    await screen.findAllByRole('button', { name: 'Open' });
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('refreshes the list after saving', async () => {
    const preview = { token: 'p1', changes: [], deletes: [], removedPayments: 0, problems: [] };
    stub({
      previewResolution: vi.fn(async () => ok(preview)),
      resolveConflict: vi.fn(async () => {
        items = [items[1]!];
        return ok({
          id: 'e1',
          type: 'edit_delete',
          title: 'Milk',
          inventoryName: null,
          choice: 'keep',
          userName: null,
          device,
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
        });
      }),
    });
    show('/conflicts?conflict=c1');
    await dialog();

    fireEvent.click(screen.getByRole('radio', { name: /^Keep/ }));
    fireEvent.click(screen.getByRole('button', { name: 'Review' }));
    await screen.findByRole('region', { name: 'What saving will do' });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await waitFor(() => expect(screen.getAllByRole('button', { name: 'Open' })).toHaveLength(1));
    // The router navigates in a transition, which may end after the dialog is gone.
    await waitFor(() => expect(address).toBe('/conflicts'));
  });
});

describe('review mark: opening (FR-013)', () => {
  function Opened() {
    const location = useLocation();
    return <p data-testid="state">{JSON.stringify(location.state)}</p>;
  }
  const mark = async (conflicts: number) => {
    const one = marking(['Customer', 'r1']);
    stubBackend({
      getConflictMarks: vi.fn(async () => {
        const { data } = await one();
        return ok((data as { recordId: string }[]).map((entry) => ({ ...entry, conflictIds: ['c1', 'c2'].slice(0, conflicts) })));
      }),
    });
    show(
      '/customers',
      <>
        <ReviewMark records={[{ type: 'Customer', id: 'r1' }]} />
        <Opened />
      </>,
    );
    fireEvent.click(await screen.findByRole('button', { name: 'Needs review' }));
    await waitFor(() => expect(address).toBe('/conflicts?record=r1'));
    return JSON.parse(screen.getByTestId('state').textContent!);
  };

  it('asks for the conflict itself when there is one', async () => {
    expect(await mark(1)).toEqual({ conflict: 'c1' });
  });

  it('asks only for the list when there are several', async () => {
    expect(await mark(2)).toBeNull();
  });
});
