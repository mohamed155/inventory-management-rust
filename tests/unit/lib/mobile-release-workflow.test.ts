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
