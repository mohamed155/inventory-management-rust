# Contract: Bridge release (current app 2.3.0)

The bridge release is built on branch `bridge-release` of the current app's repository, in a separate
`git worktree` created from tag `v2.2.1` (research R11). Nothing else in that repository is touched,
and nothing is pushed. It changes nothing but the items below (FR-003).

## Launch decision (main process, `src/electron.ts`)

| Condition at launch | What the app does |
|---------------------|-------------------|
| `<userData>\app.db.adopted` exists (the new app has adopted the database) | Opens the window with `?screen=moved` **without** opening the database (FR-009a). |
| The window re-created after a failed install (`?move=failed&reason=…`) | The database is already open; the move screen opens on the failed state. |
| Otherwise | Opens normally, with the database, and shows the move screen over the first screen. It is offered at every launch until the move is done (US1/AC2). |

## IPC added to the preload bridge (`window.electronAPI`)

| Method | Direction | Behavior |
|--------|-----------|----------|
| `startMove(preferences)` | renderer → main | `preferences` is `{ lang, settings, activeInventoryId }`, read from `localStorage` (`lang`, `app-settings`, `inventory`; never `user`). It runs the move steps in research R5 and emits progress. |
| `onMoveProgress(cb)` | main → renderer | `cb({ step: "export" \| "download" \| "verify" \| "close" \| "install", percent?: number })` |
| `onMoveFailed(cb)` | main → renderer | `cb({ step, reason: "network" \| "disk" \| "verification" \| "cancelled" \| "failed" })`; the app stays usable. |
| `openNewApp()` | renderer → main | From the "moved" screen. Starts the new app from the path in its uninstall entry `HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\Inventory Management`: `DisplayIcon` (`"<folder>\inventory-management.exe"`), falling back to `InstallLocation` plus `MainBinaryName`. Then it quits. |
| `useOldAppAnyway()` | renderer → main | Checks for `inventory-management.exe` for this user (R3). Returns `{ ok: false }` while the new app is running. Otherwise it opens the database, returns `{ ok: true }`, and the app continues normally. |

The renderer never reads or writes files itself.

## Files written

- `<userData>\preferences-export.json`: format in data-model.md (`PreferencesExport`, `formatVersion: 1`).
- `%TEMP%\inventory-management-move\<installer name>`: the downloaded installer. It is deleted after
  a failed verification and left for Windows to clean otherwise.

## Closing and the installer run

- **Close**: the main process closes every window and stays alive. Today the window's `close` handler
  calls `app.quit()`, and Electron quits when the last window closes. A move phase suppresses both
  only after the windows were closed on purpose for the installer. Closing the window while the move is
  still exporting or downloading cancels it (the download is aborted and its partial file deleted) and
  quits as usual, so the app is never left running without a window.
- **Database**: it is not disconnected. `initPrismaActions` binds 67 handlers to one client and cannot
  run twice, and nothing writes during the install. On success the old app starts the new app and exits
  within seconds, inside the new app's 5-second wait (research R3).
- **Run**: a hidden, non-elevated PowerShell runs `Start-Process "<installer>" -ArgumentList '/P'
  -Verb RunAs -Wait -PassThru`, and the main process waits for it (research R5). A declined prompt
  exits with `1223`. The installer is **not** asked to relaunch the app (`/R`): if an administrator typed
  their own password at the prompt, the installer would start the new app under that other account, which
  adopts that account's empty data folder.
- **Result**: success means `HKLM\…\Uninstall\Inventory Management` reports `DisplayVersion ==
  BridgeTarget.version` (32- and 64-bit registry views), read after PowerShell exits. On success the old
  app starts the new app itself, without administrator rights (the `DisplayIcon` path of `openNewApp`),
  then quits. Otherwise it re-opens its window with `?move=failed&reason=<reason>`, so the failed screen
  does not depend on an event reaching a window that is still loading.

## Screens and texts (en and ar, right-to-left in Arabic, FR-008, FR-027)

| Screen | Content (English; Arabic to be added with the same keys) |
|--------|-----------------------------------------------------------|
| Move offer | Title "Inventory Management is moving to a new version". Body: all data is kept, and nothing is deleted; you will sign in once with your usual username and password; Windows will ask for permission to install; the permission window may say "Unknown publisher", which is expected; if Windows shows "Windows
protected your PC", choose "More info" and then "Run anyway". Buttons "Move now", "Later". |
| Progress | "Downloading the new version… {percent}%", "Checking the download…", "Starting the installer…" |
| Move failed | "The move did not finish. Your data has not changed. You can try again." Reasons: no connection; not enough disk space; the download was damaged; the installation was cancelled (an administrator must approve it); the installation failed. Button "Try again". |
| Moved | Title "Inventory Management has moved". Body "Your data is now in the new app." Main button "Open the new app"; smaller choice "Use the old app anyway". |
| Use anyway blocked | "Close the new app first, then try again." |

## Error reporting in the bridge release

The existing reporting is kept. Failed move steps are reported with a fixed message
`MOVE_<STEP>_<REASON>`, with no paths and no data (FR-022).

## Publishing

- `package.json` version is `2.3.0`.
- `.github/workflows/publish.yml` runs on `workflow_dispatch` only, so a merge to `master` publishes
  nothing (FR-013). The maintainer runs it once for the bridge release.
- `README.md` points to the new app's download.
