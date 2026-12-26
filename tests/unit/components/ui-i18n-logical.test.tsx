// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, render, screen } from '@testing-library/react';
import i18n from 'i18next';
import type { ReactNode } from 'react';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

const backend = vi.hoisted(() => ({
  setWindowTitle: vi.fn(),
  onBackButton: vi.fn(() => () => {}),
  leaveApp: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({ backend, isMobilePlatform: () => false }));

import { Calendar } from '@/components/ui/calendar.tsx';
import { CommandShortcut } from '@/components/ui/command.tsx';
import { FieldError } from '@/components/ui/field.tsx';
import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationItem,
  PaginationNext,
  PaginationPrevious,
} from '@/components/ui/pagination.tsx';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select.tsx';
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table.tsx';
import BatchHistoryDialog from '@/components/dialogs/batch-history-dialog.tsx';
import PaymentHistoryDialog from '@/components/dialogs/payment-history-dialog.tsx';
import '@/i18n/i18n.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { inventoryKeys } from '@/services/inventory.ts';
import { useCurrentLang } from '@/store/lang.store.ts';

// The dialog reads the currency from the inventories, which the router has loaded by now.
function WithQueries({ children }: { children: ReactNode }) {
  const queryClient = createAppQueryClient();
  queryClient.setQueryData(inventoryKeys.all, []);
  return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
}

beforeAll(() => {
  // Radix Select calls these DOM methods when its content opens; jsdom does not implement them.
  Element.prototype.scrollIntoView = vi.fn();
  Element.prototype.hasPointerCapture = vi.fn(() => false);
  Element.prototype.releasePointerCapture = vi.fn();
});

beforeEach(async () => {
  useCurrentLang.setState({ lang: 'en' });
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

function renderPagination() {
  return render(
    <Pagination>
      <PaginationContent>
        <PaginationItem>
          <PaginationPrevious href="#" />
        </PaginationItem>
        <PaginationItem>
          <PaginationEllipsis />
        </PaginationItem>
        <PaginationItem>
          <PaginationNext href="#" />
        </PaginationItem>
      </PaginationContent>
    </Pagination>,
  );
}

describe('pagination labels follow the app language (T124)', () => {
  it('names the navigation and both links in English', () => {
    renderPagination();
    expect(screen.getByRole('navigation', { name: 'Pagination' })).toBeTruthy();
    expect(screen.getByRole('link', { name: 'Go to previous page' })).toBeTruthy();
    expect(screen.getByRole('link', { name: 'Go to next page' })).toBeTruthy();
    expect(document.body.textContent).toContain('More pages');
  });

  it('names the navigation and both links in Arabic', async () => {
    await i18n.changeLanguage('ar');
    renderPagination();
    expect(screen.getByRole('navigation', { name: 'ترقيم الصفحات' })).toBeTruthy();
    expect(screen.getByRole('link', { name: 'الانتقال إلى الصفحة السابقة' })).toBeTruthy();
    expect(screen.getByRole('link', { name: 'الانتقال إلى الصفحة التالية' })).toBeTruthy();
    expect(document.body.textContent).toContain('صفحات إضافية');
  });
});

describe('logical utilities replace physical left and right (T125)', () => {
  it('pagination text-side padding uses inline-start and inline-end', () => {
    renderPagination();
    const prev = screen.getByRole('link', { name: 'Go to previous page' });
    const next = screen.getByRole('link', { name: 'Go to next page' });
    expect(prev.className).toContain('sm:ps-2.5');
    expect(prev.className).not.toMatch(/sm:pl-2\.5/);
    expect(next.className).toContain('sm:pe-2.5');
    expect(next.className).not.toMatch(/sm:pr-2\.5/);
  });

  it('field error list is indented from the inline start', () => {
    const { container } = render(
      <FieldError errors={[{ message: 'First problem' }, { message: 'Second problem' }]} />,
    );
    const list = container.querySelector('ul');
    expect(list?.className).toContain('ms-4');
    expect(list?.className).not.toMatch(/(^|\s)ml-4(\s|$)/);
  });

  it('table cells with a checkbox drop the inline-end padding', () => {
    const { container } = render(
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Select</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <TableRow>
            <TableCell>x</TableCell>
          </TableRow>
        </TableBody>
      </Table>,
    );
    const head = container.querySelector('th');
    expect(head?.className).toContain('[&:has([role=checkbox])]:pe-0');
    expect(head?.className).not.toContain('[&:has([role=checkbox])]:pr-0');
  });

  it('command shortcut is pushed to the inline end', () => {
    render(<CommandShortcut>⌘K</CommandShortcut>);
    const shortcut = screen.getByText('⌘K');
    expect(shortcut.className).toContain('ms-auto');
    expect(shortcut.className).not.toMatch(/(^|\s)ml-auto(\s|$)/);
  });

  it('select item padding and check indicator use logical sides', () => {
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
    const item = document.querySelector('[data-slot="select-item"]') as HTMLElement;
    expect(item.className).toContain('pe-8');
    expect(item.className).toContain('ps-2');
    expect(item.className).not.toMatch(/(^|\s)pr-8(\s|$)/);
    expect(item.className).not.toMatch(/(^|\s)pl-2(\s|$)/);
    const indicator = document.querySelector('[data-slot="select-item-indicator"]') as HTMLElement;
    expect(indicator.className).toContain('end-2');
    expect(indicator.className).not.toMatch(/(^|\s)right-2(\s|$)/);
  });

  it('select items lay out in the app direction: rtl in Arabic, ltr in English', async () => {
    const renderSelect = () =>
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
    renderSelect();
    const english = document.querySelector('[data-slot="select-item"]');
    expect(english?.closest('[dir]')?.getAttribute('dir')).toBe('ltr');
    cleanup();

    await i18n.changeLanguage('ar');
    renderSelect();
    const arabic = document.querySelector('[data-slot="select-item"]');
    expect(arabic?.closest('[dir]')?.getAttribute('dir')).toBe('rtl');
  });

  it('calendar range ends use logical radius classes, not left or right', () => {
    const { container } = render(
      <Calendar
        mode="range"
        defaultMonth={new Date(2026, 0, 1)}
        selected={{ from: new Date(2026, 0, 10), to: new Date(2026, 0, 14) }}
      />,
    );
    expect(container.querySelector('[class*="rounded-l-md"]')).toBeNull();
    expect(container.querySelector('[class*="rounded-r-md"]')).toBeNull();
    const start = container.querySelector('[data-range-start="true"]') as HTMLElement;
    const end = container.querySelector('[data-range-end="true"]') as HTMLElement;
    expect(start.className).toContain('data-[range-start=true]:rounded-s-md');
    expect(end.className).toContain('data-[range-end=true]:rounded-e-md');
  });
});

/** Physical side utilities, with any variant prefix (hover:, sm:, ...) removed before matching. */
const PHYSICAL_CLASS =
  /^-?(ml|mr|pl|pr|left|right|text-left|text-right|rounded-l|rounded-r|rounded-tl|rounded-tr|rounded-bl|rounded-br|border-l|border-r)(-|$)/;

function physicalClasses(root: Element): string[] {
  return [root, ...root.querySelectorAll('*')]
    .flatMap((element) => [...element.classList])
    .filter((token) => PHYSICAL_CLASS.test(token.split(':').pop() ?? ''));
}

describe('new history dialogs use logical sides only (T057)', () => {
  const movements = [
    {
      id: 'm1', createdAt: new Date('2026-03-01T09:00:00.000Z'), type: 'sale' as const, change: -4,
      resultingQuantity: 6, userName: 'Ada', note: 'count', saleId: 'sale-1', purchaseId: null,
      reference: null, beforeUpgrade: false, purpose: null, conflictEntryId: null,
    },
  ];
  const payments = [
    { id: 'p1', createdAt: new Date('2026-03-01T09:00:00.000Z'), amount: 40, kind: 'correction' as const, userName: 'Ada',
      purpose: null, conflictEntryId: null, removed: false },
  ];

  it.each(['en', 'ar'] as const)('the batch history list has no physical side classes in %s', async (lang) => {
    await i18n.changeLanguage(lang);
    render(<BatchHistoryDialog open batchName="Tea" movements={movements} onClose={vi.fn()} onOpenRecord={vi.fn()} />);
    const list = document.querySelector('ul') as HTMLElement;
    expect(list).toBeTruthy();
    expect(physicalClasses(list)).toEqual([]);
    expect(list.className).toContain('divide-y');
  });

  it.each(['en', 'ar'] as const)('the payment history list has no physical side classes in %s', async (lang) => {
    await i18n.changeLanguage(lang);
    render(<PaymentHistoryDialog open payments={payments} onClose={() => {}} />, { wrapper: WithQueries });
    const list = document.querySelector('ul') as HTMLElement;
    expect(list).toBeTruthy();
    expect(physicalClasses(list)).toEqual([]);
  });
});

