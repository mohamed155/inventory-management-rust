// @vitest-environment jsdom
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import WindowFrame from '@/components/window-frame.tsx';
import '@/i18n/i18n.ts';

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
});
