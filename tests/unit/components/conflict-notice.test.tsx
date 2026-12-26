// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { ConflictNotice } from '@/components/conflicts/conflict-notice.tsx';
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog.tsx';
import '@/i18n/i18n.ts';
import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useConflictNoticeStore } from '@/store/conflict-notice.store.ts';
import { useDialogsStore } from '@/store/dialogs.store.ts';
import { useLockStore } from '@/store/lock.store.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';

const admin = { id: 'u1', username: 'sara', firstname: 'Sara', lastname: 'Ali', role: 'admin' } as const;
const assistant = { ...admin, id: 'u2', role: 'assistant' } as const;

let summary = { unresolved: 0, resolvableIds: [] as string[], updateNeeded: 0, everHad: false };
let getSummary = vi.fn();
let client = createAppQueryClient();
const onReview = vi.fn();

const ids = (count: number, prefix = 'c') => Array.from({ length: count }, (_, i) => `${prefix}${i}`);

/** What the backend says from now on. */
function has(resolvableIds: string[], more: Partial<typeof summary> = {}) {
  summary = {
    unresolved: resolvableIds.length,
    resolvableIds,
    updateNeeded: 0,
    everHad: true,
    ...more,
  };
}

/** A received change: every query is read again. */
const receive = () => act(async () => void (await client.invalidateQueries()));
const settle = () => act(() => new Promise<void>((resolve) => setTimeout(resolve, 20)));

const popup = () => screen.queryByRole('dialog', { name: /review|newer version/i });
const shown = async (text: string | RegExp) => {
  await waitFor(() => expect(popup()).not.toBeNull());
  expect(popup()!.textContent).toMatch(text);
};
const gone = () => waitFor(() => expect(popup()).toBeNull());
const notShown = async () => {
  await settle();
  expect(popup()).toBeNull();
};
const press = (name: string) => fireEvent.click(screen.getByRole('button', { name }));

function view(form = false) {
  return (
    <QueryClientProvider client={client}>
      {form && (
        <Dialog open>
          <DialogContent aria-describedby={undefined}>
            <DialogTitle>New sale</DialogTitle>
            <input aria-label="total" defaultValue="" />
          </DialogContent>
        </Dialog>
      )}
      <ConflictNotice onReview={onReview} />
    </QueryClientProvider>
  );
}

const signIn = (user: typeof admin | typeof assistant | null) =>
  act(() => {
    useCurrentUserStore.setState({ currentUser: user as never });
  });

beforeEach(async () => {
  await i18n.changeLanguage('en');
  signIn(null);
  signIn(admin);
  useConflictNoticeStore.getState().clear();
  useLockStore.setState({ locked: false });
  onReview.mockReset();
  has([]);
  summary.everHad = false;
  client = createAppQueryClient();
  getSummary = vi.fn(async () => ({ success: true as const, data: { ...summary } }));
  stubBackend({ getConflictSummary: getSummary });
});

afterEach(() => {
  cleanup();
  expect(useDialogsStore.getState().count).toBe(0);
});

describe('conflict popup: story 1', () => {
  it('1: leaves a half-filled form alone and appears after it is closed', async () => {
    const screenView = render(view(true));
    fireEvent.change(screen.getByLabelText('total'), { target: { value: '120' } });
    await settle();
    has(ids(5));
    await receive();
    await notShown();
    expect((screen.getByLabelText('total') as HTMLInputElement).value).toBe('120');

    screenView.rerender(view(false));

    await shown('5 conflicts need review');
    expect(screen.getAllByRole('dialog')).toHaveLength(1);
  });

  it('2: says 10 in one popup when 10 arrive together', async () => {
    render(view());
    await notShown();

    has(ids(10));
    await receive();

    await shown('10 conflicts need review');
    expect(screen.getAllByRole('dialog')).toHaveLength(1);
  });

  it('3: "Later" closes it and the same conflicts do not bring it back', async () => {
    has(ids(3));
    render(view());
    await shown('3 conflicts need review');

    press('Later');

    await gone();
    await receive();
    await notShown();
  });

  it('4: says how many are new after "Later"', async () => {
    has(ids(3));
    render(view());
    await shown('3 conflicts need review');
    press('Later');
    await gone();

    has([...ids(3), ...ids(2, 'n')]);
    await receive();

    await shown('2 new conflicts need review');
  });

  it('5: "Review now" opens the Conflicts page and closes the popup', async () => {
    has(ids(2));
    render(view());
    await shown('2 conflicts');

    press('Review now');

    expect(onReview).toHaveBeenCalledOnce();
    await gone();
    await receive();
    await notShown();
  });

  // 6 and 7 are about the count and the marks (T019, T020).

  it('8: counts for an assistant only what the role can resolve', async () => {
    signIn(assistant);
    has(['address'], { unresolved: 3 });
    render(view());

    await shown('1 conflict needs review');
  });

  it('9: shows nothing when all have closed before it could be shown', async () => {
    has(ids(2));
    const screenView = render(view(true));
    await waitFor(() => expect(getSummary).toHaveBeenCalled());
    await settle();
    // They close without any event: only reading again before opening can tell.
    has([]);
    const reads = getSummary.mock.calls.length;

    screenView.rerender(view(false));

    await waitFor(() => expect(getSummary.mock.calls.length).toBeGreaterThan(reads));
    await notShown();
  });
});

