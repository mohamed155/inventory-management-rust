import * as Sentry from '@sentry/react';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { reportingOptions, shouldInitReporting } from './lib/error-reporting.ts';
import './index.css';
import App from './App.tsx';

if (shouldInitReporting(import.meta.env)) {
  Sentry.init(
    reportingOptions(import.meta.env.VITE_SENTRY_DSN, __APP_VERSION__),
  );
}

createRoot(document.getElementById('root') as HTMLElement).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
