// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { ConflictDialog } from '@/components/conflicts/conflict-dialog.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import '@/i18n/i18n.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const ok = <T,>(data: T) => ({ success: true as const, data });
const device = { kind: 'this' as const, number: null };
const at = '2026-12-01T10:00:00.000Z';
const side = (key: string, userName: string, value: string, applied = false) => ({
  device,
  userName,
  at,
  key,
  applied,
  deleted: false,
  value: { kind: 'text', value },
  field: null,
  differs: ['value'],
});
const option = (kind: string, options: unknown[] = []) => ({
  kind,
  available: true,
  reason: null,
  options,
  confirm: false,
});

function conflict(more: Record<string, unknown> = {}) {
  return {
    id: 'c1',
    type: 'field',
    field: 'address',
    state: 'open',
    title: 'Mona',
    inventoryId: 'i1',
    inventoryName: 'Main store',
    makers: [],
    since: at,
    units: null,
    canResolve: true,
    token: 't1',
    currency: 'EGP',
    sides: [side('d1:1', 'Sara', 'Nile St', true), side('d2:1', 'Omar', 'Port Rd')],
    records: [],
    choices: [
      option('value', [
        { recordType: 'Side', id: 'd1:1', title: 'Sara', amount: null },
        { recordType: 'Side', id: 'd2:1', title: 'Omar', amount: null },
      ]),
    ],
    previous: null,
    ...more,
  };
}

let previewResolution = vi.fn();
let resolveConflict = vi.fn();

function stub(details: ReturnType<typeof conflict>) {
  previewResolution = vi.fn(async () =>
    ok({ token: 'p1', changes: [], deletes: [], removedPayments: 0, problems: [] }),
  );
  resolveConflict = vi.fn(async () => new Promise(() => {}));
  stubBackend({ getConflict: vi.fn(async () => ok(details)), previewResolution, resolveConflict });
}

async function open(more: Record<string, unknown>) {
  stub(conflict(more));
  render(
    <QueryClientProvider client={createAppQueryClient()}>
      <ConfirmProvider>
        <ConflictDialog userId="u2" conflictId="c1" onClose={() => {}} />
      </ConfirmProvider>
    </QueryClientProvider>,
  );
  await screen.findByText('Main store');
  return screen.getByRole('dialog');
}

const nothingToChoose = () => {
  expect(screen.queryByRole('radio')).toBeNull();
  expect(screen.queryByRole('checkbox')).toBeNull();
  expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Review' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
};

beforeEach(async () => {
  await i18n.changeLanguage('en');
  useCurrentUserStore.setState({ currentUser: { id: 'u2', role: 'assistant' } as never });
});

afterEach(cleanup);

describe('conflict dialog: an assistant', () => {
  it('sees the sides and that an admin needs to decide, and no choices', async () => {
    const dialog = await open({ field: 'unitPrice', canResolve: false, choices: [] });

    expect(dialog.textContent).toContain('An admin needs to decide this');
    expect(dialog.textContent).toContain('Nile St');
    expect(dialog.textContent).toContain('Port Rd');
    expect(dialog.textContent).toMatch(/Sara · This device/);
    nothingToChoose();
  });

  it('gets no choices for a conflict it may not resolve, whatever else was sent', async () => {
    const dialog = await open({ canResolve: false });

    expect(dialog.textContent).toContain('An admin needs to decide this');
    nothingToChoose();
  });

  it('sees no way to confirm or to edit a decision to check again', async () => {
    const dialog = await open({
      type: 'edit_delete',
      field: null,
      state: 'needs_review',
      canResolve: false,
      choices: [],
      records: [{ recordType: 'Customer', recordId: 'r1', title: 'Mona', figures: [] }],
    });

    expect(dialog.textContent).toContain('An admin needs to decide this');
    nothingToChoose();
    expect(screen.queryByRole('button', { name: /^Open / })).toBeNull();
  });

  it.each([
    ['an edited field', {}],
    [
      'a duplicate phone',
      {
        type: 'duplicate_phone',
        field: 'phone',
        choices: [
          option('assign', [
            { recordType: 'Customer', id: 'r1', title: 'Mona', amount: null },
            { recordType: 'Customer', id: 'r2', title: 'Nour', amount: null },
          ]),
        ],
      },
    ],
  ])('resolves %s', async (_name, more) => {
    await open(more);

    if ('type' in more) {
      fireEvent.click(screen.getByRole('radio', { name: /^Choose who keeps|^Assign|^Give/ }));
      fireEvent.click(screen.getByRole('radio', { name: /Mona/ }));
    } else {
      fireEvent.click(screen.getByRole('radio', { name: /^Choose the value/ }));
      fireEvent.click(screen.getByRole('radio', { name: /Port Rd/ }));
    }
    fireEvent.click(screen.getByRole('button', { name: 'Review' }));
    await screen.findByRole('region', { name: 'What saving will do' });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(resolveConflict).toHaveBeenCalled());
    expect(previewResolution.mock.calls[0]?.[0]).toBe('u2');
  });
});
