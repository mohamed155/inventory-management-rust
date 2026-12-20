import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

// A Windows checkout has CRLF line endings; the patterns below expect LF.
const read = (name: string) =>
  readFileSync(join(process.cwd(), '.github/workflows', name), 'utf8').replace(/\r\n/g, '\n');
const release = read('release.yml');
const ci = read('ci.yml');

const at = (needle: string | RegExp): number => {
  const index = typeof needle === 'string' ? release.indexOf(needle) : release.search(needle);
  expect(index, `release.yml should contain ${needle}`).toBeGreaterThanOrEqual(0);
  return index;
};

describe('release workflow (FR-025, FR-026, D4, A4)', () => {
  it('runs on version tags only, never on a branch push', () => {
    expect(release).toMatch(/on:\s*\n\s+push:\s*\n\s+tags:\s*\n\s+- ['"]?v\*['"]?/);
    expect(release).not.toMatch(/branches:/);
  });

  it('runs every gate of ci.yml first, and the release job needs it', () => {
    expect(release).toMatch(/checks:\s*\n\s+uses: \.\/\.github\/workflows\/ci\.yml/);
    expect(release).toMatch(/needs: checks/);
    expect(ci).toMatch(/workflow_call:/);
  });

  it('does not run ci.yml twice for a tag', () => {
    expect(ci).toMatch(/push:\s*\n(\s+#.*\n)*\s+branches:/);
  });

  it('refuses to build before the key, the public key, the tag and the version are right', () => {
    const build = at('tauri-apps/tauri-action');
    expect(at('TAURI_SIGNING_PRIVATE_KEY is not set')).toBeLessThan(build);
    expect(at('REPLACE_WITH_UPDATER_PUBLIC_KEY')).toBeLessThan(build);
    expect(at(/tag .*package\.json version|does not match/i)).toBeLessThan(build);
  });

  it('checks the 20 MB installer budget after the build', () => {
    expect(at('20 * 1024 * 1024')).toBeGreaterThan(at('tauri-apps/tauri-action'));
  });

  it('publishes a pre-release', () => {
    expect(release).toMatch(/prerelease:\s*true/);
  });

  it('passes secrets only as secret references (FR-024, constitution)', () => {
    for (const name of [
      'TAURI_SIGNING_PRIVATE_KEY',
      'TAURI_SIGNING_PRIVATE_KEY_PASSWORD',
      'SENTRY_DSN',
      'VITE_SENTRY_DSN',
    ]) {
      const lines = release.split('\n').filter((line) => new RegExp(`\\b${name}\\s*:`).test(line));
      expect(lines.length, `${name} should be passed`).toBeGreaterThan(0);
      for (const line of lines) expect(line).toContain('${{ secrets.');
    }
    expect(release).not.toMatch(/ingest\.sentry\.io|untrusted comment|BEGIN [A-Z ]*PRIVATE KEY/);
  });

  it('pins every third-party action to a full commit SHA', () => {
    const uses = [...release.matchAll(/^\s*-?\s*uses:\s*(\S+)/gm)].map((m) => m[1]);
    expect(uses.length).toBeGreaterThan(0);
    for (const action of uses.filter((name) => !name.startsWith('./'))) {
      expect(action, `${action} should be pinned`).toMatch(/@[0-9a-f]{40}$/);
    }
  });

  it('pins the bun version', () => {
    expect(release).not.toMatch(/bun-version:\s*latest/);
    expect(release).toMatch(/bun-version:\s*\d+\.\d+\.\d+/);
  });

  it('gives the signing key only to the steps that need it, not to the whole job', () => {
    const steps = release.indexOf('steps:');
    expect(release.slice(0, steps)).not.toMatch(/TAURI_SIGNING_PRIVATE_KEY/);
    // The dependency install runs lockfile scripts, so it must not see the key.
    const install = release.indexOf('- name: Install frontend dependencies');
    const afterInstall = release.indexOf('- uses: tauri-apps/tauri-action');
    expect(install).toBeGreaterThan(0);
    expect(afterInstall).toBeGreaterThan(install);
    expect(release.slice(install, afterInstall)).not.toMatch(/secrets\./);
    // The build step has all four secrets.
    const build = release.slice(afterInstall, release.indexOf('- name: Check the installer size'));
    for (const name of ['TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD', 'SENTRY_DSN', 'VITE_SENTRY_DSN']) {
      expect(build).toContain(`${name}: \${{ secrets.${name} }}`);
    }
  });

  it('never turns on the error-reporting test hooks (quickstart 5.1)', () => {
    expect(release).not.toMatch(/VITE_REPORT_TEST|INVENTORY_REPORT_TEST|fault-injection/);
  });

  it('can write the release and its update information', () => {
    expect(release).toMatch(/permissions:\s*\n\s+contents:\s*write/);
  });
});
