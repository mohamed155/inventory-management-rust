// @vitest-environment jsdom
import { cleanup, render } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

const backend = vi.hoisted(() => ({
  setWindowTitle: vi.fn(),
  onBackButton: vi.fn(() => () => {}),
  leaveApp: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({ backend, isMobilePlatform: () => false }));

import { Calendar } from '@/components/ui/calendar.tsx';
import { Command, CommandItem, CommandList } from '@/components/ui/command.tsx';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select.tsx';
import '@/i18n/i18n.ts';
import { useCurrentLang } from '@/store/lang.store.ts';

beforeAll(() => {
  // cmdk observes its list size; jsdom does not implement ResizeObserver.
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView = vi.fn();
  Element.prototype.hasPointerCapture = vi.fn(() => false);
  Element.prototype.releasePointerCapture = vi.fn();
});

beforeEach(async () => {
  useCurrentLang.setState({ lang: 'en' });
  await i18n.changeLanguage('en');
});

afterEach(cleanup);

// FR-014 / US2 AC4: a coarse pointer (finger) gets a 44 x 44 px minimum.
function expectCoarseMinimum(element: Element) {
  expect(element.className).toContain('pointer-coarse:min-h-11');
  expect(element.className).toContain('pointer-coarse:min-w-11');
}

describe('coarse-pointer touch minimum for picker controls (T128)', () => {
  it('command item (product and customer picker) has the 44 px minimum', () => {
    const { container } = render(
      <Command>
        <CommandList>
          <CommandItem value="rice">Rice</CommandItem>
        </CommandList>
      </Command>,
    );
    const item = container.querySelector('[data-slot="command-item"]');
    expect(item).toBeTruthy();
    expectCoarseMinimum(item as Element);
  });

  it('select item has the 44 px minimum', () => {
    render(
      <Select open>
        <SelectTrigger>
          <SelectValue placeholder="Pick" />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="a">Alpha</SelectItem>
        </SelectContent>
      </Select>,
    );
    const item = document.querySelector('[data-slot="select-item"]');
    expect(item).toBeTruthy();
    expectCoarseMinimum(item as Element);
  });

  it('calendar padding shrinks on coarse pointers so seven 44 px cells fit a 360 px dialog', () => {
    // 7 x 44 = 308 px of cells. A 360 px screen leaves 328 px inside a p-6 dialog, so the
    // calendar's own p-3 (24 px) would overflow by 4 px. On coarse pointers it uses p-1 (8 px).
    const { container } = render(
      <Calendar mode="single" defaultMonth={new Date(2026, 0, 1)} selected={new Date(2026, 0, 10)} />,
    );
    const root = container.querySelector('[data-slot="calendar"]');
    expect(root?.className).toContain('pointer-coarse:p-1');
  });

  it('calendar day cells have the 44 px minimum', () => {
    const { container } = render(
      <Calendar mode="single" defaultMonth={new Date(2026, 0, 1)} selected={new Date(2026, 0, 10)} />,
    );
    const days = container.querySelectorAll('button[data-day]');
    expect(days.length).toBeGreaterThan(0);
    for (const day of Array.from(days)) {
      expectCoarseMinimum(day);
    }
  });
});
