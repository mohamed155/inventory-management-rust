// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

const mobile = vi.hoisted(() => ({ value: true }));
const confirm = vi.hoisted(() => vi.fn());
vi.mock('@/lib/backend.ts', () => ({ isMobilePlatform: () => mobile.value }));
vi.mock('@/context/confirm-context.tsx', () => ({ useConfirm: () => ({ confirm }) }));

import { useUnsavedGuard } from '@/hooks/use-unsaved-guard.ts';

afterEach(() => { cleanup(); vi.clearAllMocks(); mobile.value = true; });

function Harness({ dirty, onClose }: { dirty: boolean; onClose: () => void }) {
  const onOpenChange = useUnsavedGuard({ formState: { isDirty: dirty } }, onClose);
  return <button onClick={() => onOpenChange(false)}>Close</button>;
}

describe('useUnsavedGuard', () => {
  it('asks on mobile before closing a dirty form and keeps it open on cancel', async () => {
    mobile.value = true;
    confirm.mockResolvedValue(false);
    const onClose = vi.fn();
    render(<Harness dirty onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(confirm).toHaveBeenCalledWith({
      title: 'unsaved.title',
      message: 'unsaved.body',
      confirmLabel: 'unsaved.discard',
      cancelLabel: 'unsaved.keep',
      variant: 'destructive',
    });
    await Promise.resolve();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('closes a clean form immediately and does not ask', () => {
    mobile.value = true;
    const onClose = vi.fn();
    render(<Harness dirty={false} onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledOnce();
    expect(confirm).not.toHaveBeenCalled();
  });

  it('never asks on Windows', () => {
    mobile.value = false;
    const onClose = vi.fn();
    render(<Harness dirty onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledOnce();
    expect(confirm).not.toHaveBeenCalled();
  });
});
