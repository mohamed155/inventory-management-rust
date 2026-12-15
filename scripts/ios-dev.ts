/*
 * Spec 009 T118 (FR-032, US8/AC1): the one documented command for an iOS development build.
 *
 *   bun run ios:dev [device name] [-- tauri options]
 *
 * It checks the host first, then runs `tauri ios dev`. Tauri 2.13 (cargo-mobile2 0.23 `validate_sdk`)
 * refuses to build unless an installed simulator runtime equals Xcode's iphonesimulator SDK version or
 * sorts after it. The comparison is on strings, as in cargo-mobile2. When no runtime qualifies, the CLI
 * warns "Xcode Simulator SDK <version> is not installed, please open Xcode" and opens Xcode, so the
 * script stops before that and prints the command that installs the runtime.
 *
 * Requirements on the maintainer machine: macOS, Xcode with its iOS Simulator SDK (27.2 on the spec's
 * host), a simulator runtime at that version or newer (`xcodebuild -downloadPlatform iOS`), and the Rust
 * target `aarch64-apple-ios-sim`. Tauri's dev run needs no CocoaPods because the project declares no pods.
 */
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

export const SIMULATOR_TARGET = 'aarch64-apple-ios-sim';

export type SimRuntime = { identifier: string; version: string; isAvailable: boolean };
export type SimDevice = { name: string; isAvailable: boolean };
export type DevicesByRuntime = Record<string, SimDevice[]>;

/** The runtime cargo-mobile2 accepts: available, and equal to or sorting after the SDK version (as strings). */
export function findCompatibleRuntime(sdkVersion: string, runtimes: SimRuntime[]): SimRuntime | undefined {
  return runtimes.find(
    (runtime) => runtime.isAvailable && (runtime.version === sdkVersion || runtime.version >= sdkVersion),
  );
}

/**
 * The device to pass to Tauri. A requested name must be available on the compatible runtime, because a name
 * can exist on several runtimes and Tauri may then pick one that is not the runtime checked above.
 * Without a request, the first available iPhone on that runtime is used.
 */
export function chooseDevice(
  runtime: SimRuntime,
  devices: DevicesByRuntime,
  requested: string | undefined,
): string | undefined {
  const onRuntime = (devices[runtime.identifier] ?? []).filter((device) => device.isAvailable);
  if (requested) return onRuntime.some((device) => device.name === requested) ? requested : undefined;
  return onRuntime.find((device) => device.name.startsWith('iPhone'))?.name;
}

export function deviceMessage(runtime: SimRuntime, devices: DevicesByRuntime, requested: string | undefined): string {
  const names = (devices[runtime.identifier] ?? []).filter((device) => device.isAvailable).map((device) => device.name);
  if (requested) {
    return `no available simulator named "${requested}" on iOS ${runtime.version}. Available: ${names.join(', ') || 'none'}.`;
  }
  return `no iPhone is available on iOS ${runtime.version}. Create one in Xcode > Settings > Platforms, or pass a device name.`;
}

export function missingRuntimeMessage(sdkVersion: string, runtimes: SimRuntime[]): string {
  const installed = runtimes.filter((runtime) => runtime.isAvailable).map((runtime) => runtime.version);
  return [
    `No available iOS Simulator runtime is at least ${sdkVersion}, the iphonesimulator SDK of the selected Xcode.`,
    `Installed runtimes: ${installed.length > 0 ? installed.join(', ') : 'none'}.`,
    `Install the matching runtime with: xcodebuild -downloadPlatform iOS`,
    `(or Xcode > Settings > Platforms). It is several GB and is stored on the system volume.`,
  ].join('\n');
}

export function parseArgs(argv: string[]): { requested: string | undefined; passthrough: string[] } {
  const args = argv[0] === '--' ? argv.slice(1) : argv;
  if (args.length > 0 && !args[0].startsWith('-')) {
    return { requested: args[0], passthrough: args.slice(1) };
  }
  return { requested: undefined, passthrough: args };
}

function run(command: string, args: string[]): { ok: boolean; stdout: string; stderr: string } {
  const result = spawnSync(command, args, { encoding: 'utf8' });
  return {
    ok: result.status === 0 && !result.error,
    stdout: result.stdout ?? '',
    stderr: (result.stderr ?? '') + (result.error ? String(result.error) : ''),
  };
}

function fail(message: string): never {
  console.error(`ios:dev: ${message}`);
  process.exit(1);
}

function main(): void {
  if (process.platform !== 'darwin') fail('iOS builds need macOS with Xcode.');

  const { requested, passthrough } = parseArgs(process.argv.slice(2));

  const sdk = run('xcrun', ['--sdk', 'iphonesimulator', '--show-sdk-version']);
  if (!sdk.ok) fail('Xcode is not installed or not selected. Install Xcode, then run: sudo xcode-select -s /Applications/Xcode.app');
  const sdkVersion = sdk.stdout.trim();

  const runtimesResult = run('xcrun', ['simctl', 'list', 'runtimes', '--json']);
  if (!runtimesResult.ok) fail(`could not list simulator runtimes: ${runtimesResult.stderr.trim()}`);
  const runtimes: SimRuntime[] = JSON.parse(runtimesResult.stdout).runtimes;
  const runtime = findCompatibleRuntime(sdkVersion, runtimes);
  if (!runtime) fail(missingRuntimeMessage(sdkVersion, runtimes));

  const targets = run('rustup', ['target', 'list', '--installed']);
  if (!targets.ok || !targets.stdout.split('\n').includes(SIMULATOR_TARGET)) {
    fail(`the Rust target ${SIMULATOR_TARGET} is not installed. Run: rustup target add ${SIMULATOR_TARGET}`);
  }

  const devicesResult = run('xcrun', ['simctl', 'list', 'devices', 'available', '--json']);
  if (!devicesResult.ok) fail(`could not list simulator devices: ${devicesResult.stderr.trim()}`);
  const devices: DevicesByRuntime = JSON.parse(devicesResult.stdout).devices;
  const device = chooseDevice(runtime, devices, requested);
  if (!device) fail(deviceMessage(runtime, devices, requested));

  console.log(`ios:dev: iOS ${runtime.version} simulator "${device}" (SDK ${sdkVersion})`);
  const tauri = spawnSync('bun', ['run', 'tauri', 'ios', 'dev', device, ...passthrough], { stdio: 'inherit' });
  process.exit(tauri.status ?? 1);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
