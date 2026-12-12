import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

const config = JSON.parse(
  readFileSync(resolve(process.cwd(), 'src-tauri/tauri.conf.json'), 'utf8'),
) as {
  plugins?: { updater?: { endpoints?: string[] } };
};

describe('updater endpoint configuration', () => {
  it('uses only the new desktop repository latest.json endpoint', () => {
    const endpoints = config.plugins?.updater?.endpoints ?? [];

    expect(endpoints.length).toBeGreaterThan(0);
    for (const endpoint of endpoints) {
      expect(endpoint).toMatch(
        /^https:\/\/github\.com\/[^/]+\/inventory-management-desktop\/releases\/latest\/download\/latest\.json$/,
      );
      expect(endpoint).not.toContain('/inventory-management/');
    }
  });
});
