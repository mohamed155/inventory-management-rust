// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import App from '@/App.tsx';
import OldAppRemovalDialog from '@/components/dialogs/old-app-removal-dialog.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useCurrentLang } from '@/store/lang.store.ts';
import '@/i18n/i18n.ts';
import i18n from 'i18next';

const toast = vi.hoisted(() => ({ success: vi.fn(), error: vi.fn() }));
vi.mock('sonner', async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  toast,
}));
vi.mock('@/router.tsx', () => ({ default: () => <div /> }));
vi.mock('@/components/ui/sonner.tsx', () => ({ Toaster: () => null }));

beforeEach(async () => {
  useCurrentLang.setState({ lang: 'en' });
  await i18n.changeLanguage('en');
});
afterEach(() => {
  cleanup();
  useCurrentUserStore.setState({ currentUser: null });
  vi.clearAllMocks();
});

describe('OldAppRemovalDialog', () => {
  it('checks eligibility after sign-in and shows the offer only when unanswered', async () => {
    const backend = stubBackend({
      getOldAppStatus: vi.fn().mockResolvedValue({ installed: true, offerAnswered: false }),
      answerOldAppRemoval: vi.fn().mockResolvedValue('declined'),
    });
    render(<App />);
    expect(backend.getOldAppStatus).not.toHaveBeenCalled();
    useCurrentUserStore.getState().setCurrentUser({
      id: 'user-1',
      firstname: 'Ada',
      lastname: 'Lovelace',
      username: 'ada',
      role: 'admin',
    });

    await waitFor(() =>
      expect(screen.getByRole('heading', { name: 'Remove the old app?' })).toBeTruthy(),
    );
    expect(backend.getOldAppStatus).toHaveBeenCalledOnce();
  });

  it.each([
    { installed: true, offerAnswered: true },
    { installed: false, offerAnswered: false },
  ])('does not show the offer for status $installed / $offerAnswered', async (status) => {
    const backend = stubBackend({ getOldAppStatus: vi.fn().mockResolvedValue(status) });
    render(<OldAppRemovalDialog open onClose={vi.fn()} />);
    await waitFor(() => expect(backend.getOldAppStatus).toHaveBeenCalledOnce());
    expect(screen.queryByRole('heading', { name: 'Remove the old app?' })).toBeNull();
  });

  it('keeps the app when requested and closes the offer', async () => {
    const onClose = vi.fn();
    const backend = stubBackend({
      getOldAppStatus: vi.fn().mockResolvedValue({ installed: true, offerAnswered: false }),
      answerOldAppRemoval: vi.fn().mockResolvedValue('declined'),
    });
    render(<OldAppRemovalDialog open onClose={onClose} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Keep it' }));

    await waitFor(() => expect(backend.answerOldAppRemoval).toHaveBeenCalledWith(false));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it.each([
    ['removed', 'The old app was removed.'],
    ['cancelled', 'The old app was not removed.'],
    ['failed', 'The old app was not removed.'],
  ] as const)('shows the result toast for %s and closes', async (result, message) => {
    const onClose = vi.fn();
    const backend = stubBackend({
      getOldAppStatus: vi.fn().mockResolvedValue({ installed: true, offerAnswered: false }),
      answerOldAppRemoval: vi.fn().mockResolvedValue(result),
    });
    render(<OldAppRemovalDialog open onClose={onClose} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Remove' }));

    await waitFor(() => expect(backend.answerOldAppRemoval).toHaveBeenCalledWith(true));
    if (result === 'removed') {
      expect(toast.success).toHaveBeenCalledWith(message);
    } else {
      expect(toast.error).toHaveBeenCalledWith(message);
    }
    expect(onClose).toHaveBeenCalledOnce();
  });
});
