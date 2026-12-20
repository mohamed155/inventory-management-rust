// @vitest-environment jsdom
import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import StartupGate from '@/components/startup-gate.tsx';

const backend = vi.hoisted(() => ({
  isMobilePlatform: vi.fn(),
  startupStatus: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({
  isMobilePlatform: backend.isMobilePlatform,
  backend: { startupStatus: backend.startupStatus },
}));
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const flush = async (ms = 0) => {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
};

// Spec 009 research R2: a phone's window exists before the database is open, so it waits for startup.
describe('StartupGate', () => {
  it('on Windows renders the children at once and never asks for the status', async () => {
    backend.isMobilePlatform.mockReturnValue(false);
    render(
      <StartupGate>
        <p>app</p>
      </StartupGate>,
    );
    expect(screen.getByText('app')).toBeTruthy();
    await flush(1000);
    expect(backend.startupStatus).not.toHaveBeenCalled();
  });

  it('on a phone shows the starting text until startup is ready, then the children', async () => {
    backend.isMobilePlatform.mockReturnValue(true);
    backend.startupStatus
      .mockResolvedValueOnce({ status: 'starting' })
      .mockResolvedValue({ status: 'ready' });
    render(
      <StartupGate>
        <p>app</p>
      </StartupGate>,
    );
    await flush(0);
    expect(screen.queryByText('app')).toBeNull();
    expect(screen.getByText('startup.starting')).toBeTruthy();
    // The loader matches the desktop splash and is hidden from screen readers.
    expect(document.querySelector('[role="status"] [aria-hidden="true"].animate-spin')).not.toBeNull();
    await flush(500);
    expect(screen.getByText('app')).toBeTruthy();
  });

  it('on a phone shows the translated message for a failure code and no children', async () => {
    backend.isMobilePlatform.mockReturnValue(true);
    backend.startupStatus.mockResolvedValue({
      status: 'failed',
      code: 'DB_OPEN_FAILED',
    });
    render(
      <StartupGate>
        <p>app</p>
      </StartupGate>,
    );
    await flush(0);
    expect(screen.queryByText('app')).toBeNull();
    expect(screen.getByText('startup.failed.DB_OPEN_FAILED')).toBeTruthy();
  });
});
