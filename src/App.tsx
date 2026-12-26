import { QueryClientProvider } from '@tanstack/react-query';
import i18n from 'i18next';
import { useEffect, useState } from 'react';
import WindowFrame from '@/components/window-frame.tsx';
import { Toaster } from '@/components/ui/sonner.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { applyPrimaryColor } from '@/lib/color-theme.ts';
import { queryClient } from '@/lib/query-client.ts';
import Router, { router } from '@/router.tsx';
import { useCurrentLang } from '@/store/lang.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import OldAppRemovalDialog from '@/components/dialogs/old-app-removal-dialog.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';
import { useAppResume } from '@/hooks/use-app-resume.ts';
import { useBackButton } from '@/hooks/use-back-button.ts';
import { useLock } from '@/hooks/use-lock.ts';
import { useLockStore } from '@/store/lock.store.ts';
import { LockScreen } from '@/components/lock-screen.tsx';
import { ConflictNotice } from '@/components/conflicts/conflict-notice.tsx';
import StartupGate from '@/components/startup-gate.tsx';

// initialize translations
import '@/i18n/i18n.ts';

// Apply persisted color before first render (prevents flash)
applyPrimaryColor(useCurrentSettings.getState().primaryColor);

function App() {
  useBackButton();
  const lang = useCurrentLang((s) => s.lang);
  const primaryColor = useCurrentSettings((s) => s.primaryColor);
  const signedIn = useCurrentUserStore((s) => s.currentUser !== null);
  const [showOldAppRemovalOffer, setShowOldAppRemovalOffer] = useState(false);

  useEffect(() => {
    i18n.changeLanguage(lang);
    document.documentElement.dir = i18n.dir(lang);
    document.documentElement.lang = lang;
  }, [lang]);

  useEffect(() => {
    applyPrimaryColor(primaryColor);
  }, [primaryColor]);

  useEffect(() => {
    setShowOldAppRemovalOffer(signedIn);
  }, [signedIn]);

  return (
    <ConfirmProvider>
      <WindowFrame>
        <StartupGate>
          <QueryClientProvider client={queryClient}>
            <AppRouter />
          </QueryClientProvider>
        </StartupGate>
      </WindowFrame>
      <OldAppRemovalDialog
        open={showOldAppRemovalOffer}
        onClose={() => setShowOldAppRemovalOffer(false)}
      />
      <Toaster />
    </ConfirmProvider>
  );
}

function AppRouter() {
  useAppResume();
  useLock();
  const appKey = useLockStore((state) => state.appKey);
  return (
    <>
      <Router key={appKey} />
      <LockScreen />
      {/* Through the router, so the Android back button can leave the page again. */}
      <ConflictNotice onReview={() => void router.navigate('/conflicts')} />
    </>
  );
}

export default App;
