// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import Combobox from '@/components/combobox.tsx';
import '@/i18n/i18n.ts';

// T140: on a coarse pointer the combobox popover must fit a phone in landscape. It becomes a
// column that caps at the available height, the list and search field get 44 px touch height,
// and the popover is modal only on mobile. jsdom does not lay out, so these tests pin whole class
// tokens; the real geometry and touch scrolling are checked in a browser or on a device.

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

const ITEMS = [
  'Alpha',
  'Bravo',
  'Charlie',
  'Delta',
  'Echo',
  'Foxtrot',
  'Golf',
  'Hotel',
  'India',
  'Juliett',
];

const openCombobox = (onChange = vi.fn()) => {
  render(<Combobox list={ITEMS} placeholder="Pick one" onChange={onChange} />);
  fireEvent.click(screen.getByRole('combobox'));
  const content = document.querySelector<HTMLElement>('[data-slot="popover-content"]');
  if (!content) throw new Error('popover content did not open');
  return { content, onChange };
};

const slot = (name: string) => {
  const el = document.querySelector<HTMLElement>(`[data-slot="${name}"]`);
  if (!el) throw new Error(`no element with data-slot="${name}"`);
  return el;
};

beforeEach(async () => {
  platform.mobile = false;
  await i18n.changeLanguage('en');
  // cmdk and the popover use these DOM APIs, which jsdom does not provide.
  Element.prototype.scrollIntoView = () => {};
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as never;
});

afterEach(() => {
  cleanup();
  document.body.style.pointerEvents = '';
});

describe('combobox popover on coarse pointers (T140)', () => {
  it('lays the popover out as a column capped at the available height', () => {
    const { content } = openCombobox();

    expect(hasToken(content, 'pointer-coarse:flex')).toBe(true);
    expect(hasToken(content, 'pointer-coarse:flex-col')).toBe(true);
    expect(
      hasToken(content, 'pointer-coarse:max-h-(--radix-popover-content-available-height)'),
    ).toBe(true);
  });

  it('lets the list shrink and scroll inside the capped popover', () => {
    openCombobox();
    const list = slot('command-list');

    expect(hasToken(list, 'pointer-coarse:min-h-0')).toBe(true);
    expect(hasToken(list, 'pointer-coarse:flex-1')).toBe(true);
    expect(hasToken(list, 'pointer-coarse:overscroll-contain')).toBe(true);
    // The base list cap stays, so the fine-pointer layout is unchanged.
    expect(hasToken(list, 'max-h-[300px]')).toBe(true);
  });

  it('lets the command root shrink with the popover on coarse pointers', () => {
    openCombobox();
    const root = slot('command');

    expect(hasToken(root, 'pointer-coarse:min-h-0')).toBe(true);
    expect(hasToken(root, 'pointer-coarse:flex-1')).toBe(true);
  });

  it('gives the search field a 44 px coarse-pointer height', () => {
    openCombobox();
    const wrapper = slot('command-input-wrapper');
    const input = slot('command-input');

    expect(hasToken(wrapper, 'h-9')).toBe(true);
    expect(hasToken(wrapper, 'pointer-coarse:h-11')).toBe(true);
    expect(hasToken(input, 'pointer-coarse:h-11')).toBe(true);
  });

  it('keeps the search field above the list in DOM order', () => {
    openCombobox();
    const wrapper = slot('command-input-wrapper');
    const list = slot('command-list');

    // DOCUMENT_POSITION_FOLLOWING (4) means the list comes after the wrapper.
    expect(wrapper.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('calls onChange with the item that was picked', () => {
    const { onChange } = openCombobox();
    const bravo = screen.getByText('Bravo').closest<HTMLElement>('[data-slot="command-item"]');
    if (!bravo) throw new Error('item Bravo not found');

    fireEvent.click(bravo);

    expect(onChange).toHaveBeenCalledTimes(1);
    expect(onChange).toHaveBeenCalledWith('Bravo');
  });
});

describe('combobox modal popover by platform (T140)', () => {
  it('is modal on mobile, so the dialog scroll lock does not block touch scrolling', () => {
    platform.mobile = true;
    openCombobox();

    expect(document.body.style.pointerEvents).toBe('none');
  });

  it('is non-modal on desktop, where the layout and pointer behaviour stay as they were', () => {
    platform.mobile = false;
    openCombobox();

    expect(document.body.style.pointerEvents).not.toBe('none');
  });
});
