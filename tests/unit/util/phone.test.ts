import { describe, expect, it } from 'vitest';
import {
  isPhoneConflictError,
  mapPhoneConflict,
  normalizePhone,
  phoneConflictError,
} from '@/util/phone.ts';

describe('normalizePhone', () => {
  it('trims surrounding whitespace', () => {
    expect(normalizePhone('  555  ')).toBe('555');
  });

  it('collapses blank and whitespace-only values to null', () => {
    expect(normalizePhone('')).toBeNull();
    expect(normalizePhone('   ')).toBeNull();
    expect(normalizePhone(undefined)).toBeNull();
    expect(normalizePhone(null)).toBeNull();
  });
});

describe('mapPhoneConflict', () => {
  it('returns the write result when it succeeds', async () => {
    await expect(mapPhoneConflict(async () => 'ok')).resolves.toBe('ok');
  });

  it('translates a Prisma P2002 error into PHONE_CONFLICT', async () => {
    const p2002 = Object.assign(new Error('Unique constraint failed'), {
      code: 'P2002',
    });
    await expect(
      mapPhoneConflict(async () => {
        throw p2002;
      }),
    ).rejects.toSatisfy(isPhoneConflictError);
  });

  it('passes an already-mapped PHONE_CONFLICT through unchanged', async () => {
    const conflict = phoneConflictError();
    await expect(
      mapPhoneConflict(async () => {
        throw conflict;
      }),
    ).rejects.toBe(conflict);
  });

  it('rethrows unrelated errors untouched', async () => {
    const other = new Error('boom');
    await expect(
      mapPhoneConflict(async () => {
        throw other;
      }),
    ).rejects.toBe(other);
  });
});
