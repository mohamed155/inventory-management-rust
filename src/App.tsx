import { QueryClientProvider } from '@tanstack/react-query';
import i18n from 'i18next';
import { useEffect, useState } from 'react';
import WindowFrame from '@/components/window-frame.tsx';
import { Toaster } from '@/components/ui/sonner.tsx';
import { ConfirmProvider } from '@/context/confirm-context.tsx';
import { applyPrimaryColor } from '@/lib/color-theme.ts';
import { queryClient } from '@/lib/query-client.ts';
import Router from '@/router.tsx';
import { useCurrentLang } from '@/store/lang.store.ts';
import { useCurrentSettings } from '@/store/settings.store.ts';
import OldAppRemovalDialog from '@/components/dialogs/old-app-removal-dialog.tsx';
import { useCurrentUserStore } from '@/store/user.store.ts';

// initialize translations
import '@/i18n/i18n.ts';

// Apply persisted color before first render (prevents flash)
applyPrimaryColor(useCurrentSettings.getState().primaryColor);

function App() {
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
        <QueryClientProvider client={queryClient}>
          <Router />
        </QueryClientProvider>
      </WindowFrame>
      <OldAppRemovalDialog
        open={showOldAppRemovalOffer}
        onClose={() => setShowOldAppRemovalOffer(false)}
      />
      <Toaster />
    </ConfirmProvider>
  );
}

export default App;
