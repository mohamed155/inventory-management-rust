// @vitest-environment jsdom
import { QueryClientProvider } from '@tanstack/react-query';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import { At, marking } from '../../setup/marks.tsx';
import UserList from '@/components/settings/user-management/user-list.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { createAppQueryClient } from '@/lib/query-client.ts';
import { useCurrentUserStore } from '@/store/user.store.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const user = (id: string, username: string) => ({
  id, username, firstname: 'Ada', lastname: 'Lovelace', role: 'assistant',
});

afterEach(() => {
  cleanup();
  useCurrentUserStore.setState({ currentUser: null });
});

describe('UserList review mark (FR-013)', () => {
  it('marks the user in a conflict and opens its list', async () => {
    await i18n.changeLanguage('en');
    useCurrentUserStore.setState({ currentUser: { id: 'user-1' } as never });
    stubBackend({
      getUsers: vi.fn().mockResolvedValue({ success: true, data: [user('u1', 'ada'), user('u2', 'grace')] }),
      getConflictMarks: marking(['User', 'u2']),
    });
    const queryClient = createAppQueryClient();
    render(
      <MemoryRouter>
        <QueryClientProvider client={queryClient}>
          <ConfirmProvider>
            <UserList />
            <At />
          </ConfirmProvider>
        </QueryClientProvider>
      </MemoryRouter>,
    );

    const mark = await screen.findByRole('button', { name: 'Needs review' });
    expect(mark.closest('tr')?.textContent).toContain('grace');
    fireEvent.click(mark);
    expect(screen.getByTestId('at').textContent).toBe('/conflicts?record=u2');
    queryClient.clear();
  });
});
