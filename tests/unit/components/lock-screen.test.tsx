// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const auth = vi.hoisted(() => ({ signIn: vi.fn(), unlockSession: vi.fn() }));
vi.mock('@/services/auth.ts', () => ({ signIn: auth.signIn, unlockSession: auth.unlockSession }));
vi.mock('@/lib/backend.ts', () => ({ isMobilePlatform: () => true, backend: { setWindowTitle: vi.fn() } }));

import { LockScreen } from '@/components/lock-screen.tsx';
import type { CurrentUser } from '@/models/user.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useLockStore } from '@/store/lock.store.ts';
import '@/i18n/i18n.ts';
import { BackendError } from '@/lib/backend-errors.ts';

const lockedUser = { id: 'user-a', username: 'sara', firstname: 'Sara', lastname: 'Ali', role: 'admin' } as CurrentUser;
const otherUser = { ...lockedUser, id: 'user-b', username: 'omar', firstname: 'Omar' } as CurrentUser;

function renderLock(openDialog: ReactNode = (
  <div role="dialog" data-form-dialog>
    <input aria-label="unfinished value" defaultValue="secret sale total" />
  </div>
)) {
  const client = new QueryClient();
  const clear = vi.spyOn(client, 'clear');
  const view = render(
    <QueryClientProvider client={client}>
      {openDialog}
      <LockScreen />
    </QueryClientProvider>,
  );
  return { ...view, client, clear };
}

