// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

const mobilePlatform = vi.hoisted(() => vi.fn(() => false));
const backend = vi.hoisted(() => ({
  setWindowTitle: vi.fn(),
  isMaximized: vi.fn().mockResolvedValue(false),
  onWindowMaximized: vi.fn(),
  platform: vi.fn().mockResolvedValue('win32'),
  closeWindow: vi.fn(),
  maximizeWindow: vi.fn(),
  minimizeWindow: vi.fn(),
  restoreWindow: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => ({ isMobilePlatform: mobilePlatform, backend }));

import WindowFrame from '@/components/window-frame.tsx';
import '@/i18n/i18n.ts';

afterEach(() => {
  cleanup();
  mobilePlatform.mockReturnValue(false);
  vi.unstubAllEnvs();
});

describe('WindowFrame transparent native window', () => {
  it('makes the page background transparent on desktop only, and clears it on unmount', () => {
    mobilePlatform.mockReturnValue(false);
    const { unmount } = render(<WindowFrame><span>x</span></WindowFrame>);
    expect(document.documentElement.classList.contains('desktop-frame')).toBe(true);
    expect(document.querySelector('.window-top-bar')?.parentElement?.className).toContain('overflow-hidden');
    unmount();
    expect(document.documentElement.classList.contains('desktop-frame')).toBe(false);

    mobilePlatform.mockReturnValue(true);
    render(<WindowFrame><span>y</span></WindowFrame>);
    expect(document.documentElement.classList.contains('desktop-frame')).toBe(false);
  });
});

describe('WindowFrame drag region', () => {
  it('keeps the title text draggable along with the empty title-bar area', () => {
    render(
      <WindowFrame>
        <span>content</span>
      </WindowFrame>,
    );

    expect(
      document
        .querySelector('.window-top-bar')
        ?.hasAttribute('data-tauri-drag-region'),
    ).toBe(true);
    expect(
      screen.getByRole('heading').hasAttribute('data-tauri-drag-region'),
    ).toBe(true);
  });

  it('renders only children on mobile on the first render', () => {
    mobilePlatform.mockReturnValue(true);
    render(<WindowFrame><span>mobile content</span></WindowFrame>);

    expect(mobilePlatform).toHaveBeenCalled();
    expect(screen.getByText('mobile content')).toBeTruthy();
    expect(document.querySelector('.window-top-bar')).toBeNull();
    expect(document.querySelector('.window-controls')).toBeNull();
    expect(screen.queryByText('Inventory Manager')).toBeNull();
    expect(screen.queryByText('Download update')).toBeNull();
  });
});
