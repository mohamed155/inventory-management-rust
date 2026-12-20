/**
 * Spec 009 (research R16, contracts/platform-adapter.md): which platform this build is for. Tauri passes
 * `TAURI_ENV_PLATFORM` to the frontend build; `VITE_PLATFORM` is the fallback the mobile scripts can set.
 * It is a build-time value, so the window frame, the lock and error reporting know it before the first
 * render. Only native behavior may depend on it: layout follows the width (FR-002).
 */
export type PlatformEnvironment = {
  TAURI_ENV_PLATFORM?: string;
  VITE_PLATFORM?: string;
};

const MOBILE_PLATFORMS = new Set(['android', 'ios']);

export const isMobileEnv = (env: PlatformEnvironment): boolean => {
  const platform = env.TAURI_ENV_PLATFORM?.trim() || env.VITE_PLATFORM?.trim();
  return platform !== undefined && MOBILE_PLATFORMS.has(platform);
};
