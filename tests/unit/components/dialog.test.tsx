// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog.tsx';

afterEach(cleanup);

const mobileViewport = () => {
  vi.stubGlobal('matchMedia', vi.fn().mockReturnValue({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }));
};

describe('mobile dialog primitive', () => {
  it('uses a full-screen scrolling surface and sticky footer below md', () => {
    mobileViewport();
    render(<Dialog open><DialogContent><DialogHeader><DialogTitle>Form</DialogTitle></DialogHeader><div>Body</div><DialogFooter><button>Save</button></DialogFooter></DialogContent></Dialog>);
    const content = screen.getByRole('dialog');
    expect(content.className).toContain('mobile-dialog-content');
    expect(content.className).toContain('max-md:h-dvh');
    expect(content.querySelector('[data-slot="dialog-footer"]')?.className).toContain('max-md:sticky');
  });

  it('pads the header below md so the title clears the close button', () => {
    mobileViewport();
    render(<Dialog open><DialogContent><DialogHeader><DialogTitle>Form</DialogTitle></DialogHeader></DialogContent></Dialog>);
    const header = screen.getByRole('dialog').querySelector('[data-slot="dialog-header"]');
    expect(header?.className).toContain('max-md:px-10');
    expect(header?.className).toContain('max-md:py-2');
  });

  it('scrolls a focused field into view', () => {
    mobileViewport();
    const scrollIntoView = vi.fn();
    HTMLElement.prototype.scrollIntoView = scrollIntoView;
    render(<Dialog open><DialogContent><input aria-label="Name" /></DialogContent></Dialog>);
    fireEvent.focus(screen.getByRole('textbox', { name: 'Name' }));
    expect(scrollIntoView).toHaveBeenCalledWith({ block: 'center' });
  });
});
