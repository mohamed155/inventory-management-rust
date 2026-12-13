// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { render } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

const mobile = vi.hoisted(() => ({ value: true }));
vi.mock('@/lib/backend.ts', () => ({ isMobilePlatform: () => mobile.value }));

import { useAppResume } from '@/hooks/use-app-resume.ts';

function Harness() {
  useAppResume();
  return null;
}

const renderHarness = (queryClient: QueryClient) => render(
  <QueryClientProvider client={queryClient}><Harness /></QueryClientProvider>,
);

afterEach(() => {
  vi.useRealTimers();
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' });
});

describe('useAppResume', () => {
  it('invalidates dashboard and report queries when the local day changes', () => {
    mobile.value = true;
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 0, 1, 23, 59));
    const queryClient = new QueryClient();
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
    renderHarness(queryClient);
    vi.setSystemTime(new Date(2026, 0, 2, 0, 1));
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' });
    document.dispatchEvent(new Event('visibilitychange'));
    expect(invalidate).toHaveBeenCalled();
  });

  it('does not invalidate on the same day or on Windows', () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date(2026, 0, 1, 12));
    const queryClient = new QueryClient();
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
    mobile.value = true;
    const view = renderHarness(queryClient);
    document.dispatchEvent(new Event('visibilitychange'));
    expect(invalidate).not.toHaveBeenCalled();
    view.unmount();
    mobile.value = false;
    renderHarness(queryClient);
    vi.setSystemTime(new Date(2026, 0, 2, 12));
    document.dispatchEvent(new Event('visibilitychange'));
    expect(invalidate).not.toHaveBeenCalled();
  });
});
