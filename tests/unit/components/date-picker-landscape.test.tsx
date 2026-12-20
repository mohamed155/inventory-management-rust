// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import DatePicker from '@/components/date-picker.tsx';
import '@/i18n/i18n.ts';

// T139: a six-week month is 401 px tall with coarse pointers, so the popover must cap itself at
// the height Radix reports as available and scroll. jsdom does not lay out, so these tests pin
// whole class tokens and the runtime CSS variable; the real geometry is measured in a browser.

const { platform, backend } = vi.hoisted(() => ({
  platform: { mobile: false },
  backend: { setWindowTitle: () => {} },
}));
vi.mock('@/lib/backend.ts', () => ({
  backend,
  isMobilePlatform: () => platform.mobile,
}));

// Compare whole class tokens, not substrings, so a merged token such as `...)][...]` fails.
const tokensOf = (el: Element): string[] => el.className.split(/\s+/).filter(Boolean);
const hasToken = (el: Element | null, token: string) =>
  el !== null && tokensOf(el).includes(token);

const openPicker = () => {
  render(<DatePicker value={new Date(2026, 11, 1)} onChange={vi.fn()} />);
  fireEvent.click(screen.getByRole('button'));
  const content = document.querySelector<HTMLElement>('[data-slot="popover-content"]');
  if (!content) throw new Error('popover content did not open');
  return content;
};

beforeEach(async () => {
  platform.mobile = false;
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  document.body.style.pointerEvents = '';
});

describe('date picker popover on a landscape phone (T139)', () => {
  it('caps the popover at Radix available height on coarse pointers and lets it scroll', () => {
    const content = openPicker();

    expect(
      hasToken(content, 'pointer-coarse:max-h-(--radix-popover-content-available-height)'),
    ).toBe(true);
    expect(hasToken(content, 'pointer-coarse:overflow-y-auto')).toBe(true);
    expect(hasToken(content, 'pointer-coarse:overscroll-contain')).toBe(true);
  });

  it('keeps the 44 px coarse cells on the calendar inside the popover', () => {
    const content = openPicker();
    const calendar = content.querySelector('[class~="group/calendar"]');

    expect(hasToken(calendar, 'pointer-coarse:[--cell-size:--spacing(11)]')).toBe(true);
  });

  it('leaves the fine-pointer popover layout unchanged (no new non-coarse tokens)', () => {
    const content = openPicker();
    const fineTokens = tokensOf(content).filter((token) => !token.startsWith('pointer-coarse:'));

    expect(fineTokens).toContain('overflow-hidden');
    expect(fineTokens).toContain('w-auto');
    expect(fineTokens).toContain('p-0');
    expect(fineTokens.some((token) => token.startsWith('max-h-'))).toBe(false);
    expect(fineTokens).not.toContain('overflow-y-auto');
    expect(fineTokens).not.toContain('overscroll-contain');
  });

  it('exposes Radix available height on the content element at runtime', async () => {
    const content = openPicker();
    const wrapper = content.closest<HTMLElement>('[data-radix-popper-content-wrapper]');
    if (!wrapper) throw new Error('popper wrapper not found');

    // The content element declares --radix-popover-content-available-height as a reference to
    // --radix-popper-available-height. The floating-ui size middleware writes that value on the
    // popper wrapper, and the content inherits it. jsdom has no layout, so the px value here is
    // not a real measurement, but the chain must be present and written.
    expect(content.style.getPropertyValue('--radix-popover-content-available-height')).toBe(
      'var(--radix-popper-available-height)',
    );
    await waitFor(() =>
      expect(wrapper.style.getPropertyValue('--radix-popper-available-height')).toMatch(
        /^-?\d+(\.\d+)?px$/,
      ),
    );
  });

  it('makes the popover modal on mobile so the dialog scroll lock does not block finger scrolling', () => {
    platform.mobile = true;
    openPicker();

    // A modal Radix popover adds its own scroll lock on top of the dialog's, so touch scrolling
    // inside the portaled popover is allowed. Modal popovers also disable outside pointer events.
    expect(document.body.style.pointerEvents).toBe('none');
  });

  it('keeps the non-modal popover on desktop, where the layout and pointer behaviour stay as they were', () => {
    platform.mobile = false;
    openPicker();

    expect(document.body.style.pointerEvents).not.toBe('none');
  });
});
