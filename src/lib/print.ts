import { isMobilePlatform, printWebview, type PrintWebviewArgs } from '@/lib/backend.ts';

export type PrintResult =
  | { ok: true }
  | { ok: false; reason: 'busy' }
  | { ok: false; reason: 'failed' };

let printing = false;

export const printInvoice = async (
  args: PrintWebviewArgs = { jobName: 'Invoice', header: null, pageLabels: null },
): Promise<PrintResult> => {
  if (printing) return { ok: false, reason: 'busy' };

  if (isMobilePlatform()) {
    printing = true;
    try {
      const result = await printWebview(args);
      return result === 'started' ? { ok: true } : { ok: false, reason: 'failed' };
    } catch {
      return { ok: false, reason: 'failed' };
    } finally {
      printing = false;
    }
  }

  const print = window.print;
  if (typeof print !== 'function') return { ok: false, reason: 'failed' };

  printing = true;
  let timeout: ReturnType<typeof setTimeout> | undefined;
  const finish = () => {
    if (timeout !== undefined) clearTimeout(timeout);
    timeout = undefined;
    window.removeEventListener('afterprint', finish);
    printing = false;
  };
  window.addEventListener('afterprint', finish, { once: true });

  try {
    print.call(window);
    // A blocking print may already have fired `afterprint`; then there is nothing left to clear.
    if (printing) timeout = setTimeout(finish, 300);
    return { ok: true };
  } catch {
    finish();
    return { ok: false, reason: 'failed' };
  }
};
