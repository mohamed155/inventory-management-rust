import { execFileSync, spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';

const root = resolve(fileURLToPath(new URL('../../..', import.meta.url)));
const { load } = createRequire(import.meta.url)('js-yaml') as {
  load: (source: string) => unknown;
};
const scratchDirectories: string[] = [];

afterEach(() => {
  for (const directory of scratchDirectories.splice(0)) {
    rmSync(directory, { recursive: true, force: true });
  }
});

describe('mobile release workflow', () => {
  it('builds signed Android and iOS artifacts without publishing a release', () => {
    const workflowPath = join(root, '.github/workflows/mobile-release.yml');
    const source = readFileSync(workflowPath, 'utf8');
    const workflow = load(source) as {
      on: { push?: { tags?: string[] }; workflow_dispatch?: unknown };
      permissions: { contents: string };
      jobs: Record<
        string,
        {
          'runs-on': string;
          steps: Array<{ uses?: string; run?: string; env?: Record<string, string> }>;
        }
      >;
    };

    expect(workflow.on.push?.tags).toContain('v*');
    expect(workflow.on).toHaveProperty('workflow_dispatch');
    expect(workflow.permissions).toEqual({ contents: 'read' });
    expect(Object.keys(workflow.jobs)).toEqual(expect.arrayContaining(['android', 'ios']));

    const steps = Object.values(workflow.jobs).flatMap((job) => job.steps);
    expect(steps.some((step) => step.run?.includes('tauri android build --aab --apk'))).toBe(true);
    expect(
      steps.some((step) => step.run?.includes('tauri ios build --export-method app-store-connect')),
    ).toBe(true);
    expect(steps.some((step) => step.uses?.startsWith('actions/upload-artifact@'))).toBe(true);
    expect(steps.some((step) => step.uses?.includes('action-gh-release'))).toBe(false);
    expect(steps.some((step) => step.run?.includes('gh release'))).toBe(false);
    expect(source).not.toMatch(/(?:ghp_|-----BEGIN (?:RSA |EC )?PRIVATE KEY-----)/);
    const secretEnv = steps.flatMap((step) => Object.entries(step.env ?? {}));
    expect(
      secretEnv
        .filter(([name]) => /(PASSWORD|KEYSTORE|CERTIFICATE|PROVISIONING_PROFILE|API_KEY|ISSUER|TEAM_ID|KEY_ALIAS)/.test(name))
        .every(([, value]) => value.includes('${{ secrets.')),
    ).toBe(true);
    expect(steps.filter((step) => step.uses).every((step) => /@[0-9a-f]{40}/.test(step.uses ?? ''))).toBe(true);

    expect(
      execFileSync('git', ['diff', '--', '.github/workflows/release.yml'], {
        cwd: root,
        encoding: 'utf8',
      }),
    ).toBe('');
  });

  it('passes the iOS certificate and profile straight from secrets to the build step', () => {
    const source = readFileSync(join(root, '.github/workflows/mobile-release.yml'), 'utf8');
    const workflow = load(source) as {
      jobs: {
        ios: {
          steps: Array<{ name?: string; run?: string; env?: Record<string, string> }>;
        };
      };
    };
    const steps = workflow.jobs.ios.steps;
    const configure = steps.find((step) => step.name === 'Configure App Store signing');
    const build = steps.find((step) => step.name === 'Build signed iOS package');
    const configureRun = configure?.run ?? '';
    const exported = [...configureRun.matchAll(/echo "([A-Z_]+)=/g)].map((match) => match[1]);

    // Single-line values the Tauri CLI reads, written to GITHUB_ENV by the configure step.
    expect(exported.sort()).toEqual(
      ['APPLE_API_ISSUER', 'APPLE_API_KEY', 'APPLE_API_KEY_PATH', 'APPLE_DEVELOPMENT_TEAM'].sort(),
    );
    expect(configureRun).toContain('echo "APPLE_API_KEY=$APP_STORE_CONNECT_API_KEY_ID"');
    expect(configureRun).toContain('echo "APPLE_API_ISSUER=$APP_STORE_CONNECT_ISSUER_ID"');
    expect(configureRun).toContain('echo "APPLE_API_KEY_PATH=$api_key"');
    expect(configureRun).toContain('echo "APPLE_DEVELOPMENT_TEAM=$APPLE_TEAM_ID"');

    // The certificate and profile are no longer written to GITHUB_ENV or imported by hand.
    expect(configureRun).not.toMatch(/IOS_CERTIFICATE|IOS_MOBILE_PROVISION/);
    expect(configureRun).not.toMatch(/\bsecurity\b|create-keychain|Provisioning Profiles|\.mobileprovision/);
    expect(configureRun).not.toMatch(/\bopenssl\b/);

    // Presence checks stay in the configure step, and the .p8 is still decoded there.
    for (const check of [
      'test -n "$IOS_DISTRIBUTION_CERTIFICATE_B64"',
      'test -n "$IOS_DISTRIBUTION_CERTIFICATE_PASSWORD"',
      'test -n "$IOS_PROVISIONING_PROFILE_B64"',
      'test -n "$APPLE_TEAM_ID"',
    ]) {
      expect(configureRun).toContain(check);
    }
    expect(configureRun).toContain('base64 --decode > "$api_key"');

    expect(build?.env).toEqual({
      IOS_CERTIFICATE: '${{ secrets.IOS_DISTRIBUTION_CERTIFICATE_B64 }}',
      IOS_CERTIFICATE_PASSWORD: '${{ secrets.IOS_DISTRIBUTION_CERTIFICATE_PASSWORD }}',
      IOS_MOBILE_PROVISION: '${{ secrets.IOS_PROVISIONING_PROFILE_B64 }}',
    });
    expect(build?.run).toBe('bun run tauri ios build --export-method app-store-connect');

    for (const legacy of [
      'APP_STORE_CONNECT_API_KEY_PATH',
      'APP_STORE_CONNECT_API_KEY_ID',
      'APP_STORE_CONNECT_ISSUER_ID',
      'APPLE_TEAM_ID',
    ]) {
      expect(exported, legacy).not.toContain(legacy);
    }
  });

  it('pads only a distinct scratch copy and leaves the input fixture untouched', () => {
    const directory = mkdtempSync(join(tmpdir(), 'pad-db-test-'));
    scratchDirectories.push(directory);
    const input = join(root, 'src-tauri/tests/fixtures/electron-latest.db');
    const scratch = join(directory, 'benchmark-copy.db');
    const before = createHash('sha256').update(readFileSync(input)).digest('hex');
    const stdout = execFileSync(
      'bun',
      [
        'run',
        join(root, 'scripts/pad-db.ts'),
        input,
        '--output',
        scratch,
        '--products',
        '2000',
        '--sales',
        '20000',
        '--purchases',
        '5000',
      ],
      { cwd: root, encoding: 'utf8' },
    );
    expect(statSync(scratch).isFile()).toBe(true);
    expect(stdout).toContain('Scratch copy:');
    expect(createHash('sha256').update(readFileSync(input)).digest('hex')).toBe(before);

    const samePath = spawnSync(
      'bun',
      ['run', join(root, 'scripts/pad-db.ts'), input, '--output', input],
      { cwd: root, encoding: 'utf8' },
    );
    expect(samePath.status).not.toBe(0);
    expect(samePath.stderr).toContain('must differ from the input');

    const protectedOutput = spawnSync(
      'bun',
      ['run', join(root, 'scripts/pad-db.ts'), input, '--output', join(root, 'app.db')],
      { cwd: root, encoding: 'utf8' },
    );
    expect(protectedOutput.status).not.toBe(0);
    expect(protectedOutput.stderr).toContain('refusing the repository root dev.db or app.db');
  });
});