describe('conflict popup: waiting (FR-010)', () => {
  it('does not open when reading again fails', async () => {
    has(ids(2));
    const screenView = render(view(true));
    await waitFor(() => expect(getSummary).toHaveBeenCalled());
    await settle();
    getSummary.mockRejectedValue(new BackendError('NOT_IMPLEMENTED'));
    const reads = getSummary.mock.calls.length;

    screenView.rerender(view(false));

    await waitFor(() => expect(getSummary.mock.calls.length).toBeGreaterThan(reads));
    await notShown();
  });

  it('opens after a failed read once a later one succeeds', async () => {
    has(ids(2));
    const screenView = render(view(true));
    await waitFor(() => expect(getSummary).toHaveBeenCalled());
    await settle();
    // Not retried by the query client, so the read has failed for good when the popup is checked.
    getSummary.mockRejectedValue(new BackendError('NOT_IMPLEMENTED'));
    const reads = getSummary.mock.calls.length;
    screenView.rerender(view(false));
    await waitFor(() => expect(getSummary.mock.calls.length).toBeGreaterThan(reads));
    await notShown();

    getSummary.mockImplementation(async () => ({ success: true as const, data: { ...summary } }));
    await receive();

    await shown('2 conflicts');
  });

  it('waits for unsaved Settings text, and steps back for a dialog without counting as "Later"', async () => {
    let release = () => {};
    act(() => {
      release = useDialogsStore.getState().hold();
    });
    has(ids(2));
    const screenView = render(view());
    await notShown();

    act(() => release());
    await shown('2 conflicts');

    screenView.rerender(view(true));
    await gone();
    screenView.rerender(view(false));
    await shown('2 conflicts');
  });

  it('waits while the app is locked, and unlocking is not a sign-in', async () => {
    has(ids(3));
    useLockStore.setState({ locked: true });
    render(view());
    await notShown();

    act(() => useLockStore.getState().unlock());
    await shown('3 conflicts');
    press('Later');
    await gone();

    act(() => useLockStore.setState({ locked: true }));
    act(() => useLockStore.getState().unlock());
    await receive();
    await notShown();
  });

  it('waits while signed out, and a sign-in forgets "Later"', async () => {
    has(ids(2));
    signIn(null);
    render(view());
    await notShown();
    expect(getSummary).not.toHaveBeenCalled();

    signIn(admin);
    await shown('2 conflicts');
    press('Later');
    await gone();

    signIn(null);
    await notShown();
    signIn(admin);
    await shown('2 conflicts need review');
  });

  it('treats Escape as "Later"', async () => {
    has(ids(2));
    render(view());
    await shown('2 conflicts');

    fireEvent.keyDown(popup()!, { key: 'Escape' });

    await gone();
    await receive();
    await notShown();
  });
});

describe('conflict popup: what it announces (FR-011, FR-014)', () => {
  it('announces a conflict again that was postponed, resolved and opened again', async () => {
    has(['a', 'b']);
    render(view());
    await shown('2 conflicts');
    press('Later');
    await gone();

    has(['b']);
    await receive();
    await notShown();
    has(['a', 'b']);
    await receive();

    await shown('1 new conflict needs review');
  });

  it('announces changes in a newer format to admins', async () => {
    has([], { updateNeeded: 2 });
    render(view());

    await shown('2 changes need a newer version of the app');
    expect(popup()!.textContent).not.toMatch('conflict');
    press('Later');
    await gone();
    await receive();
    await notShown();

    has([], { updateNeeded: 3 });
    await receive();
    await shown('3 changes need a newer version of the app');
  });

  it('announces a newer format to a user who became admin after an assistant\'s "Later"', async () => {
    signIn(assistant);
    has(['address'], { updateNeeded: 2 });
    render(view());
    await shown('1 conflict needs review');
    press('Later');
    await gone();

    act(() => {
      useCurrentUserStore.setState({ currentUser: { ...assistant, role: 'admin' } as never });
    });

    await shown('2 changes need a newer version of the app');
  });

  it('says nothing to an assistant about a newer format', async () => {
    signIn(assistant);
    has([], { updateNeeded: 2 });
    render(view());

    await waitFor(() => expect(getSummary).toHaveBeenCalled());
    await notShown();
  });

  it('has Arabic text with the plural form of the number', async () => {
    await i18n.changeLanguage('ar');
    has(ids(2));
    render(view());

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeNull());
    expect(screen.getByRole('dialog').textContent).toContain(
      i18n.t('conflicts.notice.count', { count: 2 }),
    );
  });
});
