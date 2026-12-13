# Contract: platform behavior through the adapter

All native behavior reaches React only through `src/lib/backend.ts` (constitution III). Nothing here
adds a Tauri import outside that file.

## Changed: `platform()`

`shell::PlatformValue` gains `Android` and `Ios`. The values become `'win32' | 'darwin' | 'linux' |
'android' | 'ios'`. `bindings.ts` is regenerated, and the diff is reviewed (an IPC contract change, so
the PR description says so).

The adapter also exports a **synchronous** `isMobilePlatform(): boolean`. It reads the build-time
constant `import.meta.env.TAURI_ENV_PLATFORM` (fallback `VITE_PLATFORM`; research R16), so that
`WindowFrame`, the lock, the Settings control and the error-reporting setup know the platform before
the first render. Every other use goes through `platform()`.

## Mobile no-op behavior of existing commands

| Command | Windows | Android and iOS |
|---------|---------|-----------------|
| `is_maximized`, `restore_window` | unchanged | `false` / no-op |
| `get_update_status` | unchanged | `{ status: 'idle' }` |
| `download_update`, `install_update` | unchanged | `AppError { code: 'NOT_SUPPORTED' }` (never called, because the UI is hidden) |
| `take_preferences_import`, `get_old_app_status` | unchanged | "nothing to do" values |
| `confirm_preferences_import`, `answer_old_app_removal` | unchanged | no-op |

## New adapter functions

| Function | Backing | Platforms |
|----------|---------|-----------|
| `onBackButton(handler): Unlisten` | `@tauri-apps/api/app` `onBackButtonPress`; fallback `native-shell` `on_back` event (research R10) | Android; a no-op elsewhere |
| `leaveApp(): Promise<void>` | new command `leave_app` → `native-shell.leave_app` | Android; a no-op elsewhere |
| `printWebview(args): Promise<'started' \| 'failed'>` | new command `print_webview` → `native-shell.print_webview` | Android, iOS |
| `startupStatus(): Promise<'starting' \| 'ready' \| { failed: string }>` | new command `startup_status` | all (Windows: always `ready` once the window exists) |

`print_webview` arguments: `{ jobName: string, header: string | null, pageLabels: { prefix, middle,
suffix } | null }`. Only iOS uses `header` and `pageLabels` (research R8). They are the same strings
spec 008 already builds.

`printInvoice()` in `src/lib/print.ts` stays the single print entry point (spec 008). It calls
`window.print()` on Windows and `printWebview` on mobile. It keeps the `busy` guard and the
`PrintResult` type.

## Native plugin `native-shell` (Rust → Kotlin/Swift; never called from the WebView)

| Rust call | Android | iOS |
|-----------|---------|-----|
| `print_webview(job, header, labels)` | `PrintManager` + `createPrintDocumentAdapter` | `UIPrintInteractionController` + `viewPrintFormatter` + a header/footer `UIPrintPageRenderer` |
| `exclude_from_backup(paths)` | no-op (the manifest rules handle it) | `URLResourceValues.isExcludedFromBackup = true` |
| `share_file(path, mime)` | `ACTION_SEND` through a `FileProvider` | `UIActivityViewController` (fallback only, research R7) |
| `leave_app()` | `moveTaskToBack(true)` | no-op |

## Frontend hooks (each in `src/hooks/`, tested in `tests/unit/hooks/`)

| Hook | Contract |
|------|----------|
| `useBackButton()` | Mounted once in `App`. Does nothing while locked. Otherwise: the **topmost** open dialog, popover or select gets Escape; else `navigate(-1)` if possible; else `leaveApp()`. |
| `useAppResume()` | On `visible`: a changed day refetches the dashboard and report queries; the lock check runs (mobile). |
| `useUnsavedGuard(form, onClose)` | Returns an `onOpenChange` that asks for confirmation when `form.formState.isDirty` (mobile only). |
| `useLock()` | The lock state machine in data-model.md. The lock screen is a full-screen Radix modal dialog opened last, so it sits above any open form dialog. It refuses Escape, outside taps and back. |
