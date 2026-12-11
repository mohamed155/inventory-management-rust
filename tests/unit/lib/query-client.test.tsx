// @vitest-environment jsdom
import {
  MutationObserver,
  QueryClientProvider,
  useQuery,
} from '@tanstack/react-query';
import { render, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const toast = vi.hoisted(() => ({
  error: vi.fn(),
  info: vi.fn(),
}));
vi.mock('sonner', () => ({ toast }));

import { BackendError, type BackendErrorCode } from '@/lib/backend-errors.ts';
import { createAppQueryClient } from '@/lib/query-client.ts';
import i18n from 'i18next';
import '@/i18n/i18n.ts';

const databaseQuery = vi.fn(() => Promise.reject(new BackendError('DATABASE')));
const invalidDashboardSettingQuery = vi.fn(() =>
  Promise.reject(new BackendError('INVALID_DASHBOARD_SETTING' as BackendErrorCode, 'days')),
);

function FailingDatabaseQuery() {
  useQuery({
    queryKey: ['database-error'],
    queryFn: databaseQuery,
  });
  return null;
}

function FailingDashboardSettingQuery() {
  useQuery({
    queryKey: ['invalid-dashboard-setting'],
    queryFn: invalidDashboardSettingQuery,
  });
  return null;
}

describe('app query client error handling', () => {
  beforeEach(async () => {
    databaseQuery.mockClear();
    invalidDashboardSettingQuery.mockClear();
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

  it('shows no notice when a page query is not supported yet, and does not retry it', async () => {
    const queryClient = createAppQueryClient();
    const unsupported = vi.fn(() =>
      Promise.reject(new BackendError('NOT_IMPLEMENTED')),
    );
    function UnsupportedQuery() {
      useQuery({ queryKey: ['unsupported'], queryFn: unsupported });
      return null;
    }

    render(
      <QueryClientProvider client={queryClient}>
        <UnsupportedQuery />
      </QueryClientProvider>,
    );

    await waitFor(() =>
      expect(queryClient.getQueryState(['unsupported'])?.status).toBe('error'),
    );
    expect(unsupported).toHaveBeenCalledOnce();
    expect(toast.info).not.toHaveBeenCalled();
    expect(toast.error).not.toHaveBeenCalled();
    queryClient.clear();
  });

  it('does not retry or toast an invalid dashboard setting query', async () => {
    const queryClient = createAppQueryClient();
    queryClient.setDefaultOptions({
      ...queryClient.getDefaultOptions(),
      queries: { ...queryClient.getDefaultOptions().queries, retryDelay: 0 },
    });

    render(
      <QueryClientProvider client={queryClient}>
        <FailingDashboardSettingQuery />
      </QueryClientProvider>,
    );

    await waitFor(() =>
      expect(queryClient.getQueryState(['invalid-dashboard-setting'])?.status).toBe('error'),
    );
    expect(invalidDashboardSettingQuery).toHaveBeenCalledOnce();
    expect(toast.error).not.toHaveBeenCalled();
    expect(toast.info).not.toHaveBeenCalled();
    queryClient.clear();
  });

  it('shows one translated notice when an action is not supported yet', async () => {
    const queryClient = createAppQueryClient();
    const unsupportedAction = new MutationObserver(queryClient, {
      mutationFn: () => Promise.reject(new BackendError('NOT_IMPLEMENTED')),
    });

    await Promise.allSettled([
      unsupportedAction.mutate(),
      unsupportedAction.mutate(),
    ]);

    expect(toast.info).toHaveBeenCalled();
    expect(
      toast.info.mock.calls.every(
        ([message, options]) =>
          message === 'This feature is not available yet' &&
          options?.id === 'backend-not-implemented',
      ),
    ).toBe(true);
    expect(toast.error).not.toHaveBeenCalled();
    queryClient.clear();
  });
});
