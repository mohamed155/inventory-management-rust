import type React from 'react';
import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backend, isMobilePlatform } from '@/lib/backend.ts';

type Status = 'starting' | 'ready' | { failed: string };

const POLL_MS = 150;

/**
 * Spec 009 research R2: a phone creates its window before the database is open, so the app waits for
 * startup here. Windows opens its window only after startup, so there the gate renders its children at
 * once and never asks (a gate there would flash and change the screenshots, SC-006).
 */
function StartupGate({ children }: { children: React.ReactNode }) {
  if (!isMobilePlatform()) return <>{children}</>;
  return <MobileStartupGate>{children}</MobileStartupGate>;
}

function MobileStartupGate({ children }: { children: React.ReactNode }) {
  const { t } = useTranslation();
  const [status, setStatus] = useState<Status>('starting');

  useEffect(() => {
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const poll = async () => {
      try {
        const next = await backend.startupStatus();
        if (cancelled) return;
        if (next.status === 'ready') return setStatus('ready');
        if (next.status === 'failed') return setStatus({ failed: next.code });
      } catch {
        // The backend is not reachable yet; keep waiting.
      }
      if (!cancelled) timer = setTimeout(poll, POLL_MS);
    };
    void poll();
    return () => {
      cancelled = true;
      if (timer) clearTimeout(timer);
    };
  }, []);

  if (status === 'ready') return <>{children}</>;
  return (
    <div
      className="flex h-dvh w-full flex-col items-center justify-center gap-6 bg-[#f0f2f5] p-8 text-center"
      role="status"
    >
      {/* Same colours as the desktop splash (public/splash.html) and the native launch screens. */}
      {typeof status !== 'object' && (
        <div
          aria-hidden="true"
          className="size-16 animate-spin rounded-full border-[6px] border-[#c3c8de] border-t-primary"
        />
      )}
      <p className="text-[#414856]">
        {typeof status === 'object'
          ? t(`startup.failed.${status.failed}`, {
              defaultValue: t('startup.failed.DB_OPEN_FAILED'),
            })
          : t('startup.starting')}
      </p>
    </div>
  );
}

export default StartupGate;