beforeEach(async () => {
  await i18n.changeLanguage('en');
  auth.signIn.mockReset();
  auth.unlockSession.mockReset();
  useCurrentUserStore.setState({ currentUser: lockedUser });
  useLockStore.setState({ locked: true, appKey: 0, backgroundedAt: 100 });
});

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe('LockScreen', () => {
  it('opens above an unfinished form, focuses the password and hides form values', async () => {
    const view = renderLock();
    await waitFor(() => expect(document.querySelector('#lock-screen-dialog')).toBeTruthy());
    const lockDialog = document.querySelector('#lock-screen-dialog') as HTMLElement;
    expect(lockDialog.textContent).toContain('A form is unfinished.');
    expect(lockDialog.textContent).not.toContain('secret sale total');
    const password = lockDialog.querySelector('input[type="password"]') as HTMLInputElement;
    expect(document.activeElement).toBe(password);
    fireEvent.keyDown(lockDialog, { key: 'Escape' });
    fireEvent.pointerDown(document.body);
    expect(useLockStore.getState().locked).toBe(true);
    view.unmount();
  });

  it('reports an unfinished form only while a marked form dialog is open (T132)', async () => {
    const view = renderLock(
      <div role="dialog" aria-label="sale">
        <input aria-label="sale value" defaultValue="unsaved" />
      </div>,
    );
    await waitFor(() => expect(document.querySelector('#lock-screen-dialog')).toBeTruthy());
    expect(document.querySelector('#lock-screen-dialog')?.textContent).not.toContain('A form is unfinished.');
    view.unmount();

    renderLock();
    await waitFor(() => expect(document.querySelector('#lock-screen-dialog')?.textContent).toContain('A form is unfinished.'));
  });

  it('does not report an unfinished form for an invoice, details or filter dialog (T132)', async () => {
    const view = renderLock(
      <div role="dialog" aria-label="invoice">
        <input aria-label="invoice value" defaultValue="secret sale total" />
      </div>,
    );
    await waitFor(() => expect(document.querySelector('#lock-screen-dialog')).toBeTruthy());
    const lockDialog = document.querySelector('#lock-screen-dialog') as HTMLElement;
    expect(lockDialog.textContent).not.toContain('A form is unfinished.');
    view.unmount();
  });

  it('unlocks as the same user and leaves the unfinished form mounted', async () => {
    const view = renderLock();
    auth.unlockSession.mockResolvedValue(lockedUser);
    const lockDialog = document.querySelector('#lock-screen-dialog') as HTMLElement;
    fireEvent.change(lockDialog.querySelector('input[type="password"]') as HTMLInputElement, { target: { value: 'correct horse' } });
    fireEvent.click(lockDialog.querySelector('button[type="submit"]') as HTMLButtonElement);
    await waitFor(() => expect(useLockStore.getState().locked).toBe(false));
    expect((document.querySelector('[aria-label="unfinished value"]') as HTMLInputElement).value).toBe('secret sale total');
    expect(view.clear).not.toHaveBeenCalled();
  });

  it('signs in another user, increments the app key and clears cached queries', async () => {
    const view = renderLock();
    auth.signIn.mockResolvedValue(otherUser);
    const lockDialog = document.querySelector('#lock-screen-dialog') as HTMLElement;
    fireEvent.click(Array.from(lockDialog.querySelectorAll('button')).find((button) => button.textContent?.includes('Sign in as someone else')) as HTMLButtonElement);
    fireEvent.change(lockDialog.querySelector('input[autocomplete="username"]') as HTMLInputElement, { target: { value: 'omar' } });
    fireEvent.change(lockDialog.querySelector('input[type="password"]') as HTMLInputElement, { target: { value: 'secret' } });
    fireEvent.click(lockDialog.querySelector('button[type="submit"]') as HTMLButtonElement);
    await waitFor(() => expect(useLockStore.getState().appKey).toBe(1));
    expect(useCurrentUserStore.getState().currentUser?.id).toBe('user-b');
    expect(view.clear).toHaveBeenCalledOnce();
  });

  it('tells a blocked user to ask an admin', async () => {
    auth.unlockSession.mockRejectedValue(new BackendError('SIGN_IN_BLOCKED'));
    renderLock();
    await waitFor(() => expect(document.querySelector('#lock-screen-dialog input[type="password"]')).toBeTruthy());
    const password = document.querySelector('#lock-screen-dialog input[type="password"]') as HTMLInputElement;
    fireEvent.change(password, { target: { value: 'secret123' } });
    fireEvent.submit(password.closest('form') as HTMLFormElement);
    await waitFor(() =>
      expect(document.querySelector('#lock-screen-dialog')?.textContent).toContain('Ask an admin for help.'),
    );
    expect(useLockStore.getState().locked).toBe(true);
  });

  it('shows the translated error for an invalid password', async () => {
    renderLock();
    auth.unlockSession.mockResolvedValue(null);
    const lockDialog = document.querySelector('#lock-screen-dialog') as HTMLElement;
    fireEvent.change(lockDialog.querySelector('input[type="password"]') as HTMLInputElement, { target: { value: 'wrong' } });
    fireEvent.click(lockDialog.querySelector('button[type="submit"]') as HTMLButtonElement);
    await waitFor(() => expect(lockDialog.textContent).toContain('The password is incorrect.'));
    expect(useLockStore.getState().locked).toBe(true);
  });

  const submitPassword = async (value: string) => {
    await waitFor(() => expect(document.querySelector('#lock-screen-dialog input[type="password"]')).toBeTruthy());
    const password = document.querySelector('#lock-screen-dialog input[type="password"]') as HTMLInputElement;
    fireEvent.change(password, { target: { value } });
    fireEvent.submit(password.closest('form') as HTMLFormElement);
  };

  it('unlocks by id, so a username that became held does not matter (spec 012, FR-061)', async () => {
    useCurrentUserStore.setState({ currentUser: { ...lockedUser, username: 'sara#user-a' } });
    auth.unlockSession.mockResolvedValue({ ...lockedUser, username: 'sara#user-a', heldUsername: 'sara' });
    renderLock();
    await submitPassword('secret123');
    await waitFor(() => expect(useLockStore.getState().locked).toBe(false));
    expect(auth.unlockSession).toHaveBeenCalledWith('user-a', 'secret123');
    expect(auth.signIn).not.toHaveBeenCalled();
  });

  it('tells another user that their username is held (spec 012, FR-060)', async () => {
    auth.signIn.mockRejectedValue(new BackendError('USERNAME_HELD'));
    renderLock();
    await waitFor(() => expect(document.querySelector('#lock-screen-dialog')).toBeTruthy());
    const lockDialog = document.querySelector('#lock-screen-dialog') as HTMLElement;
    fireEvent.click(Array.from(lockDialog.querySelectorAll('button')).find((button) => button.textContent?.includes('Sign in as someone else')) as HTMLButtonElement);
    fireEvent.change(lockDialog.querySelector('input[autocomplete="username"]') as HTMLInputElement, { target: { value: 'omar' } });
    await submitPassword('secret123');
    await waitFor(() => expect(lockDialog.textContent).toContain('Someone else uses this username.'));
    expect(useLockStore.getState().locked).toBe(true);
  });

  const dialog = async () => {
    await waitFor(() => expect(document.querySelector('#lock-screen-dialog')).toBeTruthy());
    return document.querySelector('#lock-screen-dialog') as HTMLElement;
  };
  const press = (within: HTMLElement, text: string) =>
    fireEvent.click(
      Array.from(within.querySelectorAll('button')).find((button) => button.textContent === text) as HTMLButtonElement,
    );
  const visibleLabels = (within: HTMLElement) =>
    Array.from(within.querySelectorAll('input')).map((input) => input.labels?.[0]?.textContent);

  it('shows a visible label above every input in both modes', async () => {
    renderLock();
    const lockDialog = await dialog();
    expect(visibleLabels(lockDialog)).toEqual(['Password']);
    press(lockDialog, 'Sign in as someone else');
    expect(visibleLabels(lockDialog)).toEqual(['Username', 'Password']);
  });

  it('goes back to the signed-in user and forgets what was typed', async () => {
    auth.signIn.mockResolvedValue(null);
    renderLock();
    const lockDialog = await dialog();
    press(lockDialog, 'Sign in as someone else');
    fireEvent.change(lockDialog.querySelector('input[autocomplete="username"]') as HTMLInputElement, { target: { value: 'omar' } });
    await submitPassword('secret123');
    await waitFor(() => expect(lockDialog.textContent).toContain('The password is incorrect.'));
    press(lockDialog, 'Back');
    expect(lockDialog.textContent).toContain('Sara Ali');
    expect(lockDialog.textContent).not.toContain('The password is incorrect.');
    expect(lockDialog.querySelector('input[autocomplete="username"]')).toBeNull();
    expect((lockDialog.querySelector('input[type="password"]') as HTMLInputElement).value).toBe('');
  });

  it('opens on the signed-in user at the next lock after someone else signed in', async () => {
    auth.signIn.mockResolvedValue(otherUser);
    renderLock();
    const lockDialog = await dialog();
    press(lockDialog, 'Sign in as someone else');
    fireEvent.change(lockDialog.querySelector('input[autocomplete="username"]') as HTMLInputElement, { target: { value: 'omar' } });
    await submitPassword('secret123');
    await waitFor(() => expect(useLockStore.getState().locked).toBe(false));
    useLockStore.setState({ locked: true });
    const next = await dialog();
    expect(next.textContent).toContain('Omar Ali');
    expect(next.querySelector('input[autocomplete="username"]')).toBeNull();
  });

  it('holds the form still while a sign-in is being checked', async () => {
    let answer: (user: CurrentUser | null) => void = () => {};
    auth.signIn.mockReturnValue(new Promise((resolve) => (answer = resolve)));
    renderLock();
    const lockDialog = await dialog();
    press(lockDialog, 'Sign in as someone else');
    fireEvent.change(lockDialog.querySelector('input[autocomplete="username"]') as HTMLInputElement, { target: { value: 'omar' } });
    await submitPassword('secret123');
    const buttons = () => Array.from(lockDialog.querySelectorAll('button'));
    await waitFor(() => expect(buttons().every((button) => button.disabled)).toBe(true));
    press(lockDialog, 'Back');
    await submitPassword('secret123');
    expect(lockDialog.querySelector('input[autocomplete="username"]')).toBeTruthy();
    expect(auth.signIn).toHaveBeenCalledOnce();
    answer(null);
    await waitFor(() => expect(buttons().some((button) => button.disabled)).toBe(false));
  });
});
