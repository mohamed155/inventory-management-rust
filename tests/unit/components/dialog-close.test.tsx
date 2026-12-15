// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const backend = vi.hoisted(() => ({
  setWindowTitle: vi.fn(),
  onBackButton: vi.fn(() => () => {}),
  leaveApp: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({ backend, isMobilePlatform: () => true }));

import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog.tsx';
import '@/i18n/i18n.ts';
import { useCurrentLang } from '@/store/lang.store.ts';

beforeEach(async () => {
  useCurrentLang.setState({ lang: 'en' });
  await i18n.changeLanguage('en');
});

afterEach(cleanup);

function renderDialog() {
  return render(
    <Dialog open>
      <DialogContent>
        <DialogTitle>Edit product</DialogTitle>
        <input aria-label="Name" />
      </DialogContent>
    </Dialog>,
  );
}

describe('shared dialog close control', () => {
  it('names the close button in English', () => {
    renderDialog();
    expect(screen.getByRole('button', { name: 'Close' })).toBeTruthy();
  });

  it('names the close button in Arabic', async () => {
    await i18n.changeLanguage('ar');
    renderDialog();
    expect(screen.getByRole('button', { name: 'إغلاق' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Close' })).toBeNull();
  });

  it('positions the close button by its logical inline end', () => {
    renderDialog();
    const close = screen.getByRole('button', { name: /close|إغلاق/i });
    expect(close.className).toContain(' end-4');
    expect(close.className).not.toMatch(/(^|\s)right-4(\s|$)/);
  });

  it('gives the close target a 44 px minimum on coarse pointers', () => {
    renderDialog();
    const close = screen.getByRole('button', { name: /close|إغلاق/i });
    expect(close.className).toContain('pointer-coarse:min-h-11');
    expect(close.className).toContain('pointer-coarse:min-w-11');
    expect(close.className).toContain('flex');
  });

  it('keeps the close button below the top safe-area inset and mirrors the end inset in RTL', () => {
    renderDialog();
    const close = screen.getByRole('button', { name: /close|إغلاق/i });
    expect(close.className).toContain('max-md:top-[max(1rem,env(safe-area-inset-top,0px))]');
    expect(close.className).toContain('max-md:end-[max(1rem,env(safe-area-inset-right,0px))]');
    expect(close.className).toContain('max-md:rtl:end-[max(1rem,env(safe-area-inset-left,0px))]');
  });

  it('keeps the dialog title below the top safe-area inset on mobile', () => {
    renderDialog();
    const content = screen.getByRole('dialog');
    expect(content.className).toContain('max-md:pt-[max(1.5rem,env(safe-area-inset-top,0px))]');
  });

  it('keeps a centered dialog inside the viewport height and scrollable (phone landscape is above md)', () => {
    // Landscape phones are wider than 767px, so they get the centered box, not the full-screen sheet.
    // Without a max height, a tall form on a ~410px-high landscape viewport would clip above and below.
    renderDialog();
    const content = screen.getByRole('dialog');
    expect(content.className).toContain('max-h-[calc(100dvh-2rem)]');
    expect(content.className).toContain('overflow-y-auto');
    expect(content.className).toContain('max-md:max-h-none');
  });
});
