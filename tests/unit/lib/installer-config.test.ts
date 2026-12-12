import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const root = process.cwd();
const config = JSON.parse(readFileSync(join(root, 'src-tauri/tauri.conf.json'), 'utf8'));
const hookPath = config.bundle?.windows?.nsis?.installerHooks as string | undefined;
const hook = hookPath ? readFileSync(join(root, 'src-tauri', hookPath), 'utf8') : '';

describe('installer configuration (FR-019, FR-020, research R1, R12)', () => {
  it('installs per machine in English and Arabic', () => {
    expect(config.bundle.targets).toEqual(['nsis']);
    expect(config.bundle.windows.nsis.installMode).toBe('perMachine');
    expect(config.bundle.windows.nsis.languages).toEqual(['English', 'Arabic']);
  });

  it('keeps the product name and the app identifier', () => {
    expect(config.productName).toBe('Inventory Management');
    expect(config.identifier).toBe('com.mohamed155.inventorymanagement');
  });

  it('names the main binary so shortcuts and the uninstall entry stay predictable', () => {
    expect(config.mainBinaryName).toBe('inventory-management');
  });

  it('installs WebView2 through the bootstrapper when it is missing', () => {
    expect(config.bundle.windows.webviewInstallMode).toEqual({ type: 'downloadBootstrapper' });
  });

  it('signs updates and builds their artifacts', () => {
    expect(config.bundle.createUpdaterArtifacts).toBe(true);
    expect(config.plugins.updater.windows.installMode).toBe('passive');
  });

  it('moves into its own folder when the current app occupies the chosen one (R1)', () => {
    expect(hookPath).toBe('windows/nsis-hooks.nsh');
    expect(hook).toContain('!macro NSIS_HOOK_PREINSTALL');
    expect(hook).toContain('Uninstall Inventory Management.exe');
    expect(hook).toContain('StrCpy $INSTDIR "$INSTDIR App"');
    expect(hook).toContain('SetOutPath $INSTDIR');
    expect(hook).toContain('!macroend');
  });

  it('never deletes the user data of either app (FR-012)', () => {
    expect(hook).not.toMatch(/RMDir[^\n]*(APPDATA|app\.db)/i);
    expect(hook).not.toContain('--delete-app-data');
  });
});
