// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubBackend } from '../../setup/backend.ts';
import Sidenav from '@/components/sidenav.tsx';
import '@/i18n/i18n.ts';
import i18n from 'i18next';

const toast = vi.hoisted(() => ({ error: vi.fn() }));
vi.mock('sonner', () => ({ toast }));
vi.mock('react-router', async (importOriginal) => ({
  ...((await importOriginal()) as Record<string, unknown>),
  useNavigate: () => vi.fn(),
}));

afterEach(() => cleanup());

describe('Sidenav updater', () => {
  it('moves from Download update to Downloading to Update now', async () => {
    let available: (() => void) | undefined;
    let downloaded: (() => void) | undefined;
    const backend = stubBackend({
      onUpdateAvailable: vi.fn((callback) => { available = callback; }),
      onUpdateDownloaded: vi.fn((callback) => { downloaded = callback; }),
      onUpdateError: vi.fn(),
      downloadUpdate: vi.fn(),
      installUpdate: vi.fn(),
    });
    await i18n.changeLanguage('en');
    render(<Sidenav />);
    available?.();
    fireEvent.click(await screen.findByRole('button', { name: 'Download update' }));
    expect(backend.downloadUpdate).toHaveBeenCalledOnce();
    expect(screen.getByRole('button', { name: 'Downloading...' })).toBeTruthy();
    downloaded?.();
    fireEvent.click(await screen.findByRole('button', { name: 'Update now' }));
    expect(backend.installUpdate).toHaveBeenCalledOnce();
  });

  it('shows a translated error toast and returns to Download update after an update error', async () => {
    let available: (() => void) | undefined;
    let errored: ((payload: { stage: 'download' | 'install' }) => void) | undefined;
    stubBackend({
      onUpdateAvailable: vi.fn((callback) => { available = callback; }),
      onUpdateError: vi.fn((callback) => { errored = callback; }),
    });
    await i18n.changeLanguage('en');
    render(<Sidenav />);
    available?.();
    fireEvent.click(await screen.findByRole('button', { name: 'Download update' }));
    errored?.({ stage: 'download' });

    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledWith('Update failed', {
        description: 'Check your connection and try again.',
      }),
    );
    expect(screen.getByRole('button', { name: 'Download update' })).toBeTruthy();
  });
});
