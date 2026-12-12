# IPC contract: Release and cutover (new app)

Each command is registered in `collect_commands!` (`lib.rs`), `AppManifest` (`build.rs`) and
`capabilities/main.json` (`allow-<command>`), and typed in `bindings.ts` by tauri-specta. Events are
declared with tauri-specta (`collect_events!`), so their payload types are generated too; there are no
hand-written duplicate types (Constitution IV). Every command returns `Result<T, AppError>`. Only
`src/lib/backend.ts` imports the bindings.

## Updates (FR-001, FR-015–FR-017, research R7)

### Adapter methods

The four existing methods keep their names and signatures; one new method is added.

| Adapter method | Backend | Behavior |
|----------------|---------|----------|
| `onUpdateAvailable(cb)` | event `update-available` + command `get_update_status` | Subscribes. If the current status is already `available`, `cb` is called once at once (late subscriber). |
| `onUpdateDownloaded(cb)` | event `update-downloaded` + `get_update_status` | Same, for `downloaded`. |
| `downloadUpdate()` | command `download_update` | Starts the download in the background and returns at once. Does nothing unless the status is `available`. |
| `installUpdate()` | command `install_update` | Installs the downloaded update; the app exits and the installer restarts it. Does nothing unless the status is `downloaded`. |
| `onUpdateError(cb)` (new) | event `update-error` | `cb(error: UpdateError)`. Never fired for checks or offline (FR-017). |

### Types

```text
UpdateStatus = "idle" | "available" | "downloading" | "downloaded"
UpdateError  { stage: "download" | "install" }
```

Commands `get_update_status() -> UpdateStatus`, `download_update() -> ()` and
`install_update() -> ()`. Events `update-available` (no payload), `update-downloaded` (no payload)
and `update-error` (`UpdateError`).

### Sidebar behavior (`src/components/sidenav.tsx`)

The states and texts are unchanged: "Download update" → "Downloading..." → "Update now".
On `update-error` the sidebar shows the toast `t('Update failed')`, with the description
`t('Check your connection and try again.')`, and the button returns to "Download update" (D2).

## Preferences import (FR-004, FR-005, data-model.md)

| Adapter method | Command | Result |
|----------------|---------|--------|
| `takePreferencesImport()` | `take_preferences_import` | `PreferencesImport` |
| `confirmPreferencesImport()` | `confirm_preferences_import` | `()`. Records `imported`; does nothing if an outcome is already recorded. |

```text
PreferencesImport =
  | { kind: "none" }                          // already recorded, or recorded now as missing / unreadable / unsupportedVersion
  | { kind: "apply", preferences: ImportedPreferences }
ImportedPreferences {
  lang: "en" | "ar",
  settings: { primaryColor, currency, dateFormat, expiryWarningDays: number,
              lowStockThreshold: number, purchaseSaleEditMode },   // same unions as the settings store
  activeInventoryId: string | null
}
```

`main.tsx` awaits `takePreferencesImport()` before the first render. For `apply`, it sets the `lang`,
`app-settings` and `inventory` stores, then calls `confirmPreferencesImport()`.

## Old app (FR-009, FR-010, FR-012, research R2, R3)

| Adapter method | Command | Result |
|----------------|---------|--------|
| `getOldAppStatus()` | `get_old_app_status` | `OldAppStatus { installed: boolean, offerAnswered: boolean }` |
| `answerOldAppRemoval(accept)` | `answer_old_app_removal(accept: boolean)` | `OldAppRemoval = "declined" \| "removed" \| "cancelled" \| "failed"` |

- `accept = false` records `declined` and returns `declined`.
- `accept = true` does the following, then records `accepted` only on `removed`:
  1. runs the old app's `QuietUninstallString` (`/allusers /S`) with administrator rights, through
     hidden PowerShell `Start-Process -Verb RunAs -Wait`;
  2. never passes `--delete-app-data`;
  3. treats a declined administrator prompt as `cancelled`;
  4. checks the uninstall entry: `removed` if it is gone, `failed` if it is still there;
  5. on `removed`, restores the shortcuts (R2).
- The removal-offer dialog (`src/components/dialogs/old-app-removal-dialog.tsx`, new) opens after a
  successful sign-in when `installed && !offerAnswered`. It never blocks the app.

The startup check of FR-009 is not a command. It runs on the startup thread, before the database is
opened, and shows a native English and Arabic dialog (amendment A1). Its text is in Rust:

```text
Title  "Inventory Management"
Body   "The old Inventory Management app is still open. Close it, then choose Retry.\n\n
        تطبيق إدارة المخزون القديم ما زال مفتوحًا. أغلقه ثم اختر إعادة المحاولة."
Buttons  "Retry / إعادة المحاولة", "Quit / خروج"
```

## New message keys (en and ar, FR-027)

| Key (English text) | Arabic |
|--------------------|--------|
| `Update failed` | `فشل التحديث` |
| `Check your connection and try again.` | `تحقق من الاتصال ثم حاول مرة أخرى.` |
| `Remove the old app?` | `إزالة التطبيق القديم؟` |
| `Your data has moved to this app. The old app is no longer needed. Your data stays on this computer.` | `انتقلت بياناتك إلى هذا التطبيق، ولم تعد بحاجة إلى التطبيق القديم. تبقى بياناتك على هذا الجهاز.` |
| `Remove` | `إزالة` |
| `Keep it` | `الإبقاء عليه` |
| `The old app was removed.` | `تمت إزالة التطبيق القديم.` |
| `The old app was not removed.` | `لم تتم إزالة التطبيق القديم.` |

Arabic wording is to be reviewed by the maintainer (quickstart §5).

## Error reporting (FR-021–FR-024)

No IPC. The backend initializes `sentry` first thing in `run()`, before the startup thread, so
adoption and import failures are reported. The frontend initializes `@sentry/react` in `main.tsx`.
Both use the allowlist of research R8.
