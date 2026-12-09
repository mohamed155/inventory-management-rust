import { describe, expect, it } from 'vitest';
import { BackendError } from '@/lib/backend-errors.ts';
import { isPhoneConflictError } from '@/util/phone.ts';

describe('isPhoneConflictError', () => {
  it('recognizes the typed phone conflict code', () => {
    expect(
      isPhoneConflictError(
        new BackendError('PHONE_CONFLICT'),
      ),
    ).toBe(true);
  });

  it('does not treat other backend codes as phone conflicts', () => {
    expect(isPhoneConflictError(new BackendError('NOT_FOUND'))).toBe(false);
  });

  it('does not treat plain errors as phone conflicts', () => {
    expect(isPhoneConflictError(new Error('PHONE_CONFLICT'))).toBe(false);
  });
});
