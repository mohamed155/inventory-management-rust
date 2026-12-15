import { describe, expect, it } from 'vitest';
import {
  chooseDevice,
  deviceMessage,
  findCompatibleRuntime,
  missingRuntimeMessage,
  parseArgs,
  type SimRuntime,
} from '../../../scripts/ios-dev.ts';

// Spec 009 T118: fixtures follow `xcrun simctl list runtimes --json` and `devices available --json`.
const runtime = (version: string, isAvailable = true): SimRuntime => ({
  identifier: `com.apple.CoreSimulator.SimRuntime.iOS-${version.replace('.', '-')}`,
  version,
  isAvailable,
});

describe('findCompatibleRuntime (mirrors cargo-mobile2 validate_sdk)', () => {
  it('rejects the spec host state: SDK 27.2 with only 27.0 and 18.6 installed', () => {
    expect(findCompatibleRuntime('27.2', [runtime('27.0'), runtime('18.6')])).toBeUndefined();
  });

  it('accepts a runtime equal to the SDK version', () => {
    expect(findCompatibleRuntime('27.2', [runtime('27.0'), runtime('27.2')])?.version).toBe('27.2');
  });

  it('accepts a newer runtime', () => {
    expect(findCompatibleRuntime('27.2', [runtime('28.0')])?.version).toBe('28.0');
  });

  it('ignores runtimes that are not available', () => {
    expect(findCompatibleRuntime('27.2', [runtime('27.2', false)])).toBeUndefined();
  });

  it('compares versions as strings, as the CLI does', () => {
    // "27.10" sorts before "27.2" as a string, so the CLI rejects it.
    expect(findCompatibleRuntime('27.2', [runtime('27.10')])).toBeUndefined();
  });
});

describe('chooseDevice', () => {
  const devices = {
    [runtime('27.2').identifier]: [
      { name: 'iPad Pro', isAvailable: true },
      { name: 'iPhone 18', isAvailable: false },
      { name: 'iPhone 17', isAvailable: true },
    ],
  };

  it('keeps a device name the developer passed when it is on the compatible runtime', () => {
    const withName = { [runtime('27.2').identifier]: [{ name: 'iPhone 16e', isAvailable: true }] };
    expect(chooseDevice(runtime('27.2'), withName, 'iPhone 16e')).toBe('iPhone 16e');
  });

  it('rejects a requested name that is not available on the compatible runtime', () => {
    // "iPhone 17" can exist on another runtime too; Tauri would then pick that one.
    expect(chooseDevice(runtime('27.2'), devices, 'iPhone 16e')).toBeUndefined();
    expect(chooseDevice(runtime('27.2'), devices, 'iPhone 18')).toBeUndefined();
  });

  it('lists the available names when a requested device is missing', () => {
    expect(deviceMessage(runtime('27.2'), devices, 'iPhone 16e')).toContain('Available: iPad Pro, iPhone 17.');
  });

  it('picks the first available iPhone on the chosen runtime', () => {
    expect(chooseDevice(runtime('27.2'), devices, undefined)).toBe('iPhone 17');
  });

  it('returns undefined when the runtime has no available iPhone', () => {
    expect(chooseDevice(runtime('28.0'), devices, undefined)).toBeUndefined();
  });
});

describe('parseArgs', () => {
  it('reads a leading device name and passes the rest to Tauri', () => {
    expect(parseArgs(['iPhone 17', '--features', 'mobile-smoke'])).toEqual({
      requested: 'iPhone 17',
      passthrough: ['--features', 'mobile-smoke'],
    });
  });

  it('skips the separator that bun may forward', () => {
    expect(parseArgs(['--', '--features', 'mobile-smoke'])).toEqual({
      requested: undefined,
      passthrough: ['--features', 'mobile-smoke'],
    });
  });

  it('returns no device and no options for an empty command line', () => {
    expect(parseArgs([])).toEqual({ requested: undefined, passthrough: [] });
  });
});

describe('missingRuntimeMessage', () => {
  it('names the SDK, the installed runtimes and the install command', () => {
    const message = missingRuntimeMessage('27.2', [runtime('27.0'), runtime('18.6')]);
    expect(message).toContain('at least 27.2');
    expect(message).toContain('Installed runtimes: 27.0, 18.6.');
    expect(message).toContain('xcodebuild -downloadPlatform iOS');
  });

  it('says when no runtime is installed', () => {
    expect(missingRuntimeMessage('27.2', [])).toContain('Installed runtimes: none.');
  });
});
