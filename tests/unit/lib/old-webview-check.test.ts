// @vitest-environment jsdom
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { beforeEach, describe, expect, it } from 'vitest';

// Spec 009 research R12 / FR-009: an old Android System WebView must get a clear message instead of a
// blank screen, from an inline ES5 script that runs before the module bundle.
const html = readFileSync(path.resolve(process.cwd(), 'index.html'), 'utf8');
const inline = /<script data-webview-check>([\s\S]*?)<\/script>/.exec(html)?.[1];

const run = (userAgent: string, supportsOklch = true) => {
  document.body.innerHTML = '<div id="root">app</div>';
  const w = window as unknown as {
    CSS: { supports: (...args: string[]) => boolean };
  };
  w.CSS = { supports: () => supportsOklch };
  // The script reads the user agent through navigator, so give it ours.
  new Function('navigator', 'window', 'document', inline ?? '')(
    { userAgent },
    window,
    document,
  );
};

const chrome = (version: number) =>
  `Mozilla/5.0 (Linux; Android 12; Pixel 6) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/${version}.0.0.0 Mobile Safari/537.36`;

describe('old WebView check in index.html', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
  });

  it('is an inline script placed before the module bundle', () => {
    expect(inline).toBeTruthy();
    expect(html.indexOf('data-webview-check')).toBeLessThan(
      html.indexOf('type="module"'),
    );
  });

  it('is plain ES5: no arrow functions, const, let or template strings', () => {
    expect(inline).not.toMatch(/=>|\bconst\b|\blet\b|`/);
  });

  it('replaces the page with the bilingual message below Chrome 131 on Android', () => {
    run(chrome(130));
    expect(document.body.textContent).toContain('Android System WebView');
    expect(document.body.textContent).toContain('تحديث');
    expect(document.getElementById('root')).toBeNull();
  });

  it('leaves the page alone at Chrome 131 and above', () => {
    run(chrome(131));
    expect(document.getElementById('root')).not.toBeNull();
    run(chrome(140));
    expect(document.getElementById('root')).not.toBeNull();
  });

  it('shows the message when the engine lacks oklch colors', () => {
    run(chrome(140), false);
    expect(document.getElementById('root')).toBeNull();
  });

  it('never fires for desktop or iPhone user agents', () => {
    run('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/120.0.0.0 Safari/537.36');
    expect(document.getElementById('root')).not.toBeNull();
    run('Mozilla/5.0 (iPhone; CPU iPhone OS 16_4 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148');
    expect(document.getElementById('root')).not.toBeNull();
  });
});
