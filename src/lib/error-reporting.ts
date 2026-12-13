import type { ErrorEvent, EventHint } from '@sentry/react';
import { captureException } from '@sentry/react';
import { isBackendErrorCode } from './backend-errors.ts';
import { isMobileEnv, type PlatformEnvironment } from './platform-env.ts';

const rewriteUserProfilePath = (path: string) =>
  path.replace(/C:\\Users\\[^\\]+\\/gi, 'C:\\Users\\<user>\\');

const isBackendError = (value: unknown) =>
  typeof value === 'object' &&
  value !== null &&
  'code' in value &&
  typeof value.code === 'string' &&
  isBackendErrorCode(value.code);

const keepStringFields = <T extends Record<string, unknown>>(
  value: T | undefined,
  fields: readonly (keyof T)[],
) => {
  if (!value) return undefined;
  const kept: Partial<T> = {};
  for (const field of fields) {
    if (typeof value[field] === 'string') kept[field] = value[field];
  }
  return kept;
};

export const osFromUserAgent = (
  userAgent: string,
): { name: string; version: string } | undefined => {
  const match = userAgent.match(/\bWindows NT ([\d.]+)/i);
  if (!match) return undefined;

  // Windows 10 and Windows 11 both identify as NT 10.0; that shared version is accepted.
  return { name: 'Windows', version: match[1] };
};

export const beforeSend = (
  event: ErrorEvent,
  hint: EventHint,
): ErrorEvent | null => {
  if (isBackendError(hint.originalException)) return null;

  const os = keepStringFields(event.contexts?.os, ['name', 'version']);
  return {
    type: undefined,
    ...(event.event_id ? { event_id: event.event_id } : {}),
    ...(typeof event.timestamp === 'number' ? { timestamp: event.timestamp } : {}),
    ...(event.level ? { level: event.level } : {}),
    ...(event.release ? { release: event.release } : {}),
    ...(event.environment ? { environment: event.environment } : {}),
    ...(os && Object.keys(os).length > 0 ? { contexts: { os } } : {}),
    ...(typeof event.tags?.error_code === 'string'
      ? { tags: { error_code: event.tags.error_code } }
      : {}),
    ...(event.exception?.values
      ? {
          exception: {
            values: event.exception.values.map((exception) => ({
              type: exception.type ?? 'Error',
              value: 'Unexpected error',
              ...(exception.stacktrace
                ? {
                    stacktrace: {
                      ...(exception.stacktrace.frames
                        ? {
                            frames: exception.stacktrace.frames.map((frame) => ({
                              ...(typeof frame.filename === 'string'
                                ? {
                                    filename: rewriteUserProfilePath(
                                      frame.filename,
                                    ),
                                  }
                                : {}),
                              ...(typeof frame.function === 'string'
                                ? { function: frame.function }
                                : {}),
                              ...(typeof frame.module === 'string'
                                ? { module: frame.module }
                                : {}),
                              ...(typeof frame.lineno === 'number'
                                ? { lineno: frame.lineno }
                                : {}),
                              ...(typeof frame.in_app === 'boolean'
                                ? { in_app: frame.in_app }
                                : {}),
                            })),
                          }
                        : {}),
                    },
                  }
                : {}),
            })),
          },
        }
      : {}),
  };
};

export const reportingOptions = (
  dsn: string,
  release?: string,
  userAgent?: string,
) => {
  const os = userAgent ? osFromUserAgent(userAgent) : undefined;
  return {
    dsn,
    ...(release ? { release } : {}),
    ...(os ? { initialScope: { contexts: { os } } } : {}),
    sendDefaultPii: false,
    maxBreadcrumbs: 0,
    beforeSend,
  };
};

type ReportingEnvironment = PlatformEnvironment & {
  PROD: boolean;
  VITE_SENTRY_DSN?: string;
};

// Spec 009 research R1: reporting is off on phones in this spec, which use no network.
export const shouldInitReporting = (env: ReportingEnvironment) =>
  env.PROD && Boolean(env.VITE_SENTRY_DSN?.trim()) && !isMobileEnv(env);

/**
 * Quickstart section 5.1: throws one error that carries SC-005's sample customer data, so the maintainer
 * can check that none of it arrives. Only a build made with `VITE_REPORT_TEST=1` calls it; the release
 * workflow never sets that variable.
 */
export const throwReportTestError = (): void => {
  setTimeout(() => {
    throw new Error(
      'Sample Person +1-555-0100 12 Sample Street sample-user sample-password 1234.56 C:\\Users\\Sample Person\\AppData\\Roaming\\app.db',
    );
  }, 0);
};

export const reportPrintFailure = (): void => {
  captureException(new Error('print failed'), {
    tags: { error_code: 'PRINT_START_FAILED' },
  });
};
