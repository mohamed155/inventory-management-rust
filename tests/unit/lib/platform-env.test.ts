import { describe, expect, it } from 'vitest';
import { isMobileEnv } from '../../../src/lib/platform-env.ts';

// Spec 009 contracts/platform-adapter.md: the platform is a build-time constant, known before the first render.
describe('isMobileEnv', () => {
  it('is true for Android and iOS builds', () => {
    expect(isMobileEnv({ TAURI_ENV_PLATFORM: 'android' })).toBe(true);
    expect(isMobileEnv({ TAURI_ENV_PLATFORM: 'ios' })).toBe(true);
  });

  it('is false for desktop builds and when nothing is set', () => {
    expect(isMobileEnv({ TAURI_ENV_PLATFORM: 'windows' })).toBe(false);
    expect(isMobileEnv({ TAURI_ENV_PLATFORM: 'darwin' })).toBe(false);
    expect(isMobileEnv({})).toBe(false);
  });

  it('falls back to VITE_PLATFORM when Tauri did not pass the platform', () => {
    expect(isMobileEnv({ VITE_PLATFORM: 'android' })).toBe(true);
    expect(isMobileEnv({ VITE_PLATFORM: 'windows' })).toBe(false);
    expect(
      isMobileEnv({ TAURI_ENV_PLATFORM: 'windows', VITE_PLATFORM: 'ios' }),
    ).toBe(false);
  });
});
