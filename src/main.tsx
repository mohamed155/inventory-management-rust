import * as Sentry from '@sentry/react';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import {
  reportingOptions,
  shouldInitReporting,
  throwReportTestError,
} from './lib/error-reporting.ts';
import { runPreferencesImport } from './lib/preferences-import.ts';
import './index.css';
import App from './App.tsx';

if (shouldInitReporting(import.meta.env)) {
  Sentry.init(
    reportingOptions(
      import.meta.env.VITE_SENTRY_DSN,
      __APP_VERSION__,
      navigator.userAgent,
    ),
  );
}

if (import.meta.env.VITE_REPORT_TEST === '1') {
  throwReportTestError();
}

void runPreferencesImport()
  .catch(() => undefined)
  .finally(() => {
    createRoot(document.getElementById('root') as HTMLElement).render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
  });
