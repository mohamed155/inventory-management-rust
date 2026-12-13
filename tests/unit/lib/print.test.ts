// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { printInvoice } from '../../../src/lib/print.ts';

describe('printInvoice', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    window.dispatchEvent(new Event('afterprint'));
    vi.restoreAllMocks();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('prints once and stays busy until afterprint', async () => {
    const print = vi.fn();
    vi.stubGlobal('print', print);
    await expect(printInvoice()).resolves.toEqual({ ok: true });
    await expect(printInvoice()).resolves.toEqual({ ok: false, reason: 'busy' });
    expect(print).toHaveBeenCalledTimes(1);
    window.dispatchEvent(new Event('afterprint'));
    await expect(printInvoice()).resolves.toEqual({ ok: true });
    expect(print).toHaveBeenCalledTimes(2);
  });

  it('clears busy 300ms after print returns, never synchronously', async () => {
    vi.stubGlobal('print', vi.fn());
    await expect(printInvoice()).resolves.toEqual({ ok: true });
    await expect(printInvoice()).resolves.toEqual({ ok: false, reason: 'busy' });
    await vi.advanceTimersByTimeAsync(299);
    await expect(printInvoice()).resolves.toEqual({ ok: false, reason: 'busy' });
    await vi.advanceTimersByTimeAsync(1);
    await expect(printInvoice()).resolves.toEqual({ ok: true });
  });

  it('fails without throwing when print is missing or throws', async () => {
    vi.stubGlobal('print', undefined);
    await expect(printInvoice()).resolves.toEqual({ ok: false, reason: 'failed' });
    vi.stubGlobal('print', vi.fn(() => { throw new Error('blocked'); }));
    await expect(printInvoice()).resolves.toEqual({ ok: false, reason: 'failed' });
  });

  it('never opens another window', async () => {
    const print = vi.fn();
    const open = vi.spyOn(window, 'open');
    vi.stubGlobal('print', print);
    await expect(printInvoice()).resolves.toEqual({ ok: true });
    expect(open).not.toHaveBeenCalled();
  });
});
