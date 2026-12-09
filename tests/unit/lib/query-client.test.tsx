// @vitest-environment jsdom
import { QueryClientProvider, useQuery } from '@tanstack/react-query';
import { render, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({
  error: vi.fn(),
  info: vi.fn(),
}));
vi.mock('sonner', () => ({ toast }));

import { BackendError } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const databaseQuery = vi.fn(() => Promise.reject(new BackendError('DATABASE')));

function FailingDatabaseQuery() {
  useQuery({
    queryKey: ['database-error'],
    queryFn: databaseQuery,
  });
  return null;
}

describe('app query client error handling', () => {
  beforeEach(async () => {
    databaseQuery.mockClear();
    toast.error.mockClear();
    toast.info.mockClear();
    await i18n.changeLanguage('en');
  });

  it('keeps the default three retries and database error toast for other errors', async () => {
    const queryClient = createAppQueryClient();
    queryClient.setDefaultOptions({
      ...queryClient.getDefaultOptions(),
      queries: {
        ...queryClient.getDefaultOptions().queries,
        retryDelay: 0,
      },
    });

    render(
      <QueryClientProvider client={queryClient}>
        <FailingDatabaseQuery />
      </QueryClientProvider>,
    );

    await waitFor(() => expect(databaseQuery).toHaveBeenCalledTimes(4));
    expect(toast.error).toHaveBeenCalledOnce();
    expect(toast.error).toHaveBeenCalledWith('Database error', {
      description: new BackendError('DATABASE').message,
    });
    expect(toast.info).not.toHaveBeenCalled();
    queryClient.clear();
  });
});
