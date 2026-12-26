// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { At, marking } from '../../setup/marks.tsx';
import { ReviewMark } from '@/components/conflicts/review-mark.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const clients: ReturnType<typeof createAppQueryClient>[] = [];

function renderMark(mark: React.ReactNode) {
  const client = createAppQueryClient();
  clients.push(client);
  return render(
    <MemoryRouter initialEntries={['/customers']}>
      <QueryClientProvider client={client}>
        {mark}
        <At />
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

const at = () => screen.getByTestId('at').textContent;

beforeEach(async () => {
  useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
  await i18n.changeLanguage('en');
});
afterEach(() => {
  cleanup();
  for (const client of clients.splice(0)) client.clear();
  useCurrentUserStore.setState({ currentUser: null });
});

describe('review mark (FR-013)', () => {
  it.each([
    ['en', 'Needs review'],
    ['ar', 'يحتاج إلى مراجعة'],
  ])('is a button with an icon and text that opens the record’s list, in %s', async (language, text) => {
    await i18n.changeLanguage(language);
    const backend = stubBackend({ getConflictMarks: marking(['Customer', 'customer-1']) });
    renderMark(<ReviewMark records={[{ type: 'Customer', id: 'customer-1' }]} />);

    const mark = await screen.findByRole('button', { name: text });
    expect(mark.querySelector('svg[aria-hidden="true"]')).toBeTruthy();
    expect(mark.getAttribute('type')).toBe('button');
    expect(backend.getConflictMarks).toHaveBeenCalledWith('user-1');

    fireEvent.click(mark);
    expect(at()).toBe('/conflicts?record=customer-1');
  });

  it('is absent for a record in no conflict, and for another type with the same ID', async () => {
    const backend = stubBackend({ getConflictMarks: marking(['Customer', 'shared']) });
    renderMark(
      <>
        <ReviewMark records={[{ type: 'Provider', id: 'shared' }]} />
        <ReviewMark records={[{ type: 'Customer', id: 'other' }]} />
        <ReviewMark records={[{ type: 'Customer', id: undefined }]} />
      </>,
    );

    await waitFor(() => expect(backend.getConflictMarks).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('shows one mark for a row of several records and lists every marked one', async () => {
    stubBackend({
      getConflictMarks: marking(['ProductBatch', 'batch-1'], ['Product', 'product-1']),
    });
    renderMark(
      <ReviewMark
        records={[
          { type: 'ProductBatch', id: 'batch-1' },
          { type: 'Product', id: 'product-1' },
        ]}
      />,
    );

    fireEvent.click(await screen.findByRole('button', { name: 'Needs review' }));
    expect(at()).toBe('/conflicts?record=batch-1&record=product-1');
  });

  it('leaves only when `onOpen` goes', async () => {
    stubBackend({ getConflictMarks: marking(['Customer', 'customer-1']) });
    let go: (() => void) | undefined;
    renderMark(
      <ReviewMark
        records={[{ type: 'Customer', id: 'customer-1' }]}
        onOpen={(leave) => {
          go = leave;
        }}
      />,
    );

    fireEvent.click(await screen.findByRole('button', { name: 'Needs review' }));
    expect(at()).toBe('/customers');
    act(() => go?.());
    expect(at()).toBe('/conflicts?record=customer-1');
  });

  it('is not printed', async () => {
    stubBackend({ getConflictMarks: marking(['Customer', 'customer-1']) });
    renderMark(<ReviewMark records={[{ type: 'Customer', id: 'customer-1' }]} />);

    const mark = await screen.findByRole('button', { name: 'Needs review' });
    expect(mark.className.split(/\s+/)).toContain('print:hidden');
  });
});
