// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { Dialog, DialogContent, DialogTitle, DialogTrigger } from '@/components/ui/dialog.tsx';
import '@/i18n/i18n.ts';
import { useDialogsStore } from '@/store/dialogs.store.ts';

afterEach(cleanup);

const count = () => useDialogsStore.getState().count;

function Controlled({ open }: { open: boolean }) {
  return (
    <Dialog open={open}>
      <DialogContent aria-describedby={undefined}>
        <DialogTitle>Form</DialogTitle>
      </DialogContent>
    </Dialog>
  );
}

describe('open dialog count (R11)', () => {
  it('counts a controlled dialog only while it is open', () => {
    const view = render(<Controlled open={false} />);
    expect(count()).toBe(0);

    view.rerender(<Controlled open />);
    expect(count()).toBe(1);

    view.rerender(<Controlled open={false} />);
    expect(count()).toBe(0);
  });

  it('counts a dialog opened by its trigger', () => {
    render(
      <Dialog>
        <DialogTrigger>Open</DialogTrigger>
        <DialogContent aria-describedby={undefined}>
          <DialogTitle>Form</DialogTitle>
        </DialogContent>
      </Dialog>,
    );
    expect(count()).toBe(0);

    fireEvent.click(screen.getByText('Open'));
    expect(count()).toBe(1);

    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(count()).toBe(0);
  });

  it('counts each of two dialogs and forgets one removed while open', () => {
    const view = render(
      <>
        <Controlled open />
        <Controlled open />
      </>,
    );
    expect(count()).toBe(2);

    view.unmount();
    expect(count()).toBe(0);
  });

  it('releasing a hold twice releases it once', () => {
    const first = useDialogsStore.getState().hold();
    const second = useDialogsStore.getState().hold();

    first();
    first();
    expect(count()).toBe(1);

    second();
    expect(count()).toBe(0);
  });
});
