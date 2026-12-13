// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { printInvoice } from '../../../src/lib/print.ts';

const nativePrint = vi.hoisted(() => ({
  isMobilePlatform: vi.fn(() => false),
  printWebview: vi.fn(),
}));
vi.mock('@/lib/backend.ts', () => nativePrint);

describe('printInvoice', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    nativePrint.isMobilePlatform.mockReturnValue(false);
    nativePrint.printWebview.mockReset();
  });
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

  it('uses the native print adapter on mobile with the invoice header and page labels', async () => {
    nativePrint.isMobilePlatform.mockReturnValue(true);
    nativePrint.printWebview.mockResolvedValue('started');
    const args = {
      jobName: 'Sale Details',
      header: 'Sale Details · ⁨Ada⁩ · ⁨12/13/2026⁩',
      pageLabels: { prefix: 'Page ', middle: ' of ', suffix: '' },
    };
    const print = vi.fn();
    vi.stubGlobal('print', print);

    await expect(printInvoice(args)).resolves.toEqual({ ok: true });
    expect(nativePrint.printWebview).toHaveBeenCalledWith(args);
    expect(print).not.toHaveBeenCalled();
  });

  it('keeps the mobile busy guard until the native print request finishes', async () => {
    nativePrint.isMobilePlatform.mockReturnValue(true);
    let resolvePrint: ((value: 'started' | 'failed') => void) | undefined;
    nativePrint.printWebview.mockReturnValue(new Promise((resolve) => { resolvePrint = resolve; }));

    const pending = printInvoice({ jobName: 'Invoice', header: null, pageLabels: null });
    await expect(printInvoice({ jobName: 'Invoice', header: null, pageLabels: null })).resolves.toEqual({ ok: false, reason: 'busy' });
    resolvePrint?.('started');
    await expect(pending).resolves.toEqual({ ok: true });
    await expect(printInvoice({ jobName: 'Invoice', header: null, pageLabels: null })).resolves.toEqual({ ok: true });
  });

  it('reports a native print failure without throwing', async () => {
    nativePrint.isMobilePlatform.mockReturnValue(true);
    nativePrint.printWebview.mockResolvedValue('failed');
    await expect(printInvoice({ jobName: 'Invoice', header: null, pageLabels: null })).resolves.toEqual({ ok: false, reason: 'failed' });
  });
});
