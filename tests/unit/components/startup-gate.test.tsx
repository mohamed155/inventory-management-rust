// @vitest-environment jsdom
import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import StartupGate from '@/components/startup-gate.tsx';
import { useCurrentSettings } from '@/store/settings.store.ts';

const backend = vi.hoisted(() => ({
  isMobilePlatform: vi.fn(),
  startupStatus: vi.fn(),
  adoptDeviceCurrency: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({
  isMobilePlatform: backend.isMobilePlatform,
  backend: {
    startupStatus: backend.startupStatus,
    adoptDeviceCurrency: backend.adoptDeviceCurrency,
  },
}));
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

beforeEach(() => {
  vi.useFakeTimers();
  vi.clearAllMocks();
  backend.adoptDeviceCurrency.mockResolvedValue({ success: true, data: undefined });
  useCurrentSettings.setState({ currency: 'SAR' });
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
  it('on Windows shows nothing until the handover is done and never asks for the status', async () => {
    backend.isMobilePlatform.mockReturnValue(false);
    render(
      <StartupGate>
        <p>app</p>
      </StartupGate>,
    );
    // Nothing visible, so there is no flash before the app.
    expect(document.body.textContent).toBe('');
    await flush(1000);
    expect(screen.getByText('app')).toBeTruthy();
    expect(backend.startupStatus).not.toHaveBeenCalled();
    expect(backend.adoptDeviceCurrency).toHaveBeenCalledWith('SAR');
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

  it('renders no page before the handover is done', async () => {
    backend.isMobilePlatform.mockReturnValue(false);
    let finish: (value: unknown) => void = () => {};
    backend.adoptDeviceCurrency.mockReturnValue(new Promise((resolve) => (finish = resolve)));
    render(
      <StartupGate>
        <p>app</p>
      </StartupGate>,
    );
    await flush(1000);
    expect(screen.queryByText('app')).toBeNull();
    finish({ success: true, data: undefined });
    await flush(0);
    expect(screen.getByText('app')).toBeTruthy();
  });

  it('on a phone hands over only after startup is ready', async () => {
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
    expect(backend.adoptDeviceCurrency).not.toHaveBeenCalled();
    await flush(500);
    expect(backend.adoptDeviceCurrency).toHaveBeenCalledWith('SAR');
    expect(screen.getByText('app')).toBeTruthy();
  });

  it('opens the app when the handover fails, and tries again at the next start', async () => {
    backend.isMobilePlatform.mockReturnValue(false);
    backend.adoptDeviceCurrency.mockRejectedValue(new Error('refused'));
    const app = (
      <StartupGate>
        <p>app</p>
      </StartupGate>
    );
    const first = render(app);
    await flush(0);
    expect(screen.getByText('app')).toBeTruthy();
    first.unmount();
    render(app);
    await flush(0);
    expect(backend.adoptDeviceCurrency).toHaveBeenCalledTimes(2);
  });
});
