// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const backend = vi.hoisted(() => ({
  handler: undefined as (() => void) | undefined,
  setWindowTitle: vi.fn(),
  onBackButton: vi.fn((callback: () => void) => {
    backend.handler = callback;
    return () => {};
  }),
  leaveApp: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({ backend, isMobilePlatform: () => true }));

import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { Dialog, DialogContent, DialogFooter, DialogTitle } from '@/components/ui/dialog.tsx';
import { useBackButton } from '@/hooks/use-back-button.ts';
import { useUnsavedGuard } from '@/hooks/use-unsaved-guard.ts';
import '@/i18n/i18n.ts';
import { useCurrentLang } from '@/store/lang.store.ts';
import { useLockStore } from '@/store/lock.store.ts';

// A form dialog wired the way the product forms are: every dismissal goes through the guard.
function FormDialog({ dirty = true }: { dirty?: boolean }) {
  const [open, setOpen] = useState(true);
  const openChange = useUnsavedGuard({ formState: { isDirty: dirty } }, () => setOpen(false));
  useBackButton();
  return (
    <Dialog open={open} onOpenChange={openChange}>
      <DialogContent>
        <DialogTitle>Edit product</DialogTitle>
        <input aria-label="Name" defaultValue="Rice" />
        <DialogFooter>
          <button type="button">Save</button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function renderForm(props: { dirty?: boolean } = {}) {
  return render(
    <ConfirmProvider>
      <FormDialog {...props} />
    </ConfirmProvider>,
  );
}

function pressAndroidBack() {
  act(() => backend.handler?.());
}

beforeEach(async () => {
  backend.handler = undefined;
  backend.onBackButton.mockClear();
  useLockStore.setState({ locked: false });
  useCurrentLang.setState({ lang: 'en' });
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe('unsaved form dismissal on mobile', () => {
  it('close button asks first, Keep editing leaves the form open, Discard closes it', async () => {
    renderForm();
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));

    expect(screen.getByText('Discard unsaved changes?')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
    expect(screen.queryByText('Discard unsaved changes?')).toBeNull();
    expect(screen.getByRole('textbox', { name: 'Name' })).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));
    await waitFor(() => expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull());
  });

  it('Android Back asks first and the same two buttons decide', async () => {
    renderForm();
    pressAndroidBack();
    expect(screen.getByText('Discard unsaved changes?')).toBeTruthy();
    expect(screen.getByText('Your changes have not been saved.')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
    expect(screen.getByRole('textbox', { name: 'Name' })).toBeTruthy();

    pressAndroidBack();
    fireEvent.click(screen.getByRole('button', { name: 'Discard changes' }));
    await waitFor(() => expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull());
  });

  it('the Android back-dispatch path (incl. edge swipe) asks first; no separate swipe handler exists', () => {
    // Android gesture-nav edge swipe is dispatched by OnBackPressedCallback and arrives here as
    // back-button. This test covers that dispatch, not a real touch swipe (see the emulator notes).
    renderForm();
    expect(backend.onBackButton).toHaveBeenCalledOnce();
    pressAndroidBack();
    expect(screen.getByText('Discard unsaved changes?')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
    expect(screen.getByRole('textbox', { name: 'Name' })).toBeTruthy();
  });

  it('a clean form closes without asking', () => {
    renderForm({ dirty: false });
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.queryByText('Discard unsaved changes?')).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull();
  });

  it('shows the Arabic Keep and Discard labels when the app is in Arabic', async () => {
    await i18n.changeLanguage('ar');
    renderForm();
    pressAndroidBack();
    expect(screen.getByRole('button', { name: 'متابعة التعديل' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'تجاهل التغييرات' })).toBeTruthy();
  });
});
