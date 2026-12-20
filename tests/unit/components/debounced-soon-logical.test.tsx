// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react';
import i18n from 'i18next';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import DebouncedInput from '@/components/debounced-input.tsx';
import Soon from '@/components/soon.tsx';
import '@/i18n/i18n.ts';

beforeEach(async () => {
  await i18n.changeLanguage('en');
});

afterEach(cleanup);

describe('logical positioning in shared inputs (T125)', () => {
  it('the clear button sits on the inline end, not the right', () => {
    render(<DebouncedInput value="rice" onChange={() => {}} aria-label="Search" />);
    const clear = screen.getByRole('button');
    expect(clear.className).toContain('end-0');
    expect(clear.className).not.toMatch(/(^|\s)right-0(\s|$)/);
  });

  it('the coming-soon overlay anchors to the inline start, not the left', () => {
    const { container } = render(
      <Soon>
        <span>Body</span>
      </Soon>,
    );
    const overlay = container.querySelector('.glass') as HTMLElement;
    expect(overlay.className).toContain('start-0');
    expect(overlay.className).not.toMatch(/(^|\s)left-0(\s|$)/);
  });
});
