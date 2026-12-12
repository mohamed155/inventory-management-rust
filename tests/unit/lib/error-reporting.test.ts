import type { ErrorEvent, EventHint } from '@sentry/react';
import { describe, expect, it } from 'vitest';
import {
  beforeSend,
  reportingOptions,
  shouldInitReporting,
} from '../../../src/lib/error-reporting.ts';

const samples = [
  'Sample Person',
  '+1-555-0100',
  '12 Sample Street',
  'sample-user',
  'sample-password',
  '1234.56',
  'C:\\Users\\Sample Person\\Documents\\app.db',
];

const sampleEvent: ErrorEvent = {
  type: undefined,
  event_id: 'event-123',
  timestamp: 1_800_000_000,
  level: 'error',
  release: '3.0.0',
  environment: 'production',
  message:
    'Customer Sample Person at 12 Sample Street called +1-555-0100; sample-user sample-password 1234.56 C:\\Users\\Sample Person\\Documents\\app.db',
  exception: {
    values: [
      {
        type: 'TypeError',
        value:
          'Sample Person +1-555-0100 12 Sample Street sample-user sample-password 1234.56 C:\\Users\\Sample Person\\Documents\\app.db',
        stacktrace: {
          frames: [
            {
              filename:
                'C:\\Users\\Sample Person\\Documents\\app.db\\src\\pages\\sales.tsx',
              abs_path:
                'C:\\Users\\Sample Person\\Documents\\app.db\\src\\pages\\sales.tsx',
              function: 'saveSale',
              module: 'src/pages/sales',
              lineno: 42,
              colno: 5,
              in_app: true,
              vars: {
                name: 'Sample Person',
                phone: '+1-555-0100',
                address: '12 Sample Street',
                username: 'sample-user',
                password: 'sample-password',
                amount: '1234.56',
              },
            },
          ],
        },
      },
    ],
  },
  breadcrumbs: [
    {
      message: 'sample-password',
      data: {
        name: 'Sample Person',
        phone: '+1-555-0100',
        address: '12 Sample Street',
        username: 'sample-user',
        password: 'sample-password',
        amount: '1234.56',
        path: 'C:\\Users\\Sample Person\\Documents\\app.db',
      },
    },
  ],
  user: {
    id: 'sample-user',
    username: 'sample-user',
    name: 'Sample Person',
    email: 'sample@example.invalid',
    ip_address: '+1-555-0100',
  },
  request: {
    url: 'https://example.invalid/customer/Sample Person',
    headers: { authorization: 'sample-password' },
    data: { address: '12 Sample Street', amount: '1234.56' },
  },
  extra: {
    name: 'Sample Person',
    phone: '+1-555-0100',
    address: '12 Sample Street',
    username: 'sample-user',
    password: 'sample-password',
    amount: '1234.56',
  },
  server_name: 'C:\\Users\\Sample Person\\Documents\\app.db',
  contexts: {
    os: { name: 'Windows', version: '11' },
    device: { name: 'C:\\Users\\Sample Person\\Documents\\app.db' },
  },
  tags: {
    error_code: 'INTERNAL',
    name: 'Sample Person',
    phone: '+1-555-0100',
    path: 'C:\\Users\\Sample Person\\Documents\\app.db',
  },
};

describe('frontend error reporting allowlist', () => {
  it('keeps only allowlisted event data and strips sample customer data', () => {
    const result = beforeSend(sampleEvent, {} as EventHint);

    expect(result).toEqual({
      event_id: 'event-123',
      timestamp: 1_800_000_000,
      level: 'error',
      release: '3.0.0',
      environment: 'production',
      contexts: { os: { name: 'Windows', version: '11' } },
      tags: { error_code: 'INTERNAL' },
      exception: {
        values: [
          {
            type: 'TypeError',
            value: 'Unexpected error',
            stacktrace: {
              frames: [
                {
                  filename:
                    'C:\\Users\\<user>\\Documents\\app.db\\src\\pages\\sales.tsx',
                  function: 'saveSale',
                  module: 'src/pages/sales',
                  lineno: 42,
                  in_app: true,
                },
              ],
            },
          },
        ],
      },
    });

    const serialized = JSON.stringify(result);
    for (const sample of samples) expect(serialized).not.toContain(sample);
  });

  it('drops events whose original error carries a backend code', () => {
    const hint: EventHint = {
      originalException: { code: 'DATABASE', detail: 'private database details' },
    };

    expect(beforeSend(sampleEvent, hint)).toBeNull();
  });

  it('disables default PII and breadcrumbs in the reporting options', () => {
    const options = reportingOptions('https://public@example.invalid/1');

    expect(options).toMatchObject({
      dsn: 'https://public@example.invalid/1',
      sendDefaultPii: false,
      maxBreadcrumbs: 0,
    });
    expect(options.beforeSend).toBe(beforeSend);
  });

  it('sends the app version as the release (FR-021)', () => {
    expect(reportingOptions('dsn', '3.0.0')).toMatchObject({ release: '3.0.0' });
    expect(reportingOptions('dsn')).not.toHaveProperty('release');
  });

  it('initializes only in production when a DSN is configured', () => {
    expect(shouldInitReporting({ PROD: false, VITE_SENTRY_DSN: 'dsn' })).toBe(
      false,
    );
    expect(shouldInitReporting({ PROD: true, VITE_SENTRY_DSN: '' })).toBe(
      false,
    );
    expect(shouldInitReporting({ PROD: true, VITE_SENTRY_DSN: 'dsn' })).toBe(
      true,
    );
  });
});
