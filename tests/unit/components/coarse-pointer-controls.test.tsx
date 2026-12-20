// @vitest-environment jsdom
import type { ColumnDef } from '@tanstack/react-table';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  Tabs,
  TabsList,
  TabsTrigger,
} from '@/components/animate-ui/components/animate/tabs.tsx';
import DataTable from '@/components/data-table.tsx';
import DatePicker from '@/components/date-picker.tsx';
import { ColorSwatch } from '@/components/color-swatch.tsx';
import { Calendar } from '@/components/ui/calendar.tsx';
import { COLOR_OPTIONS } from '@/lib/color-theme.ts';
import '@/i18n/i18n.ts';

// Coarse-pointer minimums for T135 (dialog tabs) and T136 (swatches, date-picker clear control,
// sort headers, calendar navigation). jsdom does not lay out, so these tests pin exact class tokens
// that produce the 44 px geometry. The real geometry is measured in a browser (see the task report).

// Compare whole class tokens, not substrings, so a merged token such as `...)][...]` fails.
const hasToken = (el: Element | null, token: string) =>
  el !== null && el.className.split(/\s+/).includes(token);

const matchMedia = (tablet: boolean) => {
  vi.stubGlobal('matchMedia', vi.fn().mockImplementation((query: string) => ({
    // The mobile card switch uses a max-width query. It matches only below tablet width.
    matches: query.includes('max-width') ? !tablet : false,
    media: query,
    onchange: null,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    addListener: vi.fn(),
    removeListener: vi.fn(),
    dispatchEvent: vi.fn(),
  })));
};

beforeEach(async () => {
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('dialog tabs on coarse pointers (T135)', () => {
  it('the list is 52 px tall on coarse pointers, so a 44 px trigger fits inside its padding', () => {
    render(
      <Tabs defaultValue="exist">
        <TabsList className="w-full">
          <TabsTrigger value="exist">Exist customer</TabsTrigger>
          <TabsTrigger value="add">New customer</TabsTrigger>
        </TabsList>
      </Tabs>,
    );
    // List content box = 52 - 2 x 3 px padding = 46 px, which holds a 44 px trigger.
    // The base h-9 (36 px) gives 30 px and cannot.
    expect(hasToken(screen.getByRole('tablist'), 'pointer-coarse:h-13')).toBe(true);
  });

  it('each trigger has a 44 px coarse-pointer minimum', () => {
    // The trigger height is calc(100% - 1px) of a wrapper that has no height, so it does not resolve
    // and the trigger would stay at its content height (about 28 px). min-h-11 sets the real minimum.
    render(
      <Tabs defaultValue="exist">
        <TabsList className="w-full">
          <TabsTrigger value="exist">Exist customer</TabsTrigger>
          <TabsTrigger value="add">New customer</TabsTrigger>
        </TabsList>
      </Tabs>,
    );
    for (const trigger of screen.getAllByRole('tab')) {
      expect(hasToken(trigger, 'pointer-coarse:min-h-11')).toBe(true);
    }
  });
});

describe('colour swatches on coarse pointers (T136)', () => {
  it('every swatch has a 44 px coarse-pointer box', () => {
    render(<ColorSwatch value="violet" onChange={() => {}} />);
    const swatches = COLOR_OPTIONS.map(({ token }) =>
      screen.getByTitle(token.charAt(0).toUpperCase() + token.slice(1)),
    );
    expect(swatches).toHaveLength(COLOR_OPTIONS.length);
    for (const swatch of swatches) {
      expect(hasToken(swatch, 'pointer-coarse:w-11')).toBe(true);
      expect(hasToken(swatch, 'pointer-coarse:h-11')).toBe(true);
    }
  });
});

describe('date picker clear control on coarse pointers (T136)', () => {
  it('the clear control is a 44 px target, not just its 16 px icon', () => {
    const { container } = render(
      <DatePicker value={new Date(2026, 0, 10)} onChange={() => {}} dismissable />,
    );
    const icon = container.querySelector('#date svg.lucide-x');
    expect(icon).toBeTruthy();
    const clear = icon?.parentElement ?? null;
    expect(hasToken(clear, 'pointer-coarse:min-h-11')).toBe(true);
    expect(hasToken(clear, 'pointer-coarse:min-w-11')).toBe(true);
    expect(hasToken(clear, 'pointer-coarse:flex')).toBe(true);
  });

  it('clicking the clear target still clears the value', () => {
    const onChange = vi.fn();
    const { container } = render(
      <DatePicker value={new Date(2026, 0, 10)} onChange={onChange} dismissable />,
    );
    const clear = container.querySelector('#date svg.lucide-x')?.parentElement as HTMLElement;
    fireEvent.click(clear);
    expect(onChange).toHaveBeenCalledWith(undefined);
  });
});

describe('calendar navigation and caption on coarse pointers (T136)', () => {
  it('the cell size grows to 44 px on coarse pointers, so nav buttons and caption follow it', () => {
    const { container } = render(
      <Calendar mode="single" defaultMonth={new Date(2026, 0, 1)} selected={new Date(2026, 0, 10)} />,
    );
    const root = container.querySelector('[data-slot="calendar"]');
    // Nav buttons are size-(--cell-size) and the caption is h-(--cell-size), so one variable covers them.
    expect(hasToken(root, 'pointer-coarse:[--cell-size:--spacing(11)]')).toBe(true);
    expect(hasToken(root, 'pointer-coarse:p-1')).toBe(true);
    // The fine-pointer base cell size is still present for desktop.
    expect(hasToken(root, '[--cell-size:--spacing(8)]')).toBe(true);
  });

  it('the month and year dropdown boxes are 44 px tall on coarse pointers', () => {
    const { container } = render(
      <Calendar mode="single" captionLayout="dropdown" defaultMonth={new Date(2026, 0, 1)} />,
    );
    const selects = container.querySelectorAll('select');
    expect(selects.length).toBeGreaterThan(0);
    for (const select of selects) {
      // The invisible <select> overlays its dropdown root (inset-0). The root's height comes from
      // the caption label sibling, so that label must carry the coarse 44 px height.
      const root = select.parentElement as HTMLElement;
      const label = Array.from(root.querySelectorAll('span')).find((el) =>
        hasToken(el, 'rdp-caption_label'),
      );
      expect(hasToken(label ?? null, 'pointer-coarse:h-11')).toBe(true);
    }
  });
});

describe('sortable table headers on coarse pointers at tablet widths (T136)', () => {
  it('a sortable header gets a 44 px coarse-pointer target at tablet widths', () => {
    matchMedia(true);
    const columns: ColumnDef<{ id: string; name: string }>[] = [
      { accessorKey: 'name', header: 'Name' },
    ];
    render(
      <DataTable
        data={[{ id: '1', name: 'Ada' }]}
        total={1}
        columns={columns}
        pagination={{ pageIndex: 0, pageSize: 20 }}
        onPaginationChange={vi.fn()}
      />,
    );
    const sortTarget = screen.getByText('Name').closest('div');
    expect(hasToken(sortTarget, 'cursor-pointer')).toBe(true);
    expect(hasToken(sortTarget, 'pointer-coarse:min-h-11')).toBe(true);
    expect(hasToken(sortTarget, 'pointer-coarse:items-center')).toBe(true);
  });
});
